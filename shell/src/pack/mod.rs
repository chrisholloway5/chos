//! Packs files into ZIP and tar files, and unpacks them.
//!
//! [`Packer`] is a little machine: [`Packer::step`] does a small piece of work and says what
//! happened. Both the command line and the ZIP Files program drive it.
//!
//! # What keeps a bad file from doing harm
//!
//! - Names are taken apart here, and each part is looked up in the folder that was chosen. A
//!   name with `..`, with a `\` or that starts at the top is refused, so nothing can ever
//!   land outside that folder.
//! - Nothing that is already there is replaced unless that was asked for, and then only once
//!   the new file is complete and its check number is right.
//! - A file can never become larger than the list says, everything together must fit on the
//!   disk, and files that would grow beyond reason ("ZIP bombs") are refused.
//! - Links and devices in tar files are left out.

pub mod crc;
pub mod deflate;
pub mod inflate;
mod make;
mod tar;
mod zip;

use crate::files::{ENTRIES, Error, FILE, FOLDER, Files, Id, PATH_TEXT, Who};
use crate::text::{Text, find_byte, same, starts_with};
use deflate::Deflater;
use inflate::Inflater;

/// What [`Packer::step`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum What {
    /// A small piece of work. Call again.
    Busy = 0,
    /// Packing: it needs something to pack. Call [`Packer::add`] or [`Packer::end`].
    Wants,
    /// Unpacking: there is a file or folder in there. Call [`Packer::accept`] or
    /// [`Packer::skip`].
    Found,
    /// The file or folder with [`Packer::name`] is packed or unpacked.
    Made,
    /// That one did not work, but it can go on with the next.
    Trouble,
    Done,
    /// Nothing more can be done.
    Failed,
}

/// The same, and what went wrong.
#[derive(Clone, Copy)]
pub struct Step {
    pub what: What,
    pub why: &'static [u8],
}

const fn just(what: What) -> Step {
    Step { what, why: b"" }
}

/// What unpacking is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Aim {
    /// Only look at what is in it.
    List = 0,
    /// Unpack some of it.
    Some,
    /// Unpack all of it, so it can be refused early if it does not fit.
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    Zip = 0,
    Tar,
    /// A tar file inside a gzip file, such as `.tar.gz`.
    TarGz,
}

// What the machine does next.
const IDLE: u32 = 0;
const WAITING: u32 = 1;
const FOLDERS: u32 = 2;
const CREATING: u32 = 3;
const FINISHING: u32 = 4;
// The rest are in `zip.rs`, `tar.rs` and `make.rs`.
const ZIP: u32 = 10;
const TAR: u32 = 30;
const MAKE: u32 = 50;

/// Contents are moved in pieces of this size, which is also how tar files are divided.
const PIECE: usize = 512;
/// Any name fits in this, too.
const ROOM: usize = 1024;

/// A file that grows to more than this must not be more than [`BOMB`] times its packed size.
/// Nothing honest comes close.
const LARGE: u64 = 32 * 1024 * 1024;
const BOMB: u64 = 200;

/// About how much work it is to move one piece.
const COST: u32 = 2 * (PIECE / 32) as u32;

static LINK: [u8; 39] = *b"This is a link. chos does not have any.";

/// Zeroed memory, then [`Packer::open`] or [`Packer::make`].
#[repr(C)]
pub struct Packer {
    phase: u32,
    /// What comes after a file or folder that is done or skipped.
    after: u32,
    who: Who,
    /// How many minutes the local time is ahead of UTC.
    zone: i32,
    kind: u32,
    aim: u32,
    /// 1 to write over files that are there.
    replace: u32,
    /// About how much work the last step was, in pieces of 32 bytes.
    pub cost: u32,

    /// The ZIP or tar file, how large it is and how far in it we are.
    archive: Id,
    size: u32,
    /// For ZIP files: where the file being unpacked is.
    at: u32,

    // The file or folder being worked on.
    pub name: Text<PATH_TEXT>,
    pub is_folder: u32,
    /// How large it is when it is not packed.
    pub length: u32,
    /// How large it is in the archive.
    pub packed: u32,
    /// Seconds since 1970, or 0 if the archive does not say.
    pub time: u64,
    pub mode: u32,
    crc: u32,
    wanted_crc: u32,
    /// How many bytes of it are done.
    pub done: u32,
    method: u32,
    flags: u32,

    /// Unpacking: the folder everything goes into, and the one for this file.
    into: Id,
    here: Id,
    /// 1 if we made that folder.
    made: u32,
    /// How much of the name has been dealt with.
    name_at: u32,
    /// The file being written, until it is complete.
    making: Id,
    /// 1 if it has another name until then, because it will replace one.
    aside: u32,

    // ZIP files: the list of contents.
    list_at: u32,
    list_end: u32,
    data_end: u32,
    count: u32,
    seen: u32,
    /// How much there is in front of the ZIP file, if it has a program around it.
    front: u32,
    /// Where the current file starts, and how much of its contents was read.
    start: u32,
    read: u32,
    sum: u64,
    packed_sum: u64,
    blocks: u32,

    // tar files, and the gzip file around one.
    gzip: u32,
    gzip_crc: u32,
    gzip_size: u32,
    /// All that has come out, to notice a bomb.
    grown: u64,
    /// How many bytes until the next heading.
    left: u64,
    /// What a long name or other extras for the next file are written in.
    extra: Text<2048>,
    extra_kind: u32,
    extra_left: u64,
    /// 1 if the extras were too long to understand.
    extra_lost: u32,
    long_name: Text<PATH_TEXT>,
    long_size: u64,
    /// 1 if `long_size` is set.
    has_size: u32,

    piece_len: u32,
    piece: [u8; ROOM],

    // Packing.
    top: Id,
    source: Id,
    /// 0 if the contents of `source` cannot be listed.
    inside: u32,
    prefix: Text<PATH_TEXT>,
    modes: [u16; ENTRIES],
    /// 1 for everything that is in the archive already.
    taken: [u8; ENTRIES],

    /// How many files, folders and bytes are done.
    pub files: u32,
    pub folders: u32,
    pub bytes: u64,
    /// How many times there was trouble.
    pub troubles: u32,

    inflater: Inflater,
    deflater: Deflater,
}

impl Packer {
    pub fn is_busy(&self) -> bool {
        self.phase != IDLE
    }

    pub fn archive(&self) -> Id {
        self.archive
    }

    /// How many bytes were packed or unpacked so far.
    pub fn moved(&self) -> u64 {
        self.bytes + self.done as u64
    }

    fn begin(&mut self, who: Who, zone: i32, archive: Id) {
        self.who = who;
        self.zone = zone;
        self.archive = archive;
        self.at = 0;
        self.making = Id::NONE;
        self.count = 0;
        self.seen = 0;
        self.grown = 0;
        self.left = 0;
        self.piece_len = 0;
        self.files = 0;
        self.folders = 0;
        self.bytes = 0;
        self.done = 0;
        self.troubles = 0;
        self.long_name.clear();
        self.has_size = 0;
        self.extra_lost = 0;
        self.name.clear();
    }

    /// Starts to look at or unpack an archive. `into` is the folder that its files go to.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        files: &Files,
        who: Who,
        zone: i32,
        archive: Id,
        into: Id,
        aim: Aim,
        replace: bool,
    ) -> Result<(), Error> {
        files.read(who, archive, 0, &mut [])?;
        self.begin(who, zone, archive);
        self.size = files.info(archive)?.size;
        self.into = into;
        self.aim = aim as u32;
        self.replace = replace as u32;
        self.phase = zip::SNIFFING;
        Ok(())
    }

    pub fn kind(&self) -> Kind {
        match self.kind {
            0 => Kind::Zip,
            1 => Kind::Tar,
            _ => Kind::TarGz,
        }
    }

    /// Stops, and deletes the file that is only half there.
    pub fn stop(&mut self, files: &mut Files) {
        self.drop_made(files);
        // Half an archive would look like a whole one.
        if self.phase >= MAKE {
            let _ = files.remove(self.who, self.archive);
        }
        self.phase = IDLE;
    }

    fn drop_made(&mut self, files: &mut Files) {
        if self.making.exists() {
            let _ = files.remove(self.who, self.making);
            self.making = Id::NONE;
        }
    }

    /// Does a small piece of work.
    pub fn step(&mut self, files: &mut Files) -> Step {
        self.cost = 4;
        match self.phase {
            IDLE => just(What::Done),
            WAITING => just(What::Found),
            FOLDERS => self.make_folders(files),
            CREATING => self.create(files),
            FINISHING => self.finish(files),
            ZIP..TAR => self.zip_step(files),
            TAR..MAKE => self.tar_step(files),
            _ => self.make_step(files),
        }
    }

    /// Unpacks the file or folder that was found.
    pub fn accept(&mut self) {
        if self.phase == WAITING {
            self.here = self.into;
            self.made = 0;
            self.name_at = 0;
            self.phase = FOLDERS;
        }
    }

    /// Leaves it out.
    pub fn skip(&mut self) {
        if self.phase == WAITING {
            self.phase = self.after;
        }
    }

    fn failed(&mut self, files: &mut Files, why: &'static [u8]) -> Step {
        self.stop(files);
        self.troubles += 1;
        Step { what: What::Failed, why }
    }

    fn bomb(&mut self, files: &mut Files) -> Step {
        self.failed(files, b"It would grow to hundreds of times its size. Such files do harm.")
    }

    /// Gives up on this file and goes on with the next.
    fn trouble(&mut self, files: &mut Files, why: &'static [u8]) -> Step {
        self.drop_made(files);
        self.troubles += 1;
        self.phase = self.after;
        Step { what: What::Trouble, why }
    }

    /// Nothing more will fit, so going on makes no sense. Other errors are about one file.
    fn file_error(&mut self, files: &mut Files, error: Error) -> Step {
        if error == Error::DiskFull || error == Error::TooManyFiles || error == Error::Gone {
            self.failed(files, error.text())
        } else {
            self.trouble(files, error.text())
        }
    }

    // ---- Putting files in place ----

    /// Goes to the next folder in the name, and makes it if it is missing.
    fn make_folders(&mut self, files: &mut Files) -> Step {
        let name = &self.name.bytes()[self.name_at as usize..];
        let end = find_byte(name, b'/');
        if end == name.len() && (self.is_folder == 0 || end == 0) {
            if self.is_folder == 0 {
                self.phase = CREATING;
                return just(What::Busy);
            }
            // A folder that was there before keeps the rights that its owner gave it.
            if self.made != 0 {
                let _ = files.set_mode(self.who, self.here, self.mode & 0o755 | 0o700);
            }
            self.folders += 1;
            self.phase = self.after;
            return just(What::Made);
        }
        let part = &name[..end];
        self.name_at += end as u32;
        if end < name.len() {
            self.name_at += 1;
        }
        let place = match files.locate(self.who, self.here, part) {
            Ok(place) => place,
            Err(error) => return self.file_error(files, error),
        };
        if place.found.exists() {
            if !files.is_folder(place.found) {
                return self.trouble(files, b"A file is in the way of this folder.");
            }
            self.here = place.found;
            return just(What::Busy);
        }
        match files.create(self.who, self.here, part, FOLDER) {
            Ok(folder) => {
                self.here = folder;
                self.made = 1;
                just(What::Busy)
            }
            Err(error) => self.file_error(files, error),
        }
    }

    fn create(&mut self, files: &mut Files) -> Step {
        let name = &self.name.bytes()[self.name_at as usize..];
        let place = match files.locate(self.who, self.here, name) {
            Ok(place) => place,
            Err(error) => return self.file_error(files, error),
        };
        self.aside = place.found.exists() as u32;
        if place.found.exists() {
            if files.is_folder(place.found) {
                return self.trouble(files, b"A folder with this name is in the way.");
            }
            if place.found == self.archive {
                return self.trouble(files, b"It would replace the file it comes from.");
            }
            if self.replace == 0 {
                return self.trouble(files, Error::Exists.text());
            }
        }
        if !files.fits(self.length as usize, 0) {
            return self.failed(files, Error::DiskFull.text());
        }
        let name = if self.aside != 0 { &b".unpacking"[..] } else { name };
        match files.create(self.who, self.here, name, FILE) {
            Ok(id) => {
                // Until it is complete, only the owner can open it.
                let _ = files.set_mode(self.who, id, 0o600);
                self.making = id;
                self.crc = 0;
                self.done = 0;
                self.phase = if self.kind == Kind::Zip as u32 { zip::STARTING } else { tar::DATA };
                just(What::Busy)
            }
            Err(error) => self.file_error(files, error),
        }
    }

    /// Adds to the file that is being unpacked.
    fn keep(&mut self, files: &mut Files, count: usize) -> Result<(), Error> {
        let bytes = &self.piece[..count];
        self.crc = crc::crc(self.crc, bytes);
        files.write(self.who, self.making, self.done as usize, bytes)?;
        self.done += count as u32;
        Ok(())
    }

    /// The contents are right. Gives the file its name, time and permissions.
    fn finish(&mut self, files: &mut Files) -> Step {
        let id = self.making;
        if self.time != 0 {
            let _ = files.set_changed(self.who, id, self.time);
        }
        let _ = files.set_mode(self.who, id, self.mode & 0o755 | 0o600);
        if self.aside != 0 {
            let name = &self.name.bytes()[self.name_at as usize..];
            if let Err(error) = files.move_to(self.who, id, self.here, name, true) {
                return self.file_error(files, error);
            }
        }
        self.making = Id::NONE;
        self.files += 1;
        self.bytes += self.length as u64;
        self.done = 0;
        self.phase = self.after;
        just(What::Made)
    }

    /// Reads some bytes of the archive into `piece`. False if they are not all there.
    fn look(&mut self, files: &Files, at: u32, count: usize) -> bool {
        match files.read(self.who, self.archive, at as usize, &mut self.piece[..count]) {
            Ok(read) => read == count,
            Err(_) => false,
        }
    }

    /// True if the name is `word`, or something inside the folder `word`.
    pub fn is_called(&self, word: &[u8]) -> bool {
        is_called(self.name.bytes(), word)
    }
}

/// True if `name` is `word`, or something inside the folder `word`.
pub fn is_called(name: &[u8], word: &[u8]) -> bool {
    let mut word = word;
    while !word.is_empty() && word[word.len() - 1] == b'/' {
        word = &word[..word.len() - 1];
    }
    if starts_with(word, b"./") {
        word = &word[2..];
    }
    starts_with(name, word)
        && (name.len() == word.len() || word.is_empty() || name[word.len()] == b'/')
}

/// Checks a name from an archive and writes it with one `/` between its parts and none
/// around it. Only names that stay inside the folder they are unpacked to are accepted.
fn read_name(from: &[u8], out: &mut Text<PATH_TEXT>) -> Result<(), Error> {
    out.clear();
    if !from.is_empty() && from[0] == b'/' {
        return Err(Error::BadName);
    }
    let mut at = 0;
    while at < from.len() {
        let end = at + find_byte(&from[at..], b'/');
        let part = &from[at..end];
        at = end + 1;
        // `./name` is how tar files often write things.
        if part.is_empty() || same(part, b".") {
            continue;
        }
        if !out.is_empty() {
            out.push(b'/');
        }
        if part.len() > out.room() {
            return Err(Error::PathTooLong);
        }
        let start = out.len();
        out.add(part);
        plain(&mut out.bytes_mut()[start..]);
        // This refuses `..`, and any `\` or `:`.
        crate::files::check_name(&out.bytes()[start..])?;
    }
    if out.is_empty() { Err(Error::BadName) } else { Ok(()) }
}

/// Shows a name that was refused. What cannot be shown becomes `?`.
fn show_name(from: &[u8], out: &mut Text<PATH_TEXT>) {
    out.set(from);
    plain(out.bytes_mut());
    let mut i = 0;
    while i < out.len() {
        if out.bytes()[i] < b' ' || out.bytes()[i] == 0x7f {
            out.bytes_mut()[i] = b'?';
        }
        i += 1;
    }
}

/// Old ZIP files have letters in ways that they do not name. Those become `_`.
fn plain(name: &mut [u8]) {
    let mut at = 0;
    while at < name.len() {
        let letter = crate::text::decode(&name[at..]);
        if name[at] >= 0x80 && letter.len == 1 {
            name[at] = b'_';
        }
        at += letter.len as usize;
    }
}

fn two(bytes: &[u8], at: usize) -> u32 {
    bytes[at] as u32 | (bytes[at + 1] as u32) << 8
}

fn four(bytes: &[u8], at: usize) -> u32 {
    two(bytes, at) | two(bytes, at + 2) << 16
}

fn put_two(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at] = value as u8;
    bytes[at + 1] = (value >> 8) as u8;
}

fn put_four(bytes: &mut [u8], at: usize, value: u32) {
    put_two(bytes, at, value);
    put_two(bytes, at + 2, value >> 16);
}
