//! Making ZIP and tar files.

use super::inflate::Progress;
use super::*;
use crate::clock;
use crate::text::copy;

const WANTING: u32 = MAKE;
const VISITING: u32 = MAKE + 1;
const PACKING: u32 = MAKE + 2;
const CLOSING: u32 = MAKE + 3;
const NEXT: u32 = MAKE + 4;
const LISTING: u32 = MAKE + 5;
const ENDING: u32 = MAKE + 6;
const NAMING: u32 = MAKE + 7;
const TAR_HEADING: u32 = MAKE + 8;
const TAR_PACKING: u32 = MAKE + 9;
const TAR_ENDING: u32 = MAKE + 10;
const GZIP_ENDING: u32 = MAKE + 11;

/// What the mode of a folder has, next to its permissions.
const FOLDER_BIT: u32 = 0o40_000;
const FILE_BIT: u32 = 0o100_000;

impl Packer {
    /// Starts to fill a new, empty file.
    pub fn make(&mut self, who: Who, zone: i32, archive: Id, kind: Kind) {
        self.begin(who, zone, archive);
        self.size = 0;
        self.kind = kind as u32;
        self.modes = [0; ENTRIES];
        self.taken = [0; ENTRIES];
        self.gzip_crc = 0;
        self.gzip_size = 0;
        if kind == Kind::TarGz {
            self.deflater.start();
        }
        self.after = NEXT;
        self.phase = WANTING;
    }

    /// Packs something, after [`What::Wants`]. A folder is packed with everything in it.
    /// `name` is what it is called in the archive. It can have folders in it.
    pub fn add(&mut self, id: Id, name: &[u8]) {
        if self.phase == WANTING {
            self.top = id;
            self.source = id;
            self.inside = 1;
            self.prefix.set(name);
            self.phase = VISITING;
        }
    }

    /// There is nothing more to pack.
    pub fn end(&mut self) {
        if self.phase == WANTING {
            self.list_at = 0;
            self.list_end = self.size;
            self.seen = 0;
            self.phase = if self.kind == Kind::Zip as u32 { LISTING } else { TAR_ENDING };
        }
    }

    pub(super) fn make_step(&mut self, files: &mut Files) -> Step {
        self.cost = COST;
        let full = self.kind == Kind::TarGz as u32 && self.deflater.room() < PIECE;
        if full && self.phase != GZIP_ENDING {
            self.deflater.step();
            return self.write_packed(files);
        }
        match self.phase {
            WANTING => just(What::Wants),
            VISITING => self.visit(files),
            PACKING => self.pack(files),
            CLOSING => self.close(files),
            NEXT => self.go_on(files),
            LISTING => self.list(files),
            ENDING => self.write_end(files),
            NAMING => self.write_name(files),
            TAR_HEADING => self.write_heading(files),
            TAR_PACKING => self.put_in_tar(files),
            TAR_ENDING => self.end_tar(files),
            _ => self.end_gzip(files),
        }
    }

    /// Adds the first bytes of `piece` to the end of the archive as they are.
    fn add_piece(&mut self, files: &mut Files, count: usize) -> Result<(), Error> {
        files.write(self.who, self.archive, self.size as usize, &self.piece[..count])?;
        self.size += count as u32;
        Ok(())
    }

    /// Adds what the deflater has ready.
    fn write_packed(&mut self, files: &mut Files) -> Step {
        let bytes = self.deflater.out();
        let result = files.write(self.who, self.archive, self.size as usize, bytes);
        self.size += bytes.len() as u32;
        self.deflater.take();
        self.written(files, result)
    }

    /// An archive that is not complete is of no use, so there is no going on after this.
    fn written(&mut self, files: &mut Files, result: Result<(), Error>) -> Step {
        match result {
            Ok(()) => just(What::Busy),
            Err(error) => self.failed(files, error.text()),
        }
    }

    // ---- Both kinds ----

    /// Starts with one file or folder.
    fn visit(&mut self, files: &mut Files) -> Step {
        let id = self.source;
        self.name.set(self.prefix.bytes());
        let Ok(info) = files.info(id) else {
            return self.trouble(files, Error::Gone.text());
        };
        let before = self.name.len();
        let _ = files.path_below(self.top, id, b'/', &mut self.name);
        self.is_folder = (info.kind == FOLDER) as u32;
        self.length = if info.kind == FOLDER { 0 } else { info.size };
        self.mode = info.mode & 0o777;
        self.time = info.changed;
        if before == 0 {
            if id == self.top {
                self.phase = NEXT; // A folder that is only there for what is in it.
                return just(What::Busy);
            }
            self.name.delete(0, 1); // The slash that came with the rest.
        } else if id != self.top && self.name.len() == before {
            return self.trouble(files, Error::PathTooLong.text());
        }
        if id == self.archive && id != self.top {
            self.phase = NEXT; // It is in a folder that is packed.
            return just(What::Busy);
        }
        if id == self.archive {
            return self.trouble(files, b"This is the file being made, so it is left out.");
        }
        if self.taken[id.number() as usize] != 0 {
            self.phase = NEXT;
            return just(What::Busy);
        }
        if self.is_folder != 0 {
            self.name.push(b'/');
        } else if let Err(error) = files.read(self.who, id, 0, &mut []) {
            return self.trouble(files, error.text());
        }
        self.done = 0;
        self.start = self.size;
        if self.kind == Kind::Zip as u32 {
            return self.write_start(files);
        }
        self.phase = if self.name.len() > 100 { NAMING } else { TAR_HEADING };
        just(What::Busy)
    }

    fn finish_one(&mut self) -> Step {
        self.taken[self.source.number() as usize] = 1;
        if self.is_folder != 0 {
            self.folders += 1;
        } else {
            self.files += 1;
        }
        self.bytes += self.done as u64;
        self.done = 0;
        self.phase = NEXT;
        just(What::Made)
    }

    /// Goes to what comes after the last one, if there is anything.
    fn go_on(&mut self, files: &mut Files) -> Step {
        match files.walk(self.who, self.top, self.source, self.inside != 0) {
            Ok(next) if next.exists() => {
                self.source = next;
                self.inside = 1;
                self.phase = VISITING;
            }
            Err(Error::NotAllowed) if self.inside != 0 => {
                self.inside = 0;
                return self.trouble(files, Error::NotAllowed.text());
            }
            _ => self.phase = WANTING,
        }
        just(What::Busy)
    }

    // ---- ZIP files ----

    /// Writes what comes before the contents. Some of it is only known later.
    fn write_start(&mut self, files: &mut Files) -> Step {
        let mut utf8 = 0;
        let mut i = 0;
        while i < self.name.len() {
            if self.name.bytes()[i] >= 0x80 {
                utf8 = 0x800;
            }
            i += 1;
        }
        self.method = if self.length == 0 { 0 } else { 8 };
        let (date, time) = dos_time(self.time, self.zone);
        let piece = &mut self.piece;
        copy(piece, b"PK\x03\x04");
        put_two(piece, 4, 20); // Version 2.0 can read it.
        put_two(piece, 6, utf8);
        put_two(piece, 8, self.method);
        put_two(piece, 10, time);
        put_two(piece, 12, date);
        put_four(piece, 14, 0);
        put_four(piece, 18, 0);
        put_four(piece, 22, 0);
        put_two(piece, 26, self.name.len() as u32);
        put_two(piece, 28, 0);
        let count = zip::START_SIZE + copy(&mut piece[zip::START_SIZE..], self.name.bytes());
        self.crc = 0;
        self.phase = CLOSING;
        if self.method != 0 {
            self.deflater.start();
            self.phase = PACKING;
        }
        let result = self.add_piece(files, count);
        self.written(files, result)
    }

    fn pack(&mut self, files: &mut Files) -> Step {
        match self.deflater.step() {
            Progress::Hungry => {
                let at = self.done as usize;
                let read = files.read(self.who, self.source, at, &mut self.piece[..PIECE]);
                let Ok(count) = read else {
                    // It was deleted meanwhile. Take back what was written of it.
                    let _ = files.cut_to(self.who, self.archive, self.start as usize);
                    self.size = self.start;
                    return self.trouble(files, Error::Gone.text());
                };
                self.crc = crc::crc(self.crc, &self.piece[..count]);
                self.deflater.feed(&self.piece[..count]);
                self.done += count as u32;
            }
            Progress::Done => self.phase = CLOSING,
            _ => {}
        }
        self.write_packed(files)
    }

    /// Fills in what was not known before.
    fn close(&mut self, files: &mut Files) -> Step {
        let contents = self.start + (zip::START_SIZE + self.name.len()) as u32;
        self.packed = self.size - contents;
        put_four(&mut self.piece, 0, self.crc);
        put_four(&mut self.piece, 4, self.packed);
        put_four(&mut self.piece, 8, self.done);
        let at = self.start as usize + 14;
        if let Err(error) = files.write(self.who, self.archive, at, &self.piece[..12]) {
            return self.failed(files, error.text());
        }
        let kind = if self.is_folder != 0 { FOLDER_BIT } else { FILE_BIT };
        self.modes[self.count as usize] = (kind | self.mode) as u16;
        self.count += 1;
        self.finish_one()
    }

    /// Writes one line of the list at the end, from what was written in front of the file.
    fn list(&mut self, files: &mut Files) -> Step {
        if self.seen == self.count {
            self.phase = ENDING;
            return just(What::Busy);
        }
        let (start, at) = (self.list_at, self.list_at + zip::START_SIZE as u32);
        if !self.look(files, start, zip::START_SIZE) {
            return self.failed(files, Error::Gone.text());
        }
        let name_len = two(&self.piece, 26) as usize;
        self.list_at = at + name_len as u32 + four(&self.piece, 18);
        // The middle part is the same in both.
        let mut i = zip::START_SIZE;
        while i > 4 {
            i -= 1;
            self.piece[i + 2] = self.piece[i];
        }
        let mode = self.modes[self.seen as usize] as u32;
        // The lowest bits are for Windows: 16 means a folder.
        let outside = mode << 16 | if mode & FOLDER_BIT != 0 { 16 } else { 0 };
        let piece = &mut self.piece;
        copy(piece, b"PK\x01\x02");
        put_two(piece, 4, 3 << 8 | 20); // Made by a system with permissions as on Linux.
        put_four(piece, 32, 0);
        put_two(piece, 36, 0);
        put_four(piece, 38, outside);
        put_four(piece, 42, start);
        self.seen += 1;
        if let Err(error) = self.add_piece(files, zip::ENTRY_SIZE) {
            return self.failed(files, error.text());
        }
        if !self.look(files, at, name_len) {
            return self.failed(files, Error::Gone.text());
        }
        let result = self.add_piece(files, name_len);
        self.written(files, result)
    }

    fn write_end(&mut self, files: &mut Files) -> Step {
        let piece = &mut self.piece;
        copy(piece, b"PK\x05\x06");
        put_four(piece, 4, 0);
        put_two(piece, 8, self.count);
        put_two(piece, 10, self.count);
        put_four(piece, 12, self.size - self.list_end);
        put_four(piece, 16, self.list_end);
        put_two(piece, 20, 0);
        self.last_piece(files, zip::END_SIZE)
    }

    fn last_piece(&mut self, files: &mut Files, count: usize) -> Step {
        if let Err(error) = self.add_piece(files, count) {
            return self.failed(files, error.text());
        }
        self.phase = IDLE;
        just(What::Done)
    }

    // ---- tar files ----

    /// Adds 512 bytes to a tar file, through the deflater if it is packed.
    fn put(&mut self, files: &mut Files) -> Step {
        if self.kind != Kind::TarGz as u32 {
            let result = self.add_piece(files, PIECE);
            return self.written(files, result);
        }
        // `make_step` has made sure that there is room.
        self.deflater.feed(&self.piece[..PIECE]);
        self.gzip_crc = crc::crc(self.gzip_crc, &self.piece[..PIECE]);
        self.gzip_size = self.gzip_size.wrapping_add(PIECE as u32);
        if self.size > 0 {
            return just(What::Busy);
        }
        // The first thing in a gzip file says what it is: nothing special, made on Linux.
        let start = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
        let result = files.write(self.who, self.archive, 0, &start);
        self.size = start.len() as u32;
        self.written(files, result)
    }

    fn fill_heading(&mut self, name_len: usize, kind: u8, size: u32) {
        self.clear_piece();
        let piece = &mut self.piece;
        let shown = if name_len < 100 { name_len } else { 100 };
        copy(piece, &self.name.bytes()[..shown]);
        put_octal(&mut piece[100..107], self.mode as u64);
        put_octal(&mut piece[108..115], self.who.user as u64);
        put_octal(&mut piece[116..123], self.who.group as u64);
        put_octal(&mut piece[124..135], size as u64);
        put_octal(&mut piece[136..147], self.time);
        piece[156] = kind;
        copy(&mut piece[257..], b"ustar  ");
    }

    fn add_sum(&mut self) {
        let sum = tar::heading_sum(&self.piece);
        put_octal(&mut self.piece[148..154], sum as u64);
        self.piece[154] = 0;
        self.piece[155] = b' ';
    }

    fn clear_piece(&mut self) {
        let mut i = 0;
        while i < PIECE {
            self.piece[i] = 0;
            i += 1;
        }
    }

    /// A name of more than 100 bytes comes first, as if it were a file with that text.
    fn write_name(&mut self, files: &mut Files) -> Step {
        let size = self.name.len() + 1;
        if self.done == 0 {
            self.done = 1;
            self.fill_heading(0, b'L', size as u32);
            copy(&mut self.piece, b"././@LongLink");
            self.add_sum();
            return self.put(files);
        }
        self.clear_piece();
        let from = (self.done as usize - 1) * PIECE;
        if from < size - 1 {
            copy(&mut self.piece[..PIECE], &self.name.bytes()[from..]);
        }
        self.done += 1;
        if from + PIECE >= size {
            self.done = 0;
            self.phase = TAR_HEADING;
        }
        self.put(files)
    }

    fn write_heading(&mut self, files: &mut Files) -> Step {
        let kind = if self.is_folder != 0 { b'5' } else { b'0' };
        self.fill_heading(self.name.len(), kind, self.length);
        self.add_sum();
        self.phase = TAR_PACKING;
        self.put(files)
    }

    /// Adds the contents. Their length is written already, so it has to stay the same.
    fn put_in_tar(&mut self, files: &mut Files) -> Step {
        if self.done == self.length {
            return self.finish_one();
        }
        self.clear_piece();
        let left = self.length - self.done;
        let want = if left < PIECE as u32 { left as usize } else { PIECE };
        let at = self.done as usize;
        let read = files.read(self.who, self.source, at, &mut self.piece[..want]).unwrap_or(0);
        if read != want {
            return self.failed(files, b"A file changed while it was being packed. Try again.");
        }
        self.done += want as u32;
        self.put(files)
    }

    /// Two empty pieces are the end.
    fn end_tar(&mut self, files: &mut Files) -> Step {
        if self.seen < 2 {
            self.seen += 1;
            self.clear_piece();
            return self.put(files);
        }
        if self.kind == Kind::TarGz as u32 {
            self.deflater.feed(&[]);
            self.phase = GZIP_ENDING;
            return just(What::Busy);
        }
        self.phase = IDLE;
        just(What::Done)
    }

    fn end_gzip(&mut self, files: &mut Files) -> Step {
        if self.deflater.step() != Progress::Done {
            return self.write_packed(files);
        }
        put_four(&mut self.piece, 0, self.gzip_crc);
        put_four(&mut self.piece, 4, self.gzip_size);
        self.last_piece(files, 8)
    }
}

/// Fills all of `out` with a number in the digits 0 to 7.
fn put_octal(out: &mut [u8], value: u64) {
    let mut value = value;
    let mut at = out.len();
    while at > 0 {
        at -= 1;
        out[at] = b'0' + (value & 7) as u8;
        value >>= 3;
    }
}

/// The date and time as ZIP files have them: local time, in steps of two seconds.
fn dos_time(seconds: u64, zone: i32) -> (u32, u32) {
    let date = clock::date(seconds, zone);
    if date.year < 1980 || date.year > 2107 {
        return (1 << 5 | 1, 0); // The first day there is.
    }
    let day = (date.year - 1980) << 9 | date.month << 5 | date.day;
    (day, date.hour << 11 | date.minute << 5 | (date.second >> 1))
}
