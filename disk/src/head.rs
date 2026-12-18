//! The start of everything: the block that says where the rest is.
//!
//! | Blocks | What |
//! |---|---|
//! | 0 to 3 | The head. Save number `n` writes it to place `n % 4`, so the one before stays |
//! | 4 to 15 | Kept free for the keys of an encrypted drive |
//! | 16 and on | The space map: see `map` |
//! | in between | Nodes and contents of files |
//! | the last ones | The second copies of the space map and of the first 16 blocks, backwards |

use crate::block::{BLOCK_BYTES, Block};
use crate::hash::Sum;
use crate::node::Pointer;

pub const MAGIC: [u32; 2] = [0x736f_6863, 0x6b73_6964]; // "chosdisk"
/// Raised when an older version could no longer read the drive.
pub const FORMAT: u32 = 1;
/// Places for the head.
pub const HEADS: u64 = 4;
/// Blocks before the space map, at both ends.
pub const FRONT: u64 = 16;
/// Blocks in one part of the space map: 128 MB.
pub const REGION: u64 = 8 * BLOCK_BYTES as u64;
/// How many parts one block of the next level of the map covers.
pub const FAN: u64 = 128;
pub const MAP_LEVELS: usize = 4;

pub const MIN_BLOCKS: u64 = 2048;
/// 256 TB. Three levels above the bits reach this far.
pub const MAX_BLOCKS: u64 = REGION * FAN * FAN * FAN;

/// Where the checksum of the head itself is, at its end.
pub const SUM_AT: usize = crate::block::WORDS - 4;

/// Goes through the fields of something in a fixed order, and reads or writes them.
pub struct Fields<'a> {
    from: Option<&'a Block>,
    to: Option<&'a mut Block>,
    at: usize,
}

impl<'a> Fields<'a> {
    pub fn reading(block: &'a Block, at: usize) -> Self {
        Fields { from: Some(block), to: None, at }
    }

    pub fn writing(block: &'a mut Block, at: usize) -> Self {
        Fields { from: None, to: Some(block), at }
    }

    pub fn word(&mut self, value: &mut u32) {
        if let Some(block) = self.from {
            *value = block.words[self.at];
        } else if let Some(block) = &mut self.to {
            block.words[self.at] = *value;
        }
        self.at += 1;
    }

    pub fn long(&mut self, value: &mut u64) {
        let (mut low, mut high) = (*value as u32, (*value >> 32) as u32);
        self.word(&mut low);
        self.word(&mut high);
        *value = low as u64 | (high as u64) << 32;
    }

    pub fn four(&mut self, value: &mut [u32; 4]) {
        for word in value {
            self.word(word);
        }
    }
}

/// What the level above says about one block of the space map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct MapEntry {
    pub check: Sum,
    /// The save that wrote it. 0 means that it was never written: all is free.
    pub birth: u64,
    /// Free blocks below it, or the largest number that fits.
    pub free: u32,
    /// Each part has two places, and the one that is not in use is written next.
    pub place: u32,
}

impl MapEntry {
    pub const WORDS: usize = 8;

    pub fn pass(&mut self, io: &mut Fields) {
        io.four(&mut self.check);
        io.long(&mut self.birth);
        io.word(&mut self.free);
        io.word(&mut self.place);
        self.place &= 1;
    }

    pub fn load(block: &Block, number: usize) -> Self {
        let mut entry = MapEntry { check: [0; 4], birth: 0, free: 0, place: 0 };
        entry.pass(&mut Fields::reading(block, number * Self::WORDS));
        entry
    }

    pub fn store(mut self, block: &mut Block, number: usize) {
        self.pass(&mut Fields::writing(block, number * Self::WORDS));
    }
}

/// The trees.
pub const FILES: usize = 0;
/// Snapshots, shared blocks, and who still needs what. Not part of any snapshot.
pub const BOOKS: usize = 1;
/// After going back to a snapshot: the tree that was left, while it is being cleared away.
pub const LEFT: usize = 2;
pub const TREES: usize = 3;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Head {
    /// A random number for this file system.
    pub name: [u32; 4],
    pub blocks: u64,
    /// Counts the saves.
    pub commit: u64,
    /// Seconds since 1970, UTC.
    pub saved_at: u64,
    pub roots: [Pointer; TREES],
    pub map: MapEntry,
    pub free: u64,
    /// The next id for a file. Ids are never used twice.
    pub next_id: u64,
    /// Puts things with the same name in order: in the bin, and among dead blocks.
    pub next_serial: u64,
    /// For encryption. Numbers below `unique_limit` may have been used, even if the save
    /// that used them never finished. So each start goes on from there.
    pub unique_limit: u64,
    pub changes: u64,
    /// How many files and folders there are.
    pub entries: u64,
    /// The newest snapshot: the number of its save, or 0.
    pub newest: u64,
    /// Snapshots after the first and up to the second were left behind by going back.
    pub left_after: u64,
    pub left_until: u64,
    /// What was born up to this save belongs to a snapshot, and not to the `LEFT` tree.
    pub left_birth: u64,
    /// Where to look for free blocks first.
    pub hints: [u64; 3],
    /// 1 while the drive is in use. 0 means that it was closed properly.
    pub open: u32,
    /// Any bit here that this version does not know means: hands off.
    pub must_know: u32,
}

impl Head {
    pub const fn empty() -> Self {
        Head {
            name: [0; 4],
            blocks: 0,
            commit: 0,
            saved_at: 0,
            roots: [Pointer::NONE; TREES],
            map: MapEntry { check: [0; 4], birth: 0, free: 0, place: 0 },
            free: 0,
            next_id: 0,
            next_serial: 0,
            unique_limit: 0,
            changes: 0,
            entries: 0,
            newest: 0,
            left_after: 0,
            left_until: 0,
            left_birth: 0,
            hints: [0; 3],
            open: 0,
            must_know: 0,
        }
    }

    pub fn pass(&mut self, io: &mut Fields) {
        io.four(&mut self.name);
        io.long(&mut self.blocks);
        io.long(&mut self.commit);
        io.long(&mut self.saved_at);
        for root in &mut self.roots {
            root.pass(io);
        }
        self.map.pass(io);
        io.long(&mut self.free);
        io.long(&mut self.next_id);
        io.long(&mut self.next_serial);
        io.long(&mut self.unique_limit);
        io.long(&mut self.changes);
        io.long(&mut self.entries);
        io.long(&mut self.newest);
        io.long(&mut self.left_after);
        io.long(&mut self.left_until);
        io.long(&mut self.left_birth);
        for hint in &mut self.hints {
            io.long(hint);
        }
        io.word(&mut self.open);
        io.word(&mut self.must_know);
    }
}

/// Where everything is that has a fixed place. It follows from the size of the drive.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Shape {
    pub blocks: u64,
    /// How many blocks each level of the map has.
    pub parts: [u64; MAP_LEVELS],
    /// The number of the first block of each level.
    pub first: [u64; MAP_LEVELS],
    /// The level that has only one block.
    pub top: u32,
    /// Blocks at each end that are not for files.
    pub fixed: u64,
}

impl Shape {
    pub const fn empty() -> Self {
        Shape { blocks: 0, parts: [0; MAP_LEVELS], first: [0; MAP_LEVELS], top: 0, fixed: 0 }
    }

    /// The caller has checked the size.
    pub fn new(blocks: u64) -> Self {
        let mut shape = Shape { blocks, ..Shape::empty() };
        let mut parts = blocks.div_ceil(REGION);
        let mut total = 0;
        let mut level = 0;
        loop {
            shape.parts[level] = parts;
            shape.first[level] = total;
            total += parts;
            if parts == 1 || level + 1 == MAP_LEVELS {
                break;
            }
            parts = parts.div_ceil(FAN);
            level += 1;
        }
        shape.top = level as u32;
        shape.fixed = FRONT + 2 * total;
        shape
    }

    pub fn head(&self, commit: u64) -> [u64; 2] {
        let place = commit % HEADS;
        [place, self.blocks - 1 - place]
    }

    /// Both copies of one block of the map, at one of its two places.
    pub fn map(&self, level: u32, number: u64, place: u32) -> [u64; 2] {
        let at = 2 * (self.first[level as usize] + number) + place as u64;
        [FRONT + at, self.blocks - self.fixed + at]
    }

    pub fn is_fixed(&self, block: u64) -> bool {
        !self.holds(block, 1)
    }

    /// True if all these blocks are between the heads and the map at both ends. Nodes and
    /// contents are only there. If a drive could say otherwise, then repairing the second
    /// copy of a node would write over a head.
    pub fn holds(&self, first: u64, count: u64) -> bool {
        let end = self.blocks - self.fixed;
        first >= self.fixed && first < end && count <= end - first
    }

    /// The bits of one word of the map that are for blocks at the two ends, or after them.
    pub fn fixed_bits(&self, region: u64, word: usize) -> u32 {
        let from = region * REGION + 32 * word as u64;
        if from >= self.fixed && from + 32 <= self.blocks - self.fixed {
            return 0; // Nearly always.
        }
        let mut bits = 0;
        for bit in 0..32 {
            bits |= (self.is_fixed(from + bit) as u32) << bit;
        }
        bits
    }

    /// How many blocks below one block of the map are free when the drive is new.
    pub fn free_when_new(&self, level: u32, number: u64) -> u64 {
        let size = REGION << (7 * level);
        let from = (number * size).max(self.fixed);
        let to = ((number + 1) * size).min(self.blocks - self.fixed);
        to.saturating_sub(from)
    }
}
