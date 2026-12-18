//! Copying and deleting whole folders.
//!
//! A copy uses the same blocks as the original until one of them changes. It is made in
//! the hidden folder, in small steps, and only gets its name when it is complete. So nobody
//! ever sees half a copy, and what a power cut leaves behind is cleared away.

use crate::block::BLOCK_BYTES;
use crate::cache::{NONE, list};
use crate::disk::Disk;
use crate::error::Error;
use crate::files::{
    Body, DEPTH_MAX, FILE, FOLDER, Id, NODES, PASS, READ, REMOVE, Record, WRITE, Who, body_key,
    entry_key, real_name, record_key,
};
use crate::head::FILES;
use crate::names::{NAME_MAX, Name, check_name, same_name};
use crate::node::{Pointer, kind};

/// Steps in one call.
const STEPS: u32 = 16;
/// The original cannot be written to while it is copied. This ends so many turns after the
/// last call, in case nobody asks again.
const WAIT: u32 = 64;

/// A copy that is being made.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Copying {
    /// The new file or folder, or 0 if nothing is being copied.
    pub root: u64,
    pub from: Id,
    pub to: u64,
    pub who: Who,
    /// What is being copied now, and its copy.
    at: u64,
    copy: u64,
    /// The next block of the file, or [`DONE`].
    block: u64,
    /// The original must not have changed half way.
    version: u64,
    /// Files and folders so far.
    made: u64,
    name_len: u32,
    name: [u8; NAME_MAX + 1],
}

const DONE: u64 = u64::MAX;

impl Copying {
    pub const NONE: Copying = Copying {
        root: 0,
        from: Id::NONE,
        to: 0,
        who: Who { user: 0, group: 0 },
        at: 0,
        copy: 0,
        block: 0,
        version: 0,
        made: 0,
        name_len: 0,
        name: [0; NAME_MAX + 1],
    };

    fn is(&self, who: Who, from: Id, to: Id, name: &[u8]) -> bool {
        let its = &self.name[..self.name_len as usize];
        self.root != 0
            && self.who == who
            && self.from == from
            && self.to == to.number
            && its.len() == name.len()
            && same_name(its, name)
    }
}

impl<const F: usize> Disk<F> {
    /// Copies a file, or a folder with everything in it. The copies belong to `who`. It is
    /// quick for any size, because the blocks are shared. Also copies out of a snapshot.
    ///
    /// Only one copy is made at a time. Others wait until it is done, or until nobody has
    /// asked for it for a while.
    pub fn copy_tree(&mut self, who: Who, id: Id, to: Id, name: &[u8]) -> Result<Id, Error> {
        if to.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.begin(NODES)?;
        if !self.copying.is(who, id, to, name) {
            if self.copying.root != 0 && self.drain > 0 {
                return Err(Error::Later);
            }
            self.give_up_copy();
            self.begin_copy(who, id, to, name)?;
        }
        self.drain = WAIT;
        for _ in 0..STEPS {
            self.begin(NODES)?;
            match self.copy_step() {
                Ok(Id::NONE) => {}
                Ok(done) => return Ok(done),
                Err(Error::Later) => return Err(Error::Later),
                Err(error) => {
                    self.give_up_copy();
                    return Err(error);
                }
            }
        }
        Err(Error::Later)
    }

    fn give_up_copy(&mut self) {
        if self.copying.root != 0 {
            self.copying = Copying::NONE;
            (self.cleaning, self.doomed_from, self.drain) = (1, 0, 0);
        }
    }

    /// True if this file must not change now, because it is being copied.
    pub(crate) fn is_copied(&self, id: u64) -> bool {
        let copying = &self.copying;
        self.drain > 0 && copying.root != 0 && copying.at == id && copying.from.when == 0
    }

    /// Checks the target, as [`Disk::create`] does, and returns how deep it is.
    fn check_target(&mut self, who: Who, to: u64, name: &[u8]) -> Result<u32, Error> {
        let root = self.head.roots[FILES];
        let (parent, depth) = self.live_folder(&root, to)?;
        check_name(name)?;
        if !parent.may(who, WRITE | PASS) {
            return Err(Error::NotAllowed);
        }
        if self.entry(&root, to, name)?.exists() {
            return Err(Error::Exists);
        }
        Ok(depth)
    }

    fn begin_copy(&mut self, who: Who, id: Id, to: Id, name: &[u8]) -> Result<(), Error> {
        if self.is_inside(to, id)? {
            return Err(Error::IntoItself);
        }
        let source = self.root_at(id.when)?;
        let record = self.known(&source, id.number)?;
        check_readable(&record, who)?;
        let depth = self.check_target(who, to.number, name)?;
        self.height(id, &record, depth)?;
        let mut copying = Copying { from: id, to: to.number, who, ..Copying::NONE };
        copying.name_len = crate::block::copy(&mut copying.name, name) as u32;
        let new = self.copy_one(who, id.number, &record, Id::DOOMED, b"")?;
        (copying.root, copying.at, copying.copy) = (new, id.number, new);
        (copying.version, copying.made) = (record.version, 1);
        self.copying = copying;
        Ok(())
    }

    /// Makes an empty file or folder that looks like the original. Until the copy is
    /// complete, `old_parent` says what it is a copy of.
    fn copy_one(
        &mut self,
        who: Who,
        from: u64,
        record: &Record,
        folder: u64,
        name: &[u8],
    ) -> Result<u64, Error> {
        check_readable(record, who)?;
        if from == 0 {
            return Err(Error::Damaged);
        }
        self.check_room(16, 1)?;
        let id = self.head.next_id;
        let hidden = folder == Id::DOOMED;
        let place = if hidden { id } else { 0 };
        self.look(FILES, &record_key(id))?;
        self.look(FILES, &entry_key(folder, name, place))?;
        if self.get(FILES, &entry_key(folder, name, place))?.is_some() {
            return Err(Error::Damaged); // Names in one folder never come twice.
        }
        let mut deeper = 0;
        if !hidden {
            deeper = self.raise(folder, 1, 0)?;
            self.room_to_raise(folder, 1)?;
        }
        self.enter();
        self.head.next_id += 1;
        let new = Record {
            kind: record.kind,
            // Not being able to write a new folder would stop it from being filled.
            mode: if record.kind == FOLDER { record.mode | 0o700 } else { record.mode },
            owner: who.user,
            group: who.group,
            parent: folder,
            place,
            old_parent: from,
            created: self.now,
            changed: self.now,
            version: self.head.changes,
            ..Record::EMPTY
        };
        self.put_record(id, &new, name)?;
        let kind = if hidden { REMOVE } else { record.kind };
        self.add_entry(folder, name, place, id, kind)?;
        if deeper > 0 {
            self.raise(folder, 1, 1)?;
        }
        self.leave();
        Ok(id)
    }

    /// One step. Gives the copy when it is complete, and [`Id::NONE`] until then.
    fn copy_step(&mut self) -> Result<Id, Error> {
        let Copying { who, from, at, copy, .. } = self.copying;
        let root = match self.root_at(from.when) {
            Err(Error::NotFound) => return Err(Error::Gone),
            other => other?,
        };
        let done = self.copying.block == DONE;
        let mut child = 0;
        match self.record(&root, at) {
            Ok(record) if record.kind == FILE && !done => return self.copy_block(&root, &record),
            // Into a folder first, then along it, then back up.
            Ok(record) if record.kind == FOLDER => {
                child = self.entry_after(&root, &entry_key(at, b"", 0))?;
            }
            Ok(_) => {}
            // It was deleted after it was copied.
            Err(Error::Gone) if done => {}
            Err(error) => return Err(error),
        }
        self.copying.block = DONE;
        // The way back follows the copy and not the original, which other programs may have
        // moved meanwhile. What comes next would be from another folder then.
        let mut folder = copy;
        for _ in 0..=DEPTH_MAX {
            if child != 0 {
                break;
            }
            if folder == self.copying.root {
                return self.finish_copy();
            }
            let Some(here) = self.any_record(folder)? else { return Err(Error::Gone) };
            let Some(above) = self.any_record(here.parent)? else { return Err(Error::Gone) };
            let mut name = Name::new(b"");
            let now = self.head.roots[FILES];
            self.name_of(&now, folder, &mut name)?;
            let key = entry_key(above.old_parent, name.bytes(), here.place + 1);
            child = self.entry_after(&root, &key)?;
            folder = here.parent;
        }
        if child == 0 {
            return Err(Error::Damaged);
        }
        if child == from.number {
            return Err(Error::Damaged); // It would never end.
        }
        let next = self.record(&root, child)?;
        let mut name = Name::new(b"");
        self.name_of(&root, child, &mut name)?;
        let new = self.copy_one(who, child, &next, folder, name.bytes())?;
        let copying = &mut self.copying;
        (copying.at, copying.copy, copying.block) = (child, new, 0);
        (copying.version, copying.made) = (next.version, copying.made + 1);
        Ok(Id::NONE)
    }

    /// Copies where the next blocks of a file are.
    fn copy_block(&mut self, root: &Pointer, record: &Record) -> Result<Id, Error> {
        let Copying { from, at, copy, block: number, version, .. } = self.copying;
        if record.version != version && from.when == 0 {
            // It has changed since the last call. Begin with this file again.
            self.give_up_copy();
            return Err(Error::Later);
        }
        if number == 0 && from.when == 0 && self.has_pages(at) {
            // Its contents have to be on the drive first. See `drain`.
            return Err(Error::Later);
        }
        self.check_room(8, 1)?;
        let pages = record.size.div_ceil(BLOCK_BYTES as u64);
        // The item with this block, or the next one.
        let mut found = self.seek_back(root, &body_key(at, number + 1))?;
        let mut start = number;
        let covers = match &found {
            Some(found) if found.item.id == at && found.item.kind == kind::BODY => {
                let block = &self.blocks[found.frame as usize];
                let whole = block.words[found.item.value] & 0xff != 0;
                let count = if whole { block.words[found.item.value] >> 8 } else { 1 };
                found.item.at + count as u64 > number
            }
            _ => false,
        };
        if !covers {
            found = self.seek(root, &body_key(at, number))?;
            start = match &found {
                Some(found) if found.item.id == at && found.item.kind == kind::BODY => {
                    found.item.at
                }
                _ => pages,
            };
        }
        let Some(found) = found.filter(|_| start < pages) else {
            return self.finish_file(copy, record.size);
        };
        let (leaf, item) = (found.frame as usize, found.item);
        let key = body_key(copy, start);
        self.look(FILES, &key)?;
        if self.blocks[leaf].words[item.value] & 0xff == 0 {
            self.enter();
            let (to, place) = self.put(FILES, &key, item.value_words)?;
            // The original may have moved, if both are in the same node.
            let Some(found) = self.get_in(&self.source_root(root), &body_key(at, start))? else {
                return Err(Error::Stopped);
            };
            for i in 0..item.value_words {
                let word = self.blocks[found.frame as usize].words[found.item.value + i];
                self.blocks[to as usize].words[place + i] = word;
            }
            self.leave();
            self.copying.block = start + 1;
            return Ok(Id::NONE);
        }
        let body = Body::load(&self.blocks[leaf], item.value);
        let skip = (start - item.at) as u32;
        let want = ((body.count - skip) as u64).min(pages - start) as u32;
        let count = self.add_user(body.addr + skip as u64, want)?;
        self.enter();
        let words = Body::WORDS + 4 * count as usize;
        let (to, place) = self.put(FILES, &key, words)?;
        let Some(found) = self.get_in(&self.source_root(root), &body_key(at, item.at))? else {
            return Err(Error::Stopped);
        };
        let sums = found.item.value + Body::WORDS + 4 * skip as usize;
        for i in 0..4 * count as usize {
            let word = self.blocks[found.frame as usize].words[sums + i];
            self.blocks[to as usize].words[place + Body::WORDS + i] = word;
        }
        let part = Body {
            count,
            addr: body.addr + skip as u64,
            // No snapshot has this copy yet.
            birth: self.epoch,
            unique: body.unique.wrapping_add(skip as u64),
            ..body
        };
        part.store(&mut self.blocks[to as usize], place);
        self.leave();
        self.copying.block = start + count as u64;
        Ok(Id::NONE)
    }

    /// The root that is copied from, which changes when the copy is in the same tree.
    fn source_root(&self, root: &Pointer) -> Pointer {
        if self.copying.from.when == 0 { self.head.roots[FILES] } else { *root }
    }

    fn finish_file(&mut self, copy: u64, size: u64) -> Result<Id, Error> {
        let Some(mut record) = self.any_record(copy)? else { return Err(Error::Gone) };
        record.size = size;
        self.enter();
        self.save_record(copy, &record)?;
        self.leave();
        self.copying.block = DONE;
        Ok(Id::NONE)
    }

    /// Gives the copy its name and its place.
    fn finish_copy(&mut self) -> Result<Id, Error> {
        let Copying { root, to, who, made, .. } = self.copying;
        let mut name = Name::new(b"");
        name.set(&self.copying.name[..self.copying.name_len as usize]);
        let depth = self.check_target(who, to, name.bytes())?;
        let Some(record) = self.any_record(root)? else { return Err(Error::Gone) };
        // The target may have moved since the copy was begun.
        if depth + 1 + record.below > DEPTH_MAX {
            return Err(Error::PathTooLong);
        }
        self.check_room(16, 1)?;
        self.room_to_raise(to, 1 + record.below)?;
        let name = real_name(to, name.bytes());
        self.look(FILES, &entry_key(Id::DOOMED, b"", root))?;
        self.enter();
        self.take_out(FILES, &entry_key(Id::DOOMED, b"", root))?;
        self.head.entries += made;
        self.head.changes += 1;
        let done = Record { parent: to, place: 0, version: self.head.changes, ..record };
        self.put_record(root, &done, name)?;
        self.add_entry(to, name, 0, root, record.kind)?;
        self.raise(to, 1 + record.below, 1)?;
        self.note_folder(to)?;
        self.leave();
        (self.copying, self.drain) = (Copying::NONE, 0);
        Ok(Id::now(root))
    }

    /// True if a file has contents that are not on the drive yet.
    fn has_pages(&self, file: u64) -> bool {
        let mut frame = self.lists[list::PAGES as usize].first;
        while frame != NONE {
            if self.frames[frame as usize].a == file {
                return true;
            }
            frame = self.frames[frame as usize].next;
        }
        self.is_moving(file)
    }

    /// Deletes a file, or a folder with everything in it, for good. If something in it
    /// cannot be deleted, that stays, with the folders it is in. With many files, it says
    /// `Later` with some of them deleted already.
    pub fn remove_tree(&mut self, who: Who, id: Id) -> Result<(), Error> {
        if id.when != 0 {
            return Err(Error::ReadOnly);
        }
        for _ in 0..STEPS {
            self.begin(NODES)?;
            let root = self.head.roots[FILES];
            let mut deepest = id.number;
            self.record(&root, deepest)?;
            for _ in 0..=DEPTH_MAX {
                let child = self.entry_after(&root, &entry_key(deepest, b"", 0))?;
                if child == 0 {
                    break;
                }
                deepest = child;
            }
            self.remove(who, Id::now(deepest))?;
            if deepest == id.number {
                return Ok(());
            }
        }
        Err(Error::Later)
    }
}

fn check_readable(record: &Record, who: Who) -> Result<(), Error> {
    let want = if record.kind == FOLDER { READ | PASS } else { READ };
    if record.may(who, want) { Ok(()) } else { Err(Error::NotAllowed) }
}
