//! Random events for tests: devices that lie, drivers that crash, and an owner who
//! never stops changing things. The same seed always gives the same events, on the
//! GPU and on the processor.

use crate::device::{Bus, DEVICES, Protection};
use crate::pci::Answers;
use crate::run::{Run, Step};
use crate::sample::{self, GOOD, Kit, PACKAGES, USB};
use crate::state::{DRIVERS, DeviceId, Drivers};
use crate::text::{copy, trim};

/// Sees everything that happens, so that a test can keep its own books.
pub trait Watch {
    fn asked(&mut self, _state: &Drivers, _step: &Step) {}
    fn loaded(&mut self, _run: Run, _right_file: bool) {}
    fn ended(&mut self, _run: Run) {}
    fn approved(&mut self, _package: usize, _yes: bool) {}
    fn trusted(&mut self, _maker: usize, _yes: bool) {}
    fn installed(&mut self, _package: usize) {}
}

/// Looks at nothing.
pub struct Nobody;
impl Watch for Nobody {}

/// What the pretend service manager knows about one run.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
#[repr(C)]
struct Track {
    number: u64,
    phase: Phase,
    driver: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
#[repr(u32)]
enum Phase {
    #[default]
    Nothing = 0,
    Loading,
    Loaded,
    Starting,
    Started,
    Ready,
    Stopping,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(C)]
pub struct Storm {
    seed: u64,
    pub now: u64,
    /// While above 0, everything works as it should, so that versions get the
    /// chance to prove themselves.
    calm: u32,
    /// How many keys and approvals were withdrawn. Too many and nothing runs.
    pub withdrawn: u32,
    tracks: [Track; DEVICES],
}

impl Storm {
    pub const fn new(seed: u64) -> Self {
        let nothing = Track { number: 0, phase: Phase::Nothing, driver: 0 };
        Storm { seed, now: 0, calm: 0, withdrawn: 0, tracks: [nothing; DEVICES] }
    }

    /// A number below `end`, from the "splitmix64" recipe.
    pub fn below(&mut self, end: u32) -> u32 {
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 32) as u32 % end
    }

    /// Sets up a PC with all its devices and the first version of every driver.
    pub fn begin<W: Watch>(&mut self, state: &mut Drivers, kit: &Kit, watch: &mut W) {
        let _ = state.set_up(&kit.setup);
        let mut i = 0;
        while i < 2 {
            let _ = state.add_key(&kit.keys[i], trim(&kit.makers[i]));
            watch.trusted(i, true);
            i += 1;
        }
        i = 0;
        while i < PACKAGES {
            if state.approve(&kit.packages[i].digest).is_ok() {
                watch.approved(i, true);
            }
            i += 1;
        }
        i = 0;
        while i < sample::DEVICES {
            let _ = state.pci_arrived(kit.places[i], &kit.answers[i], kit.protection(i), 0);
            i += 1;
        }
        i = 0;
        while i < GOOD {
            self.install(i, state, kit, watch);
            i += 3;
        }
    }

    /// Makes one thing happen.
    pub fn go<W: Watch>(&mut self, state: &mut Drivers, kit: &Kit, watch: &mut W) {
        if self.calm > 0 {
            self.calm -= 1;
            self.calm_step(state, watch);
            return;
        }
        match self.below(1000) {
            0..350 => {
                self.ask(state, watch);
            }
            350..700 => {
                let row = self.below(DEVICES as u32) as usize;
                // Look for a run that is going on, so that most tries do something.
                let mut i = 0;
                while i < DEVICES && self.tracks[(row + i) % DEVICES].number == 0 {
                    i += 1;
                }
                self.answer((row + i) % DEVICES, state, watch);
            }
            700..760 => self.now += self.below(1500) as u64,
            760..765 => self.now += self.below(60_000) as u64,
            765..840 => self.pci_arrives(state, kit),
            840..900 => self.usb_arrives(state, kit),
            900..915 => self.something_leaves(state),
            915..920 => self.fixed_arrives(state),
            920..924 => self.calm = 160,
            _ => self.owner(state, kit, watch),
        }
    }

    /// Asks once what to do next, and remembers it.
    fn ask<W: Watch>(&mut self, state: &mut Drivers, watch: &mut W) -> bool {
        let step = state.poll(self.now);
        watch.asked(state, &step);
        match step {
            Step::Idle => return false,
            Step::Again => {}
            Step::Load { run, driver, .. } => {
                self.tracks[run.device as usize] =
                    Track { number: run.number, phase: Phase::Loading, driver };
            }
            Step::Start { run } => self.tracks[run.device as usize].phase = Phase::Starting,
            Step::Stop { run, .. } => self.tracks[run.device as usize].phase = Phase::Stopping,
        }
        true
    }

    /// Reports what a well-behaved driver would do next.
    fn behave<W: Watch>(&mut self, row: usize, state: &mut Drivers, watch: &mut W) {
        let track = self.tracks[row];
        let run = Run { device: row as u32, number: track.number };
        let now = self.now;
        let next = match track.phase {
            Phase::Loading => {
                let sha256 = state.devices()[row].file_sha256;
                watch.loaded(run, true);
                let _ = state.loaded(run, &sha256, now);
                Phase::Loaded
            }
            Phase::Starting => {
                let _ = state.started(run, now);
                Phase::Started
            }
            Phase::Started => {
                let _ = state.ready(run, now);
                Phase::Ready
            }
            Phase::Ready => {
                let _ = state.heartbeat(run, now);
                Phase::Ready
            }
            Phase::Stopping => return self.end(row, state, watch),
            Phase::Nothing | Phase::Loaded => track.phase,
        };
        self.tracks[row].phase = next;
    }

    fn end<W: Watch>(&mut self, row: usize, state: &mut Drivers, watch: &mut W) {
        let run = Run { device: row as u32, number: self.tracks[row].number };
        // First, because afterwards its memory may go to somebody else.
        watch.ended(run);
        let _ = state.ended(run, self.now);
        self.tracks[row] = Track::default();
    }

    fn calm_step<W: Watch>(&mut self, state: &mut Drivers, watch: &mut W) {
        self.now += 4000;
        let mut row = 0;
        while row < DEVICES {
            if self.tracks[row].number != 0 {
                self.behave(row, state, watch);
            }
            row += 1;
        }
        let mut left = 64;
        while left > 0 && self.ask(state, watch) {
            left -= 1;
        }
    }

    fn answer<W: Watch>(&mut self, row: usize, state: &mut Drivers, watch: &mut W) {
        let track = self.tracks[row];
        if track.number == 0 {
            return;
        }
        let run = Run { device: row as u32, number: track.number };
        // The versions 1.1 never get ready, so that going back is needed often.
        let number = state.drivers()[track.driver as usize].current().number;
        let is_dud = number[1] == 1 && matches!(track.phase, Phase::Started);
        match self.below(100) {
            0..70 if !is_dud => self.behave(row, state, watch),
            // It crashes, or stops without being asked.
            70..74 => self.end(row, state, watch),
            74..80 if matches!(track.phase, Phase::Loading) => {
                watch.loaded(run, false);
                let wrong = [self.below(256) as u8; 32];
                let _ = state.loaded(run, &wrong, self.now);
                self.tracks[row].phase = Phase::Loaded;
            }
            // Reports at the wrong moment, about an old run, or about nothing.
            80..88 => {
                let made_up = Run {
                    device: if self.below(2) == 0 { run.device } else { self.below(400) },
                    number: if self.below(2) == 0 {
                        run.number - 1
                    } else {
                        u64::from(self.below(u32::MAX))
                    },
                };
                if made_up != run {
                    let _ = state.ready(made_up, self.now);
                    let _ = state.started(made_up, self.now);
                    let _ = state.heartbeat(made_up, self.now);
                }
                if !matches!(track.phase, Phase::Started) {
                    let _ = state.ready(run, self.now);
                }
            }
            _ => {}
        }
    }

    fn pci_arrives(&mut self, state: &mut Drivers, kit: &Kit) {
        let i = self.below(sample::DEVICES as u32) as usize;
        let mut place = kit.places[i];
        let mut answers = Answers { config: kit.answers[i].config, sizes: kit.answers[i].sizes };
        let mut protection = kit.protection(i);
        if self.below(2) == 0 {
            // It lies about a few things.
            let mut left = 1 + self.below(4);
            while left > 0 {
                left -= 1;
                let at = self.below(256 + 24) as usize;
                // Mostly the parts that matter.
                let at = if self.below(3) > 0 { at % 0x40 } else { at };
                let bits = 1u8 << self.below(8);
                if at < 256 {
                    answers.config[at] ^= bits;
                } else {
                    answers.sizes[(at - 256) / 4] ^= (bits as u32) << ((at % 4) * 8);
                }
            }
            if self.below(2) == 0 {
                // It pretends to be at a place where nothing is.
                place = place & !0xff | self.below(256);
            }
            if self.below(4) == 0 {
                // It claims the memory of another device, or of chos.
                let other = self.below(sample::DEVICES as u32) as usize;
                let from = &kit.answers[other].config[0x10..0x28];
                copy(&mut answers.config[0x10..0x28], from);
                answers.sizes = kit.answers[other].sizes;
            }
            if self.below(8) == 0 {
                protection = Protection::NONE;
            }
        }
        let _ = state.pci_arrived(place, &answers, protection, self.now);
    }

    /// A random device that fits, or any device at all.
    fn pick(&mut self, state: &Drivers, bus: Bus) -> DeviceId {
        let from = self.below(DEVICES as u32) as usize;
        let mut i = 0;
        while i < DEVICES {
            let row = (from + i) % DEVICES;
            if state.devices()[row].bus() as u32 == bus as u32 {
                return state.id(row);
            }
            i += 1;
        }
        DeviceId { row: self.below(DEVICES as u32 + 8), generation: self.below(4) }
    }

    /// A USB controller that works, if there is one.
    fn pick_controller(&mut self, state: &Drivers) -> Run {
        let from = self.below(DEVICES as u32) as usize;
        let mut i = 0;
        while i < DEVICES {
            let row = (from + i) % DEVICES;
            if state.devices()[row].is_usb_controller()
                && matches!(self.tracks[row].phase, Phase::Ready)
            {
                break;
            }
            i += 1;
        }
        let row = (from + i) % DEVICES;
        Run { device: row as u32, number: self.tracks[row].number }
    }

    fn usb_arrives(&mut self, state: &mut Drivers, kit: &Kit) {
        let by = self.pick_controller(state);
        let parent = if self.below(3) == 0 {
            self.pick(state, Bus::Usb)
        } else {
            state.id(by.device as usize)
        };
        let mut usb = kit.usb[self.below(USB as u32) as usize];
        if self.below(2) == 0 {
            let mut left = 1 + self.below(3);
            while left > 0 {
                left -= 1;
                let at = self.below(18 + usb.length) as usize;
                let value = self.below(256) as u8;
                if at < 18 {
                    usb.device[at] = value;
                } else {
                    usb.settings[at - 18] = value;
                }
            }
        }
        let port = self.below(8) as u8;
        let _ = state.usb_arrived(by, parent, port, &usb.device, usb.settings(), self.now);
    }

    fn fixed_arrives(&mut self, state: &mut Drivers) {
        let window = crate::range::Range::new(0xdf00_0000 + (self.below(64) as u64) * 2048, 1024);
        let Some(window) = window else { return };
        let windows = [window, crate::range::Range::EMPTY];
        let _ = state.fixed_arrived(b"PNP0303\0", [9, 0], &windows, 1, self.now);
    }

    fn something_leaves(&mut self, state: &mut Drivers) {
        if self.below(2) == 0 {
            let by = self.pick_controller(state);
            let id = self.pick(state, Bus::Usb);
            let _ = state.usb_gone(by, id, self.now);
        } else {
            let bus = if self.below(4) == 0 { Bus::Fixed } else { Bus::Pci };
            let id = self.pick(state, bus);
            let _ = state.device_gone(id, self.now);
        }
    }

    fn install<W: Watch>(&mut self, number: usize, state: &mut Drivers, kit: &Kit, watch: &mut W) {
        let package = &kit.packages[number];
        if state.install(&package.bytes, &package.file, self.now).is_ok() {
            watch.installed(number);
        }
    }

    fn owner<W: Watch>(&mut self, state: &mut Drivers, kit: &Kit, watch: &mut W) {
        let driver = self.below(DRIVERS as u32 + 1) as usize % 12;
        let package = self.below(PACKAGES as u32) as usize;
        match self.below(400) {
            0..250 => self.install(package, state, kit, watch),
            250..265 => {
                let _ = state.remove(driver);
            }
            265..275 => {
                let _ = state.set_driver_on(driver, false);
            }
            275..300 => {
                let _ = state.set_driver_on(driver, true);
            }
            300..310 => {
                let _ = state.roll_back(driver);
            }
            310..325 => {
                let _ = state.try_again(driver);
            }
            325..350 => {
                let id = self.pick(state, Bus::Pci);
                let on = self.below(4) > 0;
                let _ = state.set_device_on(id, on);
            }
            350..355 => {
                let id = self.pick(state, Bus::Pci);
                let _ = state.accept_unprotected(id, true);
            }
            355..360 => {
                if state.withdraw_approval(&kit.packages[package].digest).is_ok() {
                    watch.approved(package, false);
                    self.withdrawn += 1;
                }
            }
            360..398 => {
                if state.approve(&kit.packages[package].digest).is_ok() {
                    watch.approved(package, true);
                }
            }
            // Rare, because a withdrawn key never comes back.
            _ if self.below(50) == 0 => {
                let maker = self.below(2) as usize;
                if state.withdraw_key(&kit.keys[maker]).is_ok() {
                    watch.trusted(maker, false);
                    self.withdrawn += 1;
                }
            }
            _ => {}
        }
    }
}
