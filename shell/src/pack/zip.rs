//! Reading ZIP files.
//!
//! The list at the end of the file says what is in it. Only that list is believed: what is
//! written in front of each file is used for nothing but finding where it starts.

use super::inflate::Progress;
use super::*;
use crate::clock;
use crate::files::{BLOCKS, blocks_for};
use crate::text::copy;

pub(super) const SNIFFING: u32 = ZIP;
const ENDING: u32 = ZIP + 1;
const CHECKING: u32 = ZIP + 2;
const LISTING: u32 = ZIP + 3;
pub(super) const STARTING: u32 = ZIP + 4;
const DATA: u32 = ZIP + 5;

/// The end of the list, without the comment that can follow it.
pub(super) const END_SIZE: usize = 22;
pub(super) const ENTRY_SIZE: usize = 46;
pub(super) const START_SIZE: usize = 30;

impl Packer {
    pub(super) fn zip_step(&mut self, files: &mut Files) -> Step {
        match self.phase {
            SNIFFING => self.sniff(files),
            ENDING => self.find_end(files),
            CHECKING => self.check_entry(files),
            LISTING => self.next_entry(files),
            STARTING => self.find_start(files),
            _ => self.zip_data(files),
        }
    }

    fn zip_damaged(&mut self, files: &mut Files) -> Step {
        self.failed(files, b"The ZIP file is damaged or cut short.")
    }

    fn part_damaged(&mut self, files: &mut Files) -> Step {
        self.trouble(files, b"This part of the ZIP file is damaged.")
    }

    /// Finds out what kind of archive it is. The name does not matter.
    fn sniff(&mut self, files: &mut Files) -> Step {
        self.after = IDLE;
        if self.look(files, 0, 4) {
            if self.piece[0] == 0x1f && self.piece[1] == 0x8b {
                self.kind = Kind::TarGz as u32;
                return self.start_tar();
            }
            let zip =
                starts_with(&self.piece, b"PK\x03\x04") || starts_with(&self.piece, b"PK\x05\x06");
            if !zip && self.look(files, 0, PIECE) && tar::is_heading(&self.piece) {
                self.kind = Kind::Tar as u32;
                return self.start_tar();
            }
        }
        // Anything can be in front of a ZIP file, so look at the end.
        self.kind = Kind::Zip as u32;
        self.at = self.size;
        self.phase = ENDING;
        just(What::Busy)
    }

    /// Looks for the end of the list, backwards from the end of the file.
    fn find_end(&mut self, files: &mut Files) -> Step {
        /// How long the comment after it can be.
        const COMMENT: u32 = 0xffff;
        let high = self.at;
        let low = high.saturating_sub(PIECE as u32);
        let count = (high - low) as usize;
        if count < END_SIZE || self.size - high > COMMENT || !self.look(files, low, count) {
            return self.failed(files, b"This is not a ZIP or tar file, or it is cut short.");
        }
        self.cost = 16;
        let mut i = count - END_SIZE + 1;
        while i > 0 {
            i -= 1;
            let end = low + i as u32 + END_SIZE as u32;
            let piece = &self.piece[i..];
            if starts_with(piece, b"PK\x05\x06") && end + two(piece, 20) <= self.size {
                return self.read_end(files, low + i as u32, i);
            }
        }
        // The next piece shares a little with this one, in case the end lies across both.
        self.at = low + END_SIZE as u32 - 1;
        if low == 0 {
            self.at = 0;
        }
        just(What::Busy)
    }

    fn read_end(&mut self, files: &mut Files, at: u32, from: usize) -> Step {
        let piece = &self.piece[from..];
        let (disks, here) = (four(piece, 4), two(piece, 8));
        let (count, size, start) = (two(piece, 10), four(piece, 12), four(piece, 16));
        if count == 0xffff || size == u32::MAX || start == u32::MAX {
            return self
                .failed(files, b"This is a very large ZIP file (ZIP64). chos cannot open those.");
        }
        if disks != 0 || here != count {
            return self.failed(files, b"This is one part of several. chos cannot open those.");
        }
        // With something in front of it, all places are off by as much.
        if size > at || start > at - size {
            return self.zip_damaged(files);
        }
        self.count = count;
        self.seen = 0;
        self.data_end = at - size;
        self.list_end = at;
        self.list_at = at - size;
        self.front = at - size - start;
        self.sum = 0;
        self.packed_sum = 0;
        self.blocks = 0;
        self.phase = CHECKING;
        just(What::Busy)
    }

    /// Reads one line of the list into `piece` and returns how long the line is, or 0.
    fn read_entry(&mut self, files: &Files) -> u32 {
        if self.list_at + ENTRY_SIZE as u32 > self.list_end
            || !self.look(files, self.list_at, ENTRY_SIZE)
            || !starts_with(&self.piece, b"PK\x01\x02")
        {
            return 0;
        }
        let all =
            ENTRY_SIZE as u32 + two(&self.piece, 28) + two(&self.piece, 30) + two(&self.piece, 32);
        if self.list_at + all > self.list_end { 0 } else { all }
    }

    /// Goes through the whole list first, so that a bad file is refused before anything of
    /// it is unpacked.
    fn check_entry(&mut self, files: &mut Files) -> Step {
        if self.seen < self.count {
            let all = self.read_entry(files);
            if all == 0 {
                return self.zip_damaged(files);
            }
            self.packed_sum +=
                (START_SIZE as u32 + two(&self.piece, 28)) as u64 + four(&self.piece, 20) as u64;
            let length = four(&self.piece, 24);
            self.sum += length as u64;
            self.blocks = self.blocks.saturating_add(blocks_for(length as usize) as u32);
            self.list_at += all;
            self.seen += 1;
            return just(What::Busy);
        }
        // A famous kind of bomb uses the same data for many files.
        if self.packed_sum > (self.data_end - self.front) as u64 {
            return self
                .failed(files, b"Files in this ZIP file share their data. That does harm (bomb).");
        }
        if self.sum > LARGE && self.sum / BOMB > self.size as u64 {
            return self.bomb(files);
        }
        if self.aim == Aim::All as u32 && self.replace == 0 {
            let used = files.usage();
            if self.blocks > BLOCKS as u32 - used.blocks {
                return self.failed(files, Error::DiskFull.text());
            }
            if self.count > ENTRIES as u32 - used.entries {
                return self.failed(files, Error::TooManyFiles.text());
            }
        }
        self.list_at = self.data_end;
        self.seen = 0;
        self.after = LISTING;
        self.phase = LISTING;
        just(What::Busy)
    }

    fn next_entry(&mut self, files: &mut Files) -> Step {
        if self.seen == self.count {
            self.phase = IDLE;
            return just(What::Done);
        }
        let all = self.read_entry(files);
        if all == 0 {
            return self.zip_damaged(files);
        }
        let piece = &self.piece;
        let made_by = piece[5];
        self.flags = two(piece, 8);
        self.method = two(piece, 10);
        self.wanted_crc = four(piece, 16);
        self.packed = four(piece, 20);
        self.length = four(piece, 24);
        self.start = four(piece, 42);
        let outside = four(piece, 38);
        self.time = time_of(two(piece, 14), two(piece, 12), self.zone);
        let name_len = two(piece, 28) as usize;
        // Linux keeps the permissions here. Windows has a mark for files that are read only.
        self.mode = if made_by == 3 && outside >> 16 & 0o777 != 0 {
            outside >> 16 & 0o777
        } else if outside & 1 != 0 {
            0o555
        } else {
            0o755
        };
        let link = made_by == 3 && outside >> 28 == 0o12;
        let name_at = self.list_at + ENTRY_SIZE as u32;
        self.list_at += all;
        self.seen += 1;

        let fits = name_len <= ROOM && self.look(files, name_at, name_len);
        // The length was checked above, so only a name that is too long fails here.
        let shown = if fits { name_len } else { 0 };
        let piece = &self.piece;
        self.is_folder = (shown > 0 && piece[shown - 1] == b'/') as u32;
        if made_by != 3 && self.is_folder == 0 {
            self.mode &= 0o666;
        }
        if let Err(error) = read_name(&piece[..shown], &mut self.name) {
            let why = if fits { error.text() } else { Error::PathTooLong.text() };
            show_name(&piece[..shown], &mut self.name);
            return self.trouble(files, why);
        }
        if link {
            return self.trouble(files, &LINK);
        }
        if self.aim != Aim::List as u32 && self.is_folder == 0 {
            if self.flags & 1 != 0 {
                return self
                    .trouble(files, b"It is locked with a password. chos cannot open that yet.");
            }
            if self.method != 0 && self.method != 8 {
                return self.trouble(files, b"It is packed in a way that chos does not know.");
            }
        }
        self.phase = WAITING;
        just(What::Found)
    }

    /// Finds where the contents of the file begin.
    fn find_start(&mut self, files: &mut Files) -> Step {
        let at = self.front as u64 + self.start as u64;
        let end = self.data_end as u64;
        if at + START_SIZE as u64 > end
            || !self.look(files, at as u32, START_SIZE)
            || !starts_with(&self.piece, b"PK\x03\x04")
        {
            return self.part_damaged(files);
        }
        let names = two(&self.piece, 26) + two(&self.piece, 28);
        let at = at + START_SIZE as u64 + names as u64;
        if at + self.packed as u64 > end {
            return self.part_damaged(files);
        }
        self.at = at as u32;
        self.read = 0;
        if self.method != 0 {
            self.inflater.start();
        }
        self.phase = DATA;
        just(What::Busy)
    }

    fn zip_data(&mut self, files: &mut Files) -> Step {
        let left = self.packed - self.read;
        let count = if left < PIECE as u32 { left as usize } else { PIECE };
        self.cost = COST;
        if self.method == 0 {
            if count == 0 {
                return self.check_contents(files);
            }
            if !self.look(files, self.at + self.read, count) {
                return self.part_damaged(files);
            }
            self.read += count as u32;
            return self.keep_piece(files, count);
        }
        match self.inflater.step() {
            Progress::More => {}
            Progress::Hungry => {
                let (at, room) = ((self.at + self.read) as usize, self.inflater.room());
                let count = if room.len() < left as usize { room.len() } else { left as usize };
                let read = files.read(self.who, self.archive, at, &mut room[..count]).unwrap_or(0);
                self.inflater.filled(read);
                self.read += read as u32;
            }
            Progress::Done => {
                if self.inflater.out().is_empty() {
                    return self.check_contents(files);
                }
            }
            Progress::Broken => return self.part_damaged(files),
        }
        loop {
            let count = copy(&mut self.piece, self.inflater.out());
            if count == 0 {
                return just(What::Busy);
            }
            self.inflater.take(count);
            let step = self.keep_piece(files, count);
            if step.what != What::Busy {
                return step;
            }
        }
    }

    /// Never writes more than the list promised.
    fn keep_piece(&mut self, files: &mut Files, count: usize) -> Step {
        if count as u32 > self.length - self.done {
            return self
                .trouble(files, b"It is larger inside than it says. That can do harm (bomb).");
        }
        match self.keep(files, count) {
            Ok(()) => just(What::Busy),
            Err(error) => self.file_error(files, error),
        }
    }

    fn check_contents(&mut self, files: &mut Files) -> Step {
        if self.done != self.length || self.crc != self.wanted_crc {
            return self.trouble(files, b"It is damaged: the check number is wrong.");
        }
        self.phase = FINISHING;
        just(What::Busy)
    }
}

/// Turns the date and time of a ZIP file, which is local time, into seconds since 1970.
fn time_of(date: u32, time: u32, zone: i32) -> u64 {
    let (year, month, day) = ((date >> 9) + 1980, date >> 5 & 15, date & 31);
    if month == 0 || month > 12 || day == 0 {
        return 0;
    }
    let local = clock::days(year, month, day) as i64 * 86_400
        + ((time >> 11) * 3600 + (time >> 5 & 63) * 60 + (time & 31) * 2) as i64;
    let seconds = local - zone as i64 * 60;
    if seconds > 0 { seconds as u64 } else { 0 }
}
