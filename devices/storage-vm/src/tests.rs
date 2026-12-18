//! The tests. Each prints what it found, and the script on the host then compares
//! the drive files with what should be in them.
//!
//! The option is: kind port test serial first blocks seed [after-firmware]
//! for example: sata 0 full CHOS-S-1 1000 2048 7

use crate::machine::{self, AHCI, Device, Memory, NVME};
use crate::qemu::say;
use chos_storage::{Drive, Error, Hardware, Identity, Progress, SLOTS, Slot, State, trim};
use chos_storage::{MEMORY_BYTES, NORMAL_LIMIT_US, nvme, sata};
use core::fmt;

/// No step of a test may take longer than this, so that nothing can hang.
const PATIENCE_US: u64 = 20_000_000;
/// For the test with a drive that is far too slow.
const SHORT_LIMIT_US: u64 = 400_000;

pub enum Why {
    Text(&'static str),
    Drive(&'static str, Error),
}

impl From<&'static str> for Why {
    fn from(text: &'static str) -> Self {
        Why::Text(text)
    }
}

impl fmt::Display for Why {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Why::Text(text) => out.write_str(text),
            Why::Drive(text, error) => write!(out, "{text}: {error:?}"),
        }
    }
}

type Outcome<T = ()> = Result<T, Why>;

fn during<T>(text: &'static str, result: Result<T, Error>) -> Outcome<T> {
    result.map_err(|error| Why::Drive(text, error))
}

fn check(good: bool, text: &'static str) -> Outcome {
    if good { Ok(()) } else { Err(Why::Text(text)) }
}

#[derive(Clone, Copy)]
struct Job<'a> {
    serial: &'a [u8],
    first: u64,
    blocks: u64,
    seed: u32,
}

type Disk<H> = Drive<Device, H>;

pub fn run(option: &str, memory: Memory, ticks_per_us: u64) -> Outcome {
    say!("test: {option}");
    let mut parts = option.split_ascii_whitespace();
    let mut part = || parts.next().ok_or("the option is incomplete");
    let kind = part()?;
    let port = part()?.parse().map_err(|_| "bad port")?;
    let test = part()?;
    let job = Job {
        serial: part()?.as_bytes(),
        first: part()?.parse().map_err(|_| "bad first block")?,
        blocks: part()?.parse().map_err(|_| "bad block count")?,
        seed: part()?.parse().map_err(|_| "bad seed")?,
    };
    let limit = if test == "slow" { SHORT_LIMIT_US } else { NORMAL_LIMIT_US };
    let find = |class, number| {
        machine::find(class, memory, number, ticks_per_us).ok_or("found no such controller")
    };
    say!("shared memory: {MEMORY_BYTES} bytes");
    match (kind, test) {
        ("nvme", _) => run_one(&mut nvme(find(NVME, 0)?, limit), test, job),
        ("sata", "pair") => {
            let mut second = find(AHCI, 1)?;
            say!("ports: {:#x}", during("ports", chos_storage::ports(&mut second))?);
            let mut first = sata(find(AHCI, 0)?, port, limit);
            run_pair(&mut first, &mut sata(second, port + 1, limit), job)
        }
        ("sata", _) => run_one(&mut sata(find(AHCI, 0)?, port, limit), test, job),
        _ => Err(Why::Text("unknown kind of drive")),
    }
}

fn run_one(drive: &mut Disk<impl Hardware>, test: &str, job: Job) -> Outcome {
    if test == "unusable" {
        check(settle(drive)? == State::Failed, "it should have failed")?;
        check(drive.memory_is_free(), "the memory should be free")?;
        say!("not usable: {:?}", drive.fault());
        return Ok(());
    }
    start(drive)?;
    match test {
        "full" => full(drive, job)?,
        "read-only" => hash_all(drive)?,
        "until-killed" => write_until_killed(drive, job, true)?,
        "until-killed-no-flush" => write_until_killed(drive, job, false)?,
        "count" => count(drive, job)?,
        "errors" => errors(drive, job)?,
        "slow" => slow(drive, job)?,
        _ => return Err(Why::Text("unknown test")),
    }
    shut_down(drive)
}

/// Polls until a condition holds.
fn until<H: Hardware>(
    drive: &mut Disk<H>,
    mut done: impl FnMut(&mut Disk<H>, State) -> bool,
) -> Outcome {
    // The PC's clock runs at 1 to 10 ticks per nanosecond, so this is at least
    // the patience we want, and it ends.
    let end = machine::ticks().saturating_add(PATIENCE_US * 10_000);
    loop {
        let state = drive.poll();
        if done(drive, state) {
            return Ok(());
        }
        check(machine::ticks() < end, "nothing happened for too long")?;
    }
}

fn identity(drive: &Disk<impl Hardware>) -> Identity {
    *drive.identity().expect("the drive has started")
}

fn settle(drive: &mut Disk<impl Hardware>) -> Outcome<State> {
    let mut last = State::Stopping;
    until(drive, |_, state| {
        last = state;
        matches!(state, State::Ready | State::Failed | State::Off)
    })?;
    Ok(last)
}

fn wait(drive: &mut Disk<impl Hardware>, slot: Slot) -> Result<(), Error> {
    until(drive, |drive, _| drive.outcome(slot) != Ok(Progress::Waiting))
        .map_err(|_| Error::TimedOut)?;
    drive.outcome(slot).map(|_| ())
}

fn start(drive: &mut Disk<impl Hardware>) -> Outcome {
    if settle(drive)? != State::Ready {
        return Err(Why::Drive("start", drive.fault().unwrap_or(Error::Lost)));
    }
    let drive = identity(drive);
    let text = |name| core::str::from_utf8(trim(name)).unwrap_or("?");
    say!("serial: {}", text(&drive.serial));
    say!("model: {}", text(&drive.model));
    say!("firmware: {}", text(&drive.firmware));
    say!("size: {} blocks of {} bytes", drive.blocks, drive.block_bytes);
    say!("takes {} requests at once, of {} blocks", drive.at_once, drive.max_blocks);
    Ok(())
}

fn shut_down(drive: &mut Disk<impl Hardware>) -> Outcome {
    drive.shut_down();
    check(drive.read(0, 1).is_err(), "took a request while closing")?;
    check(settle(drive)? == State::Off, "did not shut down cleanly")?;
    check(drive.memory_is_free(), "the drive kept the memory")?;
    say!("shut down cleanly");
    Ok(())
}

/// The test pattern. `tools/check-storage.sh` has the same one.
fn pattern(seed: u32, block: u64, i: u32) -> u32 {
    let x = seed.wrapping_mul(0x9e37_79b1)
        ^ (block as u32).wrapping_mul(0x85eb_ca6b)
        ^ ((block >> 32) as u32).wrapping_mul(0xc2b2_ae35)
        ^ i.wrapping_mul(0x27d4_eb2f);
    (x ^ x >> 15).wrapping_mul(0x2545_f491)
}

fn put_pattern(
    drive: &mut Disk<impl Hardware>,
    slot: Slot,
    seed: u32,
    first: u64,
    blocks: u32,
) -> Outcome {
    let mut block_words = [0; 1024];
    let words = identity(drive).block_bytes / 4;
    for block in first..first + blocks as u64 {
        for i in 0..words {
            block_words[i as usize] = pattern(seed, block, i);
        }
        during("put", drive.put(slot, &block_words[..words as usize]))?;
    }
    Ok(())
}

fn holds_pattern(
    drive: &mut Disk<impl Hardware>,
    slot: Slot,
    seed: u32,
    first: u64,
    blocks: u32,
) -> Outcome<bool> {
    let mut block_words = [0; 1024];
    let bytes = identity(drive).block_bytes;
    for n in 0..blocks {
        let words = &mut block_words[..bytes as usize / 4];
        during("get", drive.get(slot, n * bytes, words))?;
        let block = first + n as u64;
        if words.iter().enumerate().any(|(i, word)| *word != pattern(seed, block, i as u32)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Writes or checks a range of blocks with as many requests at once as possible,
/// of all different sizes.
struct Work {
    write: bool,
    job: (u64, u64, u32),
    at: u64,
    sizes: u32,
    most_at_once: usize,
    open: [Option<(Slot, u64, u32)>; SLOTS],
}

impl Work {
    fn new(write: bool, job: &Job) -> Self {
        let Job { first, blocks, seed, .. } = *job;
        let job = (first, first + blocks, seed);
        Work { write, job, at: first, sizes: 0, most_at_once: 0, open: [None; SLOTS] }
    }

    /// One round. Returns whether everything is finished.
    fn step(&mut self, drive: &mut Disk<impl Hardware>) -> Outcome<bool> {
        let (_, end, seed) = self.job;
        for open in &mut self.open {
            if let Some((slot, first, blocks)) = *open {
                match drive.outcome(slot) {
                    Ok(Progress::Waiting) => continue,
                    Ok(Progress::Done) => {}
                    Err(error) => return Err(Why::Drive("a request failed", error)),
                }
                if !self.write {
                    let good = holds_pattern(drive, slot, seed, first, blocks)?;
                    check(good, "read back something else than was written")?;
                }
                during("release", drive.release(slot))?;
                *open = None;
            }
            if self.at < end {
                self.sizes = self.sizes * 7 % 1009 + 1;
                let blocks = 1 + self.sizes % identity(drive).max_blocks;
                let blocks = (blocks as u64).min(end - self.at) as u32;
                let slot = if self.write {
                    let slot = during("reserve", drive.reserve())?;
                    put_pattern(drive, slot, seed, self.at, blocks)?;
                    during("write", drive.write(slot, self.at))?;
                    slot
                } else {
                    during("read", drive.read(self.at, blocks))?
                };
                *open = Some((slot, self.at, blocks));
                self.at += blocks as u64;
            }
        }
        let count = self.open.iter().flatten().count();
        self.most_at_once = self.most_at_once.max(count);
        Ok(count == 0)
    }
}

fn work(drive: &mut Disk<impl Hardware>, write: bool, job: &Job) -> Outcome {
    let mut work = Work::new(write, job);
    while !work.step(drive)? {
        until(drive, |drive, _| {
            let waiting = |slot| drive.outcome(slot) == Ok(Progress::Waiting);
            !work.open.iter().flatten().all(|open| waiting(open.0))
        })?;
    }
    let what = if write { "wrote" } else { "read back" };
    say!("{what} {} blocks, {} requests at once", job.blocks, work.most_at_once);
    Ok(())
}

fn flush(drive: &mut Disk<impl Hardware>) -> Outcome {
    let slot = during("flush", drive.flush())?;
    during("flush", wait(drive, slot))?;
    during("release", drive.release(slot))
}

/// A hash of everything on the drive, for the host to compare with the file.
fn hash_all(drive: &mut Disk<impl Hardware>) -> Outcome {
    let mut block_words = [0; 1024];
    let about = identity(drive);
    let (mut at, mut hash) = (0, 0xcbf2_9ce4_8422_2325u64);
    while at < about.blocks {
        let blocks = (about.blocks - at).min(about.max_blocks as u64) as u32;
        let slot = during("read", drive.read(at, blocks))?;
        during("read", wait(drive, slot))?;
        let words = &mut block_words[..about.block_bytes as usize / 4];
        for n in 0..blocks {
            during("get", drive.get(slot, n * about.block_bytes, words))?;
            for word in words.iter() {
                hash = (hash ^ *word as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
        during("release", drive.release(slot))?;
        at += blocks as u64;
    }
    say!("hash of the whole drive: {hash:016x}");
    Ok(())
}

/// Tries to write where it must not. The slot comes back, full, for another try.
fn must_refuse(drive: &mut Disk<impl Hardware>, first: u64, blocks: u32, why: Error) -> Outcome {
    let slot = during("reserve", drive.reserve())?;
    put_pattern(drive, slot, 0xbad, first.min(1 << 40), blocks)?;
    let answer = drive.write(slot, first);
    during("release", drive.release(slot))?;
    if answer == Err(why) {
        return Ok(());
    }
    say!("writing {blocks} blocks at {first} gave {answer:?}, not {why:?}");
    Err(Why::Text("the gate let a write through, or gave the wrong reason"))
}

fn show_health(drive: &mut Disk<impl Hardware>) -> Outcome {
    let slot = during("asking for health", drive.ask_health())?;
    during("health", wait(drive, slot))?;
    say!("health: {:?}", during("health", drive.health(slot))?);
    during("release", drive.release(slot))
}

fn full(drive: &mut Disk<impl Hardware>, job: Job) -> Outcome {
    let Job { serial, first, blocks, .. } = job;
    let about = identity(drive);
    show_health(drive)?;

    // Locked at the start, and not opened by the wrong name or a wrong range.
    must_refuse(drive, first, 1, Error::ReadOnly)?;
    for wrong in [&b""[..], b"CHOS", b"SOMEONE-ELSES"] {
        check(drive.unlock(wrong, first, blocks) == Err(Error::WrongSerial), "wrong serial")?;
        must_refuse(drive, first, 1, Error::ReadOnly)?;
    }
    let beyond = drive.unlock(serial, first, about.blocks - first + 1);
    check(beyond == Err(Error::BadRange), "unlocked beyond the end of the drive")?;
    must_refuse(drive, first, 1, Error::ReadOnly)?;

    during("unlock", drive.unlock(serial, first, blocks))?;
    let end = first + blocks;
    for (at, count) in [(first - 1, 1), (first - 1, 2), (end, 1), (end - 1, 2), (0, 1)] {
        must_refuse(drive, at, count, Error::ReadOnly)?;
    }
    for (at, count) in [(about.blocks, 1), (about.blocks - 1, 2), (u64::MAX, 1), (first, 0)] {
        must_refuse(drive, at, count, Error::BadRange)?;
    }
    check(drive.read(about.blocks, 1) == Err(Error::BadRange), "read beyond the end")?;
    say!("the gate refused every write outside the range");

    work(drive, true, &job)?;
    flush(drive)?;
    work(drive, false, &job)?;

    // Locking stops a write that was accepted but not sent.
    let slot = during("reserve", drive.reserve())?;
    put_pattern(drive, slot, 0xbad, first, 1)?;
    during("write", drive.write(slot, first))?;
    drive.lock();
    check(wait(drive, slot) == Err(Error::ReadOnly), "a write went out after locking")?;
    during("release", drive.release(slot))?;
    must_refuse(drive, first, 1, Error::ReadOnly)?;
    say!("locked again");
    if about.blocks <= 1 << 16 {
        hash_all(drive)?;
    }
    Ok(())
}

/// Two drives on one controller, working at the same time.
fn run_pair(one: &mut Disk<impl Hardware>, two: &mut Disk<impl Hardware>, job: Job) -> Outcome {
    start(one)?;
    start(two)?;
    let second = Job { seed: job.seed + 1, first: job.first + 5, ..job };
    during("unlock one", one.unlock(job.serial, job.first, job.blocks))?;
    // The serial number of one must not open the other.
    let wrong = two.unlock(job.serial, second.first, second.blocks);
    check(wrong == Err(Error::WrongSerial), "the wrong drive was unlocked")?;
    let serial = identity(two).serial;
    during("unlock two", two.unlock(&serial, second.first, second.blocks))?;
    for write in [true, false] {
        let (mut first, mut other) = (Work::new(write, &job), Work::new(write, &second));
        let end = machine::ticks().saturating_add(PATIENCE_US * 10_000);
        while !(first.step(one)? & other.step(two)?) {
            one.poll();
            two.poll();
            check(machine::ticks() < end, "nothing happened for too long")?;
        }
        if write {
            flush(one)?;
            flush(two)?;
        }
    }
    say!("two drives at the same time");
    shut_down(one)?;
    shut_down(two)
}

/// Blocks in each batch of the power cut test.
const BATCH: u64 = 64;

/// Writes batch after batch, and says so when one is safe. The host pulls the
/// plug at some moment.
fn write_until_killed(drive: &mut Disk<impl Hardware>, job: Job, flushing: bool) -> Outcome {
    during("unlock", drive.unlock(job.serial, job.first, job.blocks))?;
    for batch in 0..job.blocks / BATCH {
        let part = Job { first: job.first + batch * BATCH, blocks: BATCH, ..job };
        let mut work = Work::new(true, &part);
        while !work.step(drive)? {
            drive.poll();
        }
        if flushing {
            flush(drive)?;
        }
        say!("batch {batch} is safe");
    }
    Err(Why::Text("the plug was not pulled in time"))
}

/// Counts how many batches in a row are complete after a power cut.
fn count(drive: &mut Disk<impl Hardware>, job: Job) -> Outcome {
    let mut batches = 0;
    'batches: while batches < job.blocks / BATCH {
        let mut at = job.first + batches * BATCH;
        let end = at + BATCH;
        while at < end {
            let blocks = (end - at).min(identity(drive).max_blocks as u64) as u32;
            let slot = during("read", drive.read(at, blocks))?;
            during("read", wait(drive, slot))?;
            let good = holds_pattern(drive, slot, job.seed, at, blocks)?;
            during("release", drive.release(slot))?;
            if !good {
                break 'batches;
            }
            at += blocks as u64;
        }
        batches += 1;
    }
    say!("complete batches: {batches}");
    Ok(())
}

/// Starts a request for one block.
fn touch(drive: &mut Disk<impl Hardware>, job: &Job, write: bool, block: u64) -> Outcome<Slot> {
    if !write {
        return during("read", drive.read(block, 1));
    }
    // A restart of the drive locks the gate again.
    during("unlock", drive.unlock(job.serial, job.first, job.blocks))?;
    let slot = during("reserve", drive.reserve())?;
    put_pattern(drive, slot, job.seed, block, 1)?;
    during("write", drive.write(slot, block))?;
    Ok(slot)
}

/// Reads and writes each block by itself, 16 at once, and lists those that fail.
/// Those that were only lost in a restart are tried again.
fn errors(drive: &mut Disk<impl Hardware>, job: Job) -> Outcome {
    let end = job.first + job.blocks;
    for write in [false, true] {
        let what = if write { "write" } else { "read" };
        for first in (job.first..end).step_by(SLOTS) {
            let mut open = [None; SLOTS];
            for (place, block) in open.iter_mut().zip(first..end) {
                *place = Some((touch(drive, &job, write, block)?, block));
            }
            for (slot, block) in open.into_iter().flatten() {
                let mut result = wait(drive, slot);
                during("release", drive.release(slot))?;
                if result == Err(Error::Lost) {
                    check(settle(drive)? == State::Ready, "the drive did not come back")?;
                    let slot = touch(drive, &job, write, block)?;
                    result = wait(drive, slot);
                    during("release", drive.release(slot))?;
                }
                if let Err(error) = result {
                    say!("{what} of block {block} failed: {error:?}");
                }
            }
        }
    }
    let slot = during("flush", drive.flush())?;
    let flushed = wait(drive, slot);
    during("release", drive.release(slot))?;
    say!("flush: {flushed:?}");
    say!("restarted because of: {:?}", drive.fault());
    check(drive.state() == State::Ready, "the drive did not come back")
}

/// The drive takes far longer than we allow. It must be restarted, say so, be
/// locked again, and then work as before.
fn slow(drive: &mut Disk<impl Hardware>, job: Job) -> Outcome {
    during("unlock", drive.unlock(job.serial, job.first, job.blocks))?;
    let mut slots = [None; SLOTS];
    for (n, place) in slots.iter_mut().enumerate() {
        let slot = during("reserve", drive.reserve())?;
        let block = job.first + n as u64;
        put_pattern(drive, slot, job.seed, block, 1)?;
        during("write", drive.write(slot, block))?;
        *place = Some(slot);
    }
    let mut lost = 0;
    for slot in slots.into_iter().flatten() {
        match wait(drive, slot) {
            Ok(()) => {}
            Err(Error::Lost) => lost += 1,
            Err(error) => return Err(Why::Drive("a slow write", error)),
        }
        during("release", drive.release(slot))?;
    }
    say!("{lost} of {SLOTS} slow writes were given up");
    check(lost > 0, "the drive was not slow enough to prove anything")?;
    check(settle(drive)? == State::Ready, "the drive did not come back")?;
    check(drive.fault() == Some(Error::TimedOut), "the wrong reason for the restart")?;
    must_refuse(drive, job.first, 1, Error::ReadOnly)?;
    say!("restarted after a timeout, and locked");
    if lost < SLOTS {
        check(drive.flush() == Err(Error::Lost), "unflushed writes are not in doubt")?;
    }
    // The host allows only a few writes each second, so this may need a retry.
    for _ in 0..8 {
        if settle(drive)? != State::Ready {
            break;
        }
        during("unlock", drive.unlock(job.serial, job.first, job.blocks))?;
        let slot = during("reserve", drive.reserve())?;
        put_pattern(drive, slot, job.seed + 1, job.first, 1)?;
        during("write", drive.write(slot, job.first))?;
        let written = wait(drive, slot);
        during("release", drive.release(slot))?;
        if written.is_ok() {
            flush(drive)?;
            return work(drive, false, &Job { blocks: 1, seed: job.seed + 1, ..job });
        }
    }
    Err(Why::Text("no write worked after the restart"))
}
