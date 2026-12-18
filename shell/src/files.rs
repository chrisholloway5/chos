//! The file tree: folders, files, permissions and the Recycle Bin.
//!
//! It is kept in memory for now. Phase 6 puts it on a drive.
//!
//! # Paths
//!
//! There is one tree, and both ways of writing a path reach the same file:
//!
//! | Linux style | Windows style |
//! |---|---|
//! | `/` | `C:\` |
//! | `/home/me/notes.txt` | `C:\Users\me\notes.txt` |
//! | `/tmp` | `C:\tmp` |
//!
//! - `/` and `\` mean the same, and can be mixed.
//! - `C:` is the only drive. `C:notes.txt` starts from the current folder, as on Windows.
//! - In the top folder, the name `Users` means `home`. That is the only special name.
//! - `..` in the top folder stays there.
//! - Names keep the capitals they were given, but `Notes.txt` and `notes.txt` are the
//!   same file, as on Windows. Only A to Z count as having capitals.
//! - A name cannot contain what Windows forbids (`/ \ : * ? " < > |`) or end with a
//!   dot or a space, so that every file works in both worlds.
//!
//! # Permissions
//!
//! These follow Linux. Passing through a folder needs `x`, listing it needs `r`, and
//! adding, renaming or deleting anything in it needs `w` and `x`. In a folder with the
//! `t` bit, such as `/tmp`, people can only remove their own things. User 0 may do
//! everything. Each function checks the permissions itself, so no caller can forget.

use crate::accounts::Accounts;
use crate::text::{Text, copy, decode, is_letter, is_separator, lower, order, same, same_word};

/// How many files and folders there can be, counting the top folder and the bin.
pub const ENTRIES: usize = 256;
/// The longest name, in bytes.
pub const NAME_MAX: usize = 64;
/// The longest path, in bytes, written Linux style. Nothing can be placed deeper.
pub const PATH_MAX: usize = 512;
/// Room for any path in either style: `C:` and `Users` need three bytes more.
pub const PATH_TEXT: usize = PATH_MAX + 4;
/// Contents are stored in blocks. A small file still takes a whole one. There is room for
/// several pictures as large as the screen.
pub const BLOCK: usize = 16 * 1024;
/// In the tests of this crate there are few, so that random events often fill the disk.
pub const BLOCKS: usize = if cfg!(test) { 128 } else { 8192 };
/// The most text that a program keeps in one piece. A file can be larger than this, but
/// then it is not opened as text.
pub const TEXT_MAX: usize = 256 * 1024;

/// Permission bits for [`Files::allowed`].
pub const READ: u32 = 4;
pub const WRITE: u32 = 2;
pub const PASS: u32 = 1;
/// The `t` bit of a mode.
pub const STICKY: u32 = 0o1000;

/// The user who may do everything.
pub const ADMIN: u32 = 0;

const ROOT: usize = 0;
const BIN: usize = 1;
const NO_ENTRY: u16 = u16::MAX;

const FREE: u32 = 0;
pub const FOLDER: u32 = 1;
pub const FILE: u32 = 2;

/// Who is asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Who {
    pub user: u32,
    pub group: u32,
}

/// Names a file or folder. It follows the file when that is moved or renamed, and
/// stops working when it is deleted, even if the space is used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Id {
    index: u32,
    generation: u32,
}

impl Id {
    /// Nothing. Never valid, because entries start at generation 1.
    pub const NONE: Id = Id { index: 0, generation: 0 };
    /// The top folder.
    pub const TOP: Id = Id { index: ROOT as u32, generation: 1 };

    pub fn exists(self) -> bool {
        self.generation != 0
    }

    /// A short number for lists. It can mean another file after this one is deleted.
    pub fn number(self) -> u32 {
        self.index
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Error {
    NotFound = 1,
    NotFolder,
    IsFolder,
    Exists,
    NotAllowed,
    BadName,
    NameTooLong,
    PathTooLong,
    /// There is no room for more contents.
    DiskFull,
    /// There is no room for another file or folder.
    TooManyFiles,
    NotEmpty,
    /// A folder cannot be put inside itself.
    IntoItself,
    /// The file was deleted while something was still using it.
    Gone,
    NoDrive,
    NoNetwork,
    /// The folder it was deleted from is not there any more.
    OldFolderGone,
    /// Writing would leave a gap after the end of the file.
    BadOffset,
    BadMode,
    /// The command line is reading and writing the same file.
    Busy,
    /// It is longer than [`TEXT_MAX`].
    TooLong,
}

impl Error {
    pub fn text(self) -> &'static [u8] {
        match self {
            Error::NotFound => b"There is no such file or folder.",
            Error::NotFolder => b"This is a file, not a folder.",
            Error::IsFolder => b"This is a folder.",
            Error::Exists => b"Something with this name is already there.",
            Error::NotAllowed => b"You do not have permission.",
            Error::BadName => {
                b"A name cannot contain / \\ : * ? \" < > | or end with a dot or a space."
            }
            Error::NameTooLong => b"The name is too long. The limit is 64 bytes.",
            Error::PathTooLong => b"The path is too long. The limit is 512 bytes.",
            Error::DiskFull => b"The disk is full. Delete something or empty the Recycle Bin.",
            Error::TooManyFiles => {
                b"There are too many files. Delete something or empty the Recycle Bin."
            }
            Error::NotEmpty => b"The folder is not empty.",
            Error::IntoItself => b"A folder cannot be put inside itself.",
            Error::Gone => b"It has been deleted.",
            Error::NoDrive => b"There is no such drive. The only drive is C:.",
            Error::NoNetwork => b"Network folders are not supported yet.",
            Error::OldFolderGone => b"The folder it came from is gone.",
            Error::BadOffset => b"The position is after the end of the file.",
            Error::BadMode => b"This is not a valid permission.",
            Error::Busy => b"The output goes to this file, so it cannot be read here too.",
            Error::TooLong => b"This file is too long to open as text. The limit is 256 KB.",
        }
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Entry {
    /// Raised each time the entry is freed, so that old `Id`s stop working.
    generation: u32,
    kind: u32,
    parent: u16,
    /// Folders only. Children are kept in name order.
    first_child: u16,
    /// The next one in the same folder, or the next free entry.
    next: u16,
    first_block: u16,
    last_block: u16,
    name_len: u16,
    size: u32,
    owner: u32,
    group: u32,
    mode: u32,
    /// Only used in the Recycle Bin.
    deleted_by: u32,
    old_parent: Id,
    deleted_at: u64,
    changed: u64,
    /// [`Files::changes`] when this was last changed.
    version: u64,
    name: [u8; NAME_MAX],
}

/// What [`Files::info`] tells about a file or folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Info {
    /// [`FOLDER`] or [`FILE`].
    pub kind: u32,
    pub size: u32,
    pub owner: u32,
    pub group: u32,
    pub mode: u32,
    /// Seconds since 1970, UTC.
    pub changed: u64,
    /// Goes up with every change, even two in the same second.
    pub version: u64,
    /// For something in the Recycle Bin: when it went there.
    pub deleted_at: u64,
    /// For something in the Recycle Bin: the folder it came from.
    pub old_parent: Id,
}

/// Where a path leads. Everything but the last part exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Place {
    /// The folder that holds it, or would hold it.
    pub folder: Id,
    /// [`Id::NONE`] if there is nothing with that name yet.
    pub found: Id,
    /// The last name, as a range of the path. Empty for `/`, `.` and `..`.
    pub name_start: u32,
    pub name_len: u32,
    /// 1 if the path ends with a slash, which promises that it is a folder.
    pub slash: u32,
}

impl Place {
    pub fn name<'a>(&self, path: &'a [u8]) -> &'a [u8] {
        &path[self.name_start as usize..(self.name_start + self.name_len) as usize]
    }
}

/// How full it is. The limits are [`ENTRIES`] and [`BLOCKS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Usage {
    pub entries: u32,
    pub blocks: u32,
}

/// How to write a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Style {
    Linux,
    Windows,
}

/// The whole file system. Zeroed memory, then [`Files::start`].
#[repr(C)]
pub struct Files {
    /// Who can own files. Change it through [`Files::accounts_mut`].
    pub accounts: Accounts,
    /// Seconds since 1970, UTC. Used for change times. The owner keeps it up to date.
    pub now: u64,
    /// Goes up whenever anything here changes, so that windows showing a folder know
    /// when to look again.
    pub changes: u64,
    used_entries: u32,
    used_blocks: u32,
    free_entry: u16,
    free_block: u16,
    free_store: u16,
    /// For each block of a file, the next one of the same file, or the next free one.
    next_block: [u16; BLOCKS],
    /// For each block of a file, where its contents are. A copy of a file has blocks of its
    /// own, but they point at the same contents until one of the two is changed. So a copy
    /// takes no time, however large it is. Each copy still counts in full towards the limit,
    /// which makes sure that there is always room for the contents to part later.
    store: [u16; BLOCKS],
    /// For each place in `contents`, how many blocks share it, or the next free place.
    sharers: [u16; BLOCKS],
    entries: [Entry; ENTRIES],
    /// Last, so that everything before it can be compared and copied on its own.
    contents: [[u8; BLOCK]; BLOCKS],
}

/// Where the contents begin. All that comes before is small.
pub const CONTENTS: usize = core::mem::offset_of!(Files, contents);

pub const fn blocks_for(size: usize) -> usize {
    size.div_ceil(BLOCK)
}

/// Checks a name for a new file or folder.
pub fn check_name(name: &[u8]) -> Result<(), Error> {
    if name.is_empty() {
        return Err(Error::BadName);
    }
    if name.len() > NAME_MAX {
        return Err(Error::NameTooLong);
    }
    let mut at = 0;
    while at < name.len() {
        let byte = name[at];
        let letter = decode(&name[at..]);
        let invalid = byte < b' ' || byte == 0x7f || (byte >= 0x80 && letter.len == 1);
        if invalid || find_forbidden(byte) {
            return Err(Error::BadName);
        }
        at += letter.len as usize;
    }
    // This also refuses `.` and `..`.
    let last = name[name.len() - 1];
    if last == b'.' || last == b' ' { Err(Error::BadName) } else { Ok(()) }
}

fn find_forbidden(byte: u8) -> bool {
    matches!(byte, b'/' | b'\\' | b':' | b'*' | b'?' | b'"' | b'<' | b'>' | b'|')
}

/// In the top folder, `Users` means `home`.
fn real_name(folder: usize, name: &[u8]) -> &[u8] {
    if folder == ROOT && same_word(name, b"users") { b"home" } else { name }
}

impl Files {
    /// Wipes everything and makes an empty tree: just the top folder and the bin.
    pub fn start(&mut self, now: u64) {
        self.now = now;
        self.changes += 1;
        self.accounts.start();
        for i in 0..ENTRIES {
            let entry = &mut self.entries[i];
            // Generations carry on, so an `Id` from before is never valid again. The
            // top folder is always the same one.
            entry.generation = if i == ROOT { 1 } else { entry.generation.saturating_add(1) };
            entry.kind = FREE;
            entry.next = if i + 1 < ENTRIES { i as u16 + 1 } else { NO_ENTRY };
        }
        for i in 0..BLOCKS {
            let next = if i + 1 < BLOCKS { i as u16 + 1 } else { NO_ENTRY };
            self.next_block[i] = next;
            self.sharers[i] = next;
        }
        self.free_block = 0;
        self.free_store = 0;
        self.used_blocks = 0;
        self.free_entry = 2;
        self.used_entries = 2;
        let admin = Who { user: ADMIN, group: ADMIN };
        self.fill_entry(ROOT, FOLDER, admin, 0o755, b"");
        self.fill_entry(BIN, FOLDER, admin, 0o700, b"");
        self.entries[ROOT].parent = ROOT as u16;
        self.entries[BIN].parent = BIN as u16;
    }

    /// Adds the folders a new PC needs: `/tmp`, and a home folder for one person with
    /// Desktop, Documents and so on inside. Returns the home folder.
    pub fn add_home(&mut self, who: Who, name: &[u8]) -> Result<Id, Error> {
        let admin = Who { user: ADMIN, group: ADMIN };
        if self.lookup(ROOT, b"tmp") == NO_ENTRY {
            let tmp = self.create(admin, Id::TOP, b"tmp", FOLDER)?;
            self.set_mode(admin, tmp, STICKY | 0o777)?;
        }
        let found = self.lookup(ROOT, b"home");
        let homes = if found == NO_ENTRY {
            self.create(admin, Id::TOP, b"home", FOLDER)?
        } else {
            self.id(found as usize)
        };
        self.accounts.add_known(who, name);
        let home = self.create(admin, homes, name, FOLDER)?;
        self.set_owner(admin, home, who)?;
        self.set_mode(admin, home, 0o750)?;
        self.create(who, home, b"Desktop", FOLDER)?;
        self.create(who, home, b"Documents", FOLDER)?;
        self.create(who, home, b"Downloads", FOLDER)?;
        self.create(who, home, b"Music", FOLDER)?;
        self.create(who, home, b"Pictures", FOLDER)?;
        self.create(who, home, b"Videos", FOLDER)?;
        Ok(home)
    }

    // ---- Looking things up ----

    fn id(&self, index: usize) -> Id {
        Id { index: index as u32, generation: self.entries[index].generation }
    }

    fn id_or_none(&self, index: u16) -> Id {
        if index == NO_ENTRY { Id::NONE } else { self.id(index as usize) }
    }

    fn check(&self, id: Id) -> Result<usize, Error> {
        let index = id.index as usize;
        if index < ENTRIES
            && self.entries[index].kind != FREE
            && self.entries[index].generation == id.generation
        {
            Ok(index)
        } else {
            Err(Error::Gone)
        }
    }

    fn check_folder(&self, id: Id) -> Result<usize, Error> {
        let index = self.check(id)?;
        if self.entries[index].kind == FOLDER { Ok(index) } else { Err(Error::NotFolder) }
    }

    /// A folder that is in the tree and not in the bin.
    fn check_live_folder(&self, id: Id) -> Result<usize, Error> {
        let index = self.check_folder(id)?;
        if self.is_live(index) { Ok(index) } else { Err(Error::Gone) }
    }

    /// True if the entry is in the tree, and not in the bin.
    fn is_live(&self, index: usize) -> bool {
        self.inside(index, ROOT)
    }

    fn inside(&self, index: usize, top: usize) -> bool {
        let mut at = index;
        while at != top {
            if at == ROOT || at == BIN {
                return false;
            }
            at = self.entries[at].parent as usize;
        }
        true
    }

    /// The length of the path to an entry, Linux style. The top folder counts as 0.
    fn path_length(&self, index: usize) -> usize {
        let mut length = 0;
        let mut at = index;
        while at != ROOT && at != BIN {
            length += 1 + self.entries[at].name_len as usize;
            at = self.entries[at].parent as usize;
        }
        length
    }

    fn entry_name(&self, index: usize) -> &[u8] {
        let entry = &self.entries[index];
        &entry.name[..entry.name_len as usize]
    }

    fn lookup(&self, folder: usize, name: &[u8]) -> u16 {
        let name = real_name(folder, name);
        let mut at = self.entries[folder].first_child;
        while at != NO_ENTRY {
            let difference = order(self.entry_name(at as usize), name);
            if difference == 0 {
                return at;
            }
            if difference > 0 {
                break; // Children are in order, so it cannot come later.
            }
            at = self.entries[at as usize].next;
        }
        NO_ENTRY
    }

    /// The file that has a [`Id::number`] now, or [`Id::NONE`].
    pub fn with_number(&self, number: u32) -> Id {
        let index = number as usize;
        if index < ENTRIES && self.entries[index].kind != FREE { self.id(index) } else { Id::NONE }
    }

    /// True if it still exists and is not in the bin.
    pub fn is_there(&self, id: Id) -> bool {
        match self.check(id) {
            Ok(index) => self.is_live(index),
            Err(_) => false,
        }
    }

    pub fn is_folder(&self, id: Id) -> bool {
        self.check_folder(id).is_ok()
    }

    /// The name, or nothing for the top folder or something that is gone.
    pub fn name(&self, id: Id) -> &[u8] {
        match self.check(id) {
            Ok(index) => self.entry_name(index),
            Err(_) => b"",
        }
    }

    pub fn info(&self, id: Id) -> Result<Info, Error> {
        let entry = &self.entries[self.check(id)?];
        Ok(Info {
            kind: entry.kind,
            size: entry.size,
            owner: entry.owner,
            group: entry.group,
            mode: entry.mode,
            changed: entry.changed,
            version: entry.version,
            deleted_at: entry.deleted_at,
            old_parent: entry.old_parent,
        })
    }

    /// The folder something is in. The top folder is its own parent.
    pub fn parent(&self, id: Id) -> Result<Id, Error> {
        let index = self.check(id)?;
        Ok(self.id(self.entries[index].parent as usize))
    }

    pub fn usage(&self) -> Usage {
        Usage { entries: self.used_entries, blocks: self.used_blocks }
    }

    fn may(&self, who: Who, index: usize, want: u32) -> bool {
        if who.user == ADMIN {
            return true;
        }
        let entry = &self.entries[index];
        // As on Linux, only the first group of bits that applies counts.
        let bits = if who.user == entry.owner {
            entry.mode >> 6
        } else if who.group == entry.group || self.accounts.is_member(who.user, entry.group) {
            entry.mode >> 3
        } else {
            entry.mode
        };
        bits & want == want
    }

    /// For adding and removing accounts. Windows that show owners look again.
    pub fn accounts_mut(&mut self) -> &mut Accounts {
        self.changes += 1;
        &mut self.accounts
    }

    /// Checks [`READ`], [`WRITE`] and [`PASS`] for one file or folder.
    pub fn allowed(&self, who: Who, id: Id, want: u32) -> Result<(), Error> {
        let index = self.check(id)?;
        if self.may(who, index, want) { Ok(()) } else { Err(Error::NotAllowed) }
    }

    /// True if someone can get to this through all the folders above it, as a path does. Whoever
    /// comes by its number instead has to ask this first.
    pub fn can_reach(&self, who: Who, id: Id) -> bool {
        let mut at = id;
        while at != Id::TOP {
            let Ok(folder) = self.parent(at) else { return false };
            // The bin is in no folder but itself.
            if folder == at || self.allowed(who, folder, PASS).is_err() {
                return false;
            }
            at = folder;
        }
        true
    }

    /// Follows a path, starting from `from` unless it starts with a slash. The last
    /// part does not have to exist.
    pub fn locate(&self, who: Who, from: Id, path: &[u8]) -> Result<Place, Error> {
        if path.is_empty() {
            return Err(Error::NotFound);
        }
        if path.len() > PATH_TEXT {
            return Err(Error::PathTooLong);
        }
        let mut at = 0;
        if path.len() >= 2 && path[1] == b':' && is_letter(path[0]) {
            if lower(path[0]) != b'c' {
                return Err(Error::NoDrive);
            }
            at = 2;
        } else if path.len() >= 2 && path[0] == b'\\' && path[1] == b'\\' {
            return Err(Error::NoNetwork);
        }
        let slash = is_separator(path[path.len() - 1]) as u32;
        let mut here = if at < path.len() && is_separator(path[at]) {
            ROOT
        } else {
            self.check_live_folder(from)?
        };
        loop {
            while at < path.len() && is_separator(path[at]) {
                at += 1;
            }
            let start = at;
            while at < path.len() && !is_separator(path[at]) {
                at += 1;
            }
            if start == at {
                // The path ended with `/`, `.` or `..`.
                let id = self.id(here);
                return Ok(Place { folder: id, found: id, name_start: 0, name_len: 0, slash });
            }
            if self.entries[here].kind != FOLDER {
                return Err(Error::NotFolder);
            }
            if !self.may(who, here, PASS) {
                return Err(Error::NotAllowed);
            }
            let name = &path[start..at];
            if same(name, b".") {
                continue;
            }
            if same(name, b"..") {
                here = self.entries[here].parent as usize;
                continue;
            }
            let next = self.lookup(here, name);
            let mut rest = at;
            while rest < path.len() && is_separator(path[rest]) {
                rest += 1;
            }
            if rest == path.len() {
                if slash != 0 && next != NO_ENTRY && self.entries[next as usize].kind != FOLDER {
                    return Err(Error::NotFolder);
                }
                return Ok(Place {
                    folder: self.id(here),
                    found: self.id_or_none(next),
                    name_start: start as u32,
                    name_len: name.len() as u32,
                    slash,
                });
            }
            if next == NO_ENTRY {
                return Err(Error::NotFound);
            }
            here = next as usize;
        }
    }

    /// Follows a path to something that exists.
    pub fn find(&self, who: Who, from: Id, path: &[u8]) -> Result<Id, Error> {
        let place = self.locate(who, from, path)?;
        if place.found.exists() { Ok(place.found) } else { Err(Error::NotFound) }
    }

    /// Writes the full path of something. Fails for things in the bin.
    pub fn path(&self, id: Id, style: Style, out: &mut Text<PATH_TEXT>) -> Result<(), Error> {
        let index = self.check(id)?;
        if !self.is_live(index) {
            return Err(Error::Gone);
        }
        out.clear();
        let windows = style == Style::Windows;
        let slash = if windows { b'\\' } else { b'/' };
        if windows {
            out.add(b"C:");
        }
        if index == ROOT {
            out.push(slash);
        } else {
            self.write_path(ROOT, index, slash, windows, out);
        }
        Ok(())
    }

    /// Adds the path from `top` down to `id`, such as `/b/c.txt` for `c.txt` in `b` in
    /// `top`. Adds nothing if they are the same, or if it does not fit.
    pub fn path_below<const N: usize>(
        &self,
        top: Id,
        id: Id,
        slash: u8,
        out: &mut Text<N>,
    ) -> Result<(), Error> {
        let (top, index) = (self.check(top)?, self.check(id)?);
        self.write_path(top, index, slash, false, out);
        Ok(())
    }

    /// The name as Windows people know it: `/home` is `C:\Users`.
    pub fn windows_name(&self, id: Id) -> &[u8] {
        match self.check(id) {
            Ok(index) => self.path_name(index, true),
            Err(_) => &[],
        }
    }

    /// The name as it appears in a path.
    fn path_name(&self, index: usize, windows: bool) -> &[u8] {
        let name = self.entry_name(index);
        if windows && self.entries[index].parent as usize == ROOT && same_word(name, b"home") {
            b"Users"
        } else {
            name
        }
    }

    fn write_path<const N: usize>(
        &self,
        top: usize,
        index: usize,
        slash: u8,
        windows: bool,
        out: &mut Text<N>,
    ) {
        let mut length = 0;
        let mut at = index;
        while at != top && at != ROOT && at != BIN {
            length += 1 + self.path_name(at, windows).len();
            at = self.entries[at].parent as usize;
        }
        if length > out.room() {
            return;
        }
        // Names are found from the last to the first, so fill in from the back.
        let mut end = out.len() + length;
        out.resize(end);
        at = index;
        while at != top && at != ROOT && at != BIN {
            let name = self.path_name(at, windows);
            end -= name.len();
            copy(&mut out.bytes_mut()[end..], name);
            end -= 1;
            out.bytes_mut()[end] = slash;
            at = self.entries[at].parent as usize;
        }
    }

    // ---- Listing ----

    /// The first thing in a folder, in name order, or [`Id::NONE`] if it is empty.
    pub fn first(&self, who: Who, folder: Id) -> Result<Id, Error> {
        let index = self.check_folder(folder)?;
        if !self.may(who, index, READ) {
            return Err(Error::NotAllowed);
        }
        Ok(self.id_or_none(self.entries[index].first_child))
    }

    /// The one after `id` in the same folder, or [`Id::NONE`] if it was the last.
    pub fn next(&self, id: Id) -> Result<Id, Error> {
        let index = self.check(id)?;
        Ok(self.id_or_none(self.entries[index].next))
    }

    /// Visits everything in `top`: call it with `at` set to `top`, then with each result
    /// until it returns [`Id::NONE`]. A folder comes before what is in it. With `into`
    /// false, the contents of `at` are skipped.
    pub fn walk(&self, who: Who, top: Id, at: Id, into: bool) -> Result<Id, Error> {
        let top = self.check(top)?;
        let mut index = self.check(at)?;
        if into && self.entries[index].kind == FOLDER {
            if !self.may(who, index, READ | PASS) {
                return Err(Error::NotAllowed);
            }
            if self.entries[index].first_child != NO_ENTRY {
                return Ok(self.id(self.entries[index].first_child as usize));
            }
        }
        while index != top && index != ROOT && index != BIN {
            if self.entries[index].next != NO_ENTRY {
                return Ok(self.id(self.entries[index].next as usize));
            }
            index = self.entries[index].parent as usize;
        }
        Ok(Id::NONE)
    }

    /// How many folders down from `top` something is. 0 for `top` itself.
    pub fn depth_below(&self, top: Id, id: Id) -> Result<usize, Error> {
        let (top, mut at) = (self.check(top)?, self.check(id)?);
        let mut depth = 0;
        while at != top && at != ROOT && at != BIN {
            at = self.entries[at].parent as usize;
            depth += 1;
        }
        Ok(depth)
    }

    /// True if `id` is `top` or is somewhere inside it.
    pub fn is_inside(&self, id: Id, top: Id) -> bool {
        match self.check(id) {
            Ok(index) => match self.check(top) {
                Ok(top) => self.inside(index, top),
                Err(_) => false,
            },
            Err(_) => false,
        }
    }

    // ---- Contents ----

    /// Reads from `offset` and returns how many bytes there were. 0 means the end.
    pub fn read(&self, who: Who, id: Id, offset: usize, out: &mut [u8]) -> Result<usize, Error> {
        let index = self.check(id)?;
        let entry = &self.entries[index];
        if entry.kind != FILE {
            return Err(Error::IsFolder);
        }
        if !self.may(who, index, READ) {
            return Err(Error::NotAllowed);
        }
        let size = entry.size as usize;
        if offset >= size || out.is_empty() {
            return Ok(0);
        }
        let count = if size - offset < out.len() { size - offset } else { out.len() };
        let mut block = self.block_at(index, offset / BLOCK);
        let mut within = offset % BLOCK;
        let mut done = 0;
        loop {
            let store = self.store[block] as usize;
            done += copy(&mut out[done..count], &self.contents[store][within..]);
            if done >= count {
                return Ok(count);
            }
            within = 0;
            block = self.next_block[block] as usize;
        }
    }

    /// Finds a file that `who` may write to and that is not in the bin.
    fn check_writable(&self, who: Who, id: Id) -> Result<usize, Error> {
        let index = self.check(id)?;
        if self.entries[index].kind != FILE {
            return Err(Error::IsFolder);
        }
        if !self.is_live(index) {
            return Err(Error::Gone);
        }
        if self.may(who, index, WRITE) { Ok(index) } else { Err(Error::NotAllowed) }
    }

    /// Writes at `offset`, which can be at most the size of the file. Writes everything
    /// or, if there is not enough room, nothing.
    pub fn write(&mut self, who: Who, id: Id, offset: usize, data: &[u8]) -> Result<(), Error> {
        let index = self.check_writable(who, id)?;
        let size = self.entries[index].size as usize;
        if offset > size {
            return Err(Error::BadOffset);
        }
        if data.len() > BLOCK * BLOCKS {
            return Err(Error::DiskFull);
        }
        let end = offset + data.len();
        let new_size = if end > size { end } else { size };
        if !self.fits(new_size, size) {
            return Err(Error::DiskFull);
        }
        for _ in blocks_for(size)..blocks_for(new_size) {
            self.add_block(index);
        }
        self.entries[index].size = new_size as u32;
        self.note_change(index);
        if data.is_empty() {
            return Ok(());
        }
        let mut block = self.block_at(index, offset / BLOCK);
        let mut within = offset % BLOCK;
        let mut done = 0;
        loop {
            // What will be written over completely does not need to be copied first.
            let whole = within == 0 && data.len() - done >= BLOCK;
            let store = self.own_store(block, !whole);
            done += copy(&mut self.contents[store][within..], &data[done..]);
            if done >= data.len() {
                return Ok(());
            }
            within = 0;
            block = self.next_block[block] as usize;
        }
    }

    /// Makes a file shorter.
    pub fn cut_to(&mut self, who: Who, id: Id, size: usize) -> Result<(), Error> {
        let index = self.check_writable(who, id)?;
        if size > self.entries[index].size as usize {
            return Err(Error::BadOffset);
        }
        self.drop_blocks_after(index, blocks_for(size));
        self.entries[index].size = size as u32;
        self.note_change(index);
        Ok(())
    }

    // ---- Large contents ----
    //
    // One thread of the GPU is too slow for a picture. So the file is only prepared here, and
    // then many threads copy the contents at once. See `pictures.rs` in the desktop.

    /// Lists where the contents of a whole file are, one place for each block, and returns how
    /// many there are. To change them, ask for [`WRITE`]. Then nothing else shares them, and
    /// what was in them may be gone.
    pub fn places(&mut self, who: Who, id: Id, want: u32, out: &mut [u16]) -> Result<usize, Error> {
        let index = if want & WRITE != 0 { self.check_writable(who, id)? } else { self.check(id)? };
        self.allowed(who, id, want)?;
        if self.entries[index].kind != FILE {
            return Err(Error::IsFolder);
        }
        let count = blocks_for(self.entries[index].size as usize);
        if count > out.len() {
            return Err(Error::DiskFull);
        }
        let (mut block, mut i) = (self.entries[index].first_block, 0);
        while i < count {
            let at = block as usize;
            out[i] =
                if want & WRITE != 0 { self.own_store(at, false) as u16 } else { self.store[at] };
            block = self.next_block[at];
            i += 1;
        }
        Ok(count)
    }

    /// Makes a file `size` bytes long. Whoever calls this must fill all of it before anyone
    /// else can look, because it still holds what was there before.
    pub fn set_size(&mut self, who: Who, id: Id, size: usize) -> Result<(), Error> {
        let index = self.check_writable(who, id)?;
        let old = self.entries[index].size as usize;
        if size > BLOCK * BLOCKS || !self.fits(size, old) {
            return Err(Error::DiskFull);
        }
        self.drop_blocks_after(index, blocks_for(size));
        for _ in blocks_for(old)..blocks_for(size) {
            self.add_block(index);
        }
        self.entries[index].size = size as u32;
        self.note_change(index);
        Ok(())
    }

    /// One place that [`Files::places`] named.
    #[inline(always)]
    pub fn contents(&self, place: u16) -> &[u8; BLOCK] {
        &self.contents[place as usize]
    }

    #[inline(always)]
    pub fn contents_mut(&mut self, place: u16) -> &mut [u8; BLOCK] {
        &mut self.contents[place as usize]
    }

    /// Names the places that hold nothing, for tests that compare two file systems.
    pub fn free_places(&self, mut each: impl FnMut(u16)) {
        let mut at = self.free_store;
        while at != NO_ENTRY {
            each(at);
            at = self.sharers[at as usize];
        }
    }

    /// True if there is room for a file of `old` bytes to become `new` bytes long.
    pub fn fits(&self, new: usize, old: usize) -> bool {
        blocks_for(new) <= blocks_for(old) + BLOCKS - self.used_blocks as usize
    }

    /// The `number`th block of a file. It must have that many.
    fn block_at(&self, index: usize, number: usize) -> usize {
        let entry = &self.entries[index];
        if number + 1 == blocks_for(entry.size as usize) {
            return entry.last_block as usize; // Adding to the end is the usual case.
        }
        let mut block = entry.first_block as usize;
        for _ in 0..number {
            block = self.next_block[block] as usize;
        }
        block
    }

    /// The caller has checked that there is a free one.
    fn add_block(&mut self, index: usize) {
        let store = self.take_store();
        self.add_block_with(index, store);
    }

    /// A free place for contents.
    fn take_store(&mut self) -> u16 {
        let store = self.free_store;
        self.free_store = self.sharers[store as usize];
        self.sharers[store as usize] = 1;
        store
    }

    /// One block less uses this place.
    fn drop_store(&mut self, store: u16) {
        let at = store as usize;
        self.sharers[at] -= 1;
        if self.sharers[at] == 0 {
            self.sharers[at] = self.free_store;
            self.free_store = store;
        }
    }

    /// Makes sure that no other file shares the contents of a block, and returns where they
    /// are.
    fn own_store(&mut self, block: usize, keep: bool) -> usize {
        let old = self.store[block];
        if self.sharers[old as usize] == 1 {
            return old as usize;
        }
        let new = self.take_store();
        let (from, to) = (old as usize, new as usize);
        let mut i = 0;
        while keep && i < BLOCK {
            self.contents[to][i] = self.contents[from][i];
            i += 1;
        }
        self.drop_store(old);
        self.store[block] = new;
        to
    }

    fn add_block_with(&mut self, index: usize, store: u16) {
        let block = self.free_block;
        self.free_block = self.next_block[block as usize];
        self.next_block[block as usize] = NO_ENTRY;
        self.store[block as usize] = store;
        self.used_blocks += 1;
        let entry = &mut self.entries[index];
        if entry.first_block == NO_ENTRY {
            entry.first_block = block;
        } else {
            self.next_block[entry.last_block as usize] = block;
        }
        entry.last_block = block;
    }

    fn drop_blocks_after(&mut self, index: usize, keep: usize) {
        let have = blocks_for(self.entries[index].size as usize);
        if have <= keep {
            return;
        }
        let last = self.entries[index].last_block;
        let first;
        if keep == 0 {
            first = self.entries[index].first_block;
            self.entries[index].first_block = NO_ENTRY;
            self.entries[index].last_block = NO_ENTRY;
        } else {
            let kept = self.block_at(index, keep - 1);
            first = self.next_block[kept];
            self.next_block[kept] = NO_ENTRY;
            self.entries[index].last_block = kept as u16;
        }
        let mut block = first;
        for _ in keep..have {
            self.drop_store(self.store[block as usize]);
            block = self.next_block[block as usize];
        }
        // The blocks are already chained together, so free them all in one go.
        self.next_block[last as usize] = self.free_block;
        self.free_block = first;
        self.used_blocks -= (have - keep) as u32;
    }

    // ---- Adding, moving and removing ----

    fn fill_entry(&mut self, index: usize, kind: u32, who: Who, mode: u32, name: &[u8]) {
        let (now, version) = (self.now, self.changes);
        let entry = &mut self.entries[index];
        entry.kind = kind;
        entry.parent = NO_ENTRY;
        entry.first_child = NO_ENTRY;
        entry.next = NO_ENTRY;
        entry.first_block = NO_ENTRY;
        entry.last_block = NO_ENTRY;
        entry.name_len = copy(&mut entry.name, name) as u16;
        entry.size = 0;
        entry.owner = who.user;
        entry.group = who.group;
        entry.mode = mode;
        entry.deleted_by = 0;
        entry.old_parent = Id::NONE;
        entry.deleted_at = 0;
        entry.changed = now;
        entry.version = version;
    }

    /// Puts an entry into a folder, in name order.
    fn link(&mut self, index: usize, folder: usize) {
        let mut before = NO_ENTRY;
        let mut at = self.entries[folder].first_child;
        while at != NO_ENTRY && order(self.entry_name(at as usize), self.entry_name(index)) <= 0 {
            before = at;
            at = self.entries[at as usize].next;
        }
        self.entries[index].next = at;
        self.entries[index].parent = folder as u16;
        if before == NO_ENTRY {
            self.entries[folder].first_child = index as u16;
        } else {
            self.entries[before as usize].next = index as u16;
        }
        self.note_change(folder);
    }

    fn note_change(&mut self, index: usize) {
        self.changes += 1;
        self.entries[index].changed = self.now;
        self.entries[index].version = self.changes;
    }

    fn unlink(&mut self, index: usize) {
        let folder = self.entries[index].parent as usize;
        let next = self.entries[index].next;
        let mut at = self.entries[folder].first_child as usize;
        if at == index {
            self.entries[folder].first_child = next;
        } else {
            while self.entries[at].next as usize != index {
                at = self.entries[at].next as usize;
            }
            self.entries[at].next = next;
        }
        self.note_change(folder);
    }

    /// Creates an empty file or folder: `kind` is [`FILE`] or [`FOLDER`].
    pub fn create(&mut self, who: Who, folder: Id, name: &[u8], kind: u32) -> Result<Id, Error> {
        let parent = self.check_live_folder(folder)?;
        check_name(name)?;
        if !self.may(who, parent, WRITE | PASS) {
            return Err(Error::NotAllowed);
        }
        if self.lookup(parent, name) != NO_ENTRY {
            return Err(Error::Exists);
        }
        let name = real_name(parent, name);
        if self.path_length(parent) + 1 + name.len() > PATH_MAX {
            return Err(Error::PathTooLong);
        }
        if self.free_entry == NO_ENTRY {
            return Err(Error::TooManyFiles);
        }
        let index = self.free_entry as usize;
        self.free_entry = self.entries[index].next;
        self.used_entries += 1;
        if kind == FOLDER {
            self.fill_entry(index, FOLDER, who, 0o755, name);
        } else {
            self.fill_entry(index, FILE, who, 0o644, name);
        }
        self.link(index, parent);
        Ok(self.id(index))
    }

    /// Checks that `who` may take something out of the folder it is in.
    fn check_takeable(&self, who: Who, index: usize) -> Result<(), Error> {
        if index == ROOT || index == BIN {
            return Err(Error::NotAllowed);
        }
        let entry = &self.entries[index];
        let parent = entry.parent as usize;
        let folder = &self.entries[parent];
        let allowed = if who.user == ADMIN {
            true
        } else if parent == BIN {
            who.user == entry.deleted_by
        } else {
            self.may(who, parent, WRITE | PASS)
                && (folder.mode & STICKY == 0
                    || who.user == entry.owner
                    || who.user == folder.owner)
        };
        if allowed { Ok(()) } else { Err(Error::NotAllowed) }
    }

    /// Deletes a file or an empty folder for good. Also works on things in the bin.
    pub fn remove(&mut self, who: Who, id: Id) -> Result<(), Error> {
        let index = self.check(id)?;
        self.check_takeable(who, index)?;
        if self.entries[index].first_child != NO_ENTRY {
            return Err(Error::NotEmpty);
        }
        self.discard(index);
        Ok(())
    }

    fn discard(&mut self, index: usize) {
        self.drop_blocks_after(index, 0);
        self.unlink(index);
        let entry = &mut self.entries[index];
        entry.kind = FREE;
        // If the numbers run out, the entry is never used again. Starting over would
        // bring old `Id`s back to life.
        if entry.generation < u32::MAX {
            entry.generation += 1;
            entry.next = self.free_entry;
            self.free_entry = index as u16;
            self.used_entries -= 1;
        }
    }

    /// The length of the longest path inside something, counted from the folder that
    /// holds it, if its own name were `name_len` long.
    fn tallest(&self, top: usize, name_len: usize) -> usize {
        let mut length = 1 + name_len;
        let mut longest = length;
        let mut at = top;
        loop {
            let child = self.entries[at].first_child;
            if child != NO_ENTRY {
                at = child as usize;
            } else {
                while at != top && self.entries[at].next == NO_ENTRY {
                    length -= 1 + self.entries[at].name_len as usize;
                    at = self.entries[at].parent as usize;
                }
                if at == top {
                    return longest;
                }
                length -= 1 + self.entries[at].name_len as usize;
                at = self.entries[at].next as usize;
            }
            length += 1 + self.entries[at].name_len as usize;
            if length > longest {
                longest = length;
            }
        }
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
        let index = self.check(id)?;
        if !self.is_live(index) {
            return Err(Error::Gone);
        }
        self.place(who, index, folder, name, replace)
    }

    /// The shared part of moving and restoring.
    fn place(
        &mut self,
        who: Who,
        index: usize,
        folder: Id,
        name: &[u8],
        replace: bool,
    ) -> Result<(), Error> {
        let parent = self.check_live_folder(folder)?;
        check_name(name)?;
        self.check_takeable(who, index)?;
        if !self.may(who, parent, WRITE | PASS) {
            return Err(Error::NotAllowed);
        }
        if self.inside(parent, index) {
            return Err(Error::IntoItself);
        }
        // Linux also asks for this, because the folder's own `..` changes.
        let from = self.entries[index].parent as usize;
        let is_folder = self.entries[index].kind == FOLDER;
        if is_folder && from != parent && from != BIN && !self.may(who, index, WRITE) {
            return Err(Error::NotAllowed);
        }
        let found = self.lookup(parent, name);
        let in_the_way = found != NO_ENTRY && found as usize != index;
        if in_the_way {
            if !replace {
                return Err(Error::Exists);
            }
            if self.entries[found as usize].kind == FOLDER {
                return Err(Error::IsFolder);
            }
            if is_folder {
                return Err(Error::NotFolder);
            }
            self.check_takeable(who, found as usize)?;
        }
        let name = real_name(parent, name);
        if self.path_length(parent) + self.tallest(index, name.len()) > PATH_MAX {
            return Err(Error::PathTooLong);
        }
        if in_the_way {
            self.discard(found as usize);
        }
        self.unlink(index);
        let entry = &mut self.entries[index];
        entry.name_len = copy(&mut entry.name, name) as u16;
        self.link(index, parent);
        Ok(())
    }

    pub fn set_mode(&mut self, who: Who, id: Id, mode: u32) -> Result<(), Error> {
        let index = self.check(id)?;
        if mode > STICKY | 0o777 {
            return Err(Error::BadMode);
        }
        if who.user != ADMIN && who.user != self.entries[index].owner {
            return Err(Error::NotAllowed);
        }
        self.entries[index].mode = mode;
        self.changes += 1;
        Ok(())
    }

    /// Gives a file to someone else. As on Linux, only user 0 may do this.
    pub fn set_owner(&mut self, who: Who, id: Id, owner: Who) -> Result<(), Error> {
        let index = self.check(id)?;
        if who.user != ADMIN {
            return Err(Error::NotAllowed);
        }
        self.entries[index].owner = owner.user;
        self.entries[index].group = owner.group;
        self.changes += 1;
        Ok(())
    }

    /// Sets the change time to now.
    pub fn touch(&mut self, who: Who, id: Id) -> Result<(), Error> {
        let index = self.check(id)?;
        if who.user != self.entries[index].owner && !self.may(who, index, WRITE) {
            return Err(Error::NotAllowed);
        }
        self.note_change(index);
        Ok(())
    }

    /// Sets the change time, for a file that keeps the time it had in an archive.
    pub fn set_changed(&mut self, who: Who, id: Id, time: u64) -> Result<(), Error> {
        self.touch(who, id)?;
        self.entries[id.index as usize].changed = time;
        Ok(())
    }

    // ---- Whole folders at once ----

    /// Copies a file, or a folder with everything in it. If that fails, nothing is left
    /// of the copy.
    pub fn copy_tree(&mut self, who: Who, id: Id, to: Id, name: &[u8]) -> Result<Id, Error> {
        if self.is_inside(to, id) {
            return Err(Error::IntoItself);
        }
        let top = self.copy_one(who, id, to, name)?;
        let (mut from, mut copy) = (id, top);
        loop {
            // Into a folder first, then along it, then back up.
            let index = self.check(from)?;
            let child = self.entries[index].first_child;
            let folder;
            if child != NO_ENTRY {
                folder = copy;
                from = self.id(child as usize);
            } else {
                while from != id && !self.next(from)?.exists() {
                    from = self.parent(from)?;
                    copy = self.parent(copy)?;
                }
                if from == id {
                    return Ok(top);
                }
                folder = self.parent(copy)?;
                from = self.next(from)?;
            }
            let mut name = Text::<NAME_MAX>::new();
            name.set(self.name(from));
            match self.copy_one(who, from, folder, name.bytes()) {
                Ok(new) => copy = new,
                Err(error) => {
                    let _ = self.remove_tree(who, top);
                    return Err(error);
                }
            }
        }
    }

    /// Copies a file, or makes an empty folder with the same permissions.
    fn copy_one(&mut self, who: Who, id: Id, to: Id, name: &[u8]) -> Result<Id, Error> {
        let index = self.check(id)?;
        let Info { kind, size, mode, .. } = self.info(id)?;
        let size = size as usize;
        if !self.may(who, index, if kind == FOLDER { READ | PASS } else { READ }) {
            return Err(Error::NotAllowed);
        }
        if !self.fits(size, 0) {
            return Err(Error::DiskFull);
        }
        let new = self.create(who, to, name, kind)?;
        let copy = new.index as usize;
        let mut from = self.entries[index].first_block;
        while from != NO_ENTRY {
            let store = self.store[from as usize];
            self.sharers[store as usize] += 1;
            self.add_block_with(copy, store);
            from = self.next_block[from as usize];
        }
        self.entries[copy].size = size as u32;
        // Not being able to write a new folder would stop it from being filled.
        self.entries[copy].mode = if kind == FOLDER { mode | 0o700 } else { mode };
        Ok(new)
    }

    /// Deletes a file, or a folder with everything in it, for good. If something in it
    /// cannot be deleted, that stays, with the folders it is in.
    pub fn remove_tree(&mut self, who: Who, id: Id) -> Result<(), Error> {
        let mut at = id;
        loop {
            let mut index = self.check(at)?;
            while self.entries[index].first_child != NO_ENTRY {
                index = self.entries[index].first_child as usize;
            }
            let deepest = self.id(index);
            at = self.id(self.entries[index].parent as usize);
            self.remove(who, deepest)?;
            if deepest == id {
                return Ok(());
            }
        }
    }

    // ---- Recycle Bin ----

    /// Puts a file, or a folder with everything in it, in the Recycle Bin. It still
    /// takes up space there.
    pub fn recycle(&mut self, who: Who, id: Id) -> Result<(), Error> {
        let index = self.check(id)?;
        if !self.is_live(index) {
            return Err(Error::Gone);
        }
        self.check_takeable(who, index)?;
        if self.entries[index].kind == FOLDER && !self.may(who, index, WRITE) {
            return Err(Error::NotAllowed);
        }
        let old_parent = self.id(self.entries[index].parent as usize);
        self.unlink(index);
        self.link(index, BIN);
        let now = self.now;
        let entry = &mut self.entries[index];
        entry.old_parent = old_parent;
        entry.deleted_by = who.user;
        entry.deleted_at = now;
        Ok(())
    }

    /// Puts something back where it was deleted from, under the name it had.
    pub fn restore(&mut self, who: Who, id: Id) -> Result<(), Error> {
        let index = self.check_in_bin(id)?;
        let folder = self.entries[index].old_parent;
        if self.check_live_folder(folder).is_err() {
            return Err(Error::OldFolderGone);
        }
        let mut name = Text::<NAME_MAX>::new();
        name.set(self.entry_name(index));
        self.place(who, index, folder, name.bytes(), false)
    }

    /// Takes something out of the bin to a folder and name of your choice.
    pub fn restore_to(&mut self, who: Who, id: Id, folder: Id, name: &[u8]) -> Result<(), Error> {
        let index = self.check_in_bin(id)?;
        self.place(who, index, folder, name, false)
    }

    fn check_in_bin(&self, id: Id) -> Result<usize, Error> {
        let index = self.check(id)?;
        if self.entries[index].parent as usize == BIN && index != BIN {
            Ok(index)
        } else {
            Err(Error::NotFound)
        }
    }

    /// The first thing that `who` has put in the bin, in name order, or [`Id::NONE`].
    pub fn first_in_bin(&self, who: Who) -> Id {
        self.own_in_bin(who, self.entries[BIN].first_child)
    }

    pub fn next_in_bin(&self, who: Who, id: Id) -> Id {
        match self.check_in_bin(id) {
            Ok(index) => self.own_in_bin(who, self.entries[index].next),
            Err(_) => Id::NONE,
        }
    }

    fn own_in_bin(&self, who: Who, from: u16) -> Id {
        let mut at = from;
        while at != NO_ENTRY {
            if who.user == ADMIN || who.user == self.entries[at as usize].deleted_by {
                return self.id(at as usize);
            }
            at = self.entries[at as usize].next;
        }
        Id::NONE
    }
}

/// For tests: checks every rule the structure must always follow.
#[cfg(test)]
impl Files {
    pub fn assert_sound(&self) {
        let mut seen = [false; ENTRIES];
        let mut owned = [false; BLOCKS];
        let mut sharers = [0u16; BLOCKS];
        let mut stack = vec![ROOT, BIN];
        while let Some(index) = stack.pop() {
            assert!(!seen[index], "entry {index} is in two places");
            seen[index] = true;
            let entry = &self.entries[index];
            let (mut blocks, mut block, mut last) = (0, entry.first_block, NO_ENTRY);
            while block != NO_ENTRY {
                assert!(!owned[block as usize], "block {block} has two owners");
                owned[block as usize] = true;
                sharers[self.store[block as usize] as usize] += 1;
                last = block;
                blocks += 1;
                block = self.next_block[block as usize];
            }
            assert_eq!(last, entry.last_block);
            assert_eq!(blocks, blocks_for(entry.size as usize));
            assert!(entry.kind == FILE || blocks == 0);
            assert!(entry.kind == FOLDER || entry.first_child == NO_ENTRY);
            assert!(!self.is_live(index) || self.path_length(index) <= PATH_MAX);
            let mut child = entry.first_child;
            while child != NO_ENTRY {
                let at = child as usize;
                assert_eq!(self.entries[at].parent as usize, index);
                check_name(self.entry_name(at)).unwrap();
                let next = self.entries[at].next;
                if next != NO_ENTRY {
                    let difference = order(self.entry_name(at), self.entry_name(next as usize));
                    assert!(difference < 0 || index == BIN && difference == 0);
                }
                stack.push(at);
                child = next;
            }
        }
        let mut at = self.free_entry;
        while at != NO_ENTRY {
            assert!(!seen[at as usize] && self.entries[at as usize].kind == FREE);
            seen[at as usize] = true;
            at = self.entries[at as usize].next;
        }
        let mut free = 0;
        let mut at = self.free_block;
        while at != NO_ENTRY {
            assert!(!owned[at as usize], "free block {at} belongs to a file");
            owned[at as usize] = true;
            free += 1;
            at = self.next_block[at as usize];
        }
        assert_eq!(free + self.used_blocks as usize, BLOCKS);
        assert!(owned.iter().all(|&o| o), "a block is lost");
        let mut at = self.free_store;
        while at != NO_ENTRY {
            assert_eq!(sharers[at as usize], 0, "a file uses the free place {at}");
            sharers[at as usize] = self.sharers[at as usize];
            at = self.sharers[at as usize];
        }
        assert!(sharers[..] == self.sharers[..], "somebody lost count of who shares what");
        let used = self.entries.iter().filter(|e| e.kind != FREE || e.generation == u32::MAX);
        assert_eq!(used.count(), self.used_entries as usize);
        assert!(seen.iter().zip(&self.entries).all(|(&s, e)| s || e.generation == u32::MAX));
    }

    /// Makes the next entry to be used run out of generations after one use.
    pub fn age_next_entry(&mut self) {
        self.entries[self.free_entry as usize].generation = u32::MAX;
    }
}
