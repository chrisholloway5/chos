//! A million random answers for each kind of drive. Whatever the drive says, the
//! driver must not panic, hang, do too much at once, or ask for anything out of
//! range. The pretend drives check every command against the open range.

use crate::ahci::PretendAhci;
use crate::nvme::PretendNvme;
use crate::world::{Handle, Model, Random, Script, check_memory, check_register};
use chos_bus::{Bus, BusError};
use chos_storage::{Drive, Error, Hardware, MEMORY_BYTES, Progress, SLOTS, Slot, State, trim};
use std::cell::Cell;
use std::rc::Rc;

const LIMIT_US: u64 = 1_000_000;
/// The most one call of `poll` may use the bus.
const MOST_TRIPS: u64 = 2500;
/// Longer than this a request may never take, whatever happens. Commands that
/// need the drive to themselves can all queue up, and each may time out.
const PATIENCE_US: u64 = 100 * LIMIT_US;

/// What happened, to show that the test reached every part of the driver.
#[derive(Default, Debug)]
struct Tally {
    answers: u64,
    drives: u32,
    started: u32,
    failed: u32,
    off: u32,
    restarts: u32,
    good: u32,
    bad: u32,
    lost: u32,
    unlocked: u32,
    written: u32,
    refused: u32,
}

/// One drive from start to end, used by a caller that does everything at random.
fn one_life<M: Model>(seed: u64, chaos: u32, tally: &mut Tally) {
    let blocks = 2000;
    let depth = [32, 5, 0][seed as usize % 3];
    let bad_block = seed.is_multiple_of(4).then_some(50);
    let script = Script { chaos, blocks, depth, bad_block, ..Script::default() };
    let world = Handle::<M>::new(script, seed);
    let mut drive = M::driver(world.clone(), LIMIT_US);
    let mut random = Random(seed ^ 0x1234_5678_9abc);
    let mut open: Vec<(Slot, u64)> = Vec::new();
    let mut fault = None;
    tally.drives += 1;
    let length = 3000 + random.below(3000);
    let mut was_ready = false;

    for step in 0..length {
        let trips = world.look().trips;
        let state = drive.poll();
        assert!(world.look().trips - trips <= MOST_TRIPS, "too much work in one call");
        if state == State::Ready && !was_ready {
            tally.started += 1;
        }
        was_ready = state == State::Ready;
        if drive.fault() != fault {
            fault = drive.fault();
            tally.restarts += 1;
        }

        // Usually a moment passes, and sometimes a long time.
        let us = if random.chance(300) { random.below(2 * LIMIT_US) } else { random.below(200) };
        world.pass(us);
        let now = world.look().now;

        let blocks = drive.identity().map_or(0, |identity| identity.blocks);
        let first = if random.chance(5_000) { random.next() } else { random.below(blocks.max(1)) };
        match random.below(12) {
            0..3 => open.extend(drive.read(first, random.below(66) as u32).map(|slot| (slot, now))),
            3..6 => {
                if let Ok(slot) = drive.reserve() {
                    let words = vec![step as u32; 128 * random.below(4) as usize];
                    drive.put(slot, &words).unwrap();
                    match drive.write(slot, first) {
                        Ok(()) => {
                            tally.written += 1;
                            open.push((slot, now));
                        }
                        Err(_) => {
                            tally.refused += 1;
                            drive.release(slot).unwrap();
                        }
                    }
                }
            }
            6 if random.chance(20_000) => open.extend(drive.flush().map(|slot| (slot, now))),
            7 if random.chance(20_000) => open.extend(drive.ask_health().map(|slot| (slot, now))),
            8 if random.chance(20_000) => {
                let serial = drive.identity().map_or([b'?'; 20], |identity| identity.serial);
                let count = random.below(200);
                let opened = drive.unlock(trim(&serial), first, count).is_ok();
                world.core().allowed = opened.then_some((first, count));
                tally.unlocked += opened as u32;
            }
            9 if random.chance(2_000) => {
                drive.lock();
                world.core().allowed = None;
            }
            10 if random.chance(100) => drive.shut_down(),
            _ => {}
        }

        open.retain(|&(slot, since)| {
            match drive.outcome(slot) {
                Ok(Progress::Waiting) => {
                    assert!(now - since < PATIENCE_US, "a request hangs");
                    assert_eq!(drive.release(slot), Err(Error::Busy));
                    return true;
                }
                Ok(Progress::Done) => {
                    tally.good += 1;
                    // Either may be refused, depending on what this slot was.
                    let _ = drive.get(slot, 0, &mut [0; 128]);
                    let _ = drive.health(slot);
                }
                Err(Error::Lost) => tally.lost += 1,
                Err(_) => tally.bad += 1,
            }
            drive.release(slot).unwrap();
            false
        });
        if matches!(state, State::Failed | State::Off) {
            assert!(open.is_empty(), "requests left open at the end");
            break;
        }
    }
    // Everything that is still open must come to an end too.
    let end = world.look().now + PATIENCE_US;
    while open.iter().any(|&(slot, _)| drive.outcome(slot) == Ok(Progress::Waiting)) {
        assert!(world.look().now < end, "a request hangs");
        drive.poll();
        world.pass(LIMIT_US / 100);
    }
    match drive.state() {
        State::Failed => tally.failed += 1,
        State::Off => tally.off += 1,
        _ => {}
    }
    tally.answers += world.look().answers;
}

fn a_million_answers<M: Model>() {
    let mut tally = Tally::default();
    let mut seed = 1;
    while tally.answers < 1_000_000 {
        // From hardly ever to all the time, so that some lies come early and
        // others in the middle of work.
        let chaos = [10, 50, 200, 1_000, 5_000][seed as usize % 5];
        one_life::<M>(seed, chaos, &mut tally);
        seed += 1;
        assert!(seed < 5000, "the driver hardly does anything any more");
    }
    println!("{}: {tally:?}", std::any::type_name::<M>());
    for (count, what) in [
        (tally.started, "started"),
        (tally.failed, "given up"),
        (tally.off, "shut down"),
        (tally.restarts, "restarted"),
        (tally.good, "good requests"),
        (tally.bad, "bad requests"),
        (tally.lost, "lost requests"),
        (tally.unlocked, "unlocked"),
        (tally.written, "writes accepted"),
        (tally.refused, "writes refused"),
    ] {
        assert!(count > 10, "only {count} {what}, so this proves little");
    }
}

#[test]
fn a_million_answers_from_nvme() {
    a_million_answers::<PretendNvme>();
}

#[test]
fn a_million_answers_from_sata() {
    a_million_answers::<PretendAhci>();
}

/// Not even memory works: every single value is made up.
struct Noise {
    random: Random,
    window: u32,
    now: u64,
    answers: Rc<Cell<u64>>,
    trips: Rc<Cell<u64>>,
}

impl Noise {
    fn value(&mut self) -> u32 {
        self.answers.set(self.answers.get() + 1);
        match self.random.below(4) {
            0 => 0,
            1 => 1 << self.random.below(32),
            2 => self.random.next() as u32 & self.random.next() as u32,
            _ => self.random.next() as u32,
        }
    }
}

impl Bus for Noise {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        check_register(window == self.window, offset);
        self.trips.set(self.trips.get() + 1);
        Ok(self.value())
    }
    fn write32(&mut self, window: u32, offset: u32, _: u32) -> Result<(), BusError> {
        check_register(window == self.window, offset);
        self.trips.set(self.trips.get() + 1);
        Ok(())
    }
    fn memory_size(&self) -> u32 {
        MEMORY_BYTES
    }
    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        assert!(offset < MEMORY_BYTES);
        Ok(offset as u64)
    }
    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        check_memory(offset);
        self.trips.set(self.trips.get() + 1);
        Ok(self.value())
    }
    fn store32(&mut self, offset: u32, _: u32) -> Result<(), BusError> {
        check_memory(offset);
        self.trips.set(self.trips.get() + 1);
        Ok(())
    }
    fn barrier(&mut self) {}
    fn now_us(&mut self) -> u64 {
        self.now += self.random.below(5000);
        self.now
    }
}

fn pure_noise<H: Hardware>(window: u32, driver: fn(Noise) -> Drive<Noise, H>) {
    let (answers, trips) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut seed = 1;
    while answers.get() < 1_000_000 {
        seed += 1;
        let random = Random(seed * 0x9e37_79b9);
        let (answers, trips) = (answers.clone(), trips.clone());
        let mut drive = driver(Noise { random, window, now: 0, answers, trips: trips.clone() });
        let mut open = Vec::new();
        for step in 0.. {
            let before = trips.get();
            let state = drive.poll();
            assert!(trips.get() - before <= MOST_TRIPS, "too much work in one call");
            if matches!(state, State::Failed | State::Off) {
                break;
            }
            assert!(step < 1_000_000, "the driver hangs");
            open.extend(drive.read(step % 8, 1));
            open.extend(drive.flush());
            open.extend(drive.ask_health());
            open.retain(|&slot| {
                let _ = drive.health(slot);
                drive.release(slot).is_err()
            });
            assert!(open.len() <= SLOTS);
        }
    }
}

#[test]
fn pure_noise_from_nvme() {
    pure_noise(0, |bus| chos_storage::nvme(bus, LIMIT_US));
}

#[test]
fn pure_noise_from_sata() {
    pure_noise(5, |bus| chos_storage::sata(bus, 3, LIMIT_US));
}

/// Always says yes to a driver that was given too little memory.
struct Small(Noise);

impl Bus for Small {
    fn read32(&mut self, _: u32, offset: u32) -> Result<u32, BusError> {
        Ok(if offset == 0x0c { u32::MAX } else { 0 })
    }
    fn write32(&mut self, _: u32, _: u32, _: u32) -> Result<(), BusError> {
        Ok(())
    }
    fn memory_size(&self) -> u32 {
        MEMORY_BYTES - 4
    }
    fn device_address(&self, _: u32) -> Result<u64, BusError> {
        panic!("used memory it does not have");
    }
    fn load32(&mut self, _: u32) -> Result<u32, BusError> {
        panic!("used memory it does not have");
    }
    fn store32(&mut self, _: u32, _: u32) -> Result<(), BusError> {
        panic!("used memory it does not have");
    }
    fn barrier(&mut self) {}
    fn now_us(&mut self) -> u64 {
        self.0.now_us()
    }
}

#[test]
fn too_little_memory_is_refused() {
    let noise = || {
        let (answers, trips) = (Rc::default(), Rc::default());
        Small(Noise { random: Random(1), window: 0, now: 0, answers, trips })
    };
    let (mut nvme, mut sata) =
        (chos_storage::nvme(noise(), LIMIT_US), chos_storage::sata(noise(), 0, LIMIT_US));
    for _ in 0..1000 {
        nvme.poll();
        sata.poll();
    }
    assert_eq!((nvme.state(), nvme.fault()), (State::Failed, Some(Error::Bus)));
    assert_eq!((sata.state(), sata.fault()), (State::Failed, Some(Error::Bus)));
}
