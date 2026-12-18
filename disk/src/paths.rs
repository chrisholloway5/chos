//! Paths: from text to a file and back. Linux and Windows paths both work.

use crate::disk::Disk;
use crate::error::Error;
use crate::files::{DEPTH_MAX, FOLDER, Id, PASS, RECORD_WORDS, Who};
use crate::names::{Name, is_separator, lower, same_name};

/// The longest path, in bytes.
pub const PATH_MAX: usize = 4096;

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

/// How to write a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Style {
    Linux,
    Windows,
}

impl<const F: usize> Disk<F> {
    /// Follows a path, starting from `from` unless it starts with a slash. The last part
    /// does not have to exist. From a folder in a snapshot, all of it is in there.
    pub fn locate(&mut self, who: Who, from: Id, path: &[u8]) -> Result<Place, Error> {
        let root = self.ask(from)?;
        if path.is_empty() {
            return Err(Error::NotFound);
        }
        if path.len() > PATH_MAX {
            return Err(Error::PathTooLong);
        }
        let mut at = 0;
        if path.len() >= 2 && path[1] == b':' && path[0].is_ascii_alphabetic() {
            if lower(path[0]) != b'c' {
                return Err(Error::NoDrive);
            }
            at = 2;
        } else if path.len() >= 2 && path[0] == b'\\' && path[1] == b'\\' {
            return Err(Error::NoNetwork);
        }
        let when = from.when;
        let slash = is_separator(path[path.len() - 1]) as u32;
        let mut here = Id::TOP.number;
        if at >= path.len() || !is_separator(path[at]) {
            here = from.number;
            self.live_folder(&root, here)?;
        }
        loop {
            while at < path.len() && is_separator(path[at]) {
                at += 1;
            }
            let start = at;
            while at < path.len() && !is_separator(path[at]) {
                at += 1;
            }
            let id = Id { number: here, when };
            if start == at {
                // The path ended with `/`, `.` or `..`.
                return Ok(Place { folder: id, found: id, name_start: 0, name_len: 0, slash });
            }
            let record = self.record(&root, here)?;
            if record.kind != FOLDER {
                return Err(Error::NotFolder);
            }
            if !record.may(who, PASS) {
                return Err(Error::NotAllowed);
            }
            let name = &path[start..at];
            if name.len() == 1 && name[0] == b'.' {
                continue;
            }
            if name.len() == 2 && name[0] == b'.' && name[1] == b'.' {
                here = record.parent;
                continue;
            }
            let next = self.entry(&root, here, name)?.number;
            let mut rest = at;
            while rest < path.len() && is_separator(path[rest]) {
                rest += 1;
            }
            if rest == path.len() {
                if slash != 0 && next != 0 && self.record(&root, next)?.kind != FOLDER {
                    return Err(Error::NotFolder);
                }
                return Ok(Place {
                    folder: id,
                    found: Id { number: next, when: if next == 0 { 0 } else { when } },
                    name_start: start as u32,
                    name_len: name.len() as u32,
                    slash,
                });
            }
            if next == 0 {
                return Err(Error::NotFound);
            }
            here = next;
        }
    }

    /// Follows a path to something that exists.
    pub fn find(&mut self, who: Who, from: Id, path: &[u8]) -> Result<Id, Error> {
        let place = self.locate(who, from, path)?;
        if place.found.exists() { Ok(place.found) } else { Err(Error::NotFound) }
    }

    /// Copies the name as Windows people know it: `/home` is `C:\Users`.
    pub fn windows_name(&mut self, id: Id, name: &mut Name) -> Result<(), Error> {
        self.name(id, name)?;
        if same_name(name.bytes(), b"home") && self.parent(id)?.number == Id::TOP.number {
            name.set(b"Users");
        }
        Ok(())
    }

    /// Writes the full path of something, and says how long it is. Fails for things in the
    /// bin, and if there is not enough room.
    pub fn path(&mut self, id: Id, style: Style, out: &mut [u8]) -> Result<usize, Error> {
        let root = self.ask(id)?;
        self.climb(&root, id.number, 0, &mut 0)?;
        let windows = style == Style::Windows;
        let slash = if windows { b'\\' } else { b'/' };
        let drive: &[u8] = if windows { b"C:" } else { b"" };
        let mut len = drive.len();
        if out.len() <= len {
            return Err(Error::PathTooLong);
        }
        crate::block::copy(out, drive);
        if id.number == Id::TOP.number {
            out[len] = slash;
            len += 1;
        } else {
            len += self.write_path(
                Id { number: Id::TOP.number, ..id },
                id,
                slash,
                windows,
                &mut out[len..],
            )?;
        }
        Ok(len)
    }

    /// Writes the path from `top` down to `id`, such as `/b/c.txt` for `c.txt` in `b` in
    /// `top`. Writes nothing if they are the same.
    pub fn path_below(
        &mut self,
        top: Id,
        id: Id,
        slash: u8,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        self.ask(id)?;
        self.write_path(top, id, slash, false, out)
    }

    /// Names are found from the last to the first. So they are written to the end first,
    /// and moved to the start when all are there.
    fn write_path(
        &mut self,
        top: Id,
        id: Id,
        slash: u8,
        windows: bool,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let root = self.root_at(id.when)?;
        let (mut at, mut start) = (id.number, out.len());
        for _ in 0..=DEPTH_MAX {
            if at == top.number || at == Id::TOP.number || at >= Id::BINS {
                let len = out.len() - start;
                for i in 0..len {
                    out[i] = out[start + i];
                }
                return Ok(len);
            }
            let record = self.record(&root, at)?;
            let Some(found) = self.get_in(&root, &crate::files::record_key(at))? else {
                return Err(Error::Gone);
            };
            let from = 4 * (found.item.value + RECORD_WORDS);
            let bytes = self.blocks[found.frame as usize].bytes();
            let mut name = &bytes[from..from + record.name_len as usize];
            if windows && record.parent == Id::TOP.number && same_name(name, b"home") {
                name = b"Users"; // `/home` is `C:\Users`.
            }
            if start < name.len() + 1 {
                return Err(Error::PathTooLong);
            }
            start -= name.len();
            crate::block::copy(&mut out[start..], name);
            start -= 1;
            out[start] = slash;
            at = record.parent;
        }
        Err(Error::Damaged)
    }
}
