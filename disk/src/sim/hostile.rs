//! Drives made by someone who means harm. Some of what is on a good drive is changed, and
//! then all checksums are made right again, up to the head. So the file system gets to see
//! what a checksum would normally keep away from it.
//!
//! It may answer whatever it likes. It must not panic, ask for a block outside the drive, or
//! take for ever.

use std::collections::HashSet;

use super::drive::Drive;
use super::inspect::newest_head;
use super::{Machine, Random};
use crate::block::{Block, WORDS};
use crate::disk::State;
use crate::error::Error;
use crate::files::{Body, FILE, FOLDER, Id, READ, Who};
use crate::hash;
use crate::head::{FAN, Fields, HEADS, Head, MapEntry, REGION, SUM_AT, Shape, TREES};
use crate::names::Name;
use crate::node::{HEADER, Pointer, kind};
use crate::paths::Style;

const ADMIN: Who = Who { user: 0, group: 0 };
const SOMEONE: Who = Who { user: 5, group: 5 };

/// A small drive with some of everything on it.
pub fn example<const F: usize>(seed: u64) -> Drive {
    // Larger ones have more levels in their space map. They take no more memory here.
    let blocks = [4096, 50_000, 5_000_000, 1 << 32][seed as usize % 4];
    let mut machine = Machine::<F>::formatted(blocks, seed);
    let mut random = Random::new(seed);
    let mut folders = vec![Id::TOP];
    let mut files = Vec::new();
    let mut snapshots = Vec::new();
    for i in 0..90 + random.below(200) {
        let to = folders[random.below(folders.len() as u64) as usize];
        let name = format!("{}thing {i}", "long ".repeat(random.below(20) as usize));
        let id = match files.len() as u64 {
            0 => Id::NONE,
            count => files[random.below(count) as usize],
        };
        let size = [0, 100, 5000, 250_000][random.below(4) as usize];
        // Some of these fail, because things are gone. That does not matter.
        let _ = match random.below(20) {
            0..4 => machine
                .call(|disk| disk.create(ADMIN, to, name.as_bytes(), FOLDER))
                .map(|id| folders.push(id)),
            4..11 => machine.call(|disk| disk.create(ADMIN, to, name.as_bytes(), FILE)).map(|id| {
                files.push(id);
                let data = vec![i as u8; size];
                let _ = machine.call(|disk| disk.write(ADMIN, id, 0, &data));
            }),
            11 => machine.call(|disk| disk.recycle(ADMIN, id)),
            12 => machine.call(|disk| disk.remove(ADMIN, id)),
            13..15 => machine
                .call(|disk| disk.copy_tree(ADMIN, id, to, name.as_bytes()))
                .map(|id| files.push(id)),
            15 => machine.call(|disk| disk.grow_to(ADMIN, id, 9_000_000)),
            16 => machine.call(|disk| disk.cut_to(ADMIN, id, 5000)),
            17 => {
                machine.save();
                Ok(())
            }
            _ => machine.call(|disk| disk.snapshot(ADMIN, b"then")).map(|id| snapshots.push(id)),
        };
    }
    if !snapshots.is_empty() && random.below(2) == 0 {
        let to = snapshots[random.below(snapshots.len() as u64) as usize];
        let _ = machine.call(|disk| disk.go_back(ADMIN, to));
    } else {
        machine.save();
    }
    // Sometimes it still has things to clear away.
    machine.drive.settle();
    machine.drive
}

/// Changes a good drive and makes the checksums right again.
pub struct Spoiler<'a> {
    pub drive: &'a mut Drive,
    pub random: &'a mut Random,
    shape: Shape,
    /// So many of 10,000 nodes are changed.
    often: u32,
    /// Addresses that were seen, to put in other places.
    seen: Vec<u64>,
    depth: u32,
    /// Corrects the numbers of free blocks too.
    counts: bool,
}

impl Spoiler<'_> {
    /// `often`: so many of 10,000 nodes and blocks of the map are changed.
    pub fn spoil(drive: &mut Drive, random: &mut Random, often: u32) {
        let mut head = newest_head(drive).expect("it was good");
        let shape = Shape::new(head.blocks);
        let counts = random.below(4) > 0;
        let seen = vec![1, 20];
        let mut this = Spoiler { drive, random, shape, often, seen, depth: 0, counts };
        for tree in 0..TREES {
            this.tree(&mut head.roots[tree]);
        }
        let top = this.shape.top;
        this.map(top, 0, &mut head.map);
        if head.map.free < u32::MAX {
            head.free = head.map.free as u64;
        }
        let mut block = Block::empty();
        head.pass(&mut Fields::writing(&mut block, 4));
        (block.words[0], block.words[1]) = (crate::head::MAGIC[0], crate::head::MAGIC[1]);
        block.words[2] = crate::head::FORMAT;
        let end = 4 + size_of::<Head>() as u64 / 4;
        for _ in 0..this.times() {
            let at = 4 + this.random.below(end - 4) as usize;
            this.change(&mut block, at);
        }
        let commit = block.long(4 + 4 + 2);
        let sum = hash::sum(&block);
        block.words[SUM_AT..].copy_from_slice(&sum);
        for place in this.shape.head(commit % HEADS) {
            this.put(place, &block);
        }
    }

    fn times(&mut self) -> u64 {
        if self.random.happens(self.often) { self.random.below(4) + 1 } else { 0 }
    }

    fn put(&mut self, at: u64, block: &Block) {
        if at > 0 && at < self.drive.blocks || block.words[0] == crate::head::MAGIC[0] {
            self.drive.plant(at, |to| to.words = block.words);
        }
    }

    /// Something likely to do harm in a word.
    fn change(&mut self, block: &mut Block, at: usize) {
        let random = &mut *self.random;
        let seen = self.seen[random.below(self.seen.len() as u64) as usize];
        if at + 1 < WORDS && random.below(3) == 0 {
            // Both halves of a long number, or the largest ones would never come.
            let old = block.long(at);
            let new = match random.below(8) {
                0 => u64::MAX,
                1 => u64::MAX - random.below(70),
                2 => (1 << 62) + random.below(3),
                3 => (1 << 62) - 1 - random.below(3),
                4 => 1 << random.below(64),
                5 => old.wrapping_add(random.below(5)).wrapping_sub(2),
                6 => self.drive.blocks.wrapping_sub(random.below(70)),
                _ => seen,
            };
            block.set_long(at, new);
            return;
        }
        let word = &mut block.words[at];
        *word = match random.below(9) {
            0 => 0,
            1 => u32::MAX,
            2 => *word ^ 1 << random.below(32),
            3 => word.wrapping_add(1),
            4 => word.wrapping_sub(1),
            5 => random.number() as u32,
            6 => random.below(300) as u32,
            7 => 1 << random.below(32),
            _ => seen as u32,
        };
    }

    fn node(&mut self, addr: u64) -> Option<Block> {
        let block = self.drive.now.get(&addr)?;
        block.is_node(block.level(), &self.shape).then(|| Block { words: block.words })
    }

    /// Changes a tree from the leaves up.
    fn tree(&mut self, pointer: &mut Pointer) {
        let Some(mut block) = self.node(pointer.addr[0]) else { return };
        if self.depth > 8 {
            return;
        }
        self.depth += 1;
        self.seen.push(pointer.addr[0]);
        for slot in 0..block.count() {
            let item = block.item(slot);
            if block.level() > 0 || item.kind == kind::SNAP {
                let mut below = Pointer::load(&block, item.value);
                self.tree(&mut below);
                below.store(&mut block, item.value);
            } else if item.kind == kind::BODY && block.words[item.value] & 0xff == 1 {
                self.seen.push(Body::load(&block, item.value).addr);
            }
        }
        for _ in 0..self.times() {
            if !block.is_node(block.level(), &self.shape) || block.count() == 0 {
                break;
            }
            let item = block.item(self.random.below(block.count() as u64) as usize);
            // Mostly the values and the keys. The rest seldom passes the checks.
            let at = match self.random.below(8) {
                0 => self.random.below(WORDS as u64) as usize,
                1 => HEADER + self.random.below(block.count() as u64) as usize,
                2 | 3 => item.first + self.random.below(5) as usize,
                _ => item.value + self.random.below(item.value_words.clamp(1, 40) as u64) as usize,
            };
            let was = Block { words: block.words };
            self.change(&mut block, at.min(WORDS - 1));
            // What is not a node is refused at once, and that is tried often enough.
            if !block.is_node(block.level(), &self.shape) && self.random.below(50) > 0 {
                block = was;
            }
        }
        pointer.check = hash::sum(&block);
        pointer.level = block.level().min(pointer.level);
        for addr in pointer.addr {
            self.put(addr, &block);
        }
        self.depth -= 1;
    }

    fn map(&mut self, level: u32, number: u64, entry: &mut MapEntry) {
        if number >= self.shape.parts[level as usize] || entry.birth == 0 {
            return;
        }
        let addr = self.shape.map(level, number, entry.place);
        let Some(block) = self.drive.now.get(&addr[0]) else { return };
        let mut block = Block { words: block.words };
        if level > 0 {
            for i in 0..FAN as usize {
                let mut below = MapEntry::load(&block, i);
                self.map(level - 1, number * FAN + i as u64, &mut below);
                below.store(&mut block, i);
            }
        }
        for _ in 0..10 * self.times() {
            let at = self.random.below(WORDS as u64) as usize;
            self.change(&mut block, at);
        }
        if level == 0 && self.random.happens(self.often) {
            // A long free stretch is what is looked for, so this one will be used. It is
            // often at an end of the drive, where the heads and the map are.
            let len = self.random.below(WORDS as u64) as usize;
            let most = WORDS - len;
            let last = (self.shape.blocks - 1) % REGION / 32;
            let from = match self.random.below(3) {
                0 => 0,
                1 => (last as usize).min(most),
                _ => self.random.below(most as u64) as usize,
            };
            block.words[from..from + len].fill(0);
        }
        // Mostly the numbers of free blocks agree again, or it would be refused at once.
        if self.counts {
            entry.free = if level > 0 {
                (0..FAN as usize)
                    .fold(0, |sum: u32, i| sum.saturating_add(MapEntry::load(&block, i).free))
            } else {
                block.words.iter().map(|word| word.count_zeros()).sum()
            };
        }
        entry.check = hash::sum(&block);
        for addr in addr {
            self.put(addr, &block);
        }
    }
}

/// What came of it, to see that the test reaches what it should.
#[derive(Clone, Copy, Default, Debug)]
pub struct Harm {
    pub drives: u64,
    pub opened: u64,
    pub calls: u64,
    pub good: u64,
    pub stopped: u64,
    /// The checking tool found something.
    pub found: u64,
}

impl Harm {
    pub fn add(&mut self, other: &Harm) {
        self.drives += other.drives;
        self.opened += other.opened;
        self.calls += other.calls;
        self.good += other.good;
        self.stopped += other.stopped;
        self.found += other.found;
    }
}

/// Tries a bad drive: everything that can be asked is asked.
pub fn visit<const F: usize>(drive: Drive, random: &mut Random, harm: &mut Harm) {
    harm.drives += 1;
    let mut machine = Machine::<F>::new(drive);
    machine.hostile = true;
    let reading = (random.below(4) == 0) as u32;
    machine.reopen(reading);
    if machine.disk.state() != State::Ready {
        return;
    }
    harm.opened += 1;
    let mut out = vec![0; 100_000];
    let (mut name, mut ids) = (Name::new(b""), vec![Id::TOP, Id::now(2), Id::now(Id::BINS)]);
    // Walks through everything, as a search would. It may not come by the same thing twice, or
    // it might go in circles for ever.
    let (mut at, mut met) = (Id::TOP, HashSet::new());
    while met.len() < 2000 {
        match machine.call(|disk| disk.walk(ADMIN, Id::TOP, at, true)) {
            Ok(next) if next.exists() => at = next,
            _ => break,
        }
        assert!(met.insert(at.number), "a search comes by {at:?} twice");
        if ids.len() < 200 {
            ids.push(at);
        }
    }
    let mut when = 0;
    while let Ok(Some(snapshot)) = machine.call(|disk| disk.next_snapshot(when)) {
        if snapshot.number <= when || ids.len() > 400 {
            break;
        }
        when = snapshot.number;
        ids.push(Id { number: 1, when });
        let some = ids[random.below(ids.len() as u64) as usize];
        ids.push(Id { when, ..some });
        let _ = machine.call(|disk| disk.snapshot_name(when, &mut name));
    }
    if random.below(3) == 0 {
        let repair = random.below(2) as u32;
        machine.call(|disk| disk.start_check(repair)).ok();
        let mut turns = 0;
        while machine.disk.check_report().running != 0 {
            machine.turn();
            turns += 1;
            assert!(turns < 200_000, "the check never ends: {}", machine.disk.describe());
        }
        harm.found += !machine.disk.check_report().is_good() as u64;
    }
    for i in 0..120 {
        let id = ids[random.below(ids.len() as u64) as usize];
        let other = ids[random.below(ids.len() as u64) as usize];
        let who = if random.below(4) == 0 { SOMEONE } else { ADMIN };
        let offset = match machine.call(|disk| disk.info(id)) {
            Ok(info) => random.below(info.size.saturating_add(2)),
            Err(_) => 0,
        };
        let new = format!("new {i}");
        let new = new.as_bytes();
        let size = random.below(out.len() as u64) as usize;
        harm.calls += 1;
        let result = match random.below(26) {
            0 | 1 => machine.call(|disk| disk.read(who, id, offset, &mut out[..size])).map(|_| ()),
            2 => machine.call(|disk| disk.read_ahead(id, offset, 4 << 20)),
            3 | 4 => machine.call(|disk| disk.write(who, id, offset, &out[..size])),
            5 => machine.call(|disk| disk.cut_to(who, id, offset)),
            6 => machine.call(|disk| disk.grow_to(who, id, (offset + 1) << 20)),
            7 => machine.call(|disk| disk.remove(who, id)),
            8 => machine.call(|disk| disk.remove_tree(who, id)),
            9 | 10 => machine.call(|disk| disk.copy_tree(who, id, other, new)).map(|_| ()),
            11 => machine.call(|disk| disk.move_to(who, id, other, new, i % 2 == 0)),
            12 => machine.call(|disk| disk.recycle(who, id)),
            13 => machine.call(|disk| disk.restore(who, id)),
            14 => {
                let bin = machine.call(|disk| disk.first_in_bin(who)).unwrap_or(Id::NONE);
                machine.call(|disk| disk.next_in_bin(who, bin)).map(|id| ids.push(id))
            }
            15 => machine.call(|disk| disk.create(who, id, new, FILE)).map(|id| ids.push(id)),
            16 => machine.call(|disk| disk.create(who, id, new, FOLDER)).map(|id| ids.push(id)),
            17 => machine.call(|disk| disk.snapshot(ADMIN, new)).map(|_| ()),
            18 => machine.call(|disk| disk.delete_snapshot(ADMIN, id.when)),
            19 => match random.below(5) {
                0 => machine.call(|disk| disk.go_back(ADMIN, id.when)),
                _ => Ok(()),
            },
            20 => machine.call(|disk| disk.path(id, Style::Windows, &mut out)).map(|_| ()),
            21 => machine.call(|disk| disk.allowed(who, id, READ)),
            22 => machine.call(|disk| disk.is_inside(id, other)).map(|_| ()),
            23 => machine.call(|disk| disk.set_mode(who, id, 0o700)),
            24 => machine.call(|disk| disk.save()),
            _ => machine.call(|disk| disk.depth_below(other, id)).map(|_| ()),
        };
        harm.good += result.is_ok() as u64;
        if result == Err(Error::Stopped) {
            harm.stopped += 1;
            break;
        }
        for _ in 0..random.below(4) {
            machine.turn();
        }
    }
    // Lets it clear away what it wants to.
    for _ in 0..300 {
        machine.turn();
    }
    let _ = machine.call(|disk| disk.close());
}
