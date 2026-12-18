//! Snapshots: the whole tree as it was at one moment.
//!
//! Changing something never overwrites the old one, so a snapshot is nothing but a pointer
//! to the old root. What it costs is that old blocks stay. Each block knows the save it
//! was born in:
//!
//! - If the tree stops using a block that is younger than the newest snapshot, nobody
//!   needs it, and it is free.
//! - Otherwise the newest snapshot still has it. The block is put on that snapshot's list
//!   of dead blocks.
//! - When a snapshot is deleted, only its list has to be looked at. A block on it that is
//!   younger than the snapshot before it was only in this one, so it is free. The others go
//!   on the list of the one before.

use crate::cache::list;
use crate::disk::{Disk, Release};
use crate::error::Error;
use crate::files::{Id, Who};
use crate::head::{BOOKS, FILES, LEFT};
use crate::names::{NAME_MAX, Name, check_name};
use crate::node::{Key, NUMBER_END, Pointer, kind};
use crate::tree::Found;

/// Words of a snapshot in the books, without its name: the root (16), when it was made
/// (2), the first serial number of its dead blocks (2), 1 if it is being deleted, how many
/// files there were (2), and the length of the name.
pub(crate) const SNAP_WORDS: usize = 24;
const MADE: usize = 16;
const DEAD_FROM: usize = 18;
const GOING: usize = 20;
pub(crate) const ENTRIES: usize = 21;
const NAME_LEN: usize = 23;

pub(crate) const fn snap_key(number: u64) -> Key<'static> {
    Key::new(0, kind::SNAP, number)
}

pub(crate) const fn dead_key(snapshot: u64, serial: u64) -> Key<'static> {
    Key::new(snapshot, kind::DEAD, serial)
}

/// About a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Snapshot {
    /// Higher for newer ones. Never 0.
    pub number: u64,
    /// Seconds since 1970, UTC.
    pub made: u64,
}

/// Something that is done together with the next save.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Asked {
    pub what: Ask,
    pub name_len: u32,
    /// The snapshot that was made, or the one to go back to.
    pub number: u64,
    /// When it was done.
    pub done: u64,
    pub name: [u8; NAME_MAX + 1],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Ask {
    Nothing = 0,
    Snapshot,
    /// It is written, but not safe yet.
    Written,
    Made,
    GoBack,
    WentBack,
    /// Going back did not work, because the drive is damaged.
    Failed,
}

impl Asked {
    pub const NONE: Asked =
        Asked { what: Ask::Nothing, name_len: 0, number: 0, done: 0, name: [0; NAME_MAX + 1] };
}

/// After so many seconds, an answer is too old for whoever asks now: the program that asked
/// first was closed.
const FRESH: u64 = 30;

impl<const F: usize> Disk<F> {
    /// The last answer, or nothing if it is too old.
    fn answered(&self) -> Ask {
        let done = matches!(self.asked.what, Ask::Made | Ask::WentBack | Ask::Failed);
        if done && self.now.abs_diff(self.asked.done) > FRESH {
            Ask::Nothing
        } else {
            self.asked.what
        }
    }

    /// Keeps everything as it is now. Only user 0 may do this. Asked for once, it is made
    /// with the next save, and then the answer is its number.
    pub fn snapshot(&mut self, who: Who, name: &[u8]) -> Result<u64, Error> {
        self.may_snapshot(who)?;
        match self.answered() {
            Ask::Made if self.asked.is_named(name) => {
                self.asked.what = Ask::Nothing;
                Ok(self.asked.number)
            }
            Ask::Nothing | Ask::Made | Ask::WentBack | Ask::Failed => {
                check_name(name)?;
                self.asked = Asked { what: Ask::Snapshot, ..Asked::NONE };
                self.asked.name_len = crate::block::copy(&mut self.asked.name, name) as u32;
                self.want_save = 1;
                Err(Error::Later)
            }
            _ => Err(Error::Later),
        }
    }

    fn may_snapshot(&self, who: Who) -> Result<(), Error> {
        self.check_usable()?;
        if who.user != crate::files::ADMIN {
            return Err(Error::NotAllowed);
        }
        if self.read_only != 0 { Err(Error::ReadOnly) } else { Ok(()) }
    }

    /// While saving: the tree of files is sealed, so its root can be written down.
    pub(crate) fn write_snapshot(&mut self) -> Result<(), Error> {
        if self.asked.what != Ask::Snapshot {
            return Ok(());
        }
        self.have_room(24)?;
        let key = snap_key(self.epoch);
        self.look(BOOKS, &key)?;
        self.enter();
        let (frame, at) = self.put(BOOKS, &key, SNAP_WORDS + NAME_MAX.div_ceil(4))?;
        let root = self.head.roots[FILES];
        let block = &mut self.blocks[frame as usize];
        root.store(block, at);
        block.set_long(at + MADE, self.now);
        // Nothing has died since this save.
        block.set_long(at + DEAD_FROM, self.head.next_serial);
        block.set_long(at + ENTRIES, self.head.entries);
        block.words[at + NAME_LEN] = self.asked.name_len;
        let place = 4 * (at + SNAP_WORDS);
        crate::block::copy(&mut block.bytes_mut()[place..], &self.asked.name);
        self.leave();
        self.head.newest = self.epoch;
        self.head.changes += 1;
        (self.asked.what, self.asked.number) = (Ask::Written, self.epoch);
        Ok(())
    }

    /// After a save.
    pub(crate) fn saved_snapshot(&mut self) {
        if self.asked.what == Ask::Written {
            (self.asked.what, self.asked.done) = (Ask::Made, self.now);
        }
    }

    fn snap(&mut self, number: u64) -> Result<Found, Error> {
        match self.get(BOOKS, &snap_key(number))? {
            Some(found) if self.word(&found, GOING) == 0 && !self.was_left(number) => Ok(found),
            _ => Err(Error::NotFound),
        }
    }

    fn word(&self, found: &Found, at: usize) -> u32 {
        self.blocks[found.frame as usize].words[found.item.value + at]
    }

    fn long(&self, found: &Found, at: usize) -> u64 {
        self.blocks[found.frame as usize].long(found.item.value + at)
    }

    /// True for a snapshot that was newer than the one we went back to.
    fn was_left(&self, number: u64) -> bool {
        number > self.head.left_after && number <= self.head.left_until
    }

    /// The root of the files as they are now (0), or in a snapshot.
    pub(crate) fn root_at(&mut self, when: u64) -> Result<Pointer, Error> {
        if when == 0 {
            return Ok(self.head.roots[FILES]);
        }
        let found = self.snap(when)?;
        Ok(Pointer::load(&self.blocks[found.frame as usize], found.item.value))
    }

    /// The first snapshot that is newer than this number, or nothing. Begin with 0.
    pub fn next_snapshot(&mut self, after: u64) -> Result<Option<Snapshot>, Error> {
        self.check_usable()?;
        self.step = self.step.wrapping_add(1);
        let root = self.head.roots[BOOKS];
        let mut number = after.min(NUMBER_END);
        // Those that are being deleted are passed over, but not too many at once.
        for _ in 0..64 {
            let Some(found) = self.seek(&root, &snap_key(number + 1))? else { return Ok(None) };
            if found.item.kind != kind::SNAP {
                return Ok(None);
            }
            number = found.item.at;
            if self.word(&found, GOING) == 0 && !self.was_left(number) {
                return Ok(Some(Snapshot { number, made: self.long(&found, MADE) }));
            }
        }
        Err(Error::Later)
    }

    /// The name of a snapshot. Says how long it is.
    pub fn snapshot_name(&mut self, number: u64, name: &mut Name) -> Result<usize, Error> {
        self.check_usable()?;
        self.step = self.step.wrapping_add(1);
        let found = self.snap(number)?;
        let len = self.word(&found, NAME_LEN) as usize;
        let from = 4 * (found.item.value + SNAP_WORDS);
        name.set(&self.blocks[found.frame as usize].bytes()[from..from + len]);
        Ok(len)
    }

    /// Deletes a snapshot. Its space comes back bit by bit.
    pub fn delete_snapshot(&mut self, who: Who, number: u64) -> Result<(), Error> {
        self.may_snapshot(who)?;
        self.begin(24)?;
        self.snap(number)?;
        self.enter();
        let (frame, at) = self.put(BOOKS, &snap_key(number), SNAP_WORDS + NAME_MAX.div_ceil(4))?;
        self.blocks[frame as usize].words[at + GOING] = 1;
        self.leave();
        self.head.changes += 1;
        (self.cleaning, self.going_from) = (1, 0);
        Ok(())
    }

    /// Makes everything as it was in a snapshot. What was written since then is lost, and
    /// so are newer snapshots. To get back single files, copy them out of the snapshot.
    pub fn go_back(&mut self, who: Who, number: u64) -> Result<(), Error> {
        self.may_snapshot(who)?;
        self.step = self.step.wrapping_add(1);
        if self.answered() == Ask::WentBack && self.asked.number == number {
            self.asked.what = Ask::Nothing;
            return Ok(());
        }
        if self.answered() == Ask::Failed && self.asked.number == number {
            self.asked.what = Ask::Nothing;
            let full = self.not_cleared == Error::DiskFull as u32;
            return Err(if full { Error::DiskFull } else { Error::Damaged });
        }
        self.snap(number)?;
        if !matches!(self.asked.what, Ask::Snapshot | Ask::Written | Ask::GoBack) {
            self.asked = Asked { what: Ask::GoBack, number, ..Asked::NONE };
            self.want_save = 1;
        }
        Err(Error::Later)
    }

    /// Does what `go_back` asked for, when nothing is waiting to be written.
    pub(crate) fn turn_back(&mut self) -> Result<(), Error> {
        if self.asked.what != Ask::GoBack {
            return Ok(());
        }
        let left = self.head.roots[LEFT].addr[0] != 0 || self.head.left_until != 0;
        let busy = left || self.first_going()?.is_some();
        if busy {
            // Something is still being cleared away. It comes first.
            self.cleaning = 1;
            return Ok(());
        }
        let mut changed = self.listed(list::PAGES);
        for level in 0..8 {
            changed += self.listed(list::NODES + 8 * FILES as u32 + level);
        }
        if changed > 0 || self.release_count > 0 {
            self.want_save = 1;
            return Err(Error::Later);
        }
        for run in &self.runs {
            if run.file != 0 {
                return Err(Error::Later);
            }
        }
        self.have_room(24)?;
        let number = self.asked.number;
        let found = match self.snap(number) {
            Ok(found) => found,
            Err(Error::NotFound) => {
                self.asked.what = Ask::Nothing;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let root = Pointer::load(&self.blocks[found.frame as usize], found.item.value);
        self.head.entries = self.long(&found, ENTRIES);
        self.enter();
        let (frame, at) = self.put(BOOKS, &snap_key(number), SNAP_WORDS + NAME_MAX.div_ceil(4))?;
        // What died after the snapshot is alive again.
        self.blocks[frame as usize].set_long(at + DEAD_FROM, self.head.next_serial);
        self.head.roots[LEFT] = self.head.roots[FILES];
        self.head.roots[FILES] = root;
        self.head.left_birth = self.head.newest;
        (self.head.left_after, self.head.left_until) = (number, self.head.newest);
        self.head.newest = number;
        self.head.changes += 1;
        self.leave();
        self.copying = crate::copying::Copying::NONE;
        (self.asked.what, self.asked.done) = (Ask::WentBack, self.now);
        (self.cleaning, self.want_save) = (1, 1);
        Ok(())
    }

    // ---- Clearing away ----

    /// The first snapshot that is being deleted.
    fn first_going(&mut self) -> Result<Option<Found>, Error> {
        let root = self.head.roots[BOOKS];
        let mut number = self.going_from;
        for _ in 0..64 {
            let found = match self.seek(&root, &snap_key(number + 1))? {
                Some(found) if found.item.kind == kind::SNAP => found,
                _ => {
                    self.going_from = 0;
                    return Ok(None);
                }
            };
            if self.word(&found, GOING) != 0 && !self.was_left(found.item.at) {
                return Ok(Some(found));
            }
            number = found.item.at;
            self.going_from = number;
        }
        Err(Error::Later)
    }

    /// The number of the newest snapshot before this one, or 0.
    fn before(&mut self, number: u64) -> Result<u64, Error> {
        let root = self.head.roots[BOOKS];
        match self.seek_back(&root, &snap_key(number))? {
            Some(found) if found.item.kind == kind::SNAP && found.item.id == 0 => Ok(found.item.at),
            _ => Ok(0),
        }
    }

    /// One step of deleting a snapshot. Says 0 if there is none to delete.
    pub(crate) fn clear_snapshot(&mut self) -> Result<u32, Error> {
        let Some(snap) = self.first_going()? else { return Ok(0) };
        let number = snap.item.at;
        let from = self.long(&snap, DEAD_FROM);
        let before = self.before(number)?;
        let root = self.head.roots[BOOKS];
        let dead = self.seek(&root, &dead_key(number, 0))?;
        let (dead, serial) = match dead {
            Some(found) if found.item.kind == kind::DEAD && found.item.id == number => {
                (found, found.item.at)
            }
            _ => {
                if self.release_count > 0 {
                    // Some of it may belong on the list of this snapshot.
                    self.settle(64)?;
                    return Ok(1);
                }
                self.have_room(24)?;
                self.look(BOOKS, &snap_key(number))?;
                self.enter();
                self.take_out(BOOKS, &snap_key(number))?;
                if self.head.newest == number {
                    self.head.newest = before;
                }
                self.leave();
                self.going_from = 0;
                return Ok(1);
            }
        };
        self.have_room(40)?;
        let (a, b) = (self.long(&dead, 0), self.long(&dead, 2));
        let (birth, count) = (self.long(&dead, 4), self.word(&dead, 6));
        let keeps = serial >= from && birth <= before;
        if keeps {
            self.look(BOOKS, &dead_key(before, serial))?;
        }
        self.look(BOOKS, &dead_key(number, serial))?;
        self.enter();
        self.take_out(BOOKS, &dead_key(number, serial))?;
        if keeps {
            let (frame, at) = self.put(BOOKS, &dead_key(before, serial), 8)?;
            let block = &mut self.blocks[frame as usize];
            block.set_long(at, a);
            block.set_long(at + 2, b);
            block.set_long(at + 4, birth);
            block.words[at + 6] = count;
        } else if serial >= from {
            self.release(Release { a, b, birth, count, own: 1 });
        }
        self.leave();
        Ok(1)
    }

    /// One step of clearing away what going back has left. Says 0 if there is nothing.
    pub(crate) fn clear_left(&mut self) -> Result<u32, Error> {
        if self.head.roots[LEFT].addr[0] != 0 {
            self.clear_left_tree()?;
            return Ok(1);
        }
        if self.head.left_until == 0 {
            return Ok(0);
        }
        // The next one that was left: the newest snapshot that is not older than where we
        // went back to.
        let (after, until) = (self.head.left_after, self.head.left_until);
        let number = self.before(until + 1)?;
        if number <= after {
            (self.head.left_after, self.head.left_until) = (0, 0);
            return Ok(1);
        }
        // First its list: the tree itself says what was in it.
        let root = self.head.roots[BOOKS];
        let dead = self.seek(&root, &dead_key(number, 0))?;
        self.have_room(40)?;
        if let Some(found) = dead
            && found.item.kind == kind::DEAD
            && found.item.id == number
        {
            let serial = found.item.at;
            self.look(BOOKS, &dead_key(number, serial))?;
            self.enter();
            self.take_out(BOOKS, &dead_key(number, serial))?;
            self.leave();
            return Ok(1);
        }
        let Some(found) = self.get(BOOKS, &snap_key(number))? else { return Ok(0) };
        let root = Pointer::load(&self.blocks[found.frame as usize], found.item.value);
        let before = self.before(number)?;
        self.look(BOOKS, &snap_key(number))?;
        self.enter();
        self.take_out(BOOKS, &snap_key(number))?;
        self.head.roots[LEFT] = root;
        self.head.left_birth = before.max(after);
        self.leave();
        Ok(1)
    }

    /// Takes the first leaf, or a larger part that belongs to a snapshot, off the tree that
    /// was left.
    fn clear_left_tree(&mut self) -> Result<(), Error> {
        self.have_room(40)?;
        let root = self.head.roots[LEFT];
        let first = self.head.left_birth;
        if root.birth <= first {
            self.head.roots[LEFT] = Pointer::NONE;
            return Ok(());
        }
        let path = self.first_owned(&root)?;
        let (frame, slot) = path.leaf();
        self.enter();
        self.own(LEFT, &path)?;
        if self.blocks[frame as usize].level() > 0 {
            // What is below this pointer belongs to a snapshot.
            self.blocks[frame as usize].remove_item(slot);
        } else {
            self.release_bodies(frame, first);
            while self.blocks[frame as usize].count() > 0 {
                self.blocks[frame as usize].remove_item(0);
            }
        }
        if path.depth == 1 && self.blocks[frame as usize].count() == 0 {
            self.drop_node(LEFT, frame);
            self.head.roots[LEFT] = Pointer::NONE;
        } else if path.depth > 1 {
            self.mend_path(LEFT, &path)?;
        }
        self.leave();
        Ok(())
    }

    /// Goes down on the left side, up to a leaf or to a node whose first pointer is too old.
    fn first_owned(&mut self, root: &Pointer) -> Result<crate::tree::Path, Error> {
        let mut path = self.descend(root, &Key::new(0, 0, 0))?;
        for step in 0..path.depth {
            let block = &self.blocks[path.frame[step] as usize];
            if block.level() > 0 {
                let below = Pointer::load(block, block.item(0).value);
                path.slot[step] = 0;
                if below.birth <= self.head.left_birth {
                    path.depth = step + 1;
                    break;
                }
            }
        }
        Ok(path)
    }
}

impl Asked {
    fn is_named(&self, name: &[u8]) -> bool {
        crate::names::same_name(&self.name[..self.name_len as usize], name)
    }
}

impl Id {
    /// The top folder as it was in a snapshot. Everything found from there can be read and
    /// copied, but not changed.
    pub const fn top_of(snapshot: u64) -> Id {
        Id { number: Id::TOP.number, when: snapshot }
    }
}
