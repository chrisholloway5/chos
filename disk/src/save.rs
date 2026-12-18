//! Saving: making everything that has changed safe, all at once.
//!
//! 1. Contents of files go to new places, and the tree of files learns where.
//! 2. Blocks that are not needed any more are marked as free.
//! 3. Nodes are hashed from the leaves up, because each holds the checksums of those
//!    below it. Then the space map.
//! 4. When the drive has written all that, it is asked to flush. Until here, a power cut
//!    only loses the new things.
//! 5. The head is written and flushed. From now on, the new things are there.
//!
//! Nothing can be changed while this goes on, but everything can be read.

use crate::block::BLOCK_BYTES;
use crate::cache::{Kind, NONE, Phase, list};
use crate::disk::{Disk, RUNS, State};
use crate::error::Error;
use crate::files::{Body, RECORD_WORDS, body_key};
use crate::hash::Sum;
use crate::head::{BOOKS, FILES, FORMAT, Fields, LEFT, MAGIC, SUM_AT};
use crate::node::{INLINE, Pointer, RUN};

/// How many numbers for encryption one save may use: enough for 16 TB.
const UNIQUES: u64 = 1 << 32;
/// Changes to one node of the tree need at most this many new nodes.
const NODES: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Stage {
    Idle = 0,
    Contents,
    Settle,
    SealFiles,
    Snapshot,
    SettleBooks,
    SealBooks,
    SealLeft,
    SealMap,
    Drain,
    Flush,
    Head,
    FlushHead,
}

/// Some blocks of a file on their way to the drive.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Run {
    /// 0 if this place is free.
    pub file: u64,
    /// The number of the first one in the file.
    pub first: u64,
    pub addr: u64,
    pub unique: u64,
    pub count: u32,
    /// Blocks that still have to be hashed.
    pub left: u32,
    /// Where they are in memory.
    pub frames: [u32; RUN],
}

impl Run {
    pub const NONE: Run =
        Run { file: 0, first: 0, addr: 0, unique: 0, count: 0, left: 0, frames: [NONE; RUN] };
}

impl<const F: usize> Disk<F> {
    pub(crate) fn is_saving(&self) -> bool {
        self.stage != Stage::Idle
    }

    /// Makes everything so far safe from a power cut. `Ok` once it is.
    pub fn save(&mut self) -> Result<(), Error> {
        self.check_usable()?;
        let nothing_new = self.safe != 0 && self.safe_changes == self.head.changes;
        if self.read_only != 0 || nothing_new {
            return Ok(());
        }
        self.want_save = 1;
        Err(Error::Later)
    }

    /// Saves, and then closes the file system. `Ok` when the power can go off.
    pub fn close(&mut self) -> Result<(), Error> {
        if self.state == State::Closed {
            return Ok(());
        }
        if self.read_only != 0 {
            self.state = State::Closed;
            return Ok(());
        }
        self.check_usable()?;
        self.closing = 1;
        self.want_save = 1;
        Err(Error::Later)
    }

    /// One step of the work that goes on by itself.
    pub(crate) fn work(&mut self) {
        let result = if self.stage == Stage::Idle { self.rest() } else { self.go_on() };
        match result {
            Ok(()) | Err(Error::Later) => {}
            // Saving has room kept back for it, so this should not happen.
            Err(Error::DiskFull) if self.stage != Stage::Idle => self.stop(),
            Err(Error::DiskFull | Error::Damaged) if self.stage == Stage::Idle => {}
            Err(_) => self.doubt(),
        }
    }

    fn rest(&mut self) -> Result<(), Error> {
        if self.read_only != 0 {
            (self.want_save, self.opened) = (0, 0);
            return self.check_step();
        }
        if self.want_save != 0 {
            (self.want_save, self.stage) = (0, Stage::Contents);
            // Blocks can be given back already, so that fewer are kept ready for nothing.
            return self.go_on();
        }
        if self.opened == 0 {
            self.want_save = 1;
            return Ok(());
        }
        self.step = self.step.wrapping_add(1);
        match self.write_early() {
            Ok(()) => {}
            // There is no way to keep what a program has written. Saving would find that out
            // too, but somebody may be waiting for it now.
            Err(Error::Damaged) => return Err(Error::Stopped),
            error => return error,
        }
        match self.clean() {
            Ok(()) | Err(Error::Later) => self.check_step(),
            error => error,
        }
    }

    /// Writes contents before anybody asks to save, if there are many or if they are needed
    /// on the drive.
    fn write_early(&mut self) -> Result<(), Error> {
        if self.drain > 0 || self.listed(list::PAGES) > F as u32 / 8 {
            self.drain = self.drain.saturating_sub(1);
            self.write_contents()?;
        }
        self.finish_runs()
    }

    fn go_on(&mut self) -> Result<(), Error> {
        self.step = self.step.wrapping_add(1);
        // Several stages in one turn, as long as nothing has to be waited for.
        loop {
            let next = match self.stage {
                Stage::Idle => return Ok(()),
                Stage::Contents => {
                    self.finish_runs()?;
                    self.write_contents()?;
                    if self.listed(list::PAGES) > 0 || self.active_runs() > 0 {
                        return Ok(());
                    }
                    Stage::Settle
                }
                Stage::Settle | Stage::SettleBooks => {
                    self.settle(256)?;
                    if self.release_count > 0 {
                        return Ok(());
                    }
                    if self.stage == Stage::Settle { Stage::SealFiles } else { Stage::SealBooks }
                }
                Stage::SealFiles => {
                    self.seal_tree(FILES)?;
                    Stage::Snapshot
                }
                Stage::Snapshot => {
                    self.write_snapshot()?;
                    Stage::SettleBooks
                }
                Stage::SealBooks => {
                    self.seal_tree(BOOKS)?;
                    Stage::SealLeft
                }
                Stage::SealLeft => {
                    if self.head.roots[LEFT].addr[0] != 0 {
                        self.seal_tree(LEFT)?;
                    }
                    self.return_stock()?;
                    Stage::SealMap
                }
                Stage::SealMap => {
                    self.seal_map()?;
                    Stage::Drain
                }
                Stage::Drain => {
                    if self.unwritten > 0 {
                        return Ok(());
                    }
                    self.want_flush = 1;
                    Stage::Flush
                }
                Stage::Flush => {
                    if self.want_flush != 0 {
                        return Ok(());
                    }
                    self.write_head()?;
                    Stage::Head
                }
                Stage::Head => {
                    if self.sealing > 0 || self.unwritten > 0 {
                        return Ok(());
                    }
                    self.want_flush = 1;
                    Stage::FlushHead
                }
                Stage::FlushHead => {
                    if self.want_flush != 0 {
                        return Ok(());
                    }
                    self.saved();
                    return Ok(());
                }
            };
            self.stage = next;
            self.level = 0;
        }
    }

    /// The save is complete, and a power cut cannot undo it.
    fn saved(&mut self) {
        self.safe = self.epoch;
        self.safe_changes = self.saving_changes;
        self.epoch += 1;
        self.release_held();
        self.stage = Stage::Idle;
        self.opened = 1;
        if self.closing != 0 {
            self.closing = 0;
            self.state = State::Closed;
        } else {
            self.saved_snapshot();
        }
    }

    // ---- Hashing nodes and the map ----

    /// Hashes and writes the changed nodes of a tree, one level after the other.
    fn seal_tree(&mut self, tree: usize) -> Result<(), Error> {
        loop {
            if self.sealing > 0 {
                return Err(Error::Later);
            }
            let root = self.head.roots[tree];
            if self.level > root.level {
                let frame = self.lookup(Kind::Node, root.addr[0], 0);
                if frame != NONE && root.birth == self.epoch {
                    self.head.roots[tree].check = self.frames[frame as usize].check;
                }
                return Ok(());
            }
            let list = list::NODES + 8 * tree as u32 + self.level;
            loop {
                let frame = self.lists[list as usize].first;
                if frame == NONE {
                    break;
                }
                if self.level > 0 {
                    self.take_checks(frame)?;
                }
                self.seal(frame);
            }
            self.level += 1;
        }
    }

    /// Puts the checksums of new nodes into the node above them.
    fn take_checks(&mut self, frame: u32) -> Result<(), Error> {
        for slot in 0..self.blocks[frame as usize].count() {
            let block = &self.blocks[frame as usize];
            let at = block.item(slot).value;
            if block.long(at + 4) != self.epoch {
                continue;
            }
            let mut pointer = Pointer::load(block, at);
            let below = self.lookup(Kind::Node, pointer.addr[0], 0);
            if below == NONE {
                return Err(Error::Stopped);
            }
            pointer.check = self.frames[below as usize].check;
            pointer.store(&mut self.blocks[frame as usize], at);
        }
        Ok(())
    }

    /// From now on the frame must not change. It is hashed and then written.
    fn seal(&mut self, frame: u32) {
        self.unlist(frame);
        self.frames[frame as usize].phase = Phase::Sealing;
        self.sealing += 1;
        self.push(list::HASH, frame);
    }

    /// A frame was hashed, and can be written.
    pub(crate) fn sealed(&mut self, frame: u32, sum: &Sum) {
        let this = &mut self.frames[frame as usize];
        this.check = *sum;
        match this.kind {
            Kind::Node => {
                self.sealing -= 1;
                self.changed -= 1;
            }
            Kind::Map => {
                self.sealing -= 1;
                self.changed -= 1;
                self.tell_above(frame);
            }
            Kind::Head => {
                self.sealing -= 1;
                for (i, word) in sum.iter().enumerate() {
                    self.blocks[frame as usize].words[SUM_AT + i] = *word;
                }
            }
            _ => self.runs[this.tree as usize].left -= 1,
        }
        self.write_out(frame);
    }

    fn seal_map(&mut self) -> Result<(), Error> {
        loop {
            if self.sealing > 0 {
                return Err(Error::Later);
            }
            if self.level > self.shape.top {
                return Ok(());
            }
            let list = list::MAP + self.level;
            loop {
                let frame = self.lists[list as usize].first;
                if frame == NONE {
                    break;
                }
                self.choose_place(frame)?;
                self.seal(frame);
            }
            self.level += 1;
        }
    }

    fn tell_above(&mut self, frame: u32) {
        let entry = self.map_entry_of(frame);
        let this = &self.frames[frame as usize];
        let (level, number) = (this.a, this.b);
        if level == self.shape.top as u64 {
            self.head.map = entry;
            return;
        }
        // It is in memory, because `choose_place` has changed it.
        let above = self.lookup(Kind::Map, level + 1, number / crate::head::FAN);
        if above == NONE {
            self.doubt();
            return;
        }
        let at = (number % crate::head::FAN) as usize;
        entry.store(&mut self.blocks[above as usize], at);
    }

    fn write_head(&mut self) -> Result<(), Error> {
        let place = self.epoch % crate::head::HEADS;
        let mut frame = self.lookup(Kind::Head, place, 0);
        if frame == NONE {
            frame = self.grab()?;
            self.set_key(frame, Kind::Head, place, 0);
        }
        self.head.commit = self.epoch;
        self.head.saved_at = self.now;
        self.head.unique_limit = self.next_unique + UNIQUES;
        self.head.open = 1 - self.closing;
        self.saving_changes = self.head.changes;
        let block = &mut self.blocks[frame as usize];
        block.clear();
        (block.words[0], block.words[1], block.words[2]) = (MAGIC[0], MAGIC[1], FORMAT);
        self.head.pass(&mut Fields::writing(block, 4));
        self.frames[frame as usize].addr = self.shape.head(self.epoch);
        self.seal(frame);
        Ok(())
    }

    // ---- Contents of files ----

    pub(crate) fn active_runs(&self) -> u32 {
        let mut count = 0;
        for run in &self.runs {
            count += (run.file != 0) as u32;
        }
        count
    }

    /// True if contents of this file are on their way to the drive.
    pub(crate) fn is_moving(&self, file: u64) -> bool {
        for run in &self.runs {
            if run.file == file {
                return true;
            }
        }
        false
    }

    /// Begins to write changed contents, as many as there is room for.
    fn write_contents(&mut self) -> Result<(), Error> {
        for index in 0..RUNS {
            if self.runs[index].file != 0 {
                continue;
            }
            if self.is_crowded() {
                return self.settle(256);
            }
            if self.listed(list::PAGES) == 0 {
                return Ok(());
            }
            self.step = self.step.wrapping_add(1);
            self.begin_run(index)?;
        }
        Ok(())
    }

    fn changed_page(&self, file: u64, number: u64) -> u32 {
        let frame = self.lookup(Kind::Page, file, number);
        if frame != NONE && self.frames[frame as usize].phase == Phase::Dirty {
            frame
        } else {
            NONE
        }
    }

    /// Takes the oldest changed block, and those beside it in the same file.
    fn begin_run(&mut self, index: usize) -> Result<(), Error> {
        let oldest = self.lists[list::PAGES as usize].first;
        let (file, mut first) = (self.frames[oldest as usize].a, self.frames[oldest as usize].b);
        let mut count = 1;
        while count < RUN as u64 && first > 0 && self.changed_page(file, first - 1) != NONE {
            first -= 1;
            count += 1;
        }
        while count < RUN as u64 && self.changed_page(file, first + count) != NONE {
            count += 1;
        }
        let size = match self.record_of(FILES, file)? {
            Some(record) if record.is_wanted() => record.size,
            // It was deleted before it was ever written.
            _ => 0,
        };
        let pages = size.div_ceil(BLOCK_BYTES as u64);
        if first >= pages {
            self.forget_pages(file, first, count);
            return Ok(());
        }
        count = count.min(pages - first);
        let end = (size - (pages - 1) * BLOCK_BYTES as u64) as usize;
        if first + count == pages && end <= INLINE {
            if count == 1 {
                return self.keep_inline(file, first, end);
            }
            count -= 1;
        }
        let mut addr = 0;
        let count = self.take_blocks(count as u32, &mut addr)?;
        let unique = self.uniques(count);
        let run = &mut self.runs[index];
        (run.file, run.first, run.addr, run.unique) = (file, first, addr, unique);
        (run.count, run.left) = (count, count);
        for i in 0..count as usize {
            let frame = self.lookup(Kind::Page, file, first + i as u64);
            self.runs[index].frames[i] = frame;
            let this = &mut self.frames[frame as usize];
            (this.phase, this.tree) = (Phase::Sealing, index as u32);
            this.addr = [addr + i as u64, 0];
            self.push(list::HASH, frame);
        }
        Ok(())
    }

    /// Drops changed blocks that nobody wants any more.
    pub(crate) fn forget_pages(&mut self, file: u64, first: u64, count: u64) {
        for number in first..first + count {
            let frame = self.changed_page(file, number);
            if frame != NONE {
                self.let_go(frame);
            }
        }
    }

    /// The last few bytes of a file are kept in the tree itself.
    fn keep_inline(&mut self, file: u64, number: u64, bytes: usize) -> Result<(), Error> {
        self.have_room(NODES)?;
        self.look_at_range(file, number, 1)?;
        self.enter();
        self.clear_range(file, number, 1)?;
        let words = bytes.div_ceil(4);
        let (leaf, at) = self.put(FILES, &body_key(file, number), 1 + words)?;
        let frame = self.lookup(Kind::Page, file, number);
        self.blocks[leaf as usize].words[at] = (bytes as u32) << 8;
        for i in 0..words {
            self.blocks[leaf as usize].words[at + 1 + i] = self.blocks[frame as usize].words[i];
        }
        self.let_go(frame);
        self.leave();
        Ok(())
    }

    /// Writes into the tree where contents went, once they are hashed.
    fn finish_runs(&mut self) -> Result<(), Error> {
        for index in 0..RUNS {
            if self.runs[index].file != 0 && self.runs[index].left == 0 {
                if self.is_crowded() {
                    return self.settle(256);
                }
                self.finish_run(index)?;
            }
        }
        Ok(())
    }

    fn finish_run(&mut self, index: usize) -> Result<(), Error> {
        let Run { file, first, addr, unique, count, .. } = self.runs[index];
        self.step = self.step.wrapping_add(1);
        self.have_room(NODES)?;
        self.look_at_range(file, first, count)?;
        self.enter();
        self.clear_range(file, first, count)?;
        let words = Body::WORDS + 4 * count as usize;
        let (leaf, at) = self.put(FILES, &body_key(file, first), words)?;
        let body = Body { count, addr, birth: self.epoch, unique, salt: self.salt, key: 0 };
        body.store(&mut self.blocks[leaf as usize], at);
        for i in 0..count as usize {
            let frame = self.runs[index].frames[i];
            let check = self.frames[frame as usize].check;
            let to = at + Body::WORDS + 4 * i;
            for (j, word) in check.iter().enumerate() {
                self.blocks[leaf as usize].words[to + j] = *word;
            }
            // From now on it is found by its place on the drive.
            self.set_key(frame, Kind::Data, addr + i as u64, 0);
            if self.frames[frame as usize].phase == Phase::Clean {
                self.at_rest(frame);
            }
        }
        self.runs[index].file = 0;
        self.leave();
        Ok(())
    }
}

const _: () = assert!(RECORD_WORDS < 64 && Body::WORDS + 4 * RUN == crate::node::VALUE_MAX);
