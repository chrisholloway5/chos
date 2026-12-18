mod hardware;
mod lists;
mod rules;
mod storm;
mod trust;

use crate::device::{Bus, Stage};
use crate::package::{Match, Needs};
use crate::run::{Run, Step};
use crate::sample::{self, Kit};
use crate::state::Drivers;

/// A fresh engine. Made from zero bytes, the way the GPU starts it.
fn empty() -> Box<Drivers> {
    // SAFETY: zero bytes are a valid `Drivers`, as its documentation promises.
    unsafe { Box::<Drivers>::new_zeroed().assume_init() }
}

/// A PC under test, with a service manager that does as it is told.
struct Pc {
    state: Box<Drivers>,
    kit: Box<Kit>,
    now: u64,
    /// Runs that were started and not told to stop.
    running: Vec<Run>,
    /// What to do with the drivers whose version has this number.
    broken: Vec<([u16; 4], Fault)>,
    log: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    /// Starts, but never says it is ready.
    NeverReady,
    /// Gets ready and then crashes.
    Crashes,
    /// The file on the drive was changed.
    Altered,
    /// Does not react when asked to stop.
    WontStop,
    /// Says nothing after it got ready.
    Silent,
}

impl Pc {
    fn new() -> Pc {
        let kit = Box::new(Kit::new());
        let mut state = empty();
        state.set_up(&kit.setup).unwrap();
        for i in 0..2 {
            state.add_key(&kit.keys[i], crate::sample::MAKERS[i]).unwrap();
        }
        for package in &kit.packages {
            state.approve(&package.digest).unwrap();
        }
        Pc { state, kit, now: 0, running: vec![], broken: vec![], log: vec![] }
    }

    fn with_devices() -> Pc {
        let mut pc = Pc::new();
        for i in 0..crate::sample::DEVICES {
            pc.arrive(i);
        }
        pc
    }

    fn arrive(&mut self, i: usize) -> usize {
        let protection = self.kit.protection(i);
        let (place, answers) = (self.kit.places[i], &self.kit.answers[i]);
        self.state.pci_arrived(place, answers, protection, self.now).unwrap().row as usize
    }

    fn install(&mut self, driver: usize, version: usize) -> Result<usize, crate::Refusal> {
        let package = &self.kit.packages[driver * 3 + version];
        self.state.install(&package.bytes, &package.file, self.now)
    }

    /// Installs a driver that is made up for one test.
    fn custom(&mut self, name: &[u8], entry: Match, needs: Needs) -> usize {
        let mut description = sample::describe(0, 0);
        description.name = [0; 32];
        description.name[..name.len()].copy_from_slice(name);
        description.version.matches[0] = entry;
        description.version.needs = needs;
        let file = sample::read_file(&sample::file_bytes(0, 0), b"");
        let package = sample::sign(&description, &sample::key(0), file);
        self.state.approve(&package.digest).unwrap();
        self.state.install(&package.bytes, &package.file, self.now).unwrap()
    }

    fn fault(&self, row: usize) -> Option<Fault> {
        let version = self.state.devices[row].version;
        self.broken.iter().find(|(number, _)| *number == version).map(|(_, fault)| *fault)
    }

    /// Carries out everything that can be done now.
    fn settle(&mut self) {
        let now = self.now;
        for _ in 0..5000 {
            match self.state.poll(now) {
                Step::Idle => return,
                Step::Again => {}
                Step::Load { run, file_sha256, driver } => {
                    assert_eq!(self.state.grant(run, 0), None, "rights before the check");
                    let row = run.device as usize;
                    let name = String::from_utf8(self.state.drivers[driver as usize].name().into());
                    self.log.push(format!("load {} {row}", name.unwrap()));
                    let altered = self.fault(row) == Some(Fault::Altered);
                    let sha256 = if altered { [1; 32] } else { file_sha256 };
                    self.state.loaded(run, &sha256, now).unwrap();
                }
                Step::Start { run } => {
                    self.running.push(run);
                    self.state.started(run, now).unwrap();
                    let fault = self.fault(run.device as usize);
                    if fault != Some(Fault::NeverReady) {
                        self.state.ready(run, now).unwrap();
                    }
                    if fault == Some(Fault::Crashes) {
                        self.running.retain(|r| *r != run);
                        self.state.ended(run, now).unwrap();
                    }
                }
                Step::Stop { run, force } => {
                    self.log.push(format!("stop {} {force}", run.device));
                    if force || self.fault(run.device as usize) != Some(Fault::WontStop) {
                        self.running.retain(|r| *r != run);
                        self.state.ended(run, now).unwrap();
                    }
                }
            }
        }
        panic!("never settles");
    }

    /// Lets time pass, with heartbeats from everything that works.
    fn wait(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            self.now = end.min(self.now + 1000);
            for run in self.running.clone() {
                let working = self.state.devices[run.device as usize].stage == Stage::Running;
                if working && self.fault(run.device as usize) != Some(Fault::Silent) {
                    self.state.heartbeat(run, self.now).unwrap();
                }
            }
            self.settle();
        }
    }

    fn row_at(&self, bus: u8, device: u8, function: u8) -> usize {
        let place = crate::arrive::pci_place(0, bus, device, function);
        let found = |d: &crate::device::Device| d.bus == Bus::Pci && d.place == place;
        self.state.devices.iter().position(found).unwrap()
    }

    fn run_of(&self, row: usize) -> Run {
        Run { device: row as u32, number: self.state.devices[row].run }
    }

    /// The driver that works for this device, and its version.
    fn working(&self, row: usize) -> Option<(String, [u16; 4])> {
        let device = &self.state.devices[row];
        (device.stage == Stage::Running).then(|| {
            let name = self.state.drivers[device.driver as usize].name();
            (String::from_utf8(name.into()).unwrap(), device.version)
        })
    }
}

const V10: [u16; 4] = [1, 0, 0, 0];
const V11: [u16; 4] = [1, 1, 0, 0];
const V20: [u16; 4] = [2, 0, 0, 0];

fn is(name: &str, version: [u16; 4]) -> Option<(String, [u16; 4])> {
    Some((name.into(), version))
}
