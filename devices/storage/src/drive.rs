//! The part a caller sees, the same for every kind of drive.
//!
//! Call [`Drive::poll`] again and again. Each call does a little work and returns.
//! Requests live in slots, each with its own buffer:
//!
//! - To read: `read`, then `outcome` until it is `Done`, `get`, `release`.
//! - To write: `reserve`, `put`, `write`, then `outcome`, `release`.
//! - To make writes survive a power cut: wait until they are `Done`, then `flush`,
//!   and wait until that is `Done`.
//!
//! The drive may carry out open requests in any order. Do not read or write
//! blocks while another request is still writing them.
//!
//! If anything goes wrong, the drive is restarted. Open requests then end as
//! `Lost`, and the safety gate locks again. Writes that were `Done` but not flushed
//! are in doubt too, because the drive may have lost power for a moment: the next
//! `flush` then fails as `Lost`, once, so write them again.
//!
//! If a `flush` fails for any reason, write everything again that was written since
//! the last good one. Only asking for another `flush` is not enough: a drive may
//! drop the blocks it could not save, and then say that all is well.
//!
//! After three restarts without one successful request in between, the driver gives
//! up.

use crate::ahci::Ahci;
use crate::gate::{Gate, inside};
use crate::hardware::*;
use crate::nvme::Nvme;
use chos_bus::Bus;

const MAX_RESTARTS: u32 = 3;
/// A drive with a full cache needs a while to save it before power off.
const SHUT_DOWN_LIMIT_US: u64 = 60_000_000;

pub type NvmeDrive<B> = Drive<B, Nvme>;
pub type SataDrive<B> = Drive<B, Ahci>;

/// The first drive behind an NVMe controller, whose registers are in window 0.
pub const fn nvme<B: Bus>(bus: B, limit_us: u64) -> NvmeDrive<B> {
    Drive::new(bus, Nvme::new(), limit_us)
}

/// The drive on one port of an AHCI controller, whose registers are in window 5.
/// Each port needs its own block of shared memory.
pub const fn sata<B: Bus>(bus: B, port: u32, limit_us: u64) -> SataDrive<B> {
    Drive::new(bus, Ahci::new(port), limit_us)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    /// On its way to `Starting`, `Off` or `Failed`.
    Stopping = 0,
    Starting = 1,
    /// Takes requests.
    Ready = 2,
    /// Finishing open requests and saving its cache.
    Closing = 3,
    /// Shut down cleanly. The power can go off.
    Off = 4,
    /// Given up. `Drive::fault` says why.
    Failed = 5,
}

/// One request. It stops working once released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    index: u32,
    /// Which use of the slot this is, so that an old `Slot` is recognised.
    turn: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Progress {
    Waiting = 0,
    Done = 1,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Free = 0,
    /// Being filled by the caller for a write.
    Filling,
    /// Complete, but not sent yet.
    Waiting,
    /// With the drive, which may use the buffer at any moment.
    Sent,
    Done,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Kind {
    Read = 0,
    Write,
    Flush,
    Health,
}

#[derive(Clone, Copy)]
struct Entry {
    stage: Stage,
    kind: Kind,
    turn: u32,
    /// How much of the buffer is in use.
    bytes: u32,
    first: u64,
    /// Requests are sent in this order.
    order: u64,
    /// Zero until it was sent once.
    deadline: u64,
    error: Error,
}

const FREE: Entry = Entry {
    stage: Stage::Free,
    kind: Kind::Read,
    turn: 0,
    bytes: 0,
    first: 0,
    order: 0,
    deadline: 0,
    error: Error::Lost,
};

pub struct Drive<B, H> {
    // Private, and never lent out: whoever holds the bus could go round the gate.
    bus: B,
    hardware: H,
    gate: Gate,
    state: State,
    /// Where to go once the hardware has stopped: `Starting`, `Off` or `Failed`.
    next: State,
    limit_us: u64,
    restarts: u32,
    fault: Option<Error>,
    identity: Identity,
    /// Whether `identity` is filled in.
    known: bool,
    /// What the drive says during this start. It must say the same every time.
    found: Identity,
    closing: bool,
    memory_is_free: bool,
    order: u64,
    /// How many writes are done, and how many of those a flush has made safe.
    written: u64,
    safe: u64,
    /// Writes were done but not safe when the drive had to be restarted.
    in_doubt: bool,
    entries: [Entry; SLOTS],
}

impl<B: Bus, H: Hardware> Drive<B, H> {
    const fn new(bus: B, hardware: H, limit_us: u64) -> Self {
        Drive {
            bus,
            hardware,
            gate: Gate::locked(),
            // The firmware has used this drive, so it has to be stopped first.
            state: State::Stopping,
            next: State::Starting,
            limit_us,
            restarts: 0,
            fault: None,
            identity: Identity::unknown(),
            known: false,
            found: Identity::unknown(),
            closing: false,
            memory_is_free: false,
            order: 0,
            written: 0,
            safe: 0,
            in_doubt: false,
            entries: [FREE; SLOTS],
        }
    }

    /// Does a bounded amount of work. Never waits.
    pub fn poll(&mut self) -> State {
        let result = match self.state {
            State::Stopping => self.stop(),
            State::Starting => self.start(),
            State::Ready | State::Closing => self.work(),
            State::Off | State::Failed => Ok(()),
        };
        if let Err(error) = result {
            self.trouble(error);
        }
        self.state
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Why the drive was last restarted, or why it failed.
    pub fn fault(&self) -> Option<Error> {
        self.fault
    }

    /// `None` until the drive has started once.
    pub fn identity(&self) -> Option<&Identity> {
        if self.known { Some(&self.identity) } else { None }
    }

    /// Whether the drive can no longer touch the shared memory. If not, nobody
    /// else may be given that memory until the device is cut off from it.
    pub fn memory_is_free(&self) -> bool {
        self.memory_is_free
    }

    /// Allows writes to these blocks and no others. `serial` must be the serial
    /// number of this drive. A restart of the drive locks it again.
    pub fn unlock(&mut self, serial: &[u8], first: u64, blocks: u64) -> Result<(), Error> {
        self.gate.lock();
        self.check_ready()?;
        self.gate.unlock(&self.identity, serial, first, blocks)
    }

    /// Back to read-only. Writes that were not sent yet will fail.
    pub fn lock(&mut self) {
        self.gate.lock();
    }

    pub fn read(&mut self, first: u64, blocks: u32) -> Result<Slot, Error> {
        self.check_blocks(first, blocks)?;
        let index = self.find_free()?;
        Ok(self.submit(index, Kind::Read, first, blocks * self.identity.block_bytes))
    }

    /// Takes a slot for a write. Fill it with `put`.
    pub fn reserve(&mut self) -> Result<Slot, Error> {
        self.check_ready()?;
        let index = self.find_free()?;
        let entry = &mut self.entries[index];
        entry.stage = Stage::Filling;
        entry.bytes = 0;
        Ok(self.slot(index))
    }

    /// Adds to the end of a reserved slot's buffer. Only what was put there can be
    /// written, so nothing left over from an earlier request reaches the drive.
    pub fn put(&mut self, slot: Slot, words: &[u32]) -> Result<(), Error> {
        let index = self.find(slot, Stage::Filling)?;
        let used = self.entries[index].bytes;
        if words.len() > (SLOT_BYTES - used) as usize / 4 {
            return Err(Error::BadRange);
        }
        let at = buffer_at(slot.index) + used;
        for (i, word) in words.iter().enumerate() {
            self.bus.store32(at + 4 * i as u32, *word)?;
        }
        self.entries[index].bytes = used + 4 * words.len() as u32;
        Ok(())
    }

    /// Writes everything that was put in the slot. If this is refused, the slot
    /// is still yours.
    pub fn write(&mut self, slot: Slot, first: u64) -> Result<(), Error> {
        let index = self.find(slot, Stage::Filling)?;
        let bytes = self.entries[index].bytes;
        if !bytes.is_multiple_of(self.identity.block_bytes) {
            return Err(Error::BadRange);
        }
        let blocks = bytes / self.identity.block_bytes;
        self.check_blocks(first, blocks)?;
        // Only to answer early. The check that counts is in `send`.
        self.gate.permit(first, blocks)?;
        self.submit(index, Kind::Write, first, bytes);
        Ok(())
    }

    /// Makes every write that is `Done` by now safe from a power cut. Fails as
    /// `Lost` if a restart put some of them in doubt.
    pub fn flush(&mut self) -> Result<Slot, Error> {
        self.check_ready()?;
        let index = self.find_free()?;
        if self.in_doubt {
            self.in_doubt = false;
            return Err(Error::Lost);
        }
        // Instead of a block number, remember what this flush makes safe.
        Ok(self.submit(index, Kind::Flush, self.written, 0))
    }

    /// Asks for the drive's health. When it is `Done`, read it with `health`.
    pub fn ask_health(&mut self) -> Result<Slot, Error> {
        self.check_ready()?;
        if !self.identity.has_health {
            return Err(Error::Unsupported);
        }
        let index = self.find_free()?;
        Ok(self.submit(index, Kind::Health, 0, HEALTH_BYTES))
    }

    /// An error is the reason why the request failed.
    pub fn outcome(&self, slot: Slot) -> Result<Progress, Error> {
        let entry = &self.entries[self.find_any(slot)?];
        match entry.stage {
            Stage::Waiting | Stage::Sent => Ok(Progress::Waiting),
            Stage::Done => Ok(Progress::Done),
            Stage::Failed => Err(entry.error),
            Stage::Free | Stage::Filling => Err(Error::BadSlot),
        }
    }

    /// Copies out what a finished read brought, from this byte on.
    pub fn get(&mut self, slot: Slot, offset: u32, words: &mut [u32]) -> Result<(), Error> {
        let entry = self.entries[self.find(slot, Stage::Done)?];
        if entry.kind != Kind::Read {
            return Err(Error::BadSlot);
        }
        let room = entry.bytes.checked_sub(offset).ok_or(Error::BadRange)?;
        if !offset.is_multiple_of(4) || words.len() > room as usize / 4 {
            return Err(Error::BadRange);
        }
        let at = buffer_at(slot.index) + offset;
        for (i, word) in words.iter_mut().enumerate() {
            *word = self.bus.load32(at + 4 * i as u32)?;
        }
        Ok(())
    }

    pub fn health(&mut self, slot: Slot) -> Result<Health, Error> {
        let index = self.find(slot, Stage::Done)?;
        if self.entries[index].kind != Kind::Health {
            return Err(Error::BadSlot);
        }
        self.hardware.health(&mut self.bus, slot.index)
    }

    /// Gives a slot back. Not possible while the drive may still use its buffer.
    pub fn release(&mut self, slot: Slot) -> Result<(), Error> {
        let index = self.find_any(slot)?;
        let entry = &mut self.entries[index];
        if matches!(entry.stage, Stage::Waiting | Stage::Sent) {
            return Err(Error::Busy);
        }
        entry.stage = Stage::Free;
        entry.turn = entry.turn.wrapping_add(1);
        Ok(())
    }

    /// Takes no more requests, finishes the open ones, has the drive save its
    /// cache, and ends in `Off`. Ending in `Failed` means it was not clean: writes
    /// that were `Done` but not flushed may be lost.
    pub fn shut_down(&mut self) {
        // While restarting, wait: the drive may still have writes in its cache.
        self.closing = true;
        if self.state == State::Ready {
            self.state = State::Closing;
        }
    }

    fn check_ready(&self) -> Result<(), Error> {
        if self.state == State::Ready { Ok(()) } else { Err(Error::NotReady) }
    }

    fn check_blocks(&self, first: u64, blocks: u32) -> Result<(), Error> {
        self.check_ready()?;
        let fits = blocks <= self.identity.max_blocks;
        if fits && inside(first, blocks as u64, 0, self.identity.blocks) {
            Ok(())
        } else {
            Err(Error::BadRange)
        }
    }

    fn slot(&self, index: usize) -> Slot {
        Slot { index: index as u32, turn: self.entries[index].turn }
    }

    fn find_any(&self, slot: Slot) -> Result<usize, Error> {
        match self.entries.get(slot.index as usize) {
            Some(entry) if entry.turn == slot.turn => Ok(slot.index as usize),
            _ => Err(Error::BadSlot),
        }
    }

    fn find(&self, slot: Slot, stage: Stage) -> Result<usize, Error> {
        let index = self.find_any(slot)?;
        if self.entries[index].stage == stage { Ok(index) } else { Err(Error::BadSlot) }
    }

    fn find_free(&self) -> Result<usize, Error> {
        let free = |entry: &Entry| entry.stage == Stage::Free;
        self.entries.iter().position(free).ok_or(Error::Busy)
    }

    fn submit(&mut self, index: usize, kind: Kind, first: u64, bytes: u32) -> Slot {
        self.order += 1;
        let entry = &mut self.entries[index];
        entry.stage = Stage::Waiting;
        entry.kind = kind;
        entry.first = first;
        entry.bytes = bytes;
        entry.order = self.order;
        entry.deadline = 0;
        self.slot(index)
    }

    /// Something is wrong with the drive as a whole: stop it, then decide.
    fn trouble(&mut self, error: Error) {
        self.gate.lock();
        self.fault = Some(error);
        if self.written > self.safe {
            self.in_doubt = true;
            self.safe = self.written;
        }
        if self.state == State::Stopping {
            // It cannot even be stopped. There is nothing more we can do.
            self.give_up_requests();
            self.state = State::Failed;
            return;
        }
        let again = self.next == State::Starting
            && self.state != State::Closing
            && !error.is_final()
            && self.restarts < MAX_RESTARTS;
        self.restarts += 1;
        self.next = if again { State::Starting } else { State::Failed };
        self.state = State::Stopping;
    }

    fn give_up_requests(&mut self) {
        for entry in &mut self.entries {
            if matches!(entry.stage, Stage::Waiting | Stage::Sent) {
                entry.stage = Stage::Failed;
                entry.error = Error::Lost;
            }
        }
    }

    fn stop(&mut self) -> Result<(), Error> {
        if self.hardware.stop(&mut self.bus)? == Step::Done {
            // Only now is it certain that the drive has let go of the buffers.
            self.give_up_requests();
            self.memory_is_free = true;
            self.state = self.next;
        }
        Ok(())
    }

    fn start(&mut self) -> Result<(), Error> {
        if self.bus.memory_size() < MEMORY_BYTES {
            return Err(Error::Bus);
        }
        self.memory_is_free = false;
        if self.hardware.start(&mut self.bus, self.limit_us, &mut self.found)? == Step::Again {
            return Ok(());
        }
        if self.known && !self.found.is(&self.identity) {
            return Err(Error::Changed);
        }
        self.identity = self.found;
        self.known = true;
        self.state = if self.closing { State::Closing } else { State::Ready };
        Ok(())
    }

    fn work(&mut self) -> Result<(), Error> {
        for _ in 0..SLOTS {
            if !self.any(Stage::Sent) {
                break; // each look at the hardware is slow
            }
            let Some(finished) = self.hardware.collect(&mut self.bus)? else { break };
            self.finish(finished)?;
        }

        let now = self.bus.now_us();
        if self.entries.iter().any(|entry| entry.stage == Stage::Sent && now > entry.deadline) {
            return Err(Error::TimedOut);
        }

        for _ in 0..SLOTS {
            let Some(index) = self.oldest_waiting() else { break };
            if self.send(index, now)? == Step::Again {
                // It may only be busy with other requests. If there are none, it is
                // stuck, and nothing else would ever end the waiting.
                if !self.any(Stage::Sent) {
                    return Err(Error::Broken);
                }
                break;
            }
        }

        let idle = !self.any(Stage::Waiting) && !self.any(Stage::Sent);
        if self.state == State::Closing && idle {
            let unsaved = self.written > self.safe;
            let step = self.hardware.shut_down(&mut self.bus, unsaved, SHUT_DOWN_LIMIT_US)?;
            if step == Step::Done {
                self.state = State::Stopping;
                self.next = State::Off;
                if self.in_doubt {
                    // No flush came to say so, and this is the last chance.
                    self.fault = Some(Error::Lost);
                    self.next = State::Failed;
                }
            }
        }
        Ok(())
    }

    fn any(&self, stage: Stage) -> bool {
        self.entries.iter().any(|entry| entry.stage == stage)
    }

    fn finish(&mut self, finished: Finished) -> Result<(), Error> {
        let entry = match self.entries.get_mut(finished.index as usize) {
            Some(entry) if entry.stage == Stage::Sent => entry,
            _ => return Err(Error::BadAnswer),
        };
        match finished.ending {
            Ending::Good => {
                entry.stage = Stage::Done;
                self.restarts = 0;
                match entry.kind {
                    Kind::Write => self.written += 1,
                    Kind::Flush => self.safe = self.safe.max(entry.first),
                    Kind::Read | Kind::Health => {}
                }
            }
            Ending::Bad(error) => {
                entry.stage = Stage::Failed;
                entry.error = error;
            }
            Ending::Dropped => entry.stage = Stage::Waiting,
        }
        Ok(())
    }

    fn oldest_waiting(&self) -> Option<usize> {
        let mut oldest = None;
        let mut order = u64::MAX;
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.stage == Stage::Waiting && entry.order < order {
                oldest = Some(index);
                order = entry.order;
            }
        }
        oldest
    }

    fn send(&mut self, index: usize, now: u64) -> Result<Step, Error> {
        let entry = &mut self.entries[index];
        let (first, blocks) = (entry.first, entry.bytes / self.identity.block_bytes);
        let command = match entry.kind {
            Kind::Read => Command::Read { first, blocks },
            Kind::Write => match self.gate.permit(first, blocks) {
                Ok(permit) => Command::Write(permit),
                Err(error) => {
                    entry.stage = Stage::Failed;
                    // If the drive had it before and dropped it, part of it may
                    // have been written.
                    entry.error = if entry.deadline == 0 { error } else { Error::Lost };
                    return Ok(Step::Done);
                }
            },
            Kind::Flush => Command::Flush,
            Kind::Health => Command::Health,
        };
        let step = self.hardware.send(&mut self.bus, index as u32, &command, entry.bytes)?;
        if step == Step::Done {
            entry.stage = Stage::Sent;
            entry.deadline = now.saturating_add(self.limit_us);
        }
        Ok(step)
    }
}
