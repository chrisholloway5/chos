//! Files and folders: the same calls, rules and permissions as in the shell's file tree.
//!
//! In the tree, all that belongs to a file is together, under its id: its record, then, for
//! a folder, the names in it, and for a file, where its contents are. Ids are never used
//! twice, so an old one can never mean another file.
//!
//! Permissions follow Linux. Passing through a folder needs `x`, listing it needs `r`, and
//! adding, renaming or deleting anything in it needs `w` and `x`. In a folder with the `t`
//! bit, such as `/tmp`, people can only remove their own things. User 0 may do everything.

use crate::block::{BLOCK_BYTES, Block};
use crate::cache::{Kind, NONE, Phase, list};
use crate::disk::{Disk, Release};
use crate::error::Error;
use crate::hash::Sum;
use crate::head::{FILES, Fields};
use crate::names::{NAME_MAX, Name, check_name, same_name};
use crate::node::{INLINE, Item, Key, NUMBER_END, Pointer, kind};
use crate::tree::Found;

/// Permission bits for [`Disk::allowed`].
pub const READ: u32 = 4;
pub const WRITE: u32 = 2;
pub const PASS: u32 = 1;
/// The `t` bit of a mode.
pub const STICKY: u32 = 0o1000;
/// The user who may do everything.
pub const ADMIN: u32 = 0;

pub const FOLDER: u32 = 1;
pub const FILE: u32 = 2;
/// In the hidden folder of things to clear away: the whole thing, or only what is after the
/// end of a file.
pub(crate) const REMOVE: u32 = 8;
pub(crate) const TRIM: u32 = 9;

/// Folders can be this deep. It keeps every walk up to the top short.
pub const DEPTH_MAX: u32 = 64;
/// The largest file: a million GB.
pub const SIZE_MAX: u64 = 1 << 50;
/// One call reads or writes at most this many bytes.
pub const CALL_MAX: usize = 64 * BLOCK_BYTES;
const CALL_PAGES: usize = CALL_MAX / BLOCK_BYTES + 1;
/// The most pieces that [`Disk::plan_read`] gives for one call. [`Disk::plan_write`] gives at
/// most half of that.
pub const PIECES: usize = 2 * CALL_PAGES;
/// A change to a file or folder needs at most this many new nodes.
pub(crate) const NODES: u32 = 64;

/// Who is asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Who {
    pub user: u32,
    pub group: u32,
}

/// Names a file or folder. It follows the file when that is moved or renamed, and stops
/// working when it is deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct Id {
    pub(crate) number: u64,
    /// 0 for now, or the number of a snapshot.
    pub(crate) when: u64,
}

impl Id {
    /// Nothing. Never valid.
    pub const NONE: Id = Id { number: 0, when: 0 };
    /// The top folder.
    pub const TOP: Id = Id { number: 1, when: 0 };
    /// Where things wait to be cleared away.
    pub(crate) const DOOMED: u64 = 2;
    /// The first id for a file.
    pub(crate) const FIRST: u64 = 16;
    /// Every user has a Recycle Bin: this plus the number of the user.
    pub(crate) const BINS: u64 = 1 << 62;

    pub(crate) const fn now(number: u64) -> Id {
        Id { number, when: 0 }
    }

    pub fn exists(self) -> bool {
        self.number != 0
    }

    /// For lists. No other file ever gets the same one.
    pub fn number(self) -> u64 {
        self.number
    }
}

/// Counts how many levels there are in a folder. See [`Disk::height`].
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Count {
    top: Id,
    /// How far it is, or [`Id::NONE`] when it is done.
    at: Id,
    /// The count is only right while this is [`Disk::changes`].
    changes: u64,
    most: u32,
    tries: u32,
}

impl Count {
    pub const NONE: Count = Count { top: Id::NONE, at: Id::NONE, changes: 0, most: 0, tries: 0 };
}

/// Steps in one call, and how often it may begin again.
const COUNT_STEPS: u32 = 32;
const COUNT_TRIES: u32 = 8;

pub(crate) const RECORD_WORDS: usize = 30;

/// What the tree knows about a file or folder. Its name follows.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Record {
    pub kind: u32,
    pub mode: u32,
    pub owner: u32,
    pub group: u32,
    pub parent: u64,
    pub size: u64,
    pub created: u64,
    pub changed: u64,
    pub version: u64,
    /// In the bin: the folder it came from. In a copy that is not complete: the original.
    pub old_parent: u64,
    pub deleted_at: u64,
    pub deleted_by: u32,
    /// Folders: no more than this many levels are below it.
    pub below: u32,
    /// Files: there may be old contents up to this block, after the end.
    pub trail: u64,
    /// In the bin, things can have the same name. This keeps them apart.
    pub place: u64,
    pub name_len: u32,
}

impl Record {
    pub const EMPTY: Record = Record {
        kind: 0,
        mode: 0,
        owner: 0,
        group: 0,
        parent: 0,
        size: 0,
        created: 0,
        changed: 0,
        version: 0,
        old_parent: 0,
        deleted_at: 0,
        deleted_by: 0,
        below: 0,
        trail: 0,
        place: 0,
        name_len: 0,
    };

    fn pass(&mut self, io: &mut Fields) {
        io.word(&mut self.kind);
        io.word(&mut self.mode);
        io.word(&mut self.owner);
        io.word(&mut self.group);
        io.long(&mut self.parent);
        io.long(&mut self.size);
        io.long(&mut self.created);
        io.long(&mut self.changed);
        io.long(&mut self.version);
        io.long(&mut self.old_parent);
        io.long(&mut self.deleted_at);
        io.word(&mut self.deleted_by);
        io.word(&mut self.below);
        io.long(&mut self.trail);
        io.long(&mut self.place);
        // Room for later: other dates, attributes, and the key of an encrypted file.
        let mut spare = 0;
        for _ in 0..5 {
            io.word(&mut spare);
        }
        io.word(&mut self.name_len);
    }

    pub fn load(block: &Block, at: usize) -> Self {
        let mut record = Record::EMPTY;
        record.pass(&mut Fields::reading(block, at));
        record
    }

    fn store(mut self, block: &mut Block, at: usize) {
        self.pass(&mut Fields::writing(block, at));
    }

    pub fn is_sane(&self) -> bool {
        (self.kind == FILE || self.kind == FOLDER)
            && self.mode <= STICKY | 0o777
            && self.size <= SIZE_MAX
            && self.place < NUMBER_END
            && self.below <= DEPTH_MAX
    }

    /// False for a file that was deleted, and is only waiting to be cleared away.
    pub fn is_wanted(&self) -> bool {
        self.kind == FILE && self.parent != Id::DOOMED
    }

    pub fn may(&self, who: Who, want: u32) -> bool {
        if who.user == ADMIN {
            return true;
        }
        // As on Linux, only the first group of bits that applies counts.
        let bits = if who.user == self.owner {
            self.mode >> 6
        } else if who.group == self.group {
            self.mode >> 3
        } else {
            self.mode
        };
        bits & want == want
    }
}

/// Some blocks in a row with contents of a file. Their checksums follow.
#[derive(Clone, Copy)]
pub(crate) struct Body {
    pub count: u32,
    pub addr: u64,
    /// The save since which this file uses them.
    pub birth: u64,
    /// For encryption: the number of the first block, and one more for each next one.
    pub unique: u64,
    pub salt: u32,
    pub key: u32,
}

impl Body {
    pub const WORDS: usize = 9;

    pub fn load(block: &Block, at: usize) -> Self {
        Body {
            count: block.words[at] >> 8,
            addr: block.long(at + 1),
            birth: block.long(at + 3),
            unique: block.long(at + 5),
            salt: block.words[at + 7],
            key: block.words[at + 8],
        }
    }

    pub fn store(&self, block: &mut Block, at: usize) {
        block.words[at] = 1 | self.count << 8;
        block.set_long(at + 1, self.addr);
        block.set_long(at + 3, self.birth);
        block.set_long(at + 5, self.unique);
        block.words[at + 7] = self.salt;
        block.words[at + 8] = self.key;
    }
}

pub(crate) const fn record_key(id: u64) -> Key<'static> {
    Key::new(id, kind::RECORD, 0)
}

pub(crate) const fn body_key(file: u64, number: u64) -> Key<'static> {
    Key::new(file, kind::BODY, number)
}

pub(crate) const fn entry_key(folder: u64, name: &[u8], place: u64) -> Key<'_> {
    Key { id: folder, kind: kind::ENTRY, name, at: place }
}

/// What [`Disk::info`] tells about a file or folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Info {
    /// [`FOLDER`] or [`FILE`].
    pub kind: u32,
    pub owner: u32,
    pub group: u32,
    pub mode: u32,
    pub size: u64,
    /// Seconds since 1970, UTC.
    pub created: u64,
    pub changed: u64,
    /// Goes up with every change, even two in the same second.
    pub version: u64,
    /// For something in the Recycle Bin: when it went there.
    pub deleted_at: u64,
    /// For something in the Recycle Bin: the folder it came from.
    pub old_parent: Id,
}

/// Where a part of some contents is in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Piece {
    /// For [`Disk::block`]. [`Piece::ZEROS`] if there is nothing but zeros.
    pub frame: u32,
    /// The first byte in the block, and how many.
    pub from: u32,
    pub count: u32,
    /// When writing: 1 if the rest of the block has to be zeroed.
    pub fresh: u32,
}

impl Piece {
    pub const ZEROS: u32 = NONE;
    pub const NONE: Piece = Piece { frame: NONE, from: 0, count: 0, fresh: 0 };
}

/// Where some blocks of a file are that follow each other.
pub(crate) struct Near {
    kind: u32,
    /// The leaf that knows it, and the first word there.
    frame: u32,
    value: u32,
    bytes: u32,
    first: u64,
    end: u64,
    addr: u64,
    /// 1 if some file has contents in memory that the tree does not know yet.
    pages: u32,
}

impl Near {
    const ZEROS: u32 = 0;
    const INLINE: u32 = 1;
    const BLOCKS: u32 = 2;
    const NONE: Near = Near {
        kind: Near::ZEROS,
        frame: NONE,
        value: 0,
        bytes: 0,
        first: 0,
        end: 0,
        addr: 0,
        pages: 0,
    };
}

/// In the top folder, `Users` means `home`.
pub(crate) fn real_name(folder: u64, name: &[u8]) -> &[u8] {
    if folder == Id::TOP.number && same_name(name, b"users") { b"home" } else { name }
}

impl<const F: usize> Disk<F> {
    /// For a new file system: the top folder.
    pub(crate) fn make_trees(&mut self) -> Result<(), Error> {
        self.step = self.step.wrapping_add(1);
        self.fill_stock(8)?;
        self.make_empty_trees()?;
        let now = self.now;
        let top = Record {
            kind: FOLDER,
            mode: 0o755,
            parent: Id::TOP.number,
            created: now,
            changed: now,
            ..Record::EMPTY
        };
        self.put_record(Id::TOP.number, &top, b"")?;
        self.head.entries = 1;
        Ok(())
    }

    /// Adds the folders a new PC needs: `/tmp`, and a home folder for one person with
    /// Desktop, Documents and so on inside. Returns the home folder. Like all calls, it can
    /// be repeated after `Later`.
    pub fn add_home(&mut self, who: Who, name: &[u8]) -> Result<Id, Error> {
        let admin = Who { user: ADMIN, group: ADMIN };
        let tmp = self.make_folder(admin, Id::TOP, b"tmp")?;
        self.want_mode(admin, tmp, STICKY | 0o777)?;
        let homes = self.make_folder(admin, Id::TOP, b"home")?;
        let home = self.make_folder(admin, homes, name)?;
        if self.info(home)?.owner != who.user {
            self.set_owner(admin, home, who)?;
        }
        self.want_mode(admin, home, 0o750)?;
        self.make_folder(who, home, b"Desktop")?;
        self.make_folder(who, home, b"Documents")?;
        self.make_folder(who, home, b"Downloads")?;
        self.make_folder(who, home, b"Music")?;
        self.make_folder(who, home, b"Pictures")?;
        self.make_folder(who, home, b"Videos")?;
        Ok(home)
    }

    /// The folder with this name, which is made if it is not there.
    fn make_folder(&mut self, who: Who, folder: Id, name: &[u8]) -> Result<Id, Error> {
        match self.create(who, folder, name, FOLDER) {
            Err(Error::Exists) => {
                let root = self.root_at(0)?;
                let found = self.entry(&root, folder.number, name)?;
                if found.exists() { Ok(found) } else { Err(Error::NotFound) }
            }
            other => other,
        }
    }

    fn want_mode(&mut self, who: Who, id: Id, mode: u32) -> Result<(), Error> {
        if self.info(id)?.mode == mode { Ok(()) } else { self.set_mode(who, id, mode) }
    }

    // ---- Looking things up ----

    /// Begins a call that only reads.
    pub(crate) fn ask(&mut self, id: Id) -> Result<Pointer, Error> {
        // A drive that stopped can still be read.
        if self.state != crate::disk::State::Stopped {
            self.check_usable()?;
        }
        self.step = self.step.wrapping_add(1);
        match self.root_at(id.when) {
            Err(Error::NotFound) => Err(Error::Gone),
            other => other,
        }
    }

    /// The record of a file, also if it is waiting to be cleared away.
    pub(crate) fn record_of(&mut self, tree: usize, id: u64) -> Result<Option<Record>, Error> {
        match self.get(tree, &record_key(id))? {
            Some(found) => Ok(Some(self.record_at(&found))),
            None => Ok(None),
        }
    }

    pub(crate) fn record_at(&self, found: &Found) -> Record {
        Record::load(&self.blocks[found.frame as usize], found.item.value)
    }

    /// The record of something that exists.
    pub(crate) fn record(&mut self, root: &Pointer, id: u64) -> Result<Record, Error> {
        Ok(self.record_and_place(root, id)?.0)
    }

    fn record_and_place(&mut self, root: &Pointer, id: u64) -> Result<(Record, Found), Error> {
        match self.get_in(root, &record_key(id))? {
            Some(found) => {
                let record = self.record_at(&found);
                if record.parent == Id::DOOMED { Err(Error::Gone) } else { Ok((record, found)) }
            }
            None => Err(Error::Gone),
        }
    }

    /// The same, but `Gone` for something in a folder that is not there for anyone: a copy
    /// that is not complete, or was given up.
    pub(crate) fn known(&mut self, root: &Pointer, id: u64) -> Result<Record, Error> {
        let record = self.record(root, id)?;
        let mut at = record.parent;
        for _ in 0..=DEPTH_MAX {
            if at == Id::TOP.number || at >= Id::BINS {
                return Ok(record);
            }
            if at == Id::DOOMED {
                return Err(Error::Gone);
            }
            let Some(found) = self.get_in(root, &record_key(at))? else {
                return Err(Error::Damaged);
            };
            at = self.record_at(&found).parent;
        }
        Err(Error::Damaged)
    }

    /// What to say about something of the wrong kind: `error`, unless nobody can see it.
    fn wrong_kind(&mut self, root: &Pointer, id: u64, error: Error) -> Error {
        self.known(root, id).err().unwrap_or(error)
    }

    /// Copies the name of something, because it moves when the tree changes.
    pub(crate) fn name_of(
        &mut self,
        root: &Pointer,
        id: u64,
        name: &mut Name,
    ) -> Result<(), Error> {
        let (record, found) = self.record_and_place(root, id)?;
        let from = 4 * (found.item.value + RECORD_WORDS);
        let bytes = self.blocks[found.frame as usize].bytes();
        name.set(&bytes[from..from + record.name_len as usize]);
        Ok(())
    }

    /// How many folders lie above something, up to the top folder. `Gone` if it is in the
    /// bin. Says 1 in `met` if `other` is on the way, or is the thing itself.
    pub(crate) fn climb(
        &mut self,
        root: &Pointer,
        id: u64,
        other: u64,
        met: &mut u32,
    ) -> Result<u32, Error> {
        let mut at = id;
        for steps in 0..=DEPTH_MAX {
            *met |= (at == other) as u32;
            if at == Id::TOP.number {
                return Ok(steps);
            }
            if at >= Id::BINS || at == Id::DOOMED {
                return Err(Error::Gone);
            }
            at = match self.get_in(root, &record_key(at))? {
                Some(found) => self.record_at(&found).parent,
                None if at == id => return Err(Error::Gone),
                // Something above it is not there, which a good drive never has.
                None => return Err(Error::Damaged),
            };
        }
        Err(Error::Damaged)
    }

    pub(crate) fn live_folder(&mut self, root: &Pointer, id: u64) -> Result<(Record, u32), Error> {
        let record = self.record(root, id)?;
        if record.kind != FOLDER {
            return Err(self.wrong_kind(root, id, Error::NotFolder));
        }
        let depth = self.climb(root, id, 0, &mut 0)?;
        Ok((record, depth))
    }

    /// The thing with this name in a folder, or [`Id::NONE`].
    pub(crate) fn entry(&mut self, root: &Pointer, folder: u64, name: &[u8]) -> Result<Id, Error> {
        if name.len() > NAME_MAX {
            return Ok(Id::NONE);
        }
        match self.get_in(root, &entry_key(folder, real_name(folder, name), 0))? {
            Some(found) => Ok(Id::now(self.entry_id(&found))),
            None => Ok(Id::NONE),
        }
    }

    pub(crate) fn entry_id(&self, found: &Found) -> u64 {
        self.blocks[found.frame as usize].long(found.item.value)
    }

    /// The file that has this [`Id::number`], or [`Id::NONE`] if it is gone.
    pub fn with_number(&mut self, number: u64) -> Result<Id, Error> {
        let root = self.ask(Id::TOP)?;
        match self.known(&root, number) {
            Ok(_) => Ok(Id::now(number)),
            Err(Error::Gone) => Ok(Id::NONE),
            Err(error) => Err(error),
        }
    }

    /// True if it still exists and is not in the bin.
    pub fn is_there(&mut self, id: Id) -> Result<bool, Error> {
        let root = self.ask(id)?;
        match self.climb(&root, id.number, 0, &mut 0) {
            Ok(_) => Ok(true),
            Err(Error::Gone) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn is_folder(&mut self, id: Id) -> Result<bool, Error> {
        match self.info(id) {
            Ok(info) => Ok(info.kind == FOLDER),
            Err(Error::Gone) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Copies the name out. It is empty for the top folder.
    pub fn name(&mut self, id: Id, name: &mut Name) -> Result<(), Error> {
        let root = self.ask(id)?;
        self.name_of(&root, id.number, name)
    }

    pub fn info(&mut self, id: Id) -> Result<Info, Error> {
        let root = self.ask(id)?;
        let record = self.record(&root, id.number)?;
        let binned = record.parent >= Id::BINS;
        Ok(Info {
            kind: record.kind,
            owner: record.owner,
            group: record.group,
            mode: record.mode,
            size: record.size,
            created: record.created,
            changed: record.changed,
            version: record.version,
            deleted_at: if binned { record.deleted_at } else { 0 },
            old_parent: if binned {
                Id { number: record.old_parent, when: id.when }
            } else {
                Id::NONE
            },
        })
    }

    /// The folder something is in. The top folder is its own parent.
    pub fn parent(&mut self, id: Id) -> Result<Id, Error> {
        let root = self.ask(id)?;
        Ok(Id { number: self.record(&root, id.number)?.parent, when: id.when })
    }

    /// Checks [`READ`], [`WRITE`] and [`PASS`] for one file or folder.
    pub fn allowed(&mut self, who: Who, id: Id, want: u32) -> Result<(), Error> {
        let root = self.ask(id)?;
        let record = self.record(&root, id.number)?;
        if record.may(who, want) { Ok(()) } else { Err(Error::NotAllowed) }
    }

    // ---- Listing ----

    /// The first thing in a folder, in name order, or [`Id::NONE`] if it is empty.
    pub fn first(&mut self, who: Who, folder: Id) -> Result<Id, Error> {
        let root = self.ask(folder)?;
        let record = self.record(&root, folder.number)?;
        if record.kind != FOLDER {
            return Err(Error::NotFolder);
        }
        if !record.may(who, READ) {
            return Err(Error::NotAllowed);
        }
        let first = self.entry_after(&root, &entry_key(folder.number, b"", 0))?;
        Ok(Id { number: first, when: folder.when })
    }

    /// The one after `id` in the same folder, or [`Id::NONE`] if it was the last.
    pub fn next(&mut self, id: Id) -> Result<Id, Error> {
        let root = self.ask(id)?;
        Ok(Id { number: self.next_entry(&root, id.number)?, when: id.when })
    }

    pub(crate) fn next_entry(&mut self, root: &Pointer, id: u64) -> Result<u64, Error> {
        if id == Id::TOP.number {
            return Ok(0);
        }
        let record = self.record(root, id)?;
        let mut name = Name::new(b"");
        self.name_of(root, id, &mut name)?;
        self.entry_after(root, &entry_key(record.parent, name.bytes(), record.place + 1))
    }

    /// The first entry of a folder that is not lower than the key, or 0.
    pub(crate) fn entry_after(&mut self, root: &Pointer, key: &Key) -> Result<u64, Error> {
        match self.seek(root, key)? {
            Some(found) if found.item.id == key.id && found.item.kind == kind::ENTRY => {
                self.listed_id(root, &found)
            }
            _ => Ok(0),
        }
    }

    /// The id in an entry. The file must know the same folder and name, or a bad drive could
    /// lead in circles.
    fn listed_id(&mut self, root: &Pointer, entry: &Found) -> Result<u64, Error> {
        let id = self.entry_id(entry);
        let Some(found) = self.get_in(root, &record_key(id))? else { return Err(Error::Damaged) };
        let record = self.record_at(&found);
        let from = 4 * (found.item.value + RECORD_WORDS);
        let name = &self.blocks[found.frame as usize].bytes()[from..];
        let name = &name[..record.name_len as usize];
        let same = same_name(name, self.blocks[entry.frame as usize].item_name(&entry.item));
        let fits = record.parent == entry.item.id && record.place == entry.item.at && same;
        if fits { Ok(id) } else { Err(Error::Damaged) }
    }

    /// Visits everything in `top`: call it with `at` set to `top`, then with each result
    /// until it returns [`Id::NONE`]. A folder comes before what is in it. With `into`
    /// false, the contents of `at` are skipped.
    pub fn walk(&mut self, who: Who, top: Id, at: Id, into: bool) -> Result<Id, Error> {
        let root = self.ask(top)?;
        let mut here = at.number;
        if into {
            let record = self.record(&root, here)?;
            if record.kind == FOLDER {
                if !record.may(who, READ | PASS) {
                    return Err(Error::NotAllowed);
                }
                let first = self.entry_after(&root, &entry_key(here, b"", 0))?;
                if first != 0 {
                    if first == top.number {
                        return Err(Error::Damaged); // It would never end.
                    }
                    return Ok(Id { number: first, when: top.when });
                }
            }
        }
        for _ in 0..=DEPTH_MAX {
            if here == top.number || here == Id::TOP.number || here >= Id::BINS {
                return Ok(Id::NONE);
            }
            let next = self.next_entry(&root, here)?;
            if next != 0 {
                return Ok(Id { number: next, when: top.when });
            }
            here = self.record(&root, here)?.parent;
        }
        Err(Error::Damaged)
    }

    /// How many folders down from `top` something is. 0 for `top` itself.
    pub fn depth_below(&mut self, top: Id, id: Id) -> Result<usize, Error> {
        let root = self.ask(id)?;
        let mut at = id.number;
        for depth in 0..=DEPTH_MAX as usize {
            if at == top.number || at == Id::TOP.number || at >= Id::BINS {
                return Ok(depth);
            }
            at = self.record(&root, at)?.parent;
        }
        Err(Error::Damaged)
    }

    /// True if `id` is `top` or is somewhere inside it.
    pub fn is_inside(&mut self, id: Id, top: Id) -> Result<bool, Error> {
        let root = self.ask(id)?;
        if id.when != top.when {
            return Ok(false);
        }
        for one in [id, top] {
            match self.record(&root, one.number) {
                Err(Error::Gone) => return Ok(false),
                other => other?,
            };
        }
        let mut met = 0;
        match self.climb(&root, id.number, top.number, &mut met) {
            Ok(_) | Err(Error::Gone) => Ok(met != 0),
            Err(error) => Err(error),
        }
    }

    // ---- Contents ----

    /// Where a block of a file is in memory. `near` is where the last one was, so that the
    /// tree is only searched again when that does not help. Begin with [`Disk::nowhere`].
    pub(crate) fn find_contents(
        &mut self,
        root: &Pointer,
        id: Id,
        number: u64,
        near: &mut Near,
    ) -> Result<Piece, Error> {
        if id.when == 0 && near.pages != 0 {
            let frame = self.lookup(Kind::Page, id.number, number);
            if frame != NONE {
                self.frames[frame as usize].used_at = self.step;
                return Ok(Piece { frame, from: 0, count: BLOCK_BYTES as u32, fresh: 0 });
            }
        }
        if number < near.first || number >= near.end {
            *near = Near { pages: near.pages, ..self.look_near(root, id, number)? };
        }
        match near.kind {
            Near::INLINE => {
                Ok(Piece { frame: near.frame, from: 4 * near.value, count: near.bytes, fresh: 0 })
            }
            Near::BLOCKS => {
                let skip = number - near.first;
                let at = near.value as usize + 4 * skip as usize;
                let words = &self.blocks[near.frame as usize].words;
                let check = [words[at], words[at + 1], words[at + 2], words[at + 3]];
                let frame = self.data(near.addr + skip, &check)?;
                Ok(Piece { frame, from: 0, count: BLOCK_BYTES as u32, fresh: 0 })
            }
            _ => Ok(Piece { count: BLOCK_BYTES as u32, ..Piece::NONE }),
        }
    }

    pub(crate) fn nowhere(&self) -> Near {
        let pages = self.listed(list::PAGES) > 0 || self.active_runs() > 0;
        Near { pages: pages as u32, ..Near::NONE }
    }

    fn look_near(&mut self, root: &Pointer, id: Id, number: u64) -> Result<Near, Error> {
        let nothing = Near { first: number, end: number + 1, ..Near::NONE };
        let Some(found) = self.seek_back(root, &body_key(id.number, number + 1))? else {
            return Ok(nothing);
        };
        let Found { frame, item } = found;
        if item.id != id.number || item.kind != kind::BODY {
            return Ok(nothing);
        }
        let block = &self.blocks[frame as usize];
        let word = block.words[item.value];
        let near = if word & 0xff == 0 {
            let (value, bytes) = (item.value as u32 + 1, word >> 8);
            let (first, end) = (item.at, item.at + 1);
            Near { kind: Near::INLINE, frame, value, bytes, first, end, ..Near::NONE }
        } else {
            let body = Body::load(block, item.value);
            let (value, addr) = ((item.value + Body::WORDS) as u32, body.addr);
            let (first, end) = (item.at, item.at + body.count as u64);
            Near { kind: Near::BLOCKS, frame, value, first, end, addr, ..Near::NONE }
        };
        Ok(if number < near.end { near } else { nothing })
    }

    /// The frame with a block of contents.
    pub(crate) fn data(&mut self, addr: u64, check: &Sum) -> Result<u32, Error> {
        let mut frame = self.lookup(Kind::Data, addr, 0);
        if frame == NONE {
            frame = self.read_in(Kind::Data, (addr, 0), [addr, 0], *check, 0)?;
        }
        self.ready(frame)?;
        if !crate::hash::same(&self.frames[frame as usize].check, check) {
            return Err(Error::Damaged);
        }
        Ok(frame)
    }

    fn readable(&mut self, who: Who, root: &Pointer, id: Id) -> Result<Record, Error> {
        let record = self.record(root, id.number)?;
        if record.kind != FILE {
            return Err(self.wrong_kind(root, id.number, Error::IsFolder));
        }
        if record.may(who, READ) { Ok(record) } else { Err(Error::NotAllowed) }
    }

    /// Reads from `offset` and returns how many bytes there were. 0 means the end.
    pub fn read(&mut self, who: Who, id: Id, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        if out.len() > CALL_MAX {
            return Err(Error::TooBig);
        }
        let root = self.ask(id)?;
        let record = self.readable(who, &root, id)?;
        if offset >= record.size || out.is_empty() {
            return Ok(0);
        }
        let left = record.size - offset;
        let count = if left < out.len() as u64 { left as usize } else { out.len() };
        let mut pieces = [Piece::NONE; PIECES];
        let used = self.find_pieces(&root, id, offset, count, &mut pieces)?;
        let mut done = 0;
        for piece in &pieces[..used] {
            for i in 0..piece.count as usize {
                out[done + i] = if piece.frame == NONE {
                    0
                } else {
                    self.blocks[piece.frame as usize].bytes()[piece.from as usize + i]
                };
            }
            done += piece.count as usize;
        }
        Ok(count)
    }

    /// Like [`Disk::read`], but says where the contents are instead of copying them, so that
    /// many threads can do that. They have to be done before the next turn.
    pub fn plan_read(
        &mut self,
        who: Who,
        id: Id,
        offset: u64,
        count: usize,
        pieces: &mut [Piece],
    ) -> Result<usize, Error> {
        if count > CALL_MAX {
            return Err(Error::TooBig);
        }
        let root = self.ask(id)?;
        let record = self.readable(who, &root, id)?;
        if offset >= record.size {
            return Ok(0);
        }
        let left = record.size - offset;
        let count = if left < count as u64 { left as usize } else { count };
        self.find_pieces(&root, id, offset, count, pieces)
    }

    /// Blocks that are not in memory are all asked for at once. A block with inline contents
    /// can give two pieces: those, and zeros.
    fn find_pieces(
        &mut self,
        root: &Pointer,
        id: Id,
        offset: u64,
        count: usize,
        pieces: &mut [Piece],
    ) -> Result<usize, Error> {
        let (mut at, end) = (offset, offset + count as u64);
        let (mut used, mut near) = (0, self.nowhere());
        let mut waiting = Ok(0);
        while at < end {
            let (number, from) = (at / BLOCK_BYTES as u64, (at % BLOCK_BYTES as u64) as u32);
            let wanted = (end - at).min(BLOCK_BYTES as u64 - from as u64) as u32;
            at += wanted as u64;
            match self.find_contents(root, id, number, &mut near) {
                Ok(found) => {
                    let there = found.count.saturating_sub(from).min(wanted);
                    for (frame, from, count) in
                        [(found.frame, found.from + from, there), (NONE, 0, wanted - there)]
                    {
                        if count > 0 {
                            if used == pieces.len() {
                                return Err(Error::TooBig);
                            }
                            pieces[used] = Piece { frame, from, count, fresh: 0 };
                            used += 1;
                        }
                    }
                }
                // Without that part of the tree, nobody knows what to ask for next.
                Err(Error::Later) if number >= near.end => return Err(Error::Later),
                Err(Error::Later) => waiting = Err(Error::Later),
                Err(error) => return Err(error),
            }
        }
        waiting?;
        Ok(used)
    }

    /// Asks for a part of a file that will be read soon. `Later` if it is not even known yet
    /// where that is, so that it helps to ask again.
    pub fn read_ahead(&mut self, id: Id, offset: u64, count: usize) -> Result<(), Error> {
        let root = self.ask(id)?;
        let first = offset / BLOCK_BYTES as u64;
        let end = offset.saturating_add(count as u64).div_ceil(BLOCK_BYTES as u64);
        self.leaves_ahead(&root, &body_key(id.number, first))?;
        let mut near = self.nowhere();
        for number in first..end.min(first + crate::cache::OUTBOX as u64) {
            match self.find_contents(&root, id, number, &mut near) {
                Err(Error::Later) if number < near.end => {}
                other => other.map(|_| ())?,
            }
        }
        Ok(())
    }

    /// Finds a file that `who` may write to and that is not in the bin.
    fn writable(&mut self, who: Who, id: Id) -> Result<Record, Error> {
        if id.when != 0 {
            return Err(Error::ReadOnly);
        }
        let root = self.head.roots[FILES];
        let record = self.record(&root, id.number)?;
        if record.kind != FILE {
            return Err(self.wrong_kind(&root, id.number, Error::IsFolder));
        }
        self.climb(&root, id.number, 0, &mut 0)?;
        if record.may(who, WRITE) { Ok(record) } else { Err(Error::NotAllowed) }
    }

    /// Writes at `offset`, which can be at most the size of the file. Writes everything
    /// or, if there is not enough room, nothing.
    pub fn write(&mut self, who: Who, id: Id, offset: u64, data: &[u8]) -> Result<(), Error> {
        let mut pieces = [Piece::NONE; CALL_PAGES];
        let used = self.plan_write(who, id, offset, data.len(), &mut pieces)?;
        let mut done = 0;
        for piece in &pieces[..used] {
            let part = &data[done..done + piece.count as usize];
            fill(&mut self.blocks[piece.frame as usize], piece, part);
            done += piece.count as usize;
        }
        Ok(())
    }

    /// Like [`Disk::write`], but says where the contents belong instead of copying them, so
    /// that many threads can do that with [`fill`]. They have to be done before the next
    /// turn.
    pub fn plan_write(
        &mut self,
        who: Who,
        id: Id,
        offset: u64,
        count: usize,
        pieces: &mut [Piece],
    ) -> Result<usize, Error> {
        self.begin(NODES)?;
        let mut record = self.writable(who, id)?;
        if offset > record.size {
            return Err(Error::BadOffset);
        }
        if count > CALL_MAX || offset > SIZE_MAX - count as u64 {
            return Err(Error::TooBig);
        }
        if self.is_copied(id.number) {
            return Err(Error::Later);
        }
        let end = offset + count as u64;
        let (first, last) = (offset / BLOCK_BYTES as u64, end.div_ceil(BLOCK_BYTES as u64));
        let pages = if count == 0 { 0 } else { (last - first) as usize };
        if pages > pieces.len() {
            return Err(Error::TooBig);
        }
        self.check_room(pages as u64, 1)?;
        // First find everything that is needed. New frames are kept aside.
        let mut new = [NONE; CALL_PAGES];
        for i in 0..pages {
            let number = first + i as u64;
            let start = number * BLOCK_BYTES as u64;
            let from = offset.saturating_sub(start) as u32;
            let to = (end - start).min(BLOCK_BYTES as u64) as u32;
            pieces[i] = Piece { frame: NONE, from, count: to - from, fresh: 0 };
            match self.page_to_change(id, &record, number, from, to) {
                Ok(frame) => new[i] = frame,
                Err(error) => {
                    self.put_aside(&new[..i]);
                    return Err(error);
                }
            }
        }
        self.enter();
        for i in 0..pages {
            let number = first + i as u64;
            if new[i] == NONE {
                pieces[i].frame = self.lookup(Kind::Page, id.number, number);
            } else {
                pieces[i].fresh = self.frames[new[i] as usize].tree;
                pieces[i].frame = new[i];
                self.add_page(new[i], id.number, number);
            }
        }
        if end > record.size {
            record.size = end;
        }
        self.note_change(&mut record);
        self.save_record(id.number, &record)?;
        self.leave();
        Ok(pages)
    }

    /// Gets a block of a file ready to be changed from byte `from` up to `to`. Returns
    /// [`NONE`] if it is changed already, or a new frame with the old contents. Its `tree`
    /// is 1 if there are none worth keeping.
    fn page_to_change(
        &mut self,
        id: Id,
        record: &Record,
        number: u64,
        from: u32,
        to: u32,
    ) -> Result<u32, Error> {
        let frame = self.lookup(Kind::Page, id.number, number);
        if frame != NONE {
            let this = &mut self.frames[frame as usize];
            this.used_at = self.step;
            return if this.phase == Phase::Dirty { Ok(NONE) } else { Err(Error::Later) };
        }
        let start = number * BLOCK_BYTES as u64;
        let old = record.size.saturating_sub(start).min(BLOCK_BYTES as u64) as u32;
        let mut source = Piece::NONE;
        let keeps = old > 0 && (from > 0 || to < old);
        if keeps {
            let root = self.head.roots[FILES];
            let mut near = self.nowhere();
            source = self.find_contents(&root, id, number, &mut near)?;
        }
        let frame = self.grab()?;
        self.frames[frame as usize].tree = !keeps as u32;
        if keeps {
            self.blocks[frame as usize].clear();
            if source.frame != NONE {
                // Contents always begin at a whole word, and are followed by zeros.
                for i in 0..source.count.div_ceil(4) as usize {
                    let word =
                        self.blocks[source.frame as usize].words[source.from as usize / 4 + i];
                    self.blocks[frame as usize].words[i] = word;
                }
            }
        }
        Ok(frame)
    }

    /// Gives back frames that were not needed after all.
    fn put_aside(&mut self, frames: &[u32]) {
        for &frame in frames {
            if frame != NONE {
                self.let_go(frame);
            }
        }
    }

    fn add_page(&mut self, frame: u32, file: u64, number: u64) {
        self.set_key(frame, Kind::Page, file, number);
        let this = &mut self.frames[frame as usize];
        (this.phase, this.tree) = (Phase::Dirty, 0);
        self.push(list::PAGES, frame);
    }

    /// True if a write of this many bytes to a new file would fit now.
    pub fn fits(&self, bytes: u64) -> bool {
        let blocks = bytes.div_ceil(BLOCK_BYTES as u64);
        blocks + blocks / 16 + 128 < self.usage().free
    }

    /// Makes a file shorter.
    pub fn cut_to(&mut self, who: Who, id: Id, size: u64) -> Result<(), Error> {
        self.begin(NODES)?;
        let mut record = self.writable(who, id)?;
        if size > record.size {
            return Err(Error::BadOffset);
        }
        self.check_room(1, 2)?;
        if self.is_moving(id.number) || self.is_copied(id.number) {
            return Err(Error::Later);
        }
        self.look(FILES, &entry_key(Id::DOOMED, b"", id.number))?;
        let (number, rest) = (size / BLOCK_BYTES as u64, size % BLOCK_BYTES as u64);
        let keep = size.div_ceil(BLOCK_BYTES as u64);
        let had = record.size.div_ceil(BLOCK_BYTES as u64);
        // What is after the end is always zero, so that a longer file never shows it again.
        let mut frame = NONE;
        if rest > 0 && size < record.size {
            frame = self.page_to_change(id, &record, number, 0, 0)?;
        }
        self.enter();
        if rest > 0 && size < record.size {
            if frame == NONE {
                frame = self.lookup(Kind::Page, id.number, number);
            } else {
                self.add_page(frame, id.number, number);
            }
            self.blocks[frame as usize].clear_from(rest as usize);
        }
        self.forget_pages_from(id.number, keep);
        if had > keep {
            record.trail = record.trail.max(had);
            self.add_entry(Id::DOOMED, b"", id.number, id.number, TRIM)?;
            (self.cleaning, self.doomed_from) = (1, 0);
        }
        record.size = size;
        self.note_change(&mut record);
        self.save_record(id.number, &record)?;
        self.leave();
        Ok(())
    }

    /// Makes a file longer, with zeros. They take no space.
    pub fn grow_to(&mut self, who: Who, id: Id, size: u64) -> Result<(), Error> {
        self.begin(NODES)?;
        let mut record = self.writable(who, id)?;
        if size < record.size {
            return Err(Error::BadOffset);
        }
        if size > SIZE_MAX {
            return Err(Error::TooBig);
        }
        self.check_room(0, 1)?;
        if record.trail != 0 || self.is_copied(id.number) {
            if self.not_cleared == Error::Damaged as u32 && !self.is_copied(id.number) {
                return Err(Error::Damaged);
            }
            // Old contents after the end have to go first. If nothing is going to clear them
            // away, the drive is not as this program left it.
            let trim = entry_key(Id::DOOMED, b"", id.number);
            if record.trail != 0 && self.get(FILES, &trim)?.is_none() {
                return Err(Error::Damaged);
            }
            (self.cleaning, self.doomed_from) = (1, 0);
            return Err(Error::Later);
        }
        self.enter();
        record.size = size;
        self.note_change(&mut record);
        self.save_record(id.number, &record)?;
        self.leave();
        Ok(())
    }

    // ---- Space ----

    /// Blocks that only cleaning up may use. Without them, a full drive could not even
    /// delete anything, because that writes new nodes too.
    pub(crate) fn kept_back(&self) -> u64 {
        (self.head.blocks / 64).clamp(256, 1 << 18)
    }

    /// Checks that `blocks` new ones fit. `share` says how much of what is kept back has to
    /// be left: all (1) for new things, half (2) for deleting, a quarter (4) for clearing
    /// away.
    pub(crate) fn check_room(&mut self, blocks: u64, share: u64) -> Result<(), Error> {
        // What is changed already needs room too, with the nodes above it.
        let waiting = 4 * self.listed(list::PAGES) as u64;
        let needed = blocks + waiting + 64 + self.kept_back() / share;
        if self.head.free >= needed + self.held {
            return Ok(());
        }
        // Saving gives back what was freed, and shows what is really needed.
        let hope = self.held > 0 || self.release_count > 0 || waiting > 0;
        // Others can wait for what is being cleared away, but not clearing away itself.
        if hope || (self.cleaning != 0 && share < 4) {
            self.want_save |= hope as u32;
            return Err(Error::Later);
        }
        Err(Error::DiskFull)
    }

    // ---- Adding, moving and removing ----

    pub(crate) fn put_record(
        &mut self,
        id: u64,
        record: &Record,
        name: &[u8],
    ) -> Result<(), Error> {
        let words = RECORD_WORDS + name.len().div_ceil(4);
        let (frame, at) = self.put(FILES, &record_key(id), words)?;
        let block = &mut self.blocks[frame as usize];
        Record { name_len: name.len() as u32, ..*record }.store(block, at);
        for i in RECORD_WORDS..words {
            block.words[at + i] = 0;
        }
        let from = 4 * (at + RECORD_WORDS);
        crate::block::copy(&mut block.bytes_mut()[from..], name);
        Ok(())
    }

    /// Writes a record back. The name stays.
    pub(crate) fn save_record(&mut self, id: u64, record: &Record) -> Result<(), Error> {
        let words = RECORD_WORDS + record.name_len.div_ceil(4) as usize;
        let (frame, at) = self.put(FILES, &record_key(id), words)?;
        record.store(&mut self.blocks[frame as usize], at);
        Ok(())
    }

    pub(crate) fn add_entry(
        &mut self,
        folder: u64,
        name: &[u8],
        place: u64,
        id: u64,
        kind: u32,
    ) -> Result<(), Error> {
        let (frame, at) = self.put(FILES, &entry_key(folder, name, place), 3)?;
        self.blocks[frame as usize].set_long(at, id);
        self.blocks[frame as usize].words[at + 2] = kind;
        Ok(())
    }

    pub(crate) fn note_change(&mut self, record: &mut Record) {
        self.head.changes += 1;
        record.changed = self.now;
        record.version = self.head.changes;
    }

    /// Something was added to a folder or taken out.
    pub(crate) fn note_folder(&mut self, id: u64) -> Result<(), Error> {
        if id >= Id::BINS || id == Id::DOOMED {
            self.head.changes += 1;
            return Ok(());
        }
        let root = self.head.roots[FILES];
        let mut record = self.record(&root, id)?;
        self.note_change(&mut record);
        self.save_record(id, &record)
    }

    /// Makes sure that each folder from this one up knows how deep it is below it. `nodes`
    /// counts the folders that have to change, without changing them if `change` is 0.
    pub(crate) fn raise(&mut self, folder: u64, below: u32, change: u32) -> Result<u32, Error> {
        let (mut at, mut below, mut count) = (folder, below, 0);
        while below <= DEPTH_MAX {
            // A copy that is being made is in the hidden folder.
            let Some(mut record) = self.any_record(at)? else { return Err(Error::Damaged) };
            if record.below < below {
                count += 1;
                if change != 0 {
                    record.below = below;
                    self.save_record(at, &record)?;
                }
            }
            if at == Id::TOP.number || record.parent == Id::DOOMED {
                break;
            }
            (at, below) = (record.parent, below + 1);
        }
        Ok(count)
    }

    /// How many levels are below something that goes into a folder `depth` levels deep.
    /// What a folder says is only a limit, because nothing is counted again when things
    /// leave it. So if it says too many, they are counted, over several calls.
    pub(crate) fn height(&mut self, id: Id, record: &Record, depth: u32) -> Result<u32, Error> {
        if depth >= DEPTH_MAX {
            return Err(Error::PathTooLong);
        }
        let room = DEPTH_MAX - depth - 1;
        if record.below <= room {
            return Ok(record.below);
        }
        let changes = self.head.changes;
        if self.count.top != id || self.count.changes != changes {
            // Begin again, but not for ever if other programs change things all the time.
            let tries = if self.count.top == id { self.count.tries + 1 } else { 0 };
            self.count = Count { top: id, at: id, changes, most: 0, tries };
        }
        for step in 0..COUNT_STEPS {
            let Count { at, most, tries, .. } = self.count;
            if !at.exists() || most > room || tries > COUNT_TRIES {
                if at.exists() || most > room {
                    return Err(Error::PathTooLong);
                }
                // What the caller has looked at may be forgotten by now, so it begins again.
                return if step == 0 { Ok(most) } else { Err(Error::Later) };
            }
            let next = self.walk(Who { user: ADMIN, group: ADMIN }, id, at, true)?;
            if next.exists() {
                self.count.most = most.max(self.depth_below(id, next)? as u32);
            }
            self.count.at = next;
        }
        Err(Error::Later)
    }

    /// How deep a folder is, and how many folders [`Disk::raise`] would have to change. One
    /// way up for both.
    fn rise(&mut self, root: &Pointer, folder: u64, below: u32) -> Result<(u32, u32), Error> {
        let (mut at, mut lacking) = (folder, 0);
        for depth in 0..=DEPTH_MAX {
            let Some(found) = self.get_in(root, &record_key(at))? else {
                return Err(Error::Damaged);
            };
            let record = self.record_at(&found);
            lacking += (record.below < below + depth) as u32;
            if at == Id::TOP.number {
                return Ok((depth, lacking));
            }
            if record.parent >= Id::BINS || record.parent == Id::DOOMED {
                return Err(Error::Gone);
            }
            at = record.parent;
        }
        Err(Error::Damaged)
    }

    /// Enough new nodes for changing the folders above too.
    pub(crate) fn room_to_raise(&mut self, folder: u64, below: u32) -> Result<(), Error> {
        let count = self.raise(folder, below, 0)?;
        if count > 4 { self.have_room(NODES + 2 * count) } else { Ok(()) }
    }

    /// Creates an empty file or folder: `kind` is [`FILE`] or [`FOLDER`].
    pub fn create(&mut self, who: Who, folder: Id, name: &[u8], kind: u32) -> Result<Id, Error> {
        if folder.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.begin(NODES)?;
        let root = self.head.roots[FILES];
        let mut parent = self.record(&root, folder.number)?;
        if parent.kind != FOLDER {
            return Err(self.wrong_kind(&root, folder.number, Error::NotFolder));
        }
        let (depth, lacking) = self.rise(&root, folder.number, 1)?;
        check_name(name)?;
        if !parent.may(who, WRITE | PASS) {
            return Err(Error::NotAllowed);
        }
        if self.entry(&root, folder.number, name)?.exists() {
            return Err(Error::Exists);
        }
        if depth >= DEPTH_MAX {
            return Err(Error::PathTooLong);
        }
        self.check_room(16, 1)?;
        if lacking > 4 {
            self.have_room(NODES + 2 * lacking)?;
        }
        let name = real_name(folder.number, name);
        let id = self.head.next_id;
        self.look(FILES, &record_key(id))?;
        self.enter();
        self.head.next_id += 1;
        self.head.entries += 1;
        self.head.changes += 1;
        let record = Record {
            kind,
            mode: if kind == FOLDER { 0o755 } else { 0o644 },
            owner: who.user,
            group: who.group,
            parent: folder.number,
            created: self.now,
            changed: self.now,
            version: self.head.changes,
            ..Record::EMPTY
        };
        self.put_record(id, &record, name)?;
        self.add_entry(folder.number, name, 0, id, kind)?;
        if lacking > 0 {
            self.raise(folder.number, 1, 1)?;
            self.note_folder(folder.number)?;
        } else {
            self.note_change(&mut parent);
            self.save_record(folder.number, &parent)?;
        }
        self.leave();
        Ok(Id::now(id))
    }

    /// Checks that `who` may take something out of the folder it is in.
    fn check_takeable(&mut self, who: Who, id: u64, record: &Record) -> Result<(), Error> {
        if id == Id::TOP.number {
            return Err(Error::NotAllowed);
        }
        if who.user == ADMIN {
            return Ok(());
        }
        let allowed = if record.parent >= Id::BINS {
            who.user == record.deleted_by
        } else {
            let root = self.head.roots[FILES];
            let folder = self.record(&root, record.parent)?;
            let sticky = folder.mode & STICKY != 0;
            folder.may(who, WRITE | PASS)
                && (!sticky || who.user == record.owner || who.user == folder.owner)
        };
        if allowed { Ok(()) } else { Err(Error::NotAllowed) }
    }

    /// Deletes a file or an empty folder for good. Also works on things in the bin.
    pub fn remove(&mut self, who: Who, id: Id) -> Result<(), Error> {
        if id.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.begin(NODES)?;
        let root = self.head.roots[FILES];
        let record = self.known(&root, id.number)?;
        self.check_takeable(who, id.number, &record)?;
        if self.entry_after(&root, &entry_key(id.number, b"", 0))? != 0 {
            return Err(Error::NotEmpty);
        }
        self.check_room(16, 2)?;
        let mut name = Name::new(b"");
        self.name_of(&root, id.number, &mut name)?;
        self.look_at_place(record.parent, name.bytes(), record.place)?;
        self.look(FILES, &entry_key(Id::DOOMED, b"", id.number))?;
        self.enter();
        self.discard(id.number, &record, name.bytes())?;
        self.leave();
        Ok(())
    }

    fn look_at_place(&mut self, folder: u64, name: &[u8], place: u64) -> Result<(), Error> {
        self.look(FILES, &entry_key(folder, name, place))?;
        if folder < Id::BINS && folder != Id::DOOMED {
            self.look(FILES, &record_key(folder))?;
        }
        Ok(())
    }

    /// Takes something out of its folder. What it consists of is cleared away later.
    fn discard(&mut self, id: u64, record: &Record, name: &[u8]) -> Result<(), Error> {
        self.remove_entry(record, name)?;
        self.add_entry(Id::DOOMED, b"", id, id, REMOVE)?;
        let gone = Record { parent: Id::DOOMED, place: id, ..*record };
        self.put_record(id, &gone, b"")?;
        self.head.entries = self.head.entries.saturating_sub(1);
        (self.cleaning, self.doomed_from) = (1, 0);
        Ok(())
    }

    fn remove_entry(&mut self, record: &Record, name: &[u8]) -> Result<(), Error> {
        self.take_out(FILES, &entry_key(record.parent, name, record.place))?;
        self.note_folder(record.parent)
    }

    /// Moves something to a folder under a name, which may be its own. With `replace`,
    /// a file that is in the way is deleted. Folders are never replaced.
    pub fn move_to(
        &mut self,
        who: Who,
        id: Id,
        folder: Id,
        name: &[u8],
        replace: bool,
    ) -> Result<(), Error> {
        if id.when != 0 || folder.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.begin(NODES)?;
        let root = self.head.roots[FILES];
        self.climb(&root, id.number, 0, &mut 0)?;
        self.place(who, id.number, folder, name, replace)
    }

    /// The shared part of moving and restoring.
    fn place(
        &mut self,
        who: Who,
        id: u64,
        folder: Id,
        name: &[u8],
        replace: bool,
    ) -> Result<(), Error> {
        let root = self.head.roots[FILES];
        let record = self.record(&root, id)?;
        let (parent, _) = self.live_folder(&root, folder.number)?;
        check_name(name)?;
        self.check_takeable(who, id, &record)?;
        if !parent.may(who, WRITE | PASS) {
            return Err(Error::NotAllowed);
        }
        let mut met = 0;
        let depth = self.climb(&root, folder.number, id, &mut met)?;
        if met != 0 {
            return Err(Error::IntoItself);
        }
        // Linux also asks for this, because the folder's own `..` changes.
        let is_folder = record.kind == FOLDER;
        let moves = folder.number != record.parent && record.parent < Id::BINS;
        if is_folder && moves && !record.may(who, WRITE) {
            return Err(Error::NotAllowed);
        }
        let found = self.entry(&root, folder.number, name)?.number;
        let in_the_way = found != 0 && found != id;
        let mut other = Record::EMPTY;
        let mut other_name = Name::new(b"");
        if in_the_way {
            if !replace {
                return Err(Error::Exists);
            }
            other = self.record(&root, found)?;
            if other.kind == FOLDER {
                return Err(Error::IsFolder);
            }
            if is_folder {
                return Err(Error::NotFolder);
            }
            self.check_takeable(who, found, &other)?;
            self.name_of(&root, found, &mut other_name)?;
            self.look_at_place(folder.number, other_name.bytes(), 0)?;
            self.look(FILES, &entry_key(Id::DOOMED, b"", found))?;
        }
        let below = self.height(Id::now(id), &record, depth)?;
        let record = Record { below, ..record };
        self.check_room(16, 1)?;
        self.room_to_raise(folder.number, 1 + record.below)?;
        let name = real_name(folder.number, name);
        let mut old_name = Name::new(b"");
        self.name_of(&root, id, &mut old_name)?;
        self.look_at_place(record.parent, old_name.bytes(), record.place)?;
        self.enter();
        if in_the_way {
            self.discard(found, &other, other_name.bytes())?;
        }
        self.remove_entry(&record, old_name.bytes())?;
        let moved = Record { parent: folder.number, place: 0, ..record };
        self.put_record(id, &moved, name)?;
        self.add_entry(folder.number, name, 0, id, record.kind)?;
        self.raise(folder.number, 1 + record.below, 1)?;
        self.note_folder(folder.number)?;
        self.leave();
        Ok(())
    }

    pub fn set_mode(&mut self, who: Who, id: Id, mode: u32) -> Result<(), Error> {
        let mut record = self.record_to_change(id)?;
        if mode > STICKY | 0o777 {
            return Err(Error::BadMode);
        }
        if who.user != ADMIN && who.user != record.owner {
            return Err(Error::NotAllowed);
        }
        record.mode = mode;
        self.change_record(id, &record)
    }

    /// Gives a file to someone else. As on Linux, only user 0 may do this.
    pub fn set_owner(&mut self, who: Who, id: Id, owner: Who) -> Result<(), Error> {
        let mut record = self.record_to_change(id)?;
        if who.user != ADMIN {
            return Err(Error::NotAllowed);
        }
        (record.owner, record.group) = (owner.user, owner.group);
        self.change_record(id, &record)
    }

    /// Sets the change time to now.
    pub fn touch(&mut self, who: Who, id: Id) -> Result<(), Error> {
        let mut record = self.record_to_change(id)?;
        if who.user != record.owner && !record.may(who, WRITE) {
            return Err(Error::NotAllowed);
        }
        record.changed = self.now;
        record.version = self.head.changes + 1;
        self.change_record(id, &record)
    }

    fn record_to_change(&mut self, id: Id) -> Result<Record, Error> {
        if id.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.begin(NODES)?;
        let root = self.head.roots[FILES];
        self.known(&root, id.number)
    }

    fn change_record(&mut self, id: Id, record: &Record) -> Result<(), Error> {
        self.check_room(16, 2)?;
        self.enter();
        self.head.changes += 1;
        self.save_record(id.number, record)?;
        self.leave();
        Ok(())
    }

    // ---- Recycle Bin ----

    /// Puts a file, or a folder with everything in it, in the Recycle Bin. It still takes up
    /// space there.
    pub fn recycle(&mut self, who: Who, id: Id) -> Result<(), Error> {
        if id.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.begin(NODES)?;
        let root = self.head.roots[FILES];
        self.climb(&root, id.number, 0, &mut 0)?;
        let record = self.record(&root, id.number)?;
        self.check_takeable(who, id.number, &record)?;
        if record.kind == FOLDER && !record.may(who, WRITE) {
            return Err(Error::NotAllowed);
        }
        self.check_room(16, 2)?;
        let mut name = Name::new(b"");
        self.name_of(&root, id.number, &mut name)?;
        let bin = Id::BINS + who.user as u64;
        let place = self.head.next_serial;
        self.look_at_place(record.parent, name.bytes(), record.place)?;
        self.look_at_place(bin, name.bytes(), place)?;
        self.enter();
        self.head.next_serial += 1;
        self.remove_entry(&record, name.bytes())?;
        self.add_entry(bin, name.bytes(), place, id.number, record.kind)?;
        self.note_folder(bin)?;
        let binned = Record {
            parent: bin,
            place,
            old_parent: record.parent,
            deleted_by: who.user,
            deleted_at: self.now,
            ..record
        };
        self.save_record(id.number, &binned)?;
        self.leave();
        Ok(())
    }

    /// Puts something back where it was deleted from, under the name it had.
    pub fn restore(&mut self, who: Who, id: Id) -> Result<(), Error> {
        let record = self.begin_restore(id)?;
        let root = self.head.roots[FILES];
        match self.live_folder(&root, record.old_parent) {
            Err(Error::Gone) | Err(Error::NotFolder) => return Err(Error::OldFolderGone),
            other => other?,
        };
        let mut name = Name::new(b"");
        self.name_of(&root, id.number, &mut name)?;
        self.place(who, id.number, Id::now(record.old_parent), name.bytes(), false)
    }

    /// Takes something out of the bin to a folder and name of your choice.
    pub fn restore_to(&mut self, who: Who, id: Id, folder: Id, name: &[u8]) -> Result<(), Error> {
        self.begin_restore(id)?;
        if folder.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.place(who, id.number, folder, name, false)
    }

    fn begin_restore(&mut self, id: Id) -> Result<Record, Error> {
        if id.when != 0 {
            return Err(Error::ReadOnly);
        }
        self.begin(NODES)?;
        let root = self.head.roots[FILES];
        let record = self.record(&root, id.number)?;
        if record.parent >= Id::BINS { Ok(record) } else { Err(Error::NotFound) }
    }

    /// The first thing that `who` has put in the bin, in name order, or [`Id::NONE`]. User 0
    /// sees what everybody has put there, one person after the other.
    pub fn first_in_bin(&mut self, who: Who) -> Result<Id, Error> {
        let root = self.ask(Id::TOP)?;
        self.binned(who, &root, &entry_key(Id::BINS + who.user as u64, b"", 0))
    }

    pub fn next_in_bin(&mut self, who: Who, id: Id) -> Result<Id, Error> {
        let root = self.ask(id)?;
        let record = match self.record(&root, id.number) {
            Ok(record) if record.parent >= Id::BINS => record,
            Ok(_) | Err(Error::Gone) => return Ok(Id::NONE),
            Err(error) => return Err(error),
        };
        let mut name = Name::new(b"");
        self.name_of(&root, id.number, &mut name)?;
        self.binned(who, &root, &entry_key(record.parent, name.bytes(), record.place + 1))
    }

    fn binned(&mut self, who: Who, root: &Pointer, key: &Key) -> Result<Id, Error> {
        match self.seek(root, key)? {
            Some(found)
                if found.item.kind == kind::ENTRY
                    && (found.item.id == key.id
                        || (who.user == ADMIN && found.item.id >= Id::BINS)) =>
            {
                Ok(Id::now(self.listed_id(root, &found)?))
            }
            _ => Ok(Id::NONE),
        }
    }

    // ---- Where contents are ----

    /// Brings everything into memory that [`Disk::clear_range`] needs.
    pub(crate) fn look_at_range(&mut self, file: u64, first: u64, count: u32) -> Result<(), Error> {
        let root = self.head.roots[FILES];
        let end = first + count as u64;
        let few = 4 + count as usize;
        // The first block may be in the middle of an item.
        let mut empty = true;
        if let Some(found) = self.seek_back(&root, &body_key(file, first + 1))?
            && found.item.id == file
            && found.item.kind == kind::BODY
        {
            empty = found.item.at + crate::node::RUN as u64 <= first;
            self.look_wide(FILES, &body_key(file, found.item.at), few)?;
        }
        if empty {
            // Most often there is nothing yet, and nothing has to be removed.
            let next = self.seek(&root, &body_key(file, first))?;
            let other = |item: &Item| item.id != file || item.kind != kind::BODY || item.at >= end;
            if next.is_none_or(|found| other(&found.item)) {
                self.seek_back(&root, &body_key(file, end))?;
                return Ok(());
            }
        }
        // What comes before it is looked at when the range is empty.
        self.seek_back(&root, &body_key(file, first))?;
        self.look_wide(FILES, &body_key(file, first), few)?;
        self.look_wide(FILES, &body_key(file, end), few)?;
        let mut at = first;
        while at < end {
            match self.seek(&root, &body_key(file, at))? {
                Some(found)
                    if found.item.id == file
                        && found.item.kind == kind::BODY
                        && found.item.at < end =>
                {
                    self.look_wide(FILES, &body_key(file, found.item.at), few)?;
                    at = found.item.at + 1;
                }
                _ => break,
            }
        }
        Ok(())
    }

    /// Forgets where some blocks of a file are. The blocks are released.
    pub(crate) fn clear_range(&mut self, file: u64, first: u64, count: u32) -> Result<(), Error> {
        let end = first + count as u64;
        loop {
            // The last item that begins before the end. It is the one that has to go.
            let root = self.head.roots[FILES];
            let Some(found) = self.seek_back(&root, &body_key(file, end))? else { return Ok(()) };
            let Found { frame, item } = found;
            if item.id != file || item.kind != kind::BODY {
                return Ok(());
            }
            let key = body_key(file, item.at);
            if self.blocks[frame as usize].words[item.value] & 0xff == 0 {
                if item.at < first {
                    return Ok(());
                }
                self.take_out(FILES, &key)?;
                continue;
            }
            let body = Body::load(&self.blocks[frame as usize], item.value);
            let last = item.at + body.count as u64;
            if last <= first {
                return Ok(());
            }
            if last > end {
                self.split_body(file, item.at, end)?;
                continue;
            }
            let from = item.at.max(first);
            let keep = (from - item.at) as u32;
            self.release(Release {
                a: body.addr + keep as u64,
                b: 0,
                birth: body.birth,
                count: body.count - keep,
                own: 0,
            });
            if keep == 0 {
                self.take_out(FILES, &key)?;
            } else {
                self.shorten_body(&key, keep)?;
                return Ok(());
            }
        }
    }

    /// Cuts an item in two, so that the second one begins at block `at`.
    fn split_body(&mut self, file: u64, start: u64, at: u64) -> Result<(), Error> {
        let key = body_key(file, start);
        let Some(Found { frame, item }) = self.get(FILES, &key)? else {
            return Err(Error::Stopped);
        };
        let body = Body::load(&self.blocks[frame as usize], item.value);
        let keep = (at - start) as u32;
        let rest = body.count - keep;
        let (to, place) = self.put(FILES, &body_key(file, at), Body::WORDS + 4 * rest as usize)?;
        // The first one may have moved.
        let Some(Found { frame, item }) = self.get(FILES, &key)? else {
            return Err(Error::Stopped);
        };
        let from = item.value + Body::WORDS + 4 * keep as usize;
        for i in 0..4 * rest as usize {
            let word = self.blocks[frame as usize].words[from + i];
            self.blocks[to as usize].words[place + Body::WORDS + i] = word;
        }
        let second = Body {
            count: rest,
            addr: body.addr + keep as u64,
            unique: body.unique.wrapping_add(keep as u64),
            ..body
        };
        second.store(&mut self.blocks[to as usize], place);
        self.shorten_body(&key, keep)
    }

    /// Leaves only the first blocks of an item.
    fn shorten_body(&mut self, key: &Key, keep: u32) -> Result<(), Error> {
        let Some(Found { frame, item }) = self.get(FILES, key)? else {
            return Err(Error::Stopped);
        };
        let mut sums = [0; 4 * crate::node::RUN];
        let body = Body::load(&self.blocks[frame as usize], item.value);
        let words = 4 * keep as usize;
        for (i, word) in sums.iter_mut().enumerate().take(words) {
            *word = self.blocks[frame as usize].words[item.value + Body::WORDS + i];
        }
        let (frame, at) = self.put(FILES, key, Body::WORDS + words)?;
        Body { count: keep, ..body }.store(&mut self.blocks[frame as usize], at);
        for (i, word) in sums.iter().enumerate().take(words) {
            self.blocks[frame as usize].words[at + Body::WORDS + i] = *word;
        }
        Ok(())
    }

    /// Releases all contents in a leaf that were born after a save.
    pub(crate) fn release_bodies(&mut self, frame: u32, after: u64) {
        for slot in 0..self.blocks[frame as usize].count() {
            let item = self.blocks[frame as usize].item(slot);
            if item.kind != kind::BODY {
                continue;
            }
            let block = &self.blocks[frame as usize];
            if block.words[item.value] & 0xff == 0 {
                continue;
            }
            let Body { addr, birth, count, .. } = Body::load(block, item.value);
            if birth > after {
                self.release(Release { a: addr, b: 0, birth, count, own: 1 });
            }
        }
    }
}

/// Copies contents into a frame from [`Disk::plan_write`], and zeroes the rest if it is
/// new. The frame belongs to one piece only, so many threads can do this at once.
pub fn fill(block: &mut Block, piece: &Piece, data: &[u8]) {
    let (from, count) = (piece.from as usize, piece.count as usize);
    if piece.fresh != 0 {
        let mut word = 0;
        while word < from.div_ceil(4) {
            block.words[word] = 0;
            word += 1;
        }
        block.clear_from(from + count);
    }
    let mut i = 0;
    if from.is_multiple_of(4) {
        // Whole words first, because that is much quicker.
        while i + 4 <= count {
            let word = data[i] as u32
                | (data[i + 1] as u32) << 8
                | (data[i + 2] as u32) << 16
                | (data[i + 3] as u32) << 24;
            block.words[(from + i) / 4] = word;
            i += 4;
        }
    }
    while i < count {
        block.bytes_mut()[from + i] = data[i];
        i += 1;
    }
}

const _: () = assert!(INLINE < BLOCK_BYTES && DEPTH_MAX as usize * 2 + 64 <= crate::map::STOCK);
