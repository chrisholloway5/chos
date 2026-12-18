//! One test per kind of behaviour. Most run for both kinds of drive.

use crate::ahci::PretendAhci;
use crate::nvme::PretendNvme;
use crate::world::{Event, Handle, Model, Script};
use chos_storage::{Drive, Error, Progress, SLOT_BYTES, SLOTS, Slot, State, trim};

const LIMIT_US: u64 = 1_000_000;
const SERIAL: &[u8] = b"PRETEND-1";

struct Rig<M: Model> {
    world: Handle<M>,
    drive: Drive<Handle<M>, M::Hardware>,
}

impl<M: Model> Rig<M> {
    /// A drive that is not started yet.
    fn new(script: Script) -> Self {
        let world = Handle::<M>::new(script, 77);
        Rig { drive: M::driver(world.clone(), LIMIT_US), world }
    }

    /// A drive that is ready for use.
    fn ready(script: Script) -> Self {
        let mut rig = Self::new(script);
        assert_eq!(rig.settle(), State::Ready, "{:?}", rig.drive.fault());
        rig
    }

    fn step(&mut self) -> State {
        self.world.pass(100);
        self.drive.poll()
    }

    /// Until the drive is ready or has ended. At most 200 simulated seconds.
    fn settle(&mut self) -> State {
        for _ in 0..2_000_000 {
            if let state @ (State::Ready | State::Off | State::Failed) = self.step() {
                return state;
            }
        }
        panic!("the driver hangs");
    }

    fn wait(&mut self, slot: Slot) -> Result<(), Error> {
        for _ in 0..200_000 {
            match self.drive.outcome(slot) {
                Ok(Progress::Waiting) => self.step(),
                Ok(Progress::Done) => return Ok(()),
                Err(error) => return Err(error),
            };
        }
        panic!("a request hangs");
    }

    fn unlock(&mut self, first: u64, blocks: u64) {
        self.drive.unlock(SERIAL, first, blocks).unwrap();
        self.world.core().allowed = Some((first, blocks));
    }

    fn words(&self) -> usize {
        self.world.look().script.block_bytes as usize / 4
    }

    /// Asks for a write of blocks filled with one value.
    fn write(&mut self, first: u64, blocks: u32, value: u32) -> Result<Slot, Error> {
        let slot = self.drive.reserve()?;
        self.drive.put(slot, &vec![value; blocks as usize * self.words()])?;
        match self.drive.write(slot, first) {
            Ok(()) => Ok(slot),
            Err(error) => {
                self.drive.release(slot).unwrap();
                Err(error)
            }
        }
    }

    fn writes(&self) -> usize {
        self.world.look().events.iter().filter(|event| matches!(event, Event::Write(..))).count()
    }

    fn count(&self, wanted: Event) -> usize {
        self.world.look().events.iter().filter(|event| **event == wanted).count()
    }
}

/// Runs a test for both kinds of drive.
macro_rules! both {
    ($($name:ident)*) => {
        mod on_nvme {
            $(#[test] fn $name() { super::$name::<super::PretendNvme>(); })*
        }
        mod on_sata {
            $(#[test] fn $name() { super::$name::<super::PretendAhci>(); })*
        }
    };
}

both! {
    introduces_itself
    data_survives_any_order_and_both_block_sizes
    nothing_is_written_without_an_unlock
    writes_outside_the_range_never_arrive
    locking_stops_writes_that_still_wait
    a_restart_locks_the_gate
    a_different_drive_after_a_restart_is_refused
    a_silent_drive_is_restarted_then_given_up
    buffers_stay_taken_until_the_drive_has_stopped
    a_drive_that_cannot_be_stopped_keeps_the_memory
    a_missing_drive_is_noticed
    a_drive_pulled_out_is_noticed
    a_drive_that_never_starts_is_given_up
    only_the_request_with_the_bad_block_fails
    a_failed_flush_is_reported
    a_restart_puts_unflushed_writes_in_doubt
    slots_are_checked
    only_whole_blocks_that_were_put_can_be_written
    shutting_down_finishes_the_work_first
    shutting_down_during_a_restart_still_tells_the_drive
    a_shutdown_that_fails_is_not_called_clean
    a_shutdown_that_could_not_save_is_not_called_clean
    a_shutdown_after_losing_writes_is_not_called_clean
    nonsense_about_itself_is_refused
    the_end_of_the_drive_is_respected
    a_poll_does_little
}

fn introduces_itself<M: Model>() {
    let mut rig = Rig::<M>::new(Script::default());
    assert!(rig.drive.identity().is_none());
    assert_eq!(rig.drive.read(0, 1), Err(Error::NotReady));
    assert_eq!(rig.drive.unlock(SERIAL, 0, 1), Err(Error::NotReady));
    assert_eq!(rig.settle(), State::Ready);
    let identity = rig.drive.identity().unwrap();
    assert_eq!(trim(&identity.serial), SERIAL);
    assert_eq!((identity.blocks, identity.block_bytes), (100_000, 512));
    assert_eq!((identity.max_blocks, identity.at_once), (64, 16));
    assert!(identity.write_cache && identity.has_health && !identity.divided);
    assert_eq!(rig.drive.fault(), None);
    assert!(!rig.drive.memory_is_free());
}

fn data_survives_any_order_and_both_block_sizes<M: Model>() {
    for (block_bytes, depth) in [(512, 32), (4096, 32), (512, 0), (4096, 3)] {
        // So large that a block number needs more than 32 bits.
        let blocks = 1 << 34;
        let mut rig = Rig::<M>::ready(Script { blocks, block_bytes, depth, ..Script::default() });
        let words = rig.words();
        let max = rig.drive.identity().unwrap().max_blocks;
        assert_eq!(max, SLOT_BYTES / block_bytes);
        let first = (1 << 33) - 100;
        rig.unlock(first, 1000);
        let mut open = Vec::new();
        let mut expected = Vec::new();
        let mut at = first;
        for n in 0..60u32 {
            let count = 1 + n * 5 % max;
            let slot = loop {
                match rig.drive.reserve() {
                    Ok(slot) => break slot,
                    Err(Error::Busy) => {
                        let slot = open.remove(0);
                        assert_eq!(rig.wait(slot), Ok(()));
                        rig.drive.release(slot).unwrap();
                    }
                    Err(error) => panic!("{error:?}"),
                }
            };
            let data: Vec<u32> =
                (0..count * words as u32).map(|i| (i * 7919) ^ (n << 20)).collect();
            for part in data.chunks(33) {
                rig.drive.put(slot, part).unwrap();
            }
            rig.drive.write(slot, at).unwrap();
            open.push(slot);
            expected.push((at, count, data));
            at += count as u64;
            if at + max as u64 > first + 1000 {
                break;
            }
        }
        for slot in open {
            assert_eq!(rig.wait(slot), Ok(()));
            rig.drive.release(slot).unwrap();
        }
        for (at, count, data) in expected {
            // What is on the disk is right, and what comes back too.
            for n in 0..count as usize {
                let block = rig.world.look().block(at + n as u64);
                assert_eq!(block, data[n * words..(n + 1) * words]);
            }
            let slot = rig.drive.read(at, count).unwrap();
            assert_eq!(rig.wait(slot), Ok(()));
            let mut back = vec![0; data.len()];
            rig.drive.get(slot, 0, &mut back).unwrap();
            assert_eq!(back, data);
            rig.drive.release(slot).unwrap();
        }
        assert_eq!(rig.drive.fault(), None);
    }
}

fn nothing_is_written_without_an_unlock<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    assert_eq!(rig.write(0, 1, 1), Err(Error::ReadOnly));
    for serial in [&b""[..], b"PRETEND-2", b"PRETEND", b"pretend-1"] {
        assert_eq!(rig.drive.unlock(serial, 0, 100), Err(Error::WrongSerial));
        assert_eq!(rig.write(0, 1, 1), Err(Error::ReadOnly));
    }
    assert_eq!(rig.drive.unlock(SERIAL, 0, 100_001), Err(Error::BadRange));
    assert_eq!(rig.write(0, 1, 1), Err(Error::ReadOnly));
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    let slot = rig.drive.flush().unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    assert_eq!(rig.writes(), 0);
}

fn writes_outside_the_range_never_arrive<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.unlock(1000, 100);
    for (first, blocks) in [(999, 1), (999, 2), (1100, 1), (1099, 2), (1040, 61), (0, 1), (0, 64)] {
        assert_eq!(rig.write(first, blocks, 1), Err(Error::ReadOnly), "{first} {blocks}");
    }
    for (first, blocks) in [(1000, 0), (1000, 65), (u64::MAX, 1), (u64::MAX - 1, 2)] {
        let refused = rig.write(first, blocks, 1);
        assert_eq!(refused, Err(Error::BadRange), "{first} {blocks}");
    }
    assert_eq!(rig.writes(), 0);
    for (first, blocks) in [(1000, 1), (1099, 1), (1036, 64)] {
        let slot = rig.write(first, blocks, 1).unwrap();
        assert_eq!(rig.wait(slot), Ok(()));
    }
    // A failed unlock closes it again, and a new range replaces the old one.
    assert_eq!(rig.drive.unlock(b"WRONG", 1000, 100), Err(Error::WrongSerial));
    assert_eq!(rig.write(1000, 1, 1), Err(Error::ReadOnly));
    rig.unlock(2000, 1);
    assert_eq!(rig.write(1000, 1, 1), Err(Error::ReadOnly));
    let slot = rig.write(2000, 1, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    assert_eq!(rig.writes(), 4);
}

fn locking_stops_writes_that_still_wait<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.unlock(0, 100);
    let slots: Vec<Slot> = (0..8).map(|n| rig.write(n, 1, 1).unwrap()).collect();
    rig.drive.lock();
    rig.world.core().allowed = None; // the pretend drive now refuses every write
    for slot in slots {
        assert_eq!(rig.wait(slot), Err(Error::ReadOnly));
    }
    // The same if the range is moved away from under them.
    rig.unlock(0, 100);
    let slot = rig.write(50, 1, 1).unwrap();
    rig.unlock(0, 50);
    assert_eq!(rig.wait(slot), Err(Error::ReadOnly));
    assert_eq!(rig.writes(), 0);
}

fn a_restart_locks_the_gate<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.unlock(0, 100);
    rig.world.core().script.mute = true;
    let slot = rig.write(5, 1, 1).unwrap();
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    rig.world.core().script.mute = false;
    assert_eq!(rig.settle(), State::Ready);
    assert_eq!(rig.drive.fault(), Some(Error::TimedOut));
    assert_eq!(rig.write(5, 1, 1), Err(Error::ReadOnly));
    rig.unlock(0, 100);
    let slot = rig.write(5, 1, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
}

fn a_different_drive_after_a_restart_is_refused<M: Model>() {
    let changes: [fn(&mut Script); 3] = [
        |script| script.serial = *b"PRETEND-2           ",
        |script| script.blocks += 1,
        |script| script.block_bytes = 4096,
    ];
    for change in changes {
        let mut rig = Rig::<M>::ready(Script::default());
        rig.world.core().script.mute = true;
        let slot = rig.drive.read(5, 1).unwrap();
        assert_eq!(rig.wait(slot), Err(Error::Lost));
        rig.world.core().script.mute = false;
        change(&mut rig.world.core().script);
        assert_eq!(rig.settle(), State::Failed);
        assert_eq!(rig.drive.fault(), Some(Error::Changed));
        assert!(rig.drive.memory_is_free());
        assert_eq!(rig.drive.read(5, 1), Err(Error::NotReady));
    }
}

fn a_silent_drive_is_restarted_then_given_up<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    let stops = rig.count(Event::Stopped);
    for round in 1..=4 {
        rig.world.core().script.mute = true;
        let slots = [rig.drive.read(0, 1), rig.drive.read(1, 1), rig.drive.flush()];
        let before = rig.world.look().now;
        for slot in slots {
            let slot = slot.unwrap();
            assert_eq!(rig.wait(slot), Err(Error::Lost));
            rig.drive.release(slot).unwrap();
        }
        assert!(rig.world.look().now - before < 2 * LIMIT_US);
        rig.world.core().script.mute = false;
        let state = rig.settle();
        assert_eq!(state, if round == 4 { State::Failed } else { State::Ready });
    }
    assert_eq!(rig.drive.fault(), Some(Error::TimedOut));
    assert!(rig.count(Event::Stopped) - stops >= 3);
    assert!(rig.drive.memory_is_free());
    assert_eq!(rig.drive.read(0, 1), Err(Error::NotReady));
    assert_eq!(rig.step(), State::Failed);

    // One success in between starts the count again.
    let mut rig = Rig::<M>::ready(Script::default());
    for _ in 0..10 {
        rig.world.core().script.mute = true;
        let slot = rig.drive.read(0, 1).unwrap();
        assert_eq!(rig.wait(slot), Err(Error::Lost));
        rig.drive.release(slot).unwrap();
        rig.world.core().script.mute = false;
        assert_eq!(rig.settle(), State::Ready);
        let slot = rig.drive.read(0, 1).unwrap();
        assert_eq!(rig.wait(slot), Ok(()));
        rig.drive.release(slot).unwrap();
    }
}

fn buffers_stay_taken_until_the_drive_has_stopped<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.world.core().script.mute = true;
    let slot = rig.drive.read(0, 1).unwrap();
    let stops = rig.count(Event::Stopped);
    let end = rig.world.look().now + 10 * LIMIT_US;
    while rig.drive.outcome(slot) == Ok(Progress::Waiting) {
        assert!(rig.world.look().now < end, "a request hangs");
        assert_eq!(rig.drive.release(slot), Err(Error::Busy));
        assert_eq!(rig.drive.get(slot, 0, &mut [0]), Err(Error::BadSlot));
        rig.step();
    }
    // SATA stops through a different switch, which is not an event here.
    let switches = std::any::type_name::<M>().contains("Nvme") as usize;
    assert!(rig.count(Event::Stopped) >= stops + switches);
    assert_eq!(rig.drive.release(slot), Ok(()));
}

fn a_drive_that_cannot_be_stopped_keeps_the_memory<M: Model>() {
    let mut rig = Rig::<M>::ready(Script { never_stops: false, ..Script::default() });
    rig.world.core().script.never_stops = true;
    rig.world.core().script.mute = true;
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.settle_after_ready(), State::Failed);
    assert_eq!(rig.drive.outcome(slot), Err(Error::Lost));
    assert_eq!(rig.drive.fault(), Some(Error::TimedOut));
    assert!(!rig.drive.memory_is_free());
}

impl<M: Model> Rig<M> {
    /// Like `settle`, but waits for the drive to leave `Ready` first.
    fn settle_after_ready(&mut self) -> State {
        for _ in 0..200_000 {
            if self.step() != State::Ready {
                return self.settle();
            }
        }
        panic!("nothing happened");
    }
}

fn a_missing_drive_is_noticed<M: Model>() {
    let mut rig = Rig::<M>::new(Script { gone: true, ..Script::default() });
    assert_eq!(rig.settle(), State::Failed);
    assert_eq!(rig.drive.fault(), Some(Error::NoDrive));
}

fn a_drive_pulled_out_is_noticed<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.unlock(0, 10);
    let slot = rig.write(0, 1, 1).unwrap();
    rig.world.core().script.gone = true;
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    assert_eq!(rig.settle(), State::Failed);
    assert_eq!(rig.drive.fault(), Some(Error::NoDrive));
    assert_eq!(rig.drive.unlock(SERIAL, 0, 10), Err(Error::NotReady));
}

fn a_drive_that_never_starts_is_given_up<M: Model>() {
    let mut rig = Rig::<M>::new(Script { never_starts: true, ..Script::default() });
    assert_eq!(rig.settle(), State::Failed);
    // For SATA this is how an empty port looks.
    let why = rig.drive.fault().unwrap();
    assert!(matches!(why, Error::TimedOut | Error::NoDrive), "{why:?}");
    assert!(rig.drive.memory_is_free());
    let seconds = rig.world.look().now / 1_000_000;
    assert!(seconds < 60, "took {seconds} s to give up");
}

fn only_the_request_with_the_bad_block_fails<M: Model>() {
    for depth in [32, 0] {
        let script = Script { bad_block: Some(105), depth, ..Script::default() };
        let mut rig = Rig::<M>::ready(script);
        rig.unlock(100, 50);
        for round in 0..20u32 {
            let write = round % 2 == 0;
            let mut slots = Vec::new();
            for n in 0..10 {
                let slot =
                    if write { rig.write(100 + n, 1, round) } else { rig.drive.read(100 + n, 1) };
                slots.push(slot.unwrap());
            }
            for (n, slot) in slots.into_iter().enumerate() {
                let expected = if n == 5 { Err(Error::Damaged) } else { Ok(()) };
                assert_eq!(rig.wait(slot), expected, "request {n} of round {round}");
                if !write && n != 5 {
                    let mut word = [0];
                    rig.drive.get(slot, 0, &mut word).unwrap();
                    assert_eq!(word, [round - 1]);
                }
                rig.drive.release(slot).unwrap();
            }
        }
        // No restart was needed, so the gate is still open.
        assert_eq!(rig.drive.fault(), None);
        assert_eq!(rig.drive.state(), State::Ready);
        assert!(rig.write(100, 1, 1).is_ok());
    }
}

fn a_failed_flush_is_reported<M: Model>() {
    let mut rig = Rig::<M>::ready(Script { fail_flush: true, ..Script::default() });
    let slot = rig.drive.flush().unwrap();
    assert_eq!(rig.wait(slot), Err(Error::Refused));
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    assert_eq!(rig.drive.fault(), None);
}

fn a_restart_puts_unflushed_writes_in_doubt<M: Model>() {
    for flushed in [true, false] {
        let mut rig = Rig::<M>::ready(Script::default());
        rig.unlock(0, 100);
        if !flushed {
            // This flush comes too early to cover the write after it.
            let flush = rig.drive.flush().unwrap();
            assert_eq!(rig.wait(flush), Ok(()));
        }
        let slot = rig.write(5, 1, 1).unwrap();
        assert_eq!(rig.wait(slot), Ok(()));
        if flushed {
            let flush = rig.drive.flush().unwrap();
            assert_eq!(rig.wait(flush), Ok(()));
        }
        rig.world.core().script.mute = true;
        let slot = rig.drive.read(5, 1).unwrap();
        assert_eq!(rig.wait(slot), Err(Error::Lost));
        rig.world.core().script.mute = false;
        assert_eq!(rig.settle(), State::Ready);
        if !flushed {
            assert_eq!(rig.drive.flush(), Err(Error::Lost));
        }
        let flush = rig.drive.flush().unwrap();
        assert_eq!(rig.wait(flush), Ok(()));
    }
}

fn slots_are_checked<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    let slots: Vec<Slot> = (0..SLOTS as u64).map(|n| rig.drive.read(n, 1).unwrap()).collect();
    assert_eq!(rig.drive.read(0, 1), Err(Error::Busy));
    assert_eq!(rig.drive.reserve(), Err(Error::Busy));
    assert_eq!(rig.drive.flush(), Err(Error::Busy));
    assert_eq!(rig.drive.ask_health(), Err(Error::Busy));
    let old = slots[3];
    for slot in slots {
        assert_eq!(rig.wait(slot), Ok(()));
        assert_eq!(rig.drive.release(slot), Ok(()));
    }
    // A slot that was given back no longer opens anything, also once it is reused.
    let new: Vec<Slot> = (0..SLOTS as u64).map(|n| rig.drive.read(n, 1).unwrap()).collect();
    for slot in &new {
        assert_eq!(rig.wait(*slot), Ok(()));
    }
    assert_eq!(rig.drive.outcome(old), Err(Error::BadSlot));
    assert_eq!(rig.drive.get(old, 0, &mut [0]), Err(Error::BadSlot));
    assert_eq!(rig.drive.put(old, &[0]), Err(Error::BadSlot));
    assert_eq!(rig.drive.write(old, 0), Err(Error::BadSlot));
    assert_eq!(rig.drive.release(old), Err(Error::BadSlot));

    // Nothing beyond what was read can be seen: it may be someone else's.
    let slot = new[0];
    let mut words = [0; 128];
    assert_eq!(rig.drive.get(slot, 0, &mut words), Ok(()));
    assert_eq!(rig.drive.get(slot, 508, &mut words[..1]), Ok(()));
    assert_eq!(rig.drive.get(slot, 512, &mut []), Ok(()));
    for (offset, count) in [(4, 128), (512, 1), (508, 2), (2, 1), (516, 0), (u32::MAX - 3, 1)] {
        let refused = rig.drive.get(slot, offset, &mut words[..count]);
        assert_eq!(refused, Err(Error::BadRange), "{offset} {count}");
    }
    assert_eq!(rig.drive.health(slot), Err(Error::BadSlot));
    assert_eq!(rig.drive.put(slot, &[0]), Err(Error::BadSlot));
    assert_eq!(rig.drive.write(slot, 0), Err(Error::BadSlot));
}

fn only_whole_blocks_that_were_put_can_be_written<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.unlock(0, 100);
    let slot = rig.drive.reserve().unwrap();
    assert_eq!(rig.drive.outcome(slot), Err(Error::BadSlot));
    assert_eq!(rig.drive.write(slot, 0), Err(Error::BadRange)); // nothing in it
    rig.drive.put(slot, &[1; 127]).unwrap();
    assert_eq!(rig.drive.write(slot, 0), Err(Error::BadRange));
    rig.drive.put(slot, &[2; 1]).unwrap();
    let room = SLOT_BYTES as usize / 4 - 128;
    assert_eq!(rig.drive.put(slot, &vec![3; room + 1]), Err(Error::BadRange));
    assert_eq!(rig.drive.write(slot, 0), Ok(()));
    assert_eq!(rig.drive.put(slot, &[4]), Err(Error::BadSlot)); // too late
    assert_eq!(rig.wait(slot), Ok(()));
    assert_eq!(rig.world.look().events.last(), Some(&Event::Write(0, 1)));
    assert_eq!(rig.world.look().block(0)[126..], [1, 2]);
}

fn shutting_down_finishes_the_work_first<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.unlock(0, 100);
    let slots: Vec<Slot> = (0..8).map(|n| rig.write(n, 1, 9).unwrap()).collect();
    rig.drive.shut_down();
    assert_eq!(rig.drive.read(0, 1), Err(Error::NotReady));
    assert_eq!(rig.settle(), State::Off);
    for slot in slots {
        assert_eq!(rig.drive.outcome(slot), Ok(Progress::Done));
    }
    assert!(rig.drive.memory_is_free());
    assert_eq!(rig.count(Event::ShutDown), 1);
    let last_write = rig.world.look().events.iter().rposition(|e| matches!(e, Event::Write(..)));
    let told = rig.world.look().events.iter().position(|e| *e == Event::ShutDown);
    assert!(last_write < told);
    assert_eq!(rig.step(), State::Off);
}

fn shutting_down_during_a_restart_still_tells_the_drive<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.world.core().script.mute = true;
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    rig.drive.shut_down();
    rig.world.core().script.mute = false;
    assert_eq!(rig.settle(), State::Off);
    assert_eq!(rig.count(Event::ShutDown), 1);
}

fn a_shutdown_that_fails_is_not_called_clean<M: Model>() {
    let mut rig = Rig::<M>::ready(Script::default());
    rig.world.core().script.mute = true;
    let slot = rig.drive.read(0, 1).unwrap();
    rig.drive.shut_down();
    assert_eq!(rig.settle(), State::Failed);
    assert_eq!(rig.drive.outcome(slot), Err(Error::Lost));
}

fn a_shutdown_that_could_not_save_is_not_called_clean<M: Model>() {
    for fail_flush in [true, false] {
        let mut rig = Rig::<M>::ready(Script { fail_flush, ..Script::default() });
        rig.unlock(0, 100);
        let slot = rig.write(5, 1, 1).unwrap();
        assert_eq!(rig.wait(slot), Ok(()));
        rig.drive.shut_down();
        assert_eq!(rig.settle(), if fail_flush { State::Failed } else { State::Off });
        assert_eq!(rig.drive.fault(), if fail_flush { Some(Error::Refused) } else { None });
        assert_eq!(rig.count(Event::Flush), 1);
    }
}

/// The caller was told `Done`, then the drive restarted. If the caller does not
/// flush, shutting down is the last chance to say that the write is in doubt.
fn a_shutdown_after_losing_writes_is_not_called_clean<M: Model>() {
    for asked in [false, true] {
        let mut rig = Rig::<M>::ready(Script::default());
        rig.unlock(0, 100);
        let slot = rig.write(5, 1, 1).unwrap();
        assert_eq!(rig.wait(slot), Ok(()));
        rig.world.core().script.mute = true;
        let slot = rig.drive.read(5, 1).unwrap();
        assert_eq!(rig.wait(slot), Err(Error::Lost));
        rig.world.core().script.mute = false;
        assert_eq!(rig.settle(), State::Ready);
        if asked {
            assert_eq!(rig.drive.flush(), Err(Error::Lost)); // now the caller knows
        }
        rig.drive.shut_down();
        assert_eq!(rig.settle(), if asked { State::Off } else { State::Failed });
        assert_eq!(rig.count(Event::ShutDown), 1); // it was told in both cases
        if !asked {
            assert_eq!(rig.drive.fault(), Some(Error::Lost));
        }
        assert!(rig.drive.memory_is_free());
    }
}

fn nonsense_about_itself_is_refused<M: Model>() {
    for (blocks, block_bytes) in [(0, 512), (u64::MAX, 512), (u64::MAX, 4096), (100, 1024)] {
        let mut rig = Rig::<M>::new(Script { blocks, block_bytes, ..Script::default() });
        assert_eq!(rig.settle(), State::Failed, "{blocks} {block_bytes}");
        let why = rig.drive.fault().unwrap();
        assert!(matches!(why, Error::BadAnswer | Error::Unsupported), "{why:?}");
        assert!(rig.drive.identity().is_none());
    }
    // An answer that never came must not pass for one.
    let mut rig =
        Rig::<M>::new(Script { edit: Some(|_, answer| answer.fill(0)), ..Script::default() });
    assert_eq!(rig.settle(), State::Failed);
}

fn the_end_of_the_drive_is_respected<M: Model>() {
    let mut rig = Rig::<M>::ready(Script { blocks: 100, ..Script::default() });
    for (first, blocks) in [(100, 1), (99, 2), (36, 65), (0, 0), (u64::MAX, 1), (u64::MAX, 64)] {
        assert_eq!(rig.drive.read(first, blocks), Err(Error::BadRange), "{first} {blocks}");
    }
    let slot = rig.drive.read(36, 64).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
}

fn a_poll_does_little<M: Model>() {
    let mut rig = Rig::<M>::new(Script::default());
    let (mut most, mut open) = (0, Vec::new());
    for _ in 0..2000 {
        let before = rig.world.look().trips;
        rig.drive.poll();
        most = most.max(rig.world.look().trips - before);
        rig.world.pass(100);
        while let Ok(slot) = rig.drive.read(7, 64) {
            open.push(slot);
        }
        open.retain(|&slot| rig.drive.release(slot).is_err());
    }
    assert!(most < 2500, "{most} trips to the hardware in one call");
}

#[test]
fn nvme_answers_that_make_no_sense_cause_a_restart() {
    // Every answer comes twice.
    let mut rig = Rig::<PretendNvme>::ready(Script::default());
    rig.world.core().script.repeat = true;
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    rig.drive.release(slot).unwrap();
    let slot = rig.drive.read(1, 1).unwrap();
    rig.world.core().script.mute = true; // only the repeated answer is there
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    assert_eq!(rig.drive.fault(), Some(Error::BadAnswer));
}

#[test]
fn nvme_answers_to_nobody_do_not_end_a_request() {
    let mut rig = Rig::<PretendNvme>::ready(Script::default());
    rig.world.core().script.mute = true;
    let slot = rig.drive.ask_health().unwrap();
    rig.drive.poll();
    rig.world.core().script.stray = true;
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    assert_eq!(rig.drive.fault(), Some(Error::BadAnswer));
}

#[test]
fn nvme_drives_with_several_parts_stay_read_only() {
    let two_parts = |question: u32, answer: &mut [u8]| {
        if question == 2 {
            answer[4] = 2;
        }
    };
    let mut rig = Rig::<PretendNvme>::ready(Script { edit: Some(two_parts), ..Script::default() });
    assert!(rig.drive.identity().unwrap().divided);
    assert_eq!(rig.drive.unlock(SERIAL, 0, 10), Err(Error::Unsupported));
    assert_eq!(rig.write(0, 1, 1), Err(Error::ReadOnly));
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
}

#[test]
fn nvme_drives_we_cannot_use_are_refused() {
    type Edit = fn(u32, &mut [u8]);
    let edits: [(Edit, Error); 7] = [
        (
            |q, a| {
                if q == 1 {
                    a[512] = 0x67
                }
            },
            Error::Unsupported,
        ), // larger commands
        (
            |q, a| {
                if q == 1 {
                    a[513] = 0x45
                }
            },
            Error::Unsupported,
        ), // larger answers
        (
            |q, a| {
                if q == 2 {
                    a.fill(0)
                }
            },
            Error::NoDrive,
        ), // no parts at all
        (
            |q, a| {
                if q == 2 {
                    a[..4].fill(0xff)
                }
            },
            Error::BadAnswer,
        ),
        (
            |q, a| {
                if q == 0 {
                    a[26] = 2
                }
            },
            Error::BadAnswer,
        ), // a format it does not list
        (
            |q, a| {
                if q == 0 {
                    a[29] = 1
                }
            },
            Error::Unsupported,
        ), // extra checks
        (
            |q, a| {
                if q == 0 {
                    a[132] = 8
                }
            },
            Error::Unsupported,
        ), // extra bytes per block
    ];
    for (edit, why) in edits {
        let mut rig = Rig::<PretendNvme>::new(Script { edit: Some(edit), ..Script::default() });
        assert_eq!(rig.settle(), State::Failed);
        assert_eq!(rig.drive.fault(), Some(why));
    }
}

#[test]
fn nvme_transfers_respect_the_drives_own_limit() {
    for (power, blocks) in [(0, 64), (1, 16), (2, 32), (3, 64), (4, 64), (255, 64)] {
        assert!(power < 5 || blocks == 64);
        let mut rig = Rig::<PretendNvme>::ready(Script {
            edit: match power {
                0 => Some(|q, a| {
                    if q == 1 {
                        a[77] = 0
                    }
                }),
                1 => Some(|q, a| {
                    if q == 1 {
                        a[77] = 1
                    }
                }),
                2 => Some(|q, a| {
                    if q == 1 {
                        a[77] = 2
                    }
                }),
                3 => Some(|q, a| {
                    if q == 1 {
                        a[77] = 3
                    }
                }),
                4 => Some(|q, a| {
                    if q == 1 {
                        a[77] = 4
                    }
                }),
                _ => Some(|q, a| {
                    if q == 1 {
                        a[77] = 255
                    }
                }),
            },
            ..Script::default()
        });
        assert_eq!(rig.drive.identity().unwrap().max_blocks, blocks);
        assert_eq!(rig.drive.read(0, blocks + 1), Err(Error::BadRange));
        let slot = rig.drive.read(0, blocks).unwrap();
        assert_eq!(rig.wait(slot), Ok(()));
    }
}

#[test]
fn nvme_health() {
    for failing in [false, true] {
        let mut rig = Rig::<PretendNvme>::ready(Script { failing, ..Script::default() });
        // Several at once have to take turns.
        let slots = [(); 3].map(|_| rig.drive.ask_health().unwrap());
        for slot in slots {
            assert_eq!(rig.wait(slot), Ok(()));
            let health = rig.drive.health(slot).unwrap();
            assert_eq!(health.failing, failing);
            assert_eq!((health.celsius, health.used_percent), (Some(37), Some(7)));
            assert_eq!((health.power_on_hours, health.power_cycles), (Some(34), Some(12)));
            assert_eq!(health.bytes_written, Some(512_000_000));
            assert_eq!(health.bad_blocks, Some(u64::MAX));
            assert_eq!(rig.drive.get(slot, 0, &mut [0]), Err(Error::BadSlot));
        }
    }
}

#[test]
fn sata_health() {
    for failing in [false, true] {
        let mut rig = Rig::<PretendAhci>::ready(Script { failing, ..Script::default() });
        // In the middle of queued reads, which have to finish first.
        let before = [(); 4].map(|_| rig.drive.read(7, 8).unwrap());
        let slot = rig.drive.ask_health().unwrap();
        let after = [(); 4].map(|_| rig.drive.read(7, 8).unwrap());
        assert_eq!(rig.wait(slot), Ok(()));
        let health = rig.drive.health(slot).unwrap();
        assert_eq!(health.failing, failing);
        assert_eq!((health.celsius, health.used_percent), (Some(37), None));
        assert_eq!((health.power_on_hours, health.power_cycles), (Some(1234), Some(56)));
        assert_eq!((health.bytes_written, health.bad_blocks), (None, Some(5)));
        for slot in before.into_iter().chain(after) {
            assert_eq!(rig.wait(slot), Ok(()));
        }
    }
}

#[test]
fn sata_restarts_if_it_cannot_tell_which_request_failed() {
    let script = Script { bad_block: Some(3), no_error_log: true, ..Script::default() };
    let mut rig = Rig::<PretendAhci>::ready(script);
    let slots: Vec<Slot> = (0..6).map(|n| rig.drive.read(n, 1).unwrap()).collect();
    for slot in slots {
        let outcome = rig.wait(slot);
        assert!(matches!(outcome, Ok(()) | Err(Error::Lost)), "{outcome:?}");
    }
    assert_eq!(rig.settle(), State::Ready);
    assert_eq!(rig.drive.fault(), Some(Error::Broken));
    // From then on it takes one at a time, and knows.
    let stops = rig.count(Event::Stopped);
    let slots: Vec<Slot> = (0..6).map(|n| rig.drive.read(n, 1).unwrap()).collect();
    for (n, slot) in slots.into_iter().enumerate() {
        assert_eq!(rig.wait(slot), if n == 3 { Err(Error::Damaged) } else { Ok(()) });
    }
    assert_eq!(rig.count(Event::Stopped), stops);
}

/// The gate was opened for the old drive. The pretend drive stops the test if a
/// write reaches the new one.
#[test]
fn sata_never_writes_to_a_drive_that_was_swapped_in() {
    for depth in [32, 0] {
        let mut rig = Rig::<PretendAhci>::ready(Script { depth, ..Script::default() });
        rig.unlock(0, 100);
        let slot = rig.write(5, 1, 1).unwrap();
        assert_eq!(rig.wait(slot), Ok(()));
        rig.world.swap(b"PRETEND-2           ");
        let slot = rig.write(5, 1, 2).unwrap();
        assert_eq!(rig.wait(slot), Err(Error::Lost));
        assert_eq!(rig.settle(), State::Failed);
        assert_eq!(rig.drive.fault(), Some(Error::Changed));
        assert_eq!(rig.writes(), 1);
    }
}

/// A controller that was reset has no open commands, which looks like success.
#[test]
fn sata_does_not_take_a_reset_controller_for_a_finished_one() {
    for depth in [32, 0] {
        let mut rig = Rig::<PretendAhci>::ready(Script { depth, ..Script::default() });
        rig.unlock(0, 100);
        rig.world.core().script.mute = true;
        let slots = [1, 2, 3].map(|n| rig.write(n, 1, 1).unwrap());
        rig.drive.poll();
        rig.world.forget();
        rig.world.core().script.mute = false;
        for slot in slots {
            assert_eq!(rig.wait(slot), Err(Error::Lost));
        }
        assert_eq!(rig.settle(), State::Ready);
    }
}

/// `ReadOnly` promises that nothing was sent. A write that the drive dropped, and
/// that was locked before it could be sent again, may have been half done.
#[test]
fn sata_does_not_call_a_dropped_write_unsent() {
    let mut rig = Rig::<PretendAhci>::ready(Script::default());
    rig.unlock(0, 100);
    rig.world.core().script.mute = true;
    let slots = [5, 6, 7, 8].map(|n| rig.write(n, 1, 1).unwrap());
    rig.drive.poll();
    rig.drive.lock(); // all four are with the drive by now
    rig.world.core().script.mute = false;
    rig.world.core().script.bad_block = Some(5);
    let outcomes = slots.map(|slot| rig.wait(slot));
    assert_eq!(outcomes[0], Err(Error::Damaged));
    assert!(outcomes.contains(&Err(Error::Lost)), "nothing was dropped: {outcomes:?}");
    assert!(!outcomes.contains(&Err(Error::ReadOnly)), "{outcomes:?}");
}

#[test]
fn sata_frees_a_stuck_controller_by_resetting_the_link() {
    let mut rig = Rig::<PretendAhci>::ready(Script::default());
    rig.world.core().script.stops_after_reset = true;
    rig.world.core().script.mute = true;
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    rig.world.core().script.mute = false;
    assert_eq!(rig.settle(), State::Ready);
}

/// Found by the million random answers: after this, every request hung.
#[test]
fn sata_survives_an_error_that_belongs_to_no_request() {
    let mut rig = Rig::<PretendAhci>::ready(Script::default());
    rig.world.core().script.false_alarm = true;
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    rig.world.core().script.false_alarm = false;
    let slot = rig.drive.read(1, 1).unwrap();
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    assert_eq!(rig.settle(), State::Ready);
    let slot = rig.drive.read(1, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));

    // The same just before shutting down, which is then not clean.
    rig.world.core().script.false_alarm = true;
    let slot = rig.drive.read(0, 1).unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    rig.drive.shut_down();
    assert_eq!(rig.settle_after_ready(), State::Failed);
}

#[test]
fn sata_controllers_that_cannot_reach_our_memory_are_refused() {
    // The pretend memory is above 4 GB.
    let mut rig = Rig::<PretendAhci>::new(Script { narrow: true, ..Script::default() });
    assert_eq!(rig.settle(), State::Failed);
    assert_eq!(rig.drive.fault(), Some(Error::Unsupported));
}

#[test]
fn sata_forgets_a_health_question_when_it_restarts() {
    let mut rig = Rig::<PretendAhci>::ready(Script::default());
    rig.world.core().script.mute = true;
    let slot = rig.drive.ask_health().unwrap();
    assert_eq!(rig.wait(slot), Err(Error::Lost));
    rig.world.core().script.mute = false;
    assert_eq!(rig.settle(), State::Ready);
    let slot = rig.drive.flush().unwrap();
    assert_eq!(rig.wait(slot), Ok(()));
    assert_eq!(rig.drive.fault(), Some(Error::TimedOut));
}

#[test]
fn sata_keeps_the_order_around_a_flush() {
    let mut rig = Rig::<PretendAhci>::ready(Script::default());
    rig.unlock(0, 100);
    for n in 0..5 {
        rig.write(n, 1, 1).unwrap();
    }
    let flush = rig.drive.flush().unwrap();
    for n in 5..10 {
        rig.write(n, 1, 1).unwrap();
    }
    assert_eq!(rig.wait(flush), Ok(()));
    rig.drive.shut_down();
    assert_eq!(rig.settle(), State::Off);
    let events = rig.world.look().events.clone();
    let at = events.iter().position(|event| *event == Event::Flush).unwrap();
    for (n, event) in events.iter().enumerate() {
        if let Event::Write(block, _) = event {
            assert_eq!(*block < 5, n < at, "block {block} on the wrong side of the flush");
        }
    }
    // Shutting down flushes once more, and then tells the drive to rest.
    assert_eq!(events[events.len() - 2..], [Event::Flush, Event::ShutDown]);
}
