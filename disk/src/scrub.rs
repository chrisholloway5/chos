//! The checking tool: reads both copies of everything and repairs what it can.
//!
//! It works a little each turn, while the file system is in use. It walks through every
//! tree in the order of the keys, and remembers only how far it is. So it does not matter
//! if things change meanwhile: what is written after it began may be left out.
//!
//! In a snapshot, it only looks at what is younger than the snapshot before. The rest was
//! looked at there.

use crate::cache::{Kind, NONE, Phase, list};
use crate::disk::{Disk, State};
use crate::error::Error;
use crate::files::{Body, Id, entry_key, record_key};
use crate::hash::Sum;
use crate::head::{BOOKS, FAN, FILES, Fields, HEADS, Head, MapEntry, REGION, SUM_AT};
use crate::names::{NAME_MAX, Name};
use crate::node::{Item, Key, LEVELS, Pointer, kind};
use crate::tree::Path;

/// How many blocks are read at the same time.
const PROBES: usize = 64;
/// Parts of the space map to look at in one turn.
const PARTS_AT_ONCE: u32 = 1024;
/// Instead of a level: this frame is a head, which holds its own checksum.
pub(crate) const HEAD: u32 = u32::MAX;

/// What [`Disk::start_check`] has found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Report {
    /// 1 while it is still looking.
    pub running: u32,
    pub spare: u32,
    /// Blocks that were read.
    pub checked: u64,
    /// Bad copies that were written again from the good one.
    pub repaired: u64,
    /// Blocks of files that are damaged. There is only one copy of those.
    pub damaged: u64,
    /// Blocks of the file system itself of which both copies are bad.
    pub lost: u64,
    /// Things that do not fit together, although their checksums are right.
    pub wrong: u64,
    /// The last file with damage, or [`Id::NONE`].
    pub file: Id,
}

impl Report {
    const NONE: Report = Report {
        running: 0,
        spare: 0,
        checked: 0,
        repaired: 0,
        damaged: 0,
        lost: 0,
        wrong: 0,
        file: Id::NONE,
    };

    pub fn is_good(&self) -> bool {
        self.damaged == 0 && self.lost == 0 && self.wrong == 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Round {
    Idle = 0,
    Heads,
    Map,
    Snapshots,
    Files,
    Books,
}

/// How far it is in a tree: the next key, and the next block of that item.
#[derive(Clone, Copy)]
#[repr(C)]
struct Cursor {
    id: u64,
    at: u64,
    kind: u32,
    inner: u32,
    name_len: u32,
    name: [u8; NAME_MAX + 1],
}

impl Cursor {
    const START: Cursor =
        Cursor { id: 0, at: 0, kind: 0, inner: 0, name_len: 0, name: [0; NAME_MAX + 1] };

    fn at(key: &Key, inner: u32) -> Self {
        let mut cursor = Cursor { id: key.id, at: key.at, kind: key.kind, inner, ..Cursor::START };
        cursor.name_len = crate::block::copy(&mut cursor.name, key.name) as u32;
        cursor
    }

    fn key(&self) -> Key<'_> {
        let name = &self.name[..self.name_len as usize];
        Key { id: self.id, kind: self.kind, name, at: self.at }
    }
}

/// A block to check, with its second copy if it has one.
#[derive(Clone, Copy)]
#[repr(C)]
struct Probe {
    addr: [u64; 2],
    check: Sum,
    /// The file it belongs to, for contents.
    file: u64,
    /// [`HEAD`], or anything else.
    level: u32,
    /// 1 if the space map must say that it is in use.
    mapped: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Scrub {
    report: Report,
    round: Round,
    repair: u32,
    /// The snapshot that is being checked, and the one before it.
    when: u64,
    before: u64,
    cursor: Cursor,
    level: u32,
    number: u64,
    count: u32,
    list: [Probe; PROBES],
}

impl Scrub {
    pub const NONE: Scrub = Scrub {
        report: Report::NONE,
        round: Round::Idle,
        repair: 0,
        when: 0,
        before: 0,
        cursor: Cursor::START,
        level: 0,
        number: 0,
        count: 0,
        list: [Probe { addr: [0; 2], check: [0; 4], file: 0, level: 0, mapped: 0 }; PROBES],
    };
}

/// What to do when the listed blocks are good or bad.
struct After {
    round: Round,
    cursor: Cursor,
    level: u32,
    number: u64,
    when: u64,
    before: u64,
    wrong: u64,
    lost: u64,
}

/// Only contents have one copy. Block 0 is a head, so the first address may be 0.
fn copies(addr: &[u64; 2]) -> usize {
    if addr[1] == 0 { 1 } else { 2 }
}

impl<const F: usize> Disk<F> {
    /// Begins to check everything on the drive. With `repair` not 0, bad copies are written
    /// again from the good ones. See [`Disk::check_report`].
    pub fn start_check(&mut self, repair: u32) -> Result<(), Error> {
        self.check_usable()?;
        self.scrub = Scrub::NONE;
        self.scrub.repair = (repair != 0 && self.read_only == 0) as u32;
        self.scrub.round = Round::Heads;
        self.scrub.report.running = 1;
        Ok(())
    }

    /// What was found so far. It is complete when `running` is 0.
    pub fn check_report(&self) -> Report {
        self.scrub.report
    }

    /// One step, when nothing is being saved.
    pub(crate) fn check_step(&mut self) -> Result<(), Error> {
        if self.scrub.round == Round::Idle {
            return Ok(());
        }
        self.step = self.step.wrapping_add(1);
        self.scrub.count = 0;
        let after = match self.gather() {
            Ok(after) => after,
            Err(Error::Later) => return Err(Error::Later),
            // The way to all the rest of this round is gone.
            Err(_) => {
                self.scrub.count = 0;
                self.after_damage()
            }
        };
        // Ask for all of them before waiting for any.
        let mut waiting = 0;
        for i in 0..self.scrub.count as usize {
            let Probe { addr, check, level, mapped, .. } = self.scrub.list[i];
            for copy in 0..copies(&addr) {
                if self.probe(addr[copy], &check, level)? == NONE {
                    waiting += 1;
                }
            }
            if mapped != 0 {
                if let Err(Error::Later) = self.map_frame(0, addr[0] / REGION) {
                    waiting += 1;
                }
            }
        }
        if waiting > 0 {
            return Err(Error::Later);
        }
        for i in 0..self.scrub.count as usize {
            let probe = self.scrub.list[i];
            self.judge(&probe);
        }
        let scrub = &mut self.scrub;
        (scrub.round, scrub.cursor) = (after.round, after.cursor);
        (scrub.level, scrub.number) = (after.level, after.number);
        (scrub.when, scrub.before) = (after.when, after.before);
        scrub.report.wrong += after.wrong;
        scrub.report.lost += after.lost;
        scrub.report.running = (after.round != Round::Idle) as u32;
        Ok(())
    }

    /// The frame with one copy as it is on the drive, or [`NONE`] if that is not known yet.
    fn probe(&mut self, addr: u64, check: &Sum, level: u32) -> Result<u32, Error> {
        // After a save, the place may hold something else. So the save is in the key.
        let mut frame = self.lookup(Kind::Probe, addr, self.epoch);
        if frame == NONE {
            frame = self.read_in(Kind::Probe, (addr, self.epoch), [addr, 0], *check, level)?;
        }
        self.frames[frame as usize].used_at = self.step;
        let done = matches!(self.frames[frame as usize].phase, Phase::Clean | Phase::Bad);
        Ok(if done { frame } else { NONE })
    }

    fn is_good_probe(&self, frame: u32) -> bool {
        let this = &self.frames[frame as usize];
        if this.phase != Phase::Clean {
            return false;
        }
        if this.level != HEAD {
            return true;
        }
        // An old head is whole too, but it is not the one that should be here.
        let mut head = Head::empty();
        head.pass(&mut Fields::reading(&self.blocks[frame as usize], 4));
        head.commit == self.head.commit
    }

    fn judge(&mut self, probe: &Probe) {
        let Probe { addr, file, level, mapped, .. } = *probe;
        let mut frames = [NONE; 2];
        let mut good = [false; 2];
        for copy in 0..copies(&addr) {
            frames[copy] = self.lookup(Kind::Probe, addr[copy], self.epoch);
            if frames[copy] == NONE {
                return; // Two pointers to the same place. It was judged already.
            }
            good[copy] = self.is_good_probe(frames[copy]);
            self.scrub.report.checked += 1;
            if mapped != 0 && !self.is_marked(addr[copy]) {
                self.scrub.report.wrong += 1;
            }
        }
        let mut mending = NONE;
        if addr[1] == 0 {
            if !good[0] {
                self.scrub.report.damaged += 1;
                self.scrub.report.file = Id { number: file, when: self.scrub.when };
            }
        } else if !good[0] && !good[1] {
            self.scrub.report.lost += 1;
        } else if good[0] != good[1] {
            let bad = good[0] as usize;
            if self.scrub.repair != 0 {
                mending = frames[1 - bad];
                self.mend(mending, addr, bad, level);
                self.scrub.report.repaired += 1;
            } else {
                self.scrub.report.wrong += 1;
            }
        }
        for frame in frames {
            if frame != NONE
                && frame != mending
                && self.frames[frame as usize].phase != Phase::Empty
            {
                self.let_go(frame);
            }
        }
    }

    /// Writes the good copy over the bad one.
    fn mend(&mut self, frame: u32, addr: [u64; 2], bad: usize, level: u32) {
        if level == HEAD {
            for i in 0..4 {
                let word = self.frames[frame as usize].check[i];
                self.blocks[frame as usize].words[SUM_AT + i] = word;
            }
        }
        let this = &mut self.frames[frame as usize];
        (this.addr, this.todo, this.tries) = (addr, 1 << bad, 0);
        this.phase = Phase::Mending;
        self.unwritten += 1;
        self.push(list::WRITE, frame);
    }

    /// True if the space map says that a block is in use, or if that part is damaged.
    fn is_marked(&mut self, addr: u64) -> bool {
        match self.map_frame(0, addr / REGION) {
            Ok(frame) => {
                let word = self.blocks[frame as usize].words[(addr % REGION / 32) as usize];
                word >> (addr % 32) & 1 != 0
            }
            Err(_) => true,
        }
    }

    // ---- Finding what to check ----

    fn list_probe(&mut self, probe: Probe) {
        self.scrub.list[self.scrub.count as usize] = probe;
        self.scrub.count += 1;
    }

    /// True if the list is long enough for the memory there is.
    fn is_list_full(&self) -> bool {
        let most = if F / 16 < PROBES { F / 16 } else { PROBES };
        self.scrub.count as usize + LEVELS >= most
    }

    /// Lists the next blocks, and says where to go on after that.
    fn gather(&mut self) -> Result<After, Error> {
        let Scrub { round, cursor, level, number, when, before, .. } = self.scrub;
        let mut after = After { round, cursor, level, number, when, before, wrong: 0, lost: 0 };
        match round {
            Round::Idle => {}
            Round::Heads => {
                let addr = self.shape.head(self.head.commit % HEADS);
                self.list_probe(Probe { addr, check: [0; 4], file: 0, level: HEAD, mapped: 0 });
                (after.round, after.level) = (Round::Map, self.shape.top);
            }
            Round::Map => self.gather_map(&mut after)?,
            Round::Snapshots => self.gather_snapshot(&mut after)?,
            Round::Files => {
                let root = self.head.roots[FILES];
                if self.gather_tree(&root, &mut after)? == 0 {
                    (after.round, after.cursor) = (Round::Books, Cursor::START);
                    after.before = 0;
                }
            }
            Round::Books => {
                let root = self.head.roots[BOOKS];
                if self.gather_tree(&root, &mut after)? == 0 {
                    after.round = Round::Idle;
                }
            }
        }
        Ok(after)
    }

    fn after_damage(&self) -> After {
        let round = match self.scrub.round {
            Round::Heads => Round::Map,
            Round::Map => Round::Snapshots,
            Round::Snapshots => Round::Files,
            Round::Files => Round::Books,
            Round::Books | Round::Idle => Round::Idle,
        };
        let (cursor, level) = (Cursor::START, self.shape.top);
        After { round, cursor, level, number: 0, when: 0, before: 0, wrong: 0, lost: 1 }
    }

    fn gather_map(&mut self, after: &mut After) -> Result<(), Error> {
        let top = self.shape.top;
        for _ in 0..PARTS_AT_ONCE {
            if self.is_list_full() {
                return Ok(());
            }
            if after.number >= self.shape.parts[after.level as usize] {
                after.number = 0;
                if after.level == 0 {
                    after.round = Round::Snapshots;
                    return Ok(());
                }
                after.level -= 1;
                continue;
            }
            let (level, number) = (after.level, after.number);
            let entry = if level == top {
                self.head.map
            } else {
                match self.map_frame(level + 1, number / FAN) {
                    Ok(above) => {
                        let at = (number % FAN) as usize;
                        MapEntry::load(&self.blocks[above as usize], at)
                    }
                    // It was counted one level higher.
                    Err(Error::Damaged) => {
                        after.number = (number / FAN + 1) * FAN;
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            };
            after.number += 1;
            if entry.birth != 0 {
                let addr = self.shape.map(level, number, entry.place);
                let check = entry.check;
                self.list_probe(Probe { addr, check, file: 0, level: 0, mapped: 0 });
            }
        }
        Ok(())
    }

    fn gather_snapshot(&mut self, after: &mut After) -> Result<(), Error> {
        if after.when == 0 {
            // The next one that is not being deleted.
            match self.next_snapshot(after.number)? {
                Some(next) => (after.when, after.number) = (next.number, next.number),
                None => after.round = Round::Files,
            }
            after.cursor = Cursor::START;
            return Ok(());
        }
        let root = match self.root_at(after.when) {
            Err(Error::NotFound) => {
                after.when = 0; // It was deleted meanwhile.
                return Ok(());
            }
            other => other?,
        };
        if self.gather_tree(&root, after)? == 0 {
            (after.before, after.when) = (after.when, 0);
        }
        Ok(())
    }

    /// Lists the next blocks of a tree. Says 0 if these are the last ones.
    fn gather_tree(&mut self, root: &Pointer, after: &mut After) -> Result<u32, Error> {
        if root.addr[0] == 0 || root.birth <= after.before {
            return Ok(0);
        }
        let mut path = Path::EMPTY;
        let mut pointers = [Pointer::NONE; LEVELS];
        let mut pointer = *root;
        let start = after.cursor;
        loop {
            let step = path.depth;
            let frame = match self.node(&pointer) {
                Ok(frame) => frame,
                Err(Error::Damaged) => {
                    // Neither copy can be used, so nothing below it can be found.
                    after.lost += 1;
                    self.list_nodes(&path, &pointers, step);
                    return Ok(self.next_beside(&path, after));
                }
                Err(error) => return Err(error),
            };
            let block = &self.blocks[frame as usize];
            let key = start.key();
            let leaf = pointer.level == 0;
            let slot = if leaf { block.find(&key) } else { block.find_child(&key) };
            (path.frame[step], path.slot[step], pointers[step]) = (frame, slot, pointer);
            path.depth += 1;
            if leaf {
                break;
            }
            pointer = Pointer::load(block, block.item(slot).value);
            if pointer.birth <= after.before {
                // The snapshot before has this too.
                self.list_nodes(&path, &pointers, path.depth);
                return Ok(self.next_beside(&path, after));
            }
        }
        if start.inner == 0 {
            self.list_nodes(&path, &pointers, path.depth);
        }
        let (frame, mut slot) = path.leaf();
        let mut inner = start.inner;
        while slot < self.blocks[frame as usize].count() {
            let item = self.blocks[frame as usize].item(slot);
            let same = start.kind == item.kind && start.id == item.id && start.at == item.at;
            if !same {
                inner = 0; // The one it was busy with is gone.
            }
            let left = self.check_item(frame, &item, inner, after)?;
            if left != 0 {
                after.cursor = Cursor::at(&self.blocks[frame as usize].item_key(&item), left);
                return Ok(1);
            }
            (slot, inner) = (slot + 1, 0);
        }
        Ok(self.next_beside(&path, after))
    }

    /// Lists the nodes of a path that it comes to for the first time.
    fn list_nodes(&mut self, path: &Path, pointers: &[Pointer; LEVELS], depth: usize) {
        let mut step = depth;
        while step > 0 && path.slot[step - 1] == 0 {
            step -= 1;
            let Pointer { addr, check, birth, .. } = pointers[step];
            if birth != self.epoch {
                self.list_probe(Probe { addr, check, file: 0, level: 0, mapped: 1 });
            }
        }
    }

    /// Moves the cursor to the next node beside the last one of this path, or beside one
    /// above it. Says 0 if there is none.
    fn next_beside(&mut self, path: &Path, after: &mut After) -> u32 {
        let mut step = path.depth;
        while step > 0 {
            step -= 1;
            let block = &self.blocks[path.frame[step] as usize];
            let next = path.slot[step] + 1;
            if block.level() > 0 && next < block.count() {
                let item = block.item(next);
                after.cursor = Cursor::at(&block.item_key(&item), 0);
                return 1;
            }
        }
        after.cursor = Cursor::START;
        0
    }

    /// Lists the blocks of an item, from block `inner` on. Says with which one to go on if
    /// the list is full, or 0.
    fn check_item(
        &mut self,
        frame: u32,
        item: &Item,
        inner: u32,
        after: &mut After,
    ) -> Result<u32, Error> {
        match item.kind {
            kind::BODY => {
                let block = &self.blocks[frame as usize];
                if block.words[item.value] & 0xff == 0 {
                    return Ok(0);
                }
                let Body { addr, birth, count, .. } = Body::load(block, item.value);
                if birth <= after.before || birth == self.epoch {
                    return Ok(0);
                }
                for i in inner..count {
                    if self.is_list_full() {
                        // At least one was listed, or this would never end.
                        return Ok(i.max(1));
                    }
                    let at = item.value + Body::WORDS + 4 * i as usize;
                    let words = &self.blocks[frame as usize].words;
                    let check = [words[at], words[at + 1], words[at + 2], words[at + 3]];
                    let addr = [addr + i as u64, 0];
                    self.list_probe(Probe { addr, check, file: item.id, level: 0, mapped: 1 });
                }
            }
            kind::ENTRY if after.round == Round::Files => {
                let id = self.blocks[frame as usize].long(item.value);
                let fits = match self.any_record(id) {
                    Ok(Some(record)) => record.parent == item.id || item.id == Id::DOOMED,
                    Ok(None) | Err(Error::Later) | Err(Error::Damaged) => {
                        return self.unless_later(id, after);
                    }
                    Err(error) => return Err(error),
                };
                after.wrong += !fits as u64;
            }
            kind::RECORD if after.round == Round::Files && item.id != Id::TOP.number => {
                let block = &self.blocks[frame as usize];
                let record = self.record_at(&crate::tree::Found { frame, item: *item });
                let from = 4 * (item.value + crate::files::RECORD_WORDS);
                let name = Name::new(&block.bytes()[from..from + record.name_len as usize]);
                let key = entry_key(record.parent, name.bytes(), record.place);
                match self.get(FILES, &key) {
                    Ok(Some(found)) => after.wrong += (self.entry_id(&found) != item.id) as u64,
                    Ok(None) => after.wrong += 1,
                    Err(Error::Damaged) => {}
                    Err(error) => return Err(error),
                }
            }
            _ => {}
        }
        Ok(0)
    }

    /// An entry without a record is wrong, unless that is not known yet.
    fn unless_later(&mut self, id: u64, after: &mut After) -> Result<u32, Error> {
        match self.get(FILES, &record_key(id)) {
            Ok(None) => after.wrong += 1,
            Err(Error::Later) => return Err(Error::Later),
            _ => {}
        }
        Ok(0)
    }

    /// Nothing more can be checked on a drive that has stopped.
    pub(crate) fn end_check(&mut self) {
        if self.state != State::Ready {
            self.scrub.round = Round::Idle;
            self.scrub.report.running = 0;
        }
    }
}
