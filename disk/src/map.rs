//! The space map: which blocks are in use.
//!
//! One bit for each block, 1 if it is in use, in parts of 128 MB. Above the bits are up to
//! three levels that hold the checksum of each part and how much is free in it, and the
//! head holds the top. Each part has two places on the drive, and a save writes the one
//! that the last save does not use. So the map needs no space of its own, and a power cut
//! leaves the old one whole.
//!
//! A block that was freed is not used again before the next save: the old contents are
//! still needed if the power goes.

use crate::block::WORDS;
use crate::cache::{Kind, NONE, Phase, list};
use crate::disk::{Disk, Release};
use crate::error::Error;
use crate::head::{FAN, MapEntry, REGION};
use crate::snapshots::dead_key;
use crate::tree::BOOKS;

/// Blocks kept ready for each of the two copies of new nodes.
pub(crate) const STOCK: usize = 192;
/// A part with at least this many free blocks is worth going to.
const ROOMY: u32 = REGION as u32 / 8;
/// Where new contents of files come from. The other two are for the copies of nodes.
const CONTENTS: usize = 2;

/// Addresses that are marked as used, but that nothing uses yet.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Stock {
    pub count: u32,
    pub spare: u32,
    pub addr: [u64; STOCK],
}

/// Where new blocks are taken from.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Pocket {
    /// The part of the drive, or [`NOWHERE`].
    region: u64,
    /// The next one to look at, and how many were looked at in vain.
    look: u64,
    seen: u64,
    /// The next word of the bits.
    at: u32,
    /// 1 if any bit of `pocket_held` is set.
    held: u32,
}

const NOWHERE: u64 = u64::MAX;

impl Pocket {
    pub const NONE: Pocket = Pocket { region: NOWHERE, look: NOWHERE, seen: 0, at: 0, held: 0 };
}

impl<const F: usize> Disk<F> {
    // ---- The map in memory ----

    /// The frame with one block of the map.
    pub(crate) fn map_frame(&mut self, level: u32, number: u64) -> Result<u32, Error> {
        let frame = self.lookup(Kind::Map, level as u64, number);
        if frame != NONE {
            self.ready(frame)?;
            return Ok(frame);
        }
        // Down from the top, because each level has the checksums of the next.
        let top = self.shape.top;
        let mut entry = self.head.map;
        let mut at = top;
        loop {
            let its = number >> (7 * (at - level));
            let mut frame = self.lookup(Kind::Map, at as u64, its);
            if frame == NONE {
                let addr = self.shape.map(at, its, entry.place);
                if entry.birth != 0 {
                    frame = self.read_in(Kind::Map, (at as u64, its), addr, entry.check, at)?;
                } else {
                    frame = self.grab()?;
                    self.fill_new(frame, at, its);
                    self.set_key(frame, Kind::Map, at as u64, its);
                    self.frames[frame as usize].phase = Phase::Clean;
                    self.at_rest(frame);
                }
                let this = &mut self.frames[frame as usize];
                (this.free, this.birth) = (entry.free, entry.birth);
            }
            self.ready(frame)?;
            if at == level {
                return Ok(frame);
            }
            at -= 1;
            let next = number >> (7 * (at - level));
            entry = MapEntry::load(&self.blocks[frame as usize], (next % FAN) as usize);
        }
    }

    /// What a block of the map holds when nothing was ever written to it.
    fn fill_new(&mut self, frame: u32, level: u32, number: u64) {
        let shape = self.shape;
        let block = &mut self.blocks[frame as usize];
        block.clear();
        if level > 0 {
            for i in 0..FAN {
                let child = number * FAN + i;
                let free = shape.free_when_new(level - 1, child).min(u32::MAX as u64) as u32;
                let entry = MapEntry { check: [0; 4], birth: 0, free, place: 0 };
                entry.store(block, i as usize);
            }
            return;
        }
        for word in 0..WORDS {
            block.words[word] = shape.fixed_bits(number, word);
        }
    }

    /// True if a block of the map agrees with what the level above says about it, and gives
    /// nothing away that is not for files. All else relies on that.
    pub(crate) fn is_map(&self, frame: u32) -> bool {
        let this = &self.frames[frame as usize];
        let (level, number) = (this.a as u32, this.b);
        let block = &self.blocks[frame as usize];
        let mut free = 0u64;
        if level > 0 {
            for i in 0..FAN {
                let entry = MapEntry::load(block, i as usize);
                if entry.free as u64 > self.shape.free_when_new(level - 1, number * FAN + i) {
                    return false;
                }
                free += entry.free as u64;
            }
            return free.min(u32::MAX as u64) as u32 == this.free;
        }
        for word in 0..WORDS {
            let fixed = self.shape.fixed_bits(number, word);
            if block.words[word] & fixed != fixed {
                return false;
            }
            free += block.words[word].count_zeros() as u64;
        }
        free == this.free as u64
    }

    /// Marks a block of the map as changed.
    fn change_map(&mut self, frame: u32) {
        let this = &mut self.frames[frame as usize];
        if this.phase == Phase::Clean {
            this.phase = Phase::Dirty;
            let list = list::MAP + this.a as u32;
            self.changed += 1;
            self.push(list, frame);
        }
    }

    // ---- Taking blocks ----

    /// Makes sure that each copy of `nodes` new nodes has a place.
    pub(crate) fn fill_stock(&mut self, nodes: u32) -> Result<(), Error> {
        for copy in 0..2 {
            while self.stock[copy].count < nodes {
                let addr = self.take_one(copy)?;
                let stock = &mut self.stock[copy];
                stock.addr[stock.count as usize] = addr;
                stock.count += 1;
            }
        }
        Ok(())
    }

    /// Takes one free block from a pocket and marks it as used.
    fn take_one(&mut self, pocket: usize) -> Result<u64, Error> {
        let mut addr = 0;
        self.take_run(pocket, 1, &mut addr)?;
        Ok(addr)
    }

    /// Takes free blocks for contents, if possible `want` in a row. Says how many.
    pub(crate) fn take_blocks(&mut self, want: u32, addr: &mut u64) -> Result<u32, Error> {
        self.take_run(CONTENTS, want, addr)
    }

    fn take_run(&mut self, pocket: usize, want: u32, addr: &mut u64) -> Result<u32, Error> {
        loop {
            let region = self.pockets[pocket].region;
            if region == NOWHERE {
                self.next_region(pocket)?;
                continue;
            }
            let frame = self.map_frame(0, region)?;
            let first = self.find_free(pocket, frame);
            if first == NONE {
                self.pockets[pocket].region = NOWHERE;
                continue;
            }
            let mut count = 0;
            while count < want && first + count < REGION as u32 {
                let bit = first + count;
                if !self.is_free(pocket, frame, bit) {
                    break;
                }
                if self.forget_address(region * REGION + bit as u64) != 0 {
                    break;
                }
                count += 1;
            }
            if count == 0 {
                // The drive is still busy with an old request for this block.
                return Err(Error::Later);
            }
            self.change_map(frame);
            for bit in first..first + count {
                self.blocks[frame as usize].words[bit as usize / 32] |= 1 << (bit % 32);
            }
            self.frames[frame as usize].free -= count;
            self.head.free -= count as u64;
            self.pockets[pocket].seen = 0;
            *addr = region * REGION + first as u64;
            return Ok(count);
        }
    }

    fn is_free(&self, pocket: usize, frame: u32, bit: u32) -> bool {
        let word = bit as usize / 32;
        let used = self.blocks[frame as usize].words[word] | self.pocket_held[pocket].words[word];
        used >> (bit % 32) & 1 == 0
    }

    /// The next free bit of the open part, or [`NONE`].
    fn find_free(&mut self, pocket: usize, frame: u32) -> u32 {
        let mut word = self.pockets[pocket].at as usize;
        while word < WORDS {
            let used =
                self.blocks[frame as usize].words[word] | self.pocket_held[pocket].words[word];
            if used != u32::MAX {
                self.pockets[pocket].at = word as u32;
                return 32 * word as u32 + used.trailing_ones();
            }
            word += 1;
        }
        NONE
    }

    /// Looks for a part of the drive with free blocks, and opens it. First for one with
    /// much room, then for any.
    fn next_region(&mut self, pocket: usize) -> Result<(), Error> {
        const AT_ONCE: u32 = 256;
        let regions = self.shape.parts[0];
        if self.pockets[pocket].look >= regions {
            self.pockets[pocket].look = self.head.hints[pocket] % regions;
        }
        for _ in 0..AT_ONCE {
            let Pocket { look, seen, .. } = self.pockets[pocket];
            if seen >= 2 * regions {
                self.pockets[pocket].seen = 0;
                return Err(self.no_room());
            }
            let cached = self.lookup(Kind::Map, 0, look);
            let free = if cached != NONE || self.shape.top == 0 {
                let frame = self.map_frame(0, look)?;
                self.frames[frame as usize].free
            } else {
                if look % FAN == 0 && self.shape.top >= 2 {
                    // Passes over 16 GB at once if there is nothing.
                    let above = self.map_frame(2, look / FAN / FAN)?;
                    let number = (look / FAN % FAN) as usize;
                    if MapEntry::load(&self.blocks[above as usize], number).free == 0 {
                        let next = look + FAN;
                        self.pockets[pocket].look = if next < regions { next } else { 0 };
                        self.pockets[pocket].seen += FAN.min(regions - look);
                        continue;
                    }
                }
                let above = self.map_frame(1, look / FAN)?;
                MapEntry::load(&self.blocks[above as usize], (look % FAN) as usize).free
            };
            // The copies of a node should not be close to each other.
            let others = self.pockets[0].region == look || self.pockets[1].region == look;
            let good = if seen >= regions {
                free > 0
            } else if regions == 1 {
                free as u64 >= self.shape.blocks / 8
            } else {
                free >= ROOMY && !others
            };
            if good {
                // On a small drive, each pocket begins somewhere else in the same part.
                let start = if seen < regions && regions == 1 { [0, 2, 1][pocket] } else { 0 };
                self.open_region(pocket, look, start * self.shape.blocks as u32 / 128)?;
            }
            self.pockets[pocket].look = (look + 1) % regions;
            self.pockets[pocket].seen += 1;
            if good {
                self.head.hints[pocket] = look;
                return Ok(());
            }
        }
        Err(Error::Later)
    }

    /// Nothing is free. Saving may help, because then what was freed can be used again.
    fn no_room(&mut self) -> Error {
        if self.held > 0 || self.release_count > 0 {
            self.want_save = 1;
            if !self.is_saving() {
                return Error::Later;
            }
        }
        Error::DiskFull
    }

    /// Begins to take blocks from a part of the drive. Finds out which of its blocks were
    /// freed since the last save.
    fn open_region(&mut self, pocket: usize, region: u64, at: u32) -> Result<(), Error> {
        let frame = self.map_frame(0, region)?;
        let mut held = 0;
        if self.frames[frame as usize].phase != Phase::Clean {
            let old = self.old_bits(region)?;
            for word in 0..WORDS {
                let freed = self.blocks[old as usize].words[word]
                    & !self.blocks[frame as usize].words[word];
                self.pocket_held[pocket].words[word] = freed;
                held |= freed;
            }
        } else if self.pockets[pocket].held != 0 {
            self.pocket_held[pocket].clear();
        }
        let this = &mut self.pockets[pocket];
        (this.region, this.at, this.held) = (region, at, (held != 0) as u32);
        Ok(())
    }

    /// The bits of a part as they were at the last save.
    fn old_bits(&mut self, region: u64) -> Result<u32, Error> {
        let found = self.lookup(Kind::OldMap, self.epoch, region);
        if found != NONE {
            self.ready(found)?;
            return Ok(found);
        }
        let entry = if self.shape.top == 0 {
            self.head.map
        } else {
            let above = self.map_frame(1, region / FAN)?;
            MapEntry::load(&self.blocks[above as usize], (region % FAN) as usize)
        };
        if entry.birth != 0 {
            let addr = self.shape.map(0, region, entry.place);
            self.read_in(Kind::OldMap, (self.epoch, region), addr, entry.check, 0)?;
            return Err(Error::Later);
        }
        let frame = self.grab()?;
        self.fill_new(frame, 0, region);
        self.set_key(frame, Kind::OldMap, self.epoch, region);
        self.frames[frame as usize].phase = Phase::Clean;
        self.at_rest(frame);
        Ok(frame)
    }

    // ---- Giving blocks back ----

    /// Remembers that a block is not needed any more. [`Disk::settle`] does the rest.
    pub(crate) fn release(&mut self, release: Release) {
        let count = self.release_count as usize;
        if count < self.releases.len() {
            self.releases[count] = release;
            self.release_count += 1;
        } else {
            self.doubt();
        }
    }

    /// Frees what was released, or writes down which snapshot still needs it.
    pub(crate) fn settle(&mut self, most: u32) -> Result<(), Error> {
        for _ in 0..most {
            if self.release_count == 0 {
                return Ok(());
            }
            self.step = self.step.wrapping_add(1);
            let last = self.release_count as usize - 1;
            let mut release = self.releases[last];
            if release.own == 0 && release.birth <= self.head.newest {
                self.have_room(24)?;
                let key = dead_key(self.head.newest, self.head.next_serial);
                self.look(BOOKS, &key)?;
                self.enter();
                // First, because adding to the books may release something too.
                self.release_count -= 1;
                self.head.next_serial += 1;
                let (frame, at) = self.put(BOOKS, &key, 8)?;
                let block = &mut self.blocks[frame as usize];
                block.set_long(at, release.a);
                block.set_long(at + 2, release.b);
                block.set_long(at + 4, release.birth);
                block.words[at + 6] = release.count;
                self.leave();
                continue;
            }
            if release.b != 0 {
                self.clear_bits(release.b, release.count)?;
                release.b = 0;
                self.releases[last] = release;
                self.clear_bits(release.a, release.count)?;
                self.release_count -= 1;
            } else {
                self.release_shared(last)?;
            }
        }
        Ok(())
    }

    /// Marks blocks as free. They all lie in one part of the drive or in two.
    pub(crate) fn clear_bits(&mut self, first: u64, count: u32) -> Result<(), Error> {
        let end = first + count as u64;
        if first < self.shape.fixed || end > self.shape.blocks - self.shape.fixed {
            self.doubt();
            return Err(Error::Damaged);
        }
        // Look at everything first, so that nothing can fail half way.
        let mut at = first;
        while at < end {
            self.map_frame(0, at / REGION)?;
            at = (at / REGION + 1) * REGION;
        }
        for block in first..end {
            let region = block / REGION;
            let frame = self.map_frame(0, region)?;
            self.change_map(frame);
            let (word, bit) = ((block % REGION / 32) as usize, 1 << (block % 32));
            if self.blocks[frame as usize].words[word] & bit == 0 {
                // Freed twice.
                self.doubt();
                return Err(Error::Damaged);
            }
            self.blocks[frame as usize].words[word] &= !bit;
            self.frames[frame as usize].free += 1;
            for pocket in 0..3 {
                if self.pockets[pocket].region == region {
                    self.pocket_held[pocket].words[word] |= bit;
                    self.pockets[pocket].held = 1;
                }
            }
        }
        self.head.free += count as u64;
        self.held += count as u64;
        Ok(())
    }

    /// Before saving: what is left of the stock was never used.
    pub(crate) fn return_stock(&mut self) -> Result<(), Error> {
        for copy in 0..2 {
            while self.stock[copy].count > 0 {
                let last = self.stock[copy].count as usize - 1;
                self.clear_bits(self.stock[copy].addr[last], 1)?;
                self.stock[copy].count -= 1;
            }
        }
        Ok(())
    }

    // ---- Saving ----

    /// Tells the level above about a part that has been hashed.
    pub(crate) fn map_entry_of(&mut self, frame: u32) -> MapEntry {
        let this = &self.frames[frame as usize];
        let free = if this.a == 0 {
            this.free
        } else {
            let mut sum = 0u64;
            for i in 0..FAN as usize {
                sum += self.blocks[frame as usize].words[i * MapEntry::WORDS + 6] as u64;
            }
            sum.min(u32::MAX as u64) as u32
        };
        MapEntry { check: this.check, birth: self.epoch, free, place: this.spare_place() }
    }

    /// Chooses the place that the last save does not use.
    pub(crate) fn choose_place(&mut self, frame: u32) -> Result<(), Error> {
        let (level, number) = {
            let this = &self.frames[frame as usize];
            (this.a as u32, this.b)
        };
        let old = if level == self.shape.top {
            self.head.map
        } else {
            let above = self.map_frame(level + 1, number / FAN)?;
            self.change_map(above);
            MapEntry::load(&self.blocks[above as usize], (number % FAN) as usize)
        };
        let place = if old.birth == 0 { 0 } else { 1 - old.place };
        let this = &mut self.frames[frame as usize];
        this.addr = self.shape.map(level, number, place);
        this.tree = place;
        Ok(())
    }

    /// After a save: what was freed before it can be used now.
    pub(crate) fn release_held(&mut self) {
        for pocket in 0..3 {
            if self.pockets[pocket].held != 0 {
                self.pocket_held[pocket].clear();
                self.pockets[pocket].held = 0;
            }
        }
        self.held = 0;
    }
}

impl crate::cache::Frame {
    /// For a block of the map, `tree` says which of its two places it goes to.
    fn spare_place(&self) -> u32 {
        self.tree
    }
}
