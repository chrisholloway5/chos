//! Writes down what two PCs ask of their cards, and repeats it from that list alone.
//!
//! With CHOS_NET_LIFE set, the lists are also saved in that folder, for `gpu/`, which
//! repeats them on the GPU.

use chos_bus::{Bus, BusError};
use chos_firewall::Firewall;

use super::pretend::{Pretend, Random};
use super::replay::{App, BARRIER, LOAD, Line, NOW, Place, READ, STORE, WRITE, add, byte, replay};
use super::router;
use super::whole::Pair;
use crate::network::Network;

struct Recorder<'a> {
    card: &'a mut Pretend,
    lines: &'a mut Vec<Line>,
}

impl Recorder<'_> {
    fn note(&mut self, what: u32, window: u32, offset: u32, result: Result<u64, BusError>) {
        let (failed, value) = (result.is_err() as u32, result.unwrap_or_default());
        self.lines.push(Line { what, window, offset, failed, value });
    }
}

impl Bus for Recorder<'_> {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let result = self.card.read32(window, offset);
        self.note(READ, window, offset, result.map(u64::from));
        result
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        let result = self.card.write32(window, offset, value);
        self.note(WRITE, window, offset, result.map(|()| value as u64));
        result
    }

    fn memory_size(&self) -> u32 {
        self.card.memory_size()
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        self.card.device_address(offset)
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        let result = self.card.load32(offset);
        self.note(LOAD, 0, offset, result.map(u64::from));
        result
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        let result = self.card.store32(offset, value);
        self.note(STORE, 0, offset, result.map(|()| value as u64));
        result
    }

    fn barrier(&mut self) {
        self.card.barrier();
        self.note(BARRIER, 0, 0, Ok(0));
    }

    fn now_us(&mut self) -> u64 {
        let now = self.card.now_us();
        self.note(NOW, 0, 0, Ok(now));
        now
    }
}

fn bytes_of<T>(value: &T) -> &[u8] {
    // SAFETY: only for writing it to a file, which the GPU reads as the same type.
    unsafe { std::slice::from_raw_parts((value as *const T).cast(), size_of::<T>()) }
}

fn copy<T>(value: &T) -> Box<T> {
    let mut copy = Box::<T>::new_uninit();
    // SAFETY: both have the same type, which holds no pointers and frees nothing.
    unsafe {
        std::ptr::copy_nonoverlapping(value, copy.as_mut_ptr(), 1);
        copy.assume_init()
    }
}

/// The sum that a program must have over what the other one sends.
fn right_sum(serves: u32, length: u32) -> u64 {
    (0..length).fold(0, |sum, at| add(sum, byte(serves, at)))
}

#[test]
fn a_life_on_the_network_can_be_repeated_exactly() {
    const LENGTH: u32 = 200_000;
    let mut pair = Pair::unjoined();
    let mut random = Random(12);
    let begin: Vec<(Box<Network>, Box<Firewall>)> =
        pair.pcs.iter().map(|pc| (copy(&*pc.net), copy(&*pc.wall))).collect();
    // SAFETY: plain numbers.
    let zero: App = unsafe { std::mem::zeroed() };
    let first = [0, 1].map(|serves| App { serves, length: LENGTH, ..zero });
    let mut apps = first;
    let mut lines = [Vec::new(), Vec::new()];
    let mut polls = 0;
    while apps.iter().any(|app| app.stage != 5 && app.failed == 0) {
        for from in 0..2 {
            let pc = &mut pair.pcs[from];
            pc.bus.now += 100;
            apps[from].act(&mut pc.net);
            let mut card = Recorder { card: &mut pc.bus, lines: &mut lines[from] };
            pc.net.poll(&mut card, &mut pc.wall);
            for frame in std::mem::take(&mut pc.bus.sent) {
                router::learn(&frame);
                let answers = router::answer(&frame);
                pair.pcs[from].bus.inbox.extend(answers);
                // Lost, twice, or fine.
                let copies = match random.below(100) {
                    0 => 0,
                    1 => 2,
                    _ => 1,
                };
                for _ in 0..copies {
                    pair.pcs[1 - from].bus.inbox.push_back(frame.clone());
                }
            }
        }
        polls += 1;
        assert!(polls < 200_000, "it never ended: {apps:?}");
    }
    for (pc, app) in apps.iter().enumerate() {
        assert_eq!((app.failed, app.pings, app.names), (0, 1, 1), "{app:?}");
        assert_eq!(app.sum, right_sum(1 - app.serves, LENGTH), "{app:?}");
        println!("PC {pc}: {polls} turns, {} questions to the card", lines[pc].len());
    }
    for (pc, (net, wall)) in begin.iter().enumerate() {
        if let Ok(folder) = std::env::var("CHOS_NET_LIFE") {
            let save = |name: &str, bytes: &[u8]| {
                std::fs::write(format!("{folder}/{name}{pc}"), bytes).expect("room for a file");
            };
            save("net", bytes_of(&**net));
            save("wall", bytes_of(&**wall));
            save("app", bytes_of(&first[pc]));
            save("end", bytes_of(&apps[pc]));
            let lines = lines[pc].iter().flat_map(|line| bytes_of(line).to_vec());
            save("lines", &lines.collect::<Vec<u8>>());
        }
        let (mut net, mut wall, mut app) = (copy(&**net), copy(&**wall), first[pc]);
        let mut place = Place { at: 0, wrong: 0, polls: 0 };
        replay(&mut net, &mut wall, &mut app, &lines[pc], &mut place, u32::MAX);
        assert_eq!(place, Place { at: lines[pc].len() as u64, wrong: 0, polls });
        assert_eq!(app, apps[pc]);
    }
}
