//! Reading tar files, also inside a gzip file.
//!
//! A tar file is a row of pieces of 512 bytes: for each file a heading, and then its contents.
//! There is no list, so it is read from the start to the end.

use super::inflate::Progress;
use super::*;
use crate::text::{copy, parse_number};

const HEADING: u32 = TAR;
const EXTRA: u32 = TAR + 1;
pub(super) const DATA: u32 = TAR + 2;
const SKIPPING: u32 = TAR + 3;
const DRAINING: u32 = TAR + 4;

// Where it is in a gzip file.
const GZIP_NONE: u32 = 0;
const GZIP_HEADING: u32 = 1;
const GZIP_DATA: u32 = 2;
const GZIP_END: u32 = 3;

/// What [`Packer::pull`] found.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Pull {
    /// `piece` has the next 512 bytes.
    Ready = 0,
    /// Not yet. Come back later.
    Again,
    End,
    Damaged,
    Bomb,
}

/// The check number of a heading is the sum of its bytes, with spaces in its own place.
pub(super) fn heading_sum(piece: &[u8]) -> u32 {
    let mut sum = 0;
    let mut i = 0;
    while i < PIECE {
        sum += if (148..156).contains(&i) { b' ' as u32 } else { piece[i] as u32 };
        i += 1;
    }
    sum
}

pub(super) fn is_heading(piece: &[u8]) -> bool {
    heading_sum(piece) as u64 == number(&piece[148..156])
}

/// Reads a number, which is written with the digits 0 to 7 or, if it is large, in bytes.
fn number(text: &[u8]) -> u64 {
    let mut value = 0u64;
    if text[0] & 0x80 != 0 {
        let mut i = 1;
        while i < text.len() {
            if value >> 56 != 0 {
                return u64::MAX;
            }
            value = value << 8 | text[i] as u64;
            i += 1;
        }
        return value;
    }
    let mut i = 0;
    while i < text.len() && text[i] == b' ' {
        i += 1;
    }
    while i < text.len() && text[i] >= b'0' && text[i] < b'8' {
        value = value << 3 | (text[i] - b'0') as u64;
        i += 1;
    }
    value
}

fn until_zero(text: &[u8]) -> &[u8] {
    &text[..find_byte(text, 0)]
}

impl Packer {
    pub(super) fn start_tar(&mut self) -> Step {
        self.gzip = if self.kind == Kind::TarGz as u32 { GZIP_HEADING } else { GZIP_NONE };
        self.phase = HEADING;
        self.after = SKIPPING;
        just(What::Busy)
    }

    fn tar_damaged(&mut self, files: &mut Files) -> Step {
        self.failed(files, b"The tar file is damaged or cut short.")
    }

    pub(super) fn tar_step(&mut self, files: &mut Files) -> Step {
        self.cost = COST;
        if self.phase == DATA && self.done == self.length {
            self.phase = FINISHING;
            return just(What::Busy);
        }
        if self.phase == SKIPPING {
            if self.left == 0 {
                self.phase = HEADING;
                return just(What::Busy);
            }
            if self.gzip == GZIP_NONE {
                // `left` was checked against the size of the file.
                self.at += self.left as u32;
                self.left = 0;
                return just(What::Busy);
            }
        }
        let pull = self.pull(files);
        if pull == Pull::Again {
            return just(What::Busy);
        }
        if pull == Pull::Bomb {
            return self.bomb(files);
        }
        if pull == Pull::End && (self.phase == DRAINING || self.phase == HEADING) {
            self.phase = IDLE;
            return just(What::Done);
        }
        if pull != Pull::Ready {
            return self.tar_damaged(files);
        }
        if self.phase == HEADING {
            return self.read_heading(files);
        }
        if self.phase == DRAINING {
            return just(What::Busy);
        }
        self.left -= PIECE as u64;
        if self.phase == DATA {
            let left = self.length - self.done;
            let count = if left < PIECE as u32 { left as usize } else { PIECE };
            if let Err(error) = self.keep(files, count) {
                return self.file_error(files, error);
            }
        } else if self.phase == EXTRA {
            let left = self.extra_left;
            let count = if left < PIECE as u64 { left as usize } else { PIECE };
            if count > self.extra.room() {
                self.extra_lost = 1;
            }
            self.extra.add(&self.piece[..count]);
            self.extra_left -= count as u64;
            if self.extra_left == 0 {
                self.read_extra();
                self.phase = SKIPPING;
            }
        }
        just(What::Busy)
    }

    /// Gets the next 512 bytes.
    fn pull(&mut self, files: &Files) -> Pull {
        if self.gzip == GZIP_NONE {
            if self.at == self.size {
                return Pull::End;
            }
            if !self.look(files, self.at, PIECE) {
                return Pull::Damaged;
            }
            self.at += PIECE as u32;
            return Pull::Ready;
        }
        if self.gzip == GZIP_HEADING {
            self.gzip_heading(files)
        } else if self.gzip == GZIP_DATA {
            self.gzip_data(files)
        } else if self.piece_len != 0 {
            Pull::Damaged
        } else {
            Pull::End
        }
    }

    /// Goes past the heading: ten bytes, and then perhaps a name, a comment and so on.
    /// None of it is needed here.
    fn gzip_heading(&mut self, files: &Files) -> Pull {
        let left = (self.size - self.at) as usize;
        let mut start = [0u8; PIECE];
        let room = if left < PIECE { left } else { PIECE };
        let count =
            files.read(self.who, self.archive, self.at as usize, &mut start[..room]).unwrap_or(0);
        if count < 12 || start[0] != 0x1f || start[1] != 0x8b || start[2] != 8 {
            return Pull::Damaged;
        }
        let flags = start[3] as u32;
        let mut at = 10;
        if flags & 4 != 0 {
            at += 2 + two(&start, 10) as usize;
        }
        // The name and the comment end with a zero.
        let mut texts = (flags >> 3 & 1) + (flags >> 4 & 1);
        while texts > 0 && at < count {
            at += find_byte(&start[at..count], 0) + 1;
            texts -= 1;
        }
        if flags & 2 != 0 {
            at += 2;
        }
        if at >= count {
            return Pull::Damaged;
        }
        self.at += at as u32;
        self.gzip_crc = 0;
        self.gzip_size = 0;
        self.inflater.start();
        self.gzip = GZIP_DATA;
        Pull::Again
    }

    fn gzip_data(&mut self, files: &Files) -> Pull {
        let from = self.piece_len as usize;
        let count = copy(&mut self.piece[from..PIECE], self.inflater.out());
        if count > 0 {
            self.inflater.take(count);
            self.gzip_crc = crc::crc(self.gzip_crc, &self.piece[from..from + count]);
            self.gzip_size = self.gzip_size.wrapping_add(count as u32);
            self.grown += count as u64;
            if self.grown > LARGE && self.grown / BOMB > self.size as u64 {
                return Pull::Bomb;
            }
            self.piece_len = (from + count) as u32;
            if from + count < PIECE {
                return Pull::Again;
            }
            self.piece_len = 0;
            return Pull::Ready;
        }
        match self.inflater.step() {
            Progress::More => Pull::Again,
            Progress::Broken => Pull::Damaged,
            Progress::Hungry => {
                let (at, room) = (self.at as usize, &mut self.inflater.input);
                let read = files.read(self.who, self.archive, at, room).unwrap_or(0);
                self.inflater.filled(read);
                self.at += read as u32;
                Pull::Again
            }
            Progress::Done => {
                if self.inflater.out().is_empty() {
                    self.gzip_end(files)
                } else {
                    Pull::Again
                }
            }
        }
    }

    /// After the data come its check number and its length.
    fn gzip_end(&mut self, files: &Files) -> Pull {
        self.at -= self.inflater.unused();
        let mut end = [0u8; 8];
        let read = files.read(self.who, self.archive, self.at as usize, &mut end).unwrap_or(0);
        if read != 8 || four(&end, 0) != self.gzip_crc || four(&end, 4) != self.gzip_size {
            return Pull::Damaged;
        }
        self.at += 8;
        // There can be another one right after it. Anything else there is ignored.
        let more = files.read(self.who, self.archive, self.at as usize, &mut end).unwrap_or(0);
        self.gzip =
            if more == 8 && end[0] == 0x1f && end[1] == 0x8b { GZIP_HEADING } else { GZIP_END };
        Pull::Again
    }

    fn read_heading(&mut self, files: &mut Files) -> Step {
        let mut i = 0;
        while i < PIECE && self.piece[i] == 0 {
            i += 1;
        }
        if i == PIECE {
            // Empty pieces are the end. Reading on checks the rest of a gzip file.
            self.phase = DRAINING;
            if self.gzip == GZIP_NONE {
                self.phase = IDLE;
                return just(What::Done);
            }
            return just(What::Busy);
        }
        if !is_heading(&self.piece) {
            return self.tar_damaged(files);
        }
        let piece = &self.piece;
        let kind = piece[156];
        let own_size = number(&piece[124..136]);
        self.mode = number(&piece[100..108]) as u32 & 0o777;
        self.time = number(&piece[136..148]);
        if self.time >> 40 != 0 {
            self.time = 0; // No such year.
        }
        let extra = kind == b'L' || kind == b'K' || kind == b'x' || kind == b'g';
        let mut size = if self.has_size != 0 && !extra { self.long_size } else { own_size };
        if (b'1'..=b'6').contains(&kind) {
            size = 0; // Only files have contents, whatever the heading says.
        }
        let rest = (self.size - self.at) as u64;
        let pieces = size / PIECE as u64 + !size.is_multiple_of(PIECE as u64) as u64;
        if size > u32::MAX as u64 || self.gzip == GZIP_NONE && pieces * PIECE as u64 > rest {
            return self.tar_damaged(files);
        }
        self.left = pieces * PIECE as u64;
        if extra {
            self.extra_kind = kind as u32;
            self.extra_left = size;
            self.extra.clear();
            self.phase = if size == 0 { SKIPPING } else { EXTRA };
            return just(What::Busy);
        }
        self.length = size as u32;
        self.packed = size as u32;
        self.name_found(files, kind)
    }

    /// Works out the name of a file after its heading, and what to do with it.
    fn name_found(&mut self, files: &mut Files, kind: u8) -> Step {
        if self.long_name.is_empty() {
            let piece = &self.piece;
            // The usual sort has more of the name in another place.
            let more = until_zero(&piece[345..500]);
            if starts_with(&piece[257..], b"ustar\0") && !more.is_empty() {
                self.long_name.add(more);
                self.long_name.push(b'/');
            }
            self.long_name.add(until_zero(&piece[..100]));
        }
        let long = self.long_name.bytes();
        let slash = !long.is_empty() && long[long.len() - 1] == b'/';
        let top = same(long, b".") || same(long, b"./");
        self.is_folder = (kind == b'5' || slash) as u32;
        let named = read_name(long, &mut self.name);
        if named.is_err() {
            show_name(long, &mut self.name);
        }
        let lost = self.extra_lost != 0;
        self.long_name.clear();
        self.has_size = 0;
        self.extra_lost = 0;
        if top {
            self.phase = SKIPPING; // The folder they go to. It is there already.
            return just(What::Busy);
        }
        if lost {
            return self.trouble(files, Error::PathTooLong.text());
        }
        if let Err(error) = named {
            return self.trouble(files, error.text());
        }
        if kind == b'1' || kind == b'2' {
            return self.trouble(files, &LINK);
        }
        if kind != 0 && kind != b'0' && kind != b'5' && kind != b'7' {
            return self.trouble(files, b"This is not a file or folder, so it is left out.");
        }
        self.phase = WAITING;
        just(What::Found)
    }

    /// Takes what the next file needs from the extras before it.
    fn read_extra(&mut self) {
        if self.extra_kind == b'L' as u32 {
            let name = until_zero(self.extra.bytes());
            if name.len() > PATH_TEXT {
                self.extra_lost = 1;
            }
            self.long_name.set(name);
            return;
        }
        if self.extra_kind != b'x' as u32 {
            return;
        }
        // Lines such as `28 path=some/long/name`, where 28 is the length of the line.
        let text = self.extra.bytes();
        let mut at = 0;
        while at < text.len() {
            let space = at + find_byte(&text[at..], b' ');
            let Some(length) = parse_number(&text[at..space]) else { return };
            if length < 4 || length > (text.len() - at) as u64 {
                return;
            }
            let end = at + length as usize;
            if space + 1 >= end {
                return;
            }
            let line = &text[space + 1..end - 1];
            let middle = find_byte(line, b'=');
            if middle < line.len() {
                let (key, value) = (&line[..middle], &line[middle + 1..]);
                if same(key, b"path") {
                    if value.len() > PATH_TEXT {
                        self.extra_lost = 1;
                    }
                    self.long_name.set(value);
                } else if same(key, b"size") {
                    self.long_size = parse_number(value).unwrap_or(u64::MAX);
                    self.has_size = 1;
                }
            }
            at = end;
        }
    }
}
