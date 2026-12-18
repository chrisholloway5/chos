//! One node of a tree, and what is stored in it.
//!
//! A node is a block with items in the order of their keys. A short list at the start says
//! where each item is, and the items themselves fill the block from the end:
//!
//! | Words | What |
//! |---|---|
//! | 0 | [`MAGIC`] |
//! | 1 | level: 0 holds the items, the others point to nodes one level below |
//! | 2 | how many items |
//! | 3 | the first word that is used by an item |
//! | 4 | how many words are used, the list included |
//! | 5 to 7 | zero |
//! | 8 and on | for each item: its first word, and its length in words times 65536 |
//!
//! An item is: id (2 words), kind + name length * 256 + value words * 65536 (1 word),
//! `at` (2 words), the name, the value.
//!
//! The level above keeps the first key below each pointer. The key of the first pointer
//! counts as lower than everything.

use crate::block::{Block, WORDS};
use crate::head::{Fields, Shape};
use crate::names::{NAME_MAX, check_name, order};

pub const MAGIC: u32 = 0x6e73_6863; // "chsn"
pub const HEADER: usize = 8;
/// Words for items and their places in the list.
pub const ROOM: usize = WORDS - HEADER;
/// Tests can make nodes smaller, because a tree only gets deep with many nodes.
#[cfg(any(test, feature = "sim"))]
pub static SMALLER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(ROOM);

/// How many words of a node are used at most.
pub fn room() -> usize {
    #[cfg(any(test, feature = "sim"))]
    return SMALLER.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(any(test, feature = "sim")))]
    ROOM
}

/// Words of an item before its name, and one for its place in the list.
const FRONT: usize = 5;
pub const LEVELS: usize = 8;

/// Kinds of items. Within an id they are kept in this order. Numbers 5 to 15 are free for
/// later, such as extra attributes and permission lists of Windows and Linux.
pub mod kind {
    /// About a file or folder: see `Record`.
    pub const RECORD: u32 = 1;
    /// A name in a folder. Value: the id, and the kind of thing it is.
    pub const ENTRY: u32 = 2;
    /// A part of what is in a file, from block `at` on: see `Body`.
    pub const BODY: u32 = 3;
    /// In the books: more than one file uses these blocks. Value: how many blocks, and
    /// how many files besides the first.
    pub const SHARE: u32 = 16;
    /// In the books: a snapshot. See `Snapshot`.
    pub const SNAP: u32 = 17;
    /// In the books: blocks that only the snapshot `id` and older ones still use.
    pub const DEAD: u32 = 18;
}

/// The most words in a value.
pub const VALUE_MAX: usize = 9 + 4 * RUN;
/// The most blocks in one item of a file.
pub const RUN: usize = 60;
/// The end of a file stays in the tree if it is at most this long, in bytes.
pub const INLINE: usize = 960;
/// The largest item in a level above the leaves.
pub const BRANCH_MAX: usize = FRONT + NAME_MAX.div_ceil(4) + Pointer::WORDS + 1;

/// Places, numbers of files and snapshots, and counts are all lower than this.
pub const NUMBER_END: u64 = 1 << 62;

/// What items are sorted by.
#[derive(Clone, Copy)]
pub struct Key<'a> {
    pub id: u64,
    pub kind: u32,
    pub name: &'a [u8],
    pub at: u64,
}

impl Key<'_> {
    pub const fn new(id: u64, kind: u32, at: u64) -> Self {
        Key { id, kind, name: b"", at }
    }

    pub fn words(&self, value: usize) -> usize {
        FRONT + self.name.len().div_ceil(4) + value + 1
    }
}

/// Where a node is, and how to know that it is the right one. The levels above hold
/// these, so each checksum is covered by the one above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Pointer {
    /// Two copies.
    pub addr: [u64; 2],
    /// The number of the save that wrote it.
    pub birth: u64,
    /// For encryption: with `salt`, a number that is never used twice.
    pub unique: u64,
    pub salt: u32,
    /// For encryption: which key. 0 means that the block is not encrypted.
    pub key: u32,
    /// The checksum. For encryption: the tag, which is a checksum that needs the key.
    pub check: [u32; 4],
    pub level: u32,
    pub spare: u32,
}

impl Pointer {
    pub const WORDS: usize = 16;
    pub const NONE: Pointer = Pointer {
        addr: [0; 2],
        birth: 0,
        unique: 0,
        salt: 0,
        key: 0,
        check: [0; 4],
        level: 0,
        spare: 0,
    };

    /// Reads or writes all fields, so that both always agree.
    pub fn pass(&mut self, io: &mut Fields) {
        io.long(&mut self.addr[0]);
        io.long(&mut self.addr[1]);
        io.long(&mut self.birth);
        io.long(&mut self.unique);
        io.word(&mut self.salt);
        io.word(&mut self.key);
        io.four(&mut self.check);
        io.word(&mut self.level);
        io.word(&mut self.spare);
    }

    pub fn load(block: &Block, at: usize) -> Self {
        let mut pointer = Pointer::NONE;
        pointer.pass(&mut Fields::reading(block, at));
        pointer
    }

    pub fn store(mut self, block: &mut Block, at: usize) {
        self.pass(&mut Fields::writing(block, at));
    }
}

/// Where an item is in its node.
#[derive(Clone, Copy)]
pub struct Item {
    /// Its first word.
    pub first: usize,
    pub words: usize,
    pub id: u64,
    pub kind: u32,
    pub at: u64,
    pub name_len: usize,
    /// The first word of the value.
    pub value: usize,
    pub value_words: usize,
}

/// Nodes are blocks, so these are functions of a block.
impl Block {
    pub fn start_node(&mut self, level: u32) {
        self.clear();
        self.words[0] = MAGIC;
        self.words[1] = level;
        self.words[3] = WORDS as u32;
    }

    pub fn level(&self) -> u32 {
        self.words[1]
    }

    pub fn count(&self) -> usize {
        self.words[2] as usize
    }

    pub fn used(&self) -> usize {
        self.words[4] as usize
    }

    pub fn item(&self, slot: usize) -> Item {
        let place = self.words[HEADER + slot];
        let first = (place & 0xffff) as usize;
        let info = self.words[first + 2];
        let name_len = (info >> 8 & 0xff) as usize;
        Item {
            first,
            words: (place >> 16) as usize,
            id: self.long(first),
            kind: info & 0xff,
            at: self.long(first + 3),
            name_len,
            value: first + FRONT + name_len.div_ceil(4),
            value_words: (info >> 16) as usize,
        }
    }

    pub fn item_name(&self, item: &Item) -> &[u8] {
        let from = 4 * (item.first + FRONT);
        &self.bytes()[from..from + item.name_len]
    }

    pub fn item_key(&self, item: &Item) -> Key<'_> {
        Key { id: item.id, kind: item.kind, name: self.item_name(item), at: item.at }
    }

    /// Less than, equal to or greater than zero, for an item against a key.
    fn compare(&self, slot: usize, key: &Key) -> i32 {
        let first = (self.words[HEADER + slot] & 0xffff) as usize;
        let id = self.long(first);
        if id != key.id {
            return if id < key.id { -1 } else { 1 };
        }
        let info = self.words[first + 2];
        if info & 0xff != key.kind {
            return if info & 0xff < key.kind { -1 } else { 1 };
        }
        if info >> 8 & 0xff != 0 || !key.name.is_empty() {
            let difference = order(self.item_name(&self.item(slot)), key.name);
            if difference != 0 {
                return difference;
            }
        }
        let at = self.long(first + 3);
        (at > key.at) as i32 - (at < key.at) as i32
    }

    /// The first item that is not lower than the key.
    pub fn find(&self, key: &Key) -> usize {
        self.find_from(0, key)
    }

    fn find_from(&self, start: usize, key: &Key) -> usize {
        let (mut low, mut high) = (start, self.count());
        while low < high {
            let middle = (low + high) / 2;
            if self.compare(middle, key) < 0 {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    pub fn is_at(&self, slot: usize, key: &Key) -> bool {
        slot < self.count() && self.compare(slot, key) == 0
    }

    /// Which pointer leads to the key. The first one leads to everything before the second,
    /// and its own key says nothing: it may even be higher than what is below it.
    pub fn find_child(&self, key: &Key) -> usize {
        let slot = self.find_from(1, key);
        if self.is_at(slot, key) { slot } else { slot - 1 }
    }

    pub fn fits(&self, words: usize) -> bool {
        self.used() + words <= room()
    }

    /// Takes the item out of the list. Its space is found again by [`Block::tidy`].
    pub fn remove_item(&mut self, slot: usize) {
        let count = self.count();
        let words = (self.words[HEADER + slot] >> 16) as usize;
        for i in slot + 1..count {
            self.words[HEADER + i - 1] = self.words[HEADER + i];
        }
        self.words[HEADER + count - 1] = 0;
        self.words[2] -= 1;
        self.words[4] -= words as u32 + 1;
        if count == 1 {
            self.words[3] = WORDS as u32;
        }
    }

    /// Puts all items together at the end of the block.
    pub fn tidy(&mut self, spare: &mut Block) {
        let mut low = WORDS;
        for slot in 0..self.count() {
            let place = self.words[HEADER + slot];
            let (first, words) = ((place & 0xffff) as usize, (place >> 16) as usize);
            low -= words;
            for i in 0..words {
                spare.words[low + i] = self.words[first + i];
            }
            self.words[HEADER + slot] = low as u32 | (words as u32) << 16;
        }
        // What was removed does not stay behind.
        for i in HEADER + self.count()..low {
            self.words[i] = 0;
        }
        for i in low..WORDS {
            self.words[i] = spare.words[i];
        }
        self.words[3] = low as u32;
    }

    /// Makes room in the list and among the items, and says where the item begins. The
    /// caller has checked that it fits.
    fn open_slot(&mut self, slot: usize, words: usize, spare: &mut Block) -> usize {
        let count = self.count();
        if (self.words[3] as usize) < HEADER + count + 1 + words {
            self.tidy(spare);
        }
        let mut i = count;
        while i > slot {
            self.words[HEADER + i] = self.words[HEADER + i - 1];
            i -= 1;
        }
        let first = self.words[3] as usize - words;
        self.words[HEADER + slot] = first as u32 | (words as u32) << 16;
        self.words[2] += 1;
        self.words[3] = first as u32;
        self.words[4] += words as u32 + 1;
        first
    }

    /// Adds an item with a value of zeros, and says where the value begins.
    pub fn add_item(
        &mut self,
        slot: usize,
        key: &Key,
        value_words: usize,
        spare: &mut Block,
    ) -> usize {
        let words = key.words(value_words) - 1;
        let first = self.open_slot(slot, words, spare);
        self.set_long(first, key.id);
        self.words[first + 2] =
            key.kind | (key.name.len() as u32) << 8 | (value_words as u32) << 16;
        self.set_long(first + 3, key.at);
        for i in FRONT..words {
            self.words[first + i] = 0;
        }
        let mut i = 0;
        while i < key.name.len() {
            let to = first + FRONT + i / 4;
            self.words[to] |= (key.name[i] as u32) << (i % 4 * 8);
            i += 1;
        }
        first + words - value_words
    }

    /// Copies an item to the end of another node.
    pub fn append_to(&self, slot: usize, to: &mut Block, spare: &mut Block) {
        let place = self.words[HEADER + slot];
        let (from, words) = ((place & 0xffff) as usize, (place >> 16) as usize);
        let first = to.open_slot(to.count(), words, spare);
        for i in 0..words {
            to.words[first + i] = self.words[from + i];
        }
    }

    /// Checks everything that the rest of the code relies on. A drive may hold anything,
    /// and a checksum only says that it is what was written.
    pub fn is_node(&self, level: u32, shape: &Shape) -> bool {
        let count = self.count();
        if self.words[0] != MAGIC || self.level() != level || count > ROOM / (FRONT + 1) {
            return false;
        }
        let low = self.words[3] as usize;
        if low < HEADER + count || low > WORDS {
            return false;
        }
        let mut used = 0;
        for slot in 0..count {
            let place = self.words[HEADER + slot];
            let (first, words) = ((place & 0xffff) as usize, (place >> 16) as usize);
            if first < low || words < FRONT || words > WORDS - low || first > WORDS - words {
                return false;
            }
            used += words + 1;
            let info = self.words[first + 2];
            let (name, value) = ((info >> 8 & 0xff) as usize, (info >> 16) as usize);
            if words != FRONT + name.div_ceil(4) + value {
                return false;
            }
            let item = self.item(slot);
            let good = if level > 0 {
                value == Pointer::WORDS && self.is_pointer(item.value, level, shape)
            } else {
                self.is_value(&item, shape)
            };
            // See `find_child` about the first one.
            let first = (level > 0) as usize;
            if !good || (slot > first && self.compare(slot - 1, &self.item_key(&item)) >= 0) {
                return false;
            }
        }
        used == self.used() && used <= ROOM && (count > 0 || level == 0)
    }

    fn is_pointer(&self, at: usize, level: u32, shape: &Shape) -> bool {
        let Pointer { addr, level: below, .. } = Pointer::load(self, at);
        below == level - 1 && shape.holds(addr[0], 1) && shape.holds(addr[1], 1)
    }

    fn is_value(&self, item: &Item, shape: &Shape) -> bool {
        use crate::files::{RECORD_WORDS, Record};
        let (at, words) = (item.value, item.value_words);
        if item.kind != kind::ENTRY && item.name_len != 0 {
            return false;
        }
        // Others add one to it, to find what comes next.
        if item.at >= NUMBER_END {
            return false;
        }
        match item.kind {
            kind::RECORD => {
                if words < RECORD_WORDS || item.at != 0 {
                    return false;
                }
                let len = self.words[at + RECORD_WORDS - 1] as usize;
                let place = 4 * (at + RECORD_WORDS);
                Record::load(self, at).is_sane()
                    && len <= NAME_MAX
                    && words == RECORD_WORDS + len.div_ceil(4)
                    && (len == 0 || check_name(&self.bytes()[place..place + len]).is_ok())
            }
            kind::ENTRY => {
                let name = self.item_name(item);
                words == 3 && (name.is_empty() || check_name(name).is_ok())
            }
            kind::BODY => {
                if words == 0 {
                    return false;
                }
                let count = (self.words[at] >> 8) as usize;
                if self.words[at] & 0xff == 0 {
                    return (1..=INLINE).contains(&count) && words == 1 + count.div_ceil(4);
                }
                self.words[at] & 0xff == 1
                    && (1..=RUN).contains(&count)
                    && words == 9 + 4 * count
                    && shape.holds(self.long(at + 1), count as u64)
                    && item.at < 1 << 52
            }
            kind::SHARE => {
                words == 4
                    && item.id == 0
                    && self.long(at) > 0
                    && shape.holds(item.at, self.long(at))
                    && self.long(at + 2) < 1 << 48
            }
            kind::SNAP => {
                use crate::snapshots::{ENTRIES, SNAP_WORDS};
                let root = item.id == 0 && words == SNAP_WORDS + NAME_MAX.div_ceil(4);
                root && {
                    let pointer = Pointer::load(self, at);
                    pointer.level < LEVELS as u32
                        && shape.holds(pointer.addr[0], 1)
                        && shape.holds(pointer.addr[1], 1)
                        && self.long(at + ENTRIES) < NUMBER_END
                        && self.words[at + SNAP_WORDS - 1] as usize <= NAME_MAX
                }
            }
            kind::DEAD => {
                if words != 8 {
                    return false;
                }
                let count = self.words[at + 6] as u64;
                let second = self.long(at + 2);
                (1..=RUN as u64).contains(&count)
                    && shape.holds(self.long(at), count)
                    && (second == 0 || shape.holds(second, count))
            }
            _ => false,
        }
    }
}
