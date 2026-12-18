//! The whole state, and what happens in one turn.

use crate::block::Block;
use crate::cache::{Frame, Kind, List, NONE, OUTBOX, Phase, Request, list};
use crate::copying::Copying;
use crate::error::Error;
use crate::files::{Count, Id};
use crate::hash::{self, PARTS, Part, Sum};
use crate::head::{FORMAT, HEADS, Head, MAGIC, MAX_BLOCKS, MIN_BLOCKS, SUM_AT, Shape};
use crate::head::{Fields, TREES};
use crate::map::{Pocket, Stock};
use crate::node::{LEVELS, Pointer};
use crate::save::{Run, Stage};
use crate::scrub::Scrub;

/// How many blocks can be hashed in one turn.
pub const JOBS: usize = 1024;
/// Blocks that are not needed any more, waiting to be marked as free.
pub(crate) const RELEASES: usize = 2048;
pub(crate) const RUNS: usize = 32;
/// The fewest frames that work.
const FEWEST: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    Empty = 0,
    /// Looking for the newest head.
    Opening,
    /// Wiping the old heads, if there are any.
    Formatting,
    Ready,
    /// Closed properly.
    Closed,
    /// It did not open. [`Disk::trouble`] says why.
    Unusable,
    /// The drive failed, or something did not add up. What was saved before is safe, and
    /// can still be read.
    Stopped,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Release {
    /// Both copies of a node, or the first block of some contents.
    pub a: u64,
    pub b: u64,
    pub birth: u64,
    pub count: u32,
    /// 1 if no snapshot can hold it.
    pub own: u32,
}

/// How full it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Usage {
    /// Files and folders, those in the Recycle Bin included.
    pub entries: u64,
    pub blocks: u64,
    /// Blocks that programs may still fill. Some are kept back for cleaning up.
    pub free: u64,
}

/// The file system, with `F` blocks of memory for what it has read and changed. `F` must
/// be at least 512.
#[repr(C)]
pub struct Disk<const F: usize> {
    /// Seconds since 1970, UTC. The owner keeps it up to date.
    pub now: u64,
    pub(crate) head: Head,
    pub(crate) shape: Shape,
    pub(crate) state: State,
    pub(crate) stage: Stage,
    /// The save that is being made ready. The last finished one is `head.commit`.
    pub(crate) epoch: u64,
    /// The last save that a power cut cannot undo any more.
    pub(crate) safe: u64,
    pub(crate) trouble: u32,
    pub(crate) read_only: u32,
    /// Counts calls, so that nothing a call has looked at is forgotten during it.
    pub(crate) step: u32,
    /// 1 while a call changes things. If it is left like this, something went wrong.
    pub(crate) changing: u32,

    pub(crate) want_save: u32,
    /// 1 if the drive should flush, 2 while it does.
    pub(crate) want_flush: u32,
    /// Frames that are being written.
    pub(crate) unwritten: u32,
    /// Frames that are being hashed before they are written.
    pub(crate) sealing: u32,
    pub(crate) level: u32,
    /// Changed frames: nodes and space map. Those of files are in their list.
    pub(crate) changed: u32,
    /// The last change that is in the save being made, and in the last one that is safe.
    pub(crate) saving_changes: u64,
    pub(crate) safe_changes: u64,
    /// For so many turns, contents are written as soon as possible. See `copying`.
    pub(crate) drain: u32,
    /// 1 if this save is the last one before closing.
    pub(crate) closing: u32,
    /// 1 if the newest save may be missing: both copies of the head after the opened one are
    /// damaged. A power cut during a save does this too, and then nothing that was promised
    /// is missing. Whoever opens a drive that was not cut off should tell its owner.
    pub older: u32,

    pub(crate) salt: u32,
    /// 1 once the drive says that it is in use. Nothing changes before that.
    pub(crate) opened: u32,
    pub(crate) next_unique: u64,

    pub(crate) pockets: [Pocket; 3],
    pub(crate) stock: [Stock; 2],
    /// Blocks that were freed since the last save. A power cut would bring back what is in
    /// them, so they cannot be used yet.
    pub(crate) held: u64,

    /// How many blocks were repaired from their second copy, and how many could not be.
    pub mended: u32,
    pub damaged: u32,

    /// Snapshots up to this number are not being deleted.
    pub(crate) going_from: u64,
    /// Where to go on in the hidden folder of deleted files.
    pub(crate) doomed_from: u64,
    /// There may be something to clear away.
    pub(crate) cleaning: u32,
    /// Why something could not be cleared away since the start, as an [`Error`], or 0.
    pub(crate) not_cleared: u32,
    pub(crate) made: u32,
    pub(crate) taken: u32,

    /// Asked for with [`Disk::snapshot`] and [`Disk::go_back`].
    pub(crate) asked: crate::snapshots::Asked,
    pub(crate) copying: Copying,
    pub(crate) scrub: Scrub,
    pub(crate) count: Count,

    pub(crate) release_count: u32,
    pub(crate) job_count: u32,
    pub(crate) releases: [Release; RELEASES],
    pub(crate) runs: [Run; RUNS],
    pub(crate) lists: [List; list::COUNT],
    pub(crate) outbox: [Request; OUTBOX],
    /// Frames that have to be hashed now, and the results.
    pub(crate) jobs: [u32; JOBS],
    pub(crate) parts: [[Part; PARTS]; JOBS],
    pub(crate) sums: [Sum; JOBS],
    /// The first frame of each bucket, for finding what is in memory.
    pub(crate) buckets: [[u32; 4]; F],
    pub(crate) frames: [Frame; F],
    /// For putting a node in order.
    pub(crate) table: Block,
    pub(crate) pocket_held: [Block; 3],
    pub(crate) blocks: [Block; F],
}

/// Hashes one part of one job. Many threads can do this at once, each with its own part.
pub fn hash_part(block: &Block, part: usize) -> Part {
    hash::part(block, part)
}

/// The last step of a job, when all its parts are done.
pub fn hash_join(parts: &[Part; PARTS]) -> Sum {
    hash::join(parts)
}

impl<const F: usize> Disk<F> {
    // ---- Starting ----

    /// Forgets everything that is in memory.
    fn reset(&mut self, blocks: u64) -> Result<(), Error> {
        const { assert!(F >= FEWEST && F < 1 << 30) };
        let usable = (MIN_BLOCKS..=MAX_BLOCKS).contains(&blocks);
        self.state = State::Unusable;
        self.trouble = Error::NoFileSystem as u32;
        if !usable {
            return Err(Error::NoFileSystem);
        }
        self.head = Head::empty();
        self.shape = Shape::new(blocks);
        self.stage = Stage::Idle;
        (self.epoch, self.safe, self.step, self.changing) = (0, 0, 1, 0);
        (self.want_save, self.want_flush, self.unwritten, self.sealing) = (0, 0, 0, 0);
        (self.opened, self.closing, self.older, self.safe_changes) = (0, 0, 0, 0);
        (self.level, self.changed, self.saving_changes, self.drain) = (0, 0, 0, 0);
        (self.next_unique, self.held, self.mended, self.damaged) = (0, 0, 0, 0);
        (self.going_from, self.doomed_from) = (0, 0);
        (self.cleaning, self.not_cleared, self.made, self.taken) = (0, 0, 0, 0);
        (self.release_count, self.job_count) = (0, 0);
        self.asked = crate::snapshots::Asked::NONE;
        self.copying = Copying::NONE;
        self.scrub = Scrub::NONE;
        self.count = Count::NONE;
        for i in 0..3 {
            self.pockets[i] = Pocket::NONE;
            self.pocket_held[i].clear();
        }
        for stock in &mut self.stock {
            stock.count = 0;
        }
        for i in 0..self.runs.len() {
            self.runs[i] = Run::NONE;
        }
        for i in 0..self.lists.len() {
            self.lists[i] = List { first: NONE, last: NONE, count: 0 };
        }
        for i in 0..F {
            self.buckets[i] = [NONE; 4];
            self.frames[i] = Frame::EMPTY;
        }
        for i in 0..F {
            self.push(list::FREE, i as u32);
        }
        Ok(())
    }

    /// Makes a new, empty file system. Everything on the drive is lost. `blocks` is the
    /// size of the drive in blocks of 4096 bytes, and `random` is a number nobody has used
    /// before. Ready when [`Disk::state`] says so.
    pub fn format(&mut self, blocks: u64, random: [u32; 4], now: u64) -> Result<(), Error> {
        self.reset(blocks)?;
        self.now = now;
        self.read_only = 0;
        self.salt = random[3];
        self.head.name = random;
        self.head.blocks = blocks;
        (self.head.next_id, self.head.next_serial) = (Id::FIRST, 1);
        self.head.free = blocks - 2 * self.shape.fixed;
        self.head.map.free = self.head.free.min(u32::MAX as u64) as u32;
        self.head.hints = [0, self.shape.parts[0] / 2, self.shape.parts[0] / 4];
        // An old file system must not come back because its heads are newer.
        for place in 0..HEADS {
            let frame = self.grab()?;
            self.blocks[frame as usize].clear();
            self.set_key(frame, Kind::Head, place, 0);
            self.frames[frame as usize].addr = self.shape.head(place);
            self.write_out(frame);
        }
        (self.state, self.trouble) = (State::Formatting, 0);
        Ok(())
    }

    /// Opens the file system on a drive, as it was at its last save. `random` is a new
    /// random number. With `read_only` not 0, nothing on the drive is changed.
    ///
    /// If this memory was in use before, as after [`Error::Stopped`], the drive must have
    /// ended or dropped all older requests. Their late answers would be taken for new ones.
    pub fn open(
        &mut self,
        blocks: u64,
        random: u32,
        now: u64,
        read_only: u32,
    ) -> Result<(), Error> {
        self.reset(blocks)?;
        (self.now, self.salt, self.read_only) = (now, random, read_only);
        for place in 0..HEADS {
            for copy in 0..2 {
                let addr = self.shape.head(place)[copy];
                self.read_in(Kind::Head, (place, copy as u64), [addr, 0], [0; 4], 0)?;
            }
        }
        (self.state, self.trouble) = (State::Opening, 0);
        Ok(())
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Why it did not open, or why it stopped.
    pub fn trouble(&self) -> Option<Error> {
        let known = [Error::NoFileSystem, Error::TooNew, Error::Stopped, Error::Damaged];
        known.into_iter().find(|&error| self.trouble == error as u32)
    }

    /// The contents of a frame, for a request. Only the drive may use this.
    pub fn block(&self, frame: u32) -> &Block {
        &self.blocks[frame as usize]
    }

    pub fn block_mut(&mut self, frame: u32) -> &mut Block {
        &mut self.blocks[frame as usize]
    }

    /// A head holds its own checksum, which counts as zero while it is made.
    pub(crate) fn take_sum(&mut self, frame: u32) {
        for i in 0..4 {
            let word = &mut self.blocks[frame as usize].words[SUM_AT + i];
            self.frames[frame as usize].check[i] = *word;
            *word = 0;
        }
    }

    /// All heads have been read: takes the newest.
    fn choose_head(&mut self) {
        let mut best = Head::empty();
        let mut too_new = 0;
        for place in 0..HEADS {
            for copy in 0..2 {
                let frame = self.lookup(Kind::Head, place, copy);
                if frame == NONE {
                    continue;
                }
                match self.ready(frame) {
                    Err(Error::Later) => return,
                    Err(_) => continue,
                    Ok(()) => {}
                }
                let block = &self.blocks[frame as usize];
                if block.words[0] != MAGIC[0] || block.words[1] != MAGIC[1] {
                    continue;
                }
                let mut head = Head::empty();
                head.pass(&mut Fields::reading(block, 4));
                if block.words[2] != FORMAT || head.must_know != 0 {
                    too_new = 1;
                } else if head.commit > best.commit && self.is_head(&head, place) {
                    best = head;
                }
            }
        }
        if too_new != 0 || best.commit == 0 {
            self.state = State::Unusable;
            let why = if too_new != 0 { Error::TooNew } else { Error::NoFileSystem };
            self.trouble = why as u32;
            return;
        }
        self.older = self.is_head_broken((best.commit + 1) % HEADS) as u32;
        self.head = best;
        self.shape = Shape::new(best.blocks);
        if self.read_only != 0 {
            (self.safe, self.safe_changes) = (best.commit, best.changes);
        }
        // A save after this one may have been cut off, with some of it on the drive. Its
        // number is not used again, and its place is the first to be written over.
        self.epoch = best.commit + 1 + HEADS;
        self.next_unique = best.unique_limit;
        self.state = State::Ready;
        self.cleaning = 1;
        // Says on the drive that it is in use, before anything else is written. Nothing counts
        // as safe before that: if only the program was stopped and not the drive, this head
        // may never have been flushed.
        self.want_save = 1;
    }

    /// True if there was a head in this place, and no copy of it is good.
    fn is_head_broken(&self, place: u64) -> bool {
        let mut broken = false;
        for copy in 0..2 {
            let frame = self.lookup(Kind::Head, place, copy);
            if frame == NONE {
                continue;
            }
            if self.frames[frame as usize].phase != Phase::Bad {
                return false;
            }
            for word in &self.blocks[frame as usize].words {
                broken |= *word != 0;
            }
        }
        broken
    }

    fn is_head(&self, head: &Head, place: u64) -> bool {
        let sane = head.blocks >= MIN_BLOCKS
            && head.blocks <= self.shape.blocks
            && head.commit % HEADS == place
            && head.commit < 1 << 60
            && head.free <= head.blocks
            && head.map.free as u64 == head.free.min(u32::MAX as u64)
            && head.next_id >= Id::FIRST
            && head.next_id < Id::BINS
            && head.next_serial < 1 << 62
            && head.unique_limit < 1 << 62
            && head.changes < 1 << 62
            && head.newest <= head.commit
            && head.left_after <= head.commit
            && head.left_until <= head.commit
            && head.entries < 1 << 62;
        if !sane {
            return false;
        }
        let shape = Shape::new(head.blocks);
        for tree in 0..TREES {
            let Pointer { addr, level, .. } = head.roots[tree];
            let inside = shape.holds(addr[0], 1) && shape.holds(addr[1], 1);
            let none = tree == crate::head::LEFT && addr[0] == 0 && addr[1] == 0;
            if level as usize >= LEVELS || !(inside || none) {
                return false;
            }
        }
        true
    }

    // ---- Turns ----

    /// Does a bounded amount of work and never waits. Afterwards, hash every job that is
    /// listed, and carry out the requests.
    pub fn turn(&mut self) {
        self.step = self.step.wrapping_add(1);
        self.take_sums();
        match self.state {
            State::Opening => self.choose_head(),
            State::Formatting => {
                if self.unwritten == 0 && self.want_flush == 0 {
                    self.finish_format();
                }
            }
            State::Ready => {
                if self.changing != 0 {
                    // A change that began has not ended. That must never be saved.
                    self.doubt();
                } else {
                    self.work();
                }
            }
            _ => {}
        }
        self.end_check();
        self.list_jobs();
        self.fill_outbox();
    }

    /// The old heads are gone, so make the new ones.
    fn finish_format(&mut self) {
        if self.stage == Stage::Idle {
            self.stage = Stage::Flush;
            self.want_flush = 1;
            return;
        }
        self.stage = Stage::Idle;
        self.epoch = 1;
        let result = self.make_trees();
        match result {
            Ok(()) => {
                self.state = State::Ready;
                self.want_save = 1;
            }
            Err(Error::Later) => {}
            Err(_) => self.doubt(),
        }
    }

    /// Lists the next frames that have to be hashed.
    fn list_jobs(&mut self) {
        let mut count = 0;
        while count < JOBS {
            let frame = self.pop(list::HASH);
            if frame == NONE {
                break;
            }
            self.jobs[count] = frame;
            count += 1;
        }
        self.job_count = count as u32;
    }

    /// Uses the hashes that were made since the last turn.
    fn take_sums(&mut self) {
        for job in 0..self.job_count as usize {
            let (frame, sum) = (self.jobs[job], self.sums[job]);
            match self.frames[frame as usize].phase {
                Phase::Checking => self.checked(frame, &sum),
                Phase::Sealing => self.sealed(frame, &sum),
                _ => {}
            }
        }
        self.job_count = 0;
    }

    /// How many blocks there are to hash now.
    pub fn jobs(&self) -> usize {
        self.job_count as usize
    }

    /// Hashes one block. On the processor, do this for every job. On the GPU, use
    /// [`Disk::FRAMES_AT`] instead.
    pub fn do_job(&mut self, job: usize) {
        self.sums[job] = hash::sum(&self.blocks[self.jobs[job] as usize]);
    }

    /// Where the threads of the GPU find their work, in bytes from the start. Each thread
    /// then only touches what is its own:
    ///
    /// - thread `t` takes frame number `t / 4` of the `u32`s at `FRAMES_AT`, hashes part
    ///   `t % 4` of the block with that number at `BLOCKS_AT` with [`hash_part`], and writes
    ///   the [`Part`] number `t` at `PARTS_AT`;
    /// - when all four are there, one thread calls [`hash_join`] and writes the [`Sum`]
    ///   number `t / 4` at `SUMS_AT`.
    pub const FRAMES_AT: usize = core::mem::offset_of!(Self, jobs);
    pub const PARTS_AT: usize = core::mem::offset_of!(Self, parts);
    pub const SUMS_AT: usize = core::mem::offset_of!(Self, sums);
    /// The contents of all frames. For copying many of them at once.
    pub const BLOCKS_AT: usize = core::mem::offset_of!(Self, blocks);

    pub(crate) fn makes_sense(&self, frame: u32) -> bool {
        let this = &self.frames[frame as usize];
        match this.kind {
            Kind::Node => self.blocks[frame as usize].is_node(this.level, &self.shape),
            Kind::Map => self.is_map(frame),
            _ => true,
        }
    }

    // ---- Trouble ----

    /// The drive cannot save any more.
    pub(crate) fn stop(&mut self) {
        self.trouble = Error::Stopped as u32;
        self.state = State::Stopped;
    }

    /// Something does not add up, on the drive or in this program. Nothing is written any
    /// more, so that it cannot get worse.
    pub(crate) fn doubt(&mut self) {
        self.trouble = Error::Damaged as u32;
        self.state = State::Stopped;
    }

    // ---- Calls that change something ----

    /// Every call that changes something begins with this. It fails as `Later` while
    /// saving, or when there is not enough memory at hand.
    pub(crate) fn begin(&mut self, nodes: u32) -> Result<(), Error> {
        self.step = self.step.wrapping_add(1);
        self.check_usable()?;
        if self.read_only != 0 {
            return Err(Error::ReadOnly);
        }
        let turning_back = self.asked.what == crate::snapshots::Ask::GoBack;
        if self.opened == 0 || self.is_saving() || turning_back {
            return Err(Error::Later);
        }
        self.have_room(nodes)
    }

    /// The same for what the file system does by itself, also while saving.
    pub(crate) fn have_room(&mut self, nodes: u32) -> Result<(), Error> {
        let full = self.changed + self.listed(list::PAGES) > F as u32 / 2;
        if (full || self.is_crowded()) && !self.is_saving() {
            self.want_save = 1;
            return Err(Error::Later);
        }
        self.fill_stock(nodes)
    }

    /// True if so much was released that it has to be dealt with first.
    pub(crate) fn is_crowded(&self) -> bool {
        self.release_count as usize + 256 > RELEASES
    }

    pub(crate) fn check_usable(&self) -> Result<(), Error> {
        match self.state {
            State::Ready if self.changing == 0 => Ok(()),
            State::Ready | State::Stopped => Err(Error::Stopped),
            State::Opening | State::Formatting => Err(Error::Later),
            State::Empty | State::Closed | State::Unusable => Err(Error::NoFileSystem),
        }
    }

    /// Between these two, nothing may fail. See [`Disk::turn`].
    pub(crate) fn enter(&mut self) {
        self.changing = 1;
    }

    pub(crate) fn leave(&mut self) {
        self.changing = 0;
    }

    pub fn usage(&self) -> Usage {
        Usage {
            entries: self.head.entries,
            blocks: self.head.blocks,
            free: self.head.free.saturating_sub(self.kept_back()),
        }
    }

    /// Goes up whenever anything changes, so that windows that show a folder know when to
    /// look again.
    pub fn changes(&self) -> u64 {
        self.head.changes
    }

    /// Everything up to this number of [`Disk::changes`] is safe from a power cut. 0 until
    /// the first save after opening.
    pub fn safe_changes(&self) -> u64 {
        self.safe_changes
    }

    /// The number of the last save that is safe, or 0 as above.
    pub fn safe_save(&self) -> u64 {
        self.safe
    }
}
