//! Pictures: room for a few large ones in video memory, what can be done to them, and reading
//! and writing them as `.png` and `.bmp` files.
//!
//! One thread is far too slow for a whole picture. So a program only asks for something, such
//! as [`State::fill_picture`]. That makes a [`Job`]. Right after the event, before anything
//! else happens, all threads of the GPU do it together, one pixel each ([`work`]). Single
//! pixels can be read and changed at once, with [`State::pixel`] and [`State::set_pixel`].
//!
//! Packed files take several rounds of jobs, one after the other, see [`Task`]. A packed file
//! from another program can only be read by one thread, so that goes on for a while, and
//! [`State::is_reading`] is true until it is done.
//!
//! A picture belongs to a window and goes away with it.

use chos_shell::files::{self, BLOCK, Id, PATH_TEXT, READ, WRITE};
use chos_shell::text::Text;

use crate::apps::{App, ME, screenshot};
use crate::canvas;
use crate::font;
use crate::geom::{Rect, limit, max};
use crate::png::{self, AREA, Bytes, DAMAGED, PLACES, Places, SIDE, TOO_LARGE};
use crate::state::{NONE, State};
use crate::words;
use crate::words::Words;

/// Adds a size, such as `640 × 480`.
pub fn say_size<const N: usize>(w: i32, h: i32, out: &mut Text<N>) {
    out.number(w as u64);
    out.add(words!(" × ").bytes());
    out.number(h as u64);
}

/// How many pictures there is room for, and how many of them one window can have.
pub const PICTURES: usize = 16;
pub const MOST_EACH: u32 = 4;
/// The largest screen. A picture can also stand on its side, as long as it has no more pixels.
pub const WIDE: i32 = 3840;
pub const HIGH: i32 = 2160;
/// How much can be asked for in one event.
pub const JOBS: usize = 16;

/// Bytes before the pixels in the `.bmp` files that chos writes.
const HEAD: usize = 54;
/// About how many bytes of a file from another program are unpacked at one tick. One thread of
/// the GPU does this, and the desktop waits for it.
const READ_EACH: u32 = 16_000;

/// What a picture of the screen can be for: a file at once, or the Screenshot program.
pub const FOR_FILE: u32 = 1;
pub const FOR_SHOT: u32 = 2;

/// Belongs to the desktop itself. A window has its position plus two.
const DESKTOP: u32 = 1;

/// The colours of one picture, row by row, as `0x00RRGGBB`.
pub type Pixels = [u32; AREA];
const _: () = assert!(AREA == (WIDE * HIGH) as usize);
/// All of them. They stand at the very end of [`State`].
pub type Store = [Pixels; PICTURES];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Picture {
    /// Whose it is. Zero if this place is free.
    owner: u32,
    pub width: i32,
    pub height: i32,
    /// 1 if some of it was missing or wrong in its file.
    pub damaged: u32,
}

impl Picture {
    const NOTHING: Picture = Picture { owner: 0, width: 0, height: 0, damaged: 0 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    Fill = 0,
    Line = 1,
    Copy = 2,
    Screen = 3,
    /// From and to a `.bmp` file.
    Load = 4,
    Save = 5,
    // The rest are for `.png` files. See `png.rs` for what they do.
    Pack = 6,
    Place = 7,
    Unpack = 8,
    Above = 9,
    Read = 10,
    /// Copies a whole picture, turned a quarter to the right. With `bits` 1 or 2, it is turned
    /// over instead: left to right, or top to bottom.
    Turn = 11,
    // These are for Paint, see `canvas.rs`.
    Brush = 12,
    Shape = 13,
    Words = 14,
    Spread = 15,
    Pour = 16,
    Keep = 17,
    Swap = 18,
}

/// What comes next for a `.png` file when the jobs are done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Task {
    Nothing = 0,
    /// The rows are being packed. Then they go to the file.
    Pack = 1,
    /// The rows are being unpacked. Then they are added up.
    Unpack = 2,
}

/// Something to do for every pixel of an area.
///
/// The last few numbers mean something else for some kinds in `canvas.rs`.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Job {
    pub kind: Kind,
    /// The picture that it changes, or that it saves.
    pub to: u32,
    /// The picture that it copies from.
    pub from: u32,
    /// One more that it changes, and where in there it starts.
    pub third: u32,
    pub start: u32,
    /// The pixels that may change. Always inside the picture.
    pub area: Rect,
    /// Where the whole copy goes, also the part that falls outside `area`. Or the two ends of
    /// a line.
    pub place: Rect,
    /// What is copied.
    pub source: Rect,
    /// The colour, or where the pixels start in the file.
    pub colour: u32,
    /// How wide the line is, or how many bytes a row takes in the file.
    pub width: i32,
    /// Bits of one pixel in the file.
    pub bits: u32,
    /// 1 if the file starts with the row at the top.
    pub down: u32,
    /// How wide the two pictures are.
    pub to_wide: i32,
    pub from_wide: i32,
}

#[repr(C)]
pub struct Pictures {
    table: [Picture; PICTURES],
    jobs: [Job; JOBS],
    /// How many jobs there are to do.
    pub count: u32,
    /// Where the contents of the file are that is read or written, and how many blocks it has.
    /// Zero if none is.
    places: Places,
    blocks: u32,
    task: Task,
    /// What the task is about. The file that is read is `file_size` bytes long.
    file: Id,
    file_size: u32,
    picture: u32,
    /// Its size. Kept here, because its window may close while it is being saved.
    size: [i32; 2],
    /// The picture that is being read bit by bit, plus one, how far it is out of 100, and the
    /// file it comes from. Zero if there is none.
    reading: u32,
    percent: u32,
    read_file: Id,
    read_version: u64,
    /// The picture that is the wallpaper, plus one. Zero if it is one of ours.
    wallpaper: u32,
    /// The picture that was copied last, plus one. Zero if there is none.
    copied: u32,
    /// A picture that is only needed until its jobs are done, plus one.
    pub passing: u32,
    /// What is being written on a canvas.
    pub words: Text<PATH_TEXT>,
    /// [`FOR_FILE`], [`FOR_SHOT`] or both if a picture of the screen was asked for.
    pub wants_screen: u32,
}

impl State {
    // ---- Having pictures ----

    /// Makes a new picture in one colour for a window. Returns its number, or [`NONE`] if
    /// there is no room or the size is wrong.
    pub fn new_picture(&mut self, slot: u32, width: i32, height: i32, colour: u32) -> u32 {
        let number = self.take_picture(slot + 2, width, height);
        if number != NONE {
            self.fill_picture(number, Rect::new(0, 0, width, height), colour);
        }
        number
    }

    /// The contents are still what was there before.
    pub fn take_picture(&mut self, owner: u32, width: i32, height: i32) -> u32 {
        if !is_size(width, height) {
            return NONE;
        }
        let (mut free, mut has, mut i) = (NONE, 0, 0);
        while i < PICTURES {
            let its = self.pictures.table[i].owner;
            if its == 0 && free == NONE {
                free = i as u32;
            }
            has += (its == owner) as u32;
            i += 1;
        }
        if free == NONE || has >= MOST_EACH && owner != DESKTOP {
            return NONE;
        }
        self.pictures.table[free as usize] = Picture { owner, width, height, damaged: 0 };
        free
    }

    pub fn close_picture(&mut self, number: u32) {
        if (number as usize) < PICTURES {
            self.pictures.table[number as usize] = Picture::NOTHING;
            if self.pictures.reading == number + 1 {
                self.pictures.reading = 0;
            }
        }
    }

    /// The window closes.
    pub fn close_pictures(&mut self, slot: u32) {
        let mut i = 0;
        while i < PICTURES {
            if self.pictures.table[i].owner == slot + 2 {
                self.close_picture(i as u32);
            }
            i += 1;
        }
    }

    /// How large a picture is. Empty if there is none with this number.
    pub fn picture(&self, number: u32) -> Rect {
        if (number as usize) < PICTURES {
            let picture = &self.pictures.table[number as usize];
            Rect::new(0, 0, picture.width, picture.height)
        } else {
            Rect::default()
        }
    }

    /// The colour at a place, or zero outside the picture.
    pub fn pixel(&self, number: u32, x: i32, y: i32) -> u32 {
        let whole = self.picture(number);
        if whole.contains(x, y) {
            self.pixels[number as usize][(y * whole.w + x) as usize] & 0xff_ffff
        } else {
            0
        }
    }

    /// Only for a few pixels at a time.
    pub fn set_pixel(&mut self, number: u32, x: i32, y: i32, colour: u32) {
        let whole = self.picture(number);
        if whole.contains(x, y) {
            self.pixels[number as usize][(y * whole.w + x) as usize] = colour & 0xff_ffff;
        }
    }

    // ---- Changing them ----

    /// Returns false if too much was asked for in this event already.
    pub fn add_job(&mut self, job: &Job) -> bool {
        if job.area.w <= 0 || job.area.h <= 0 {
            return true;
        }
        let at = self.pictures.count as usize;
        if at == JOBS {
            return false;
        }
        self.pictures.jobs[at] = *job;
        self.pictures.jobs[at].to_wide = self.picture(job.to).w;
        self.pictures.jobs[at].from_wide = self.picture(job.from).w;
        self.pictures.count += 1;
        self.changed = 1;
        true
    }

    /// Gives an area one colour.
    pub fn fill_picture(&mut self, number: u32, area: Rect, colour: u32) -> bool {
        let area = area.meet(&self.picture(number));
        self.add_job(&Job { to: number, area, colour, ..Job::NOTHING })
    }

    /// Draws a straight line with round ends, such as one move of a brush.
    pub fn draw_line(
        &mut self,
        number: u32,
        from: [i32; 2],
        to: [i32; 2],
        width: i32,
        colour: u32,
    ) -> bool {
        // Nothing this far away can be seen, and the sums below must not get too large.
        let near = |v: i32| limit(v, -16_000, 16_000);
        let ends = Rect::new(near(from[0]), near(from[1]), near(to[0]), near(to[1]));
        let width = limit(width, 1, 1000);
        let out = width / 2 + 1;
        let (x, y) = (ends.x.min(ends.w), ends.y.min(ends.h));
        let (right, bottom) = (ends.x.max(ends.w), ends.y.max(ends.h));
        let area = Rect::new(x, y, right - x + 1, bottom - y + 1).inset(-out);
        let area = area.meet(&self.picture(number));
        let job = Job { kind: Kind::Line, to: number, area, ..Job::NOTHING };
        self.add_job(&Job { place: ends, width, colour, ..job })
    }

    /// Copies a part of one picture over a part of another one, and stretches it to fit.
    pub fn copy_picture(&mut self, from: u32, source: Rect, to: u32, place: Rect) -> bool {
        let source = source.meet(&self.picture(from));
        if from == to || source.w <= 0 || source.h <= 0 || place.w > 1 << 16 || place.h > 1 << 16 {
            return false;
        }
        let area = place.meet(&self.picture(to));
        self.add_job(&Job { kind: Kind::Copy, to, from, area, place, source, ..Job::NOTHING })
    }

    /// Turns a picture a quarter to the right. Returns the number it has from then on, or
    /// [`NONE`] if there is no room, and then nothing has changed.
    pub fn turn_picture(&mut self, number: u32) -> u32 {
        let old = self.picture(number);
        if old.w == 0 || self.pictures.count as usize == JOBS {
            return NONE;
        }
        let owner = self.pictures.table[number as usize].owner;
        let to = self.take_picture(owner, old.h, old.w);
        if to != NONE {
            let area = self.picture(to);
            self.add_job(&Job { kind: Kind::Turn, to, from: number, area, ..Job::NOTHING });
            // Its colours stay where they are until the job is done.
            self.close_picture(number);
        }
        to
    }

    /// Copies a whole picture to another one of the right size, turned as [`Kind::Turn`] says.
    pub fn copy_turned(&mut self, from: u32, to: u32, how: u32) -> bool {
        let area = self.picture(to);
        self.add_job(&Job { kind: Kind::Turn, to, from, area, bits: how, ..Job::NOTHING })
    }

    /// Gives a picture another size. Its colours stay where they are in memory, so all of it
    /// must be drawn again. Returns false if it cannot have this size.
    pub fn reshape_picture(&mut self, number: u32, width: i32, height: i32) -> bool {
        let fits = is_size(width, height) && self.picture(number).w > 0;
        if fits {
            self.pictures.table[number as usize].width = width;
            self.pictures.table[number as usize].height = height;
        }
        fits
    }

    /// Makes a copy of a part of a picture for the desktop itself. Returns [`NONE`] if there
    /// is no room.
    pub fn keep_copy(&mut self, number: u32, area: Rect) -> u32 {
        let area = area.meet(&self.picture(number));
        if self.pictures.count as usize == JOBS {
            return NONE;
        }
        let to = self.take_picture(DESKTOP, area.w, area.h);
        if to != NONE {
            self.copy_picture(number, area, to, Rect { x: 0, y: 0, ..area });
        }
        to
    }

    /// Puts a part of a picture on the clipboard, where Paint can get it. Returns false if
    /// there is no room.
    pub fn copy_to_clipboard(&mut self, number: u32, area: Rect) -> bool {
        let old = self.copied_picture();
        let new = self.keep_copy(number, area);
        if new != NONE {
            self.pictures.copied = new + 1;
            self.close_picture(old);
        }
        new != NONE
    }

    /// The picture on the clipboard, or [`NONE`].
    pub fn copied_picture(&self) -> u32 {
        self.pictures.copied.wrapping_sub(1)
    }

    // ---- The screen ----

    /// Saves a picture of the whole screen as soon as everything that was just open on top of
    /// it is gone.
    pub fn save_screen(&mut self) {
        self.pictures.wants_screen |= FOR_FILE;
        self.changed = 1;
    }

    /// A clean picture of the screen is ready, and the threads can copy it now.
    pub fn screen_is_ready(&mut self) {
        if self.pictures.wants_screen == 0 {
            return;
        }
        self.changed = 1;
        let area = Rect::new(0, 0, self.screen_w, self.screen_h);
        let number = self.take_picture(DESKTOP, area.w, area.h);
        if number != NONE {
            self.add_job(&Job { kind: Kind::Screen, to: number, area, ..Job::NOTHING });
        }
        if self.pictures.wants_screen & FOR_SHOT != 0 {
            // If a file was asked for too, it gets the next picture.
            self.pictures.wants_screen &= !FOR_SHOT;
            return screenshot::screen_is_ready(self, number);
        }
        self.pictures.wants_screen = 0;
        if number == NONE {
            return self.notice(b"There is no room for another picture.");
        }
        self.pictures.passing = number + 1;
        let mut name = Text::<64>::new();
        match self.save_new(number, &mut name) {
            Ok(()) => {
                name.add(b" saved in Pictures");
                self.notify(App::Files, name.bytes(), b"In memory only, until chos shuts down.");
            }
            Err(error) => self.notice(error),
        }
    }

    /// Saves a picture in Pictures, under a new name that it puts in `name`.
    pub fn save_new(&mut self, number: u32, name: &mut Text<64>) -> Result<(), &'static [u8]> {
        match self.new_picture_file(name) {
            Ok(file) => {
                let saved = self.save_picture(number, file);
                if saved.is_err() {
                    let _ = self.apps.files.remove(ME, file);
                }
                saved
            }
            Err(error) => Err(error.text()),
        }
    }

    /// Makes an empty file in Pictures with a name that nothing has yet.
    fn new_picture_file(&mut self, name: &mut Text<64>) -> Result<Id, files::Error> {
        let home = self.apps.home;
        let files = &mut self.apps.files;
        let folder = match files.find(ME, home, b"Pictures") {
            Ok(folder) => folder,
            Err(_) => files.create(ME, home, b"Pictures", files::FOLDER)?,
        };
        let mut number = 1;
        loop {
            name.set(b"Screen ");
            name.number(number);
            name.add(b".png");
            match files.create(ME, folder, name.bytes(), files::FILE) {
                Err(files::Error::Exists) if number < files::ENTRIES as u64 => number += 1,
                other => return other,
            }
        }
    }

    // ---- The wallpaper ----

    /// The picture behind everything, or [`NONE`] if it is one of ours.
    pub fn wallpaper(&self) -> u32 {
        self.pictures.wallpaper.wrapping_sub(1)
    }

    pub fn drop_wallpaper(&mut self) {
        let old = self.wallpaper();
        self.pictures.wallpaper = 0;
        self.close_picture(old);
    }

    /// Shows a picture from a file behind everything.
    pub fn hang_picture(&mut self, file: Id) {
        match self.load(DESKTOP, file) {
            Ok(number) => {
                let old = self.wallpaper();
                self.pictures.wallpaper = number + 1;
                self.close_picture(old);
            }
            Err(error) => self.notice(error),
        }
    }

    /// Shows a copy of a picture behind everything. Returns false if there is no room.
    pub fn hang_copy(&mut self, number: u32) -> bool {
        let copy = self.keep_copy(number, self.picture(number));
        if copy != NONE {
            let old = self.wallpaper();
            self.pictures.wallpaper = copy + 1;
            self.close_picture(old);
        }
        copy != NONE
    }

    // ---- Files ----

    /// Reads a file into a new picture for a window, and returns its number or what is wrong
    /// in words. The picture may come bit by bit, see [`State::reading`].
    pub fn load_picture(&mut self, slot: u32, file: Id) -> Result<u32, &'static [u8]> {
        self.load(slot + 2, file)
    }

    /// How much of a picture has been read, out of 100, if there is more to come.
    pub fn reading(&self, number: u32) -> Option<u32> {
        let mine = &self.pictures;
        if mine.reading != 0 && mine.reading == number.wrapping_add(1) {
            Some(mine.percent)
        } else {
            None
        }
    }

    pub fn is_reading(&self) -> bool {
        self.pictures.reading != 0
    }

    /// True if a file is read or written in this event, so that another one has to wait.
    pub fn is_saving(&self) -> bool {
        self.pictures.blocks != 0 || self.pictures.count as usize == JOBS
    }

    /// True if some of the picture was missing or wrong in its file.
    pub fn is_damaged(&self, number: u32) -> bool {
        (number as usize) < PICTURES && self.pictures.table[number as usize].damaged != 0
    }

    fn load(&mut self, owner: u32, file: Id) -> Result<u32, &'static [u8]> {
        if self.pictures.blocks != 0 || self.pictures.count as usize == JOBS {
            return Err(BUSY.bytes());
        }
        let mut head = [0u8; HEAD + 12];
        let Ok(len) = self.apps.files.read(ME, file, 0, &mut head) else {
            return Err(b"This file cannot be read.");
        };
        if png::is_png(&head[..len]) {
            self.load_png(owner, file)
        } else {
            self.load_bmp(owner, file, &head[..len])
        }
    }

    fn load_png(&mut self, owner: u32, file: Id) -> Result<u32, &'static [u8]> {
        if self.pictures.reading != 0 {
            return Err(b"Another picture is still being read. Try again in a moment.");
        }
        let Ok(info) = self.apps.files.info(file) else {
            return Err(b"This file cannot be read.");
        };
        let Ok(blocks) = self.apps.files.places(ME, file, READ, &mut self.pictures.places) else {
            return Err(b"The file is too large.");
        };
        let reader = &mut self.scratch.reader;
        let [w, h] = reader.open(&self.apps.files, &self.pictures.places, info.size as usize)?;
        let is_ours = reader.is_ours(&self.apps.files);
        let number = self.take_picture(owner, w, h);
        if number == NONE {
            return Err(NO_ROOM.bytes());
        }
        let mine = &mut self.pictures;
        mine.read_file = file;
        mine.read_version = info.version;
        mine.percent = 0;
        if is_ours {
            mine.blocks = blocks as u32;
            mine.file_size = info.size;
            mine.picture = number;
            mine.size = [w, h];
            mine.task = Task::Unpack;
            let rows = Rect::new(0, 0, 1, h);
            self.add_job(&Job { kind: Kind::Unpack, to: number, area: rows, ..Job::NOTHING });
        } else {
            mine.reading = number + 1;
            let area = Rect::new(0, 0, w, h);
            self.add_job(&Job { to: number, area, colour: 0xff_ffff, ..Job::NOTHING });
        }
        Ok(number)
    }

    /// Called at every tick: reads a little more.
    pub fn read_on(&mut self) {
        if self.pictures.reading == 0 {
            return;
        }
        let version = match self.apps.files.info(self.pictures.read_file) {
            Ok(info) => info.version,
            Err(_) => 0,
        };
        if version != self.pictures.read_version {
            // The rest of it is not there any more.
            return self.end_reading(true);
        }
        let (number, area) = (self.pictures.reading - 1, Rect::new(0, 0, 1, 1));
        self.add_job(&Job { kind: Kind::Read, to: number, area, ..Job::NOTHING });
    }

    fn end_reading(&mut self, damaged: bool) {
        let number = self.pictures.reading - 1;
        self.pictures.reading = 0;
        self.pictures.table[number as usize].damaged = damaged as u32;
        self.changed = 1;
        if damaged && number == self.wallpaper() {
            self.notice(b"Some of this picture is damaged.");
        }
    }

    /// Reads a `.bmp` file that starts with `head`.
    fn load_bmp(&mut self, owner: u32, file: Id, head: &[u8]) -> Result<u32, &'static [u8]> {
        const UNKNOWN: Words = words!("chos can show .png and plain .bmp pictures only.");
        let number = |at: usize, bytes: usize| {
            let (mut value, mut i) = (0u32, 0);
            while i < bytes && at + i < head.len() {
                value |= (head[at + i] as u32) << (8 * i);
                i += 1;
            }
            value
        };
        if head.len() < HEAD || number(0, 2) != 0x4d42 || number(14, 4) < 40 {
            return Err(UNKNOWN.bytes());
        }
        let (start, bits, packed) = (number(10, 4) as usize, number(28, 2), number(30, 4));
        // 3 says that the order of the colours is given.
        let (red, green) = (number(54, 4), number(58, 4));
        let bits = match (bits, packed) {
            (1 | 4 | 8 | 24 | 32, 0) => bits,
            // With 16 bits, each part has five. Green can have one more.
            (16, 0) => 15,
            (16, 3) if red == 0x7c00 && green == 0x3e0 => 15,
            (16, 3) if red == 0xf800 && green == 0x7e0 => 16,
            (32, 3) if red == 0xff_0000 && green == 0xff00 => 32,
            _ => return Err(UNKNOWN.bytes()),
        };
        let (width, height) = (number(18, 4) as i32, number(22, 4) as i32);
        let down = height < 0;
        let height = height.wrapping_abs();
        if width < 1 || height < 1 {
            return Err(DAMAGED.bytes());
        }
        if !is_size(width, height) {
            return Err(TOO_LARGE.bytes());
        }
        let row = (width * bits_in_file(bits) as i32 + 31) / 32 * 4;
        let size = match self.apps.files.info(file) {
            Ok(info) => info.size as usize,
            Err(_) => 0,
        };
        if start > size || size - start < (row * height) as usize {
            return Err(b"The end of the picture is missing.");
        }
        // Up to 8 bits name one of a few colours, which come before the pixels.
        let mut list = Rect::default();
        if bits <= 8 {
            let given = number(46, 4);
            let count = if given == 0 || given > 1 << bits { 1 << bits } else { given };
            let at = number(14, 4) as usize + 14;
            if at > start || start - at < count as usize * 4 {
                return Err(DAMAGED.bytes());
            }
            list = Rect::new(at as i32, count as i32, 0, 0);
        }
        let Ok(blocks) = self.apps.files.places(ME, file, READ, &mut self.pictures.places) else {
            return Err(b"The file is too large.");
        };
        let number = self.take_picture(owner, width, height);
        if number == NONE {
            return Err(NO_ROOM.bytes());
        }
        self.pictures.blocks = blocks as u32;
        let area = Rect::new(0, 0, width, height);
        let job = Job { kind: Kind::Load, to: number, area, source: list, ..Job::NOTHING };
        let job = Job { width: row, colour: start as u32, bits, down: down as u32, ..job };
        self.add_job(&job);
        Ok(number)
    }

    /// Writes a picture over a file that is there already. If its name ends with `.bmp`, it is
    /// written like that, and as `.png` if not.
    pub fn save_picture(&mut self, number: u32, file: Id) -> Result<(), &'static [u8]> {
        let area = self.picture(number);
        if area.w == 0 || self.pictures.blocks != 0 || self.pictures.count as usize == JOBS {
            return Err(BUSY.bytes());
        }
        let is_bmp = ends_with(self.apps.files.name(file), b".bmp");
        let written =
            if is_bmp { self.write_picture(number, file) } else { self.write_png(number, file) };
        written.map_err(files::Error::text)
    }

    /// Makes room for the longest file that can come of this, and has all rows packed.
    fn write_png(&mut self, number: u32, file: Id) -> Result<(), files::Error> {
        let area = self.picture(number);
        let files = &mut self.apps.files;
        files.set_size(ME, file, png::most(area.w, area.h))?;
        let blocks = files.places(ME, file, WRITE, &mut self.pictures.places)?;
        let mine = &mut self.pictures;
        mine.blocks = blocks as u32;
        mine.task = Task::Pack;
        mine.file = file;
        mine.picture = number;
        mine.size = [area.w, area.h];
        let rows = Rect::new(0, 0, 1, area.h);
        self.add_job(&Job { kind: Kind::Pack, to: number, area: rows, ..Job::NOTHING });
        Ok(())
    }

    /// Adds the jobs that follow those that were just done. Returns false if there are none.
    fn next_task(&mut self) -> bool {
        let mine = &mut self.pictures;
        let task = mine.task;
        mine.task = Task::Nothing;
        let number = mine.picture;
        let [w, h] = mine.size;
        let is_there = mine.table[number as usize % PICTURES].width != 0;
        let job = match task {
            Task::Nothing => return false,
            Task::Pack => {
                let (files, places) = (&mut self.apps.files, &mine.places);
                let put = |at: usize, byte: u8| {
                    files.contents_mut(places[at / BLOCK % PLACES])[at % BLOCK] = byte;
                };
                let len = png::finish(&mut self.scratch, w, h, put);
                // It had room for more, so this cannot fail.
                let _ = files.cut_to(ME, mine.file, len);
                Job { kind: Kind::Place, area: Rect::new(0, 0, 1, h), ..Job::NOTHING }
            }
            // It was closed in the event that asked for this.
            Task::Unpack if !is_there => return false,
            Task::Unpack if png::all_ready(&self.scratch, h) => {
                Job { kind: Kind::Above, area: Rect::new(0, 0, w, 1), ..Job::NOTHING }
            }
            Task::Unpack => {
                // Another program must have changed it. It can still be read the slow way.
                mine.reading = number + 1;
                let area = Rect::new(0, 0, w, h);
                Job { area, colour: 0xff_ffff, ..Job::NOTHING }
            }
        };
        self.add_job(&Job { to: number, ..job });
        true
    }

    fn write_picture(&mut self, number: u32, file: Id) -> Result<(), files::Error> {
        let area = self.picture(number);
        let row = (area.w * 3 + 3) & !3;
        let pixels = (row * area.h) as usize;
        let files = &mut self.apps.files;
        files.set_size(ME, file, HEAD + pixels)?;
        let mut head = [0u8; HEAD];
        let mut put = |at: usize, value: u32| {
            let bytes = value.to_le_bytes();
            let mut i = 0;
            while i < 4 {
                head[at + i] = bytes[i];
                i += 1;
            }
        };
        put(2, (HEAD + pixels) as u32);
        put(10, HEAD as u32);
        put(14, 40);
        put(18, area.w as u32);
        put(22, area.h as u32);
        // One layer of 24 bits.
        put(26, 1 | 24 << 16);
        put(34, pixels as u32);
        // As many pixels in a metre as a common screen has.
        put(38, 3780);
        put(42, 3780);
        head[0] = b'B';
        head[1] = b'M';
        files.write(ME, file, 0, &head)?;
        let blocks = files.places(ME, file, WRITE, &mut self.pictures.places)?;
        self.pictures.blocks = blocks as u32;
        let job = Job { kind: Kind::Save, to: number, area, width: row, ..Job::NOTHING };
        self.add_job(&Job { colour: HEAD as u32, bits: 24, ..job });
        Ok(())
    }

    /// True if this is the name of a file that can be shown as a picture.
    pub fn is_picture(&self, file: Id) -> bool {
        let name = self.apps.files.name(file);
        ends_with(name, b".bmp") || ends_with(name, b".png")
    }

    // ---- Doing it ----

    /// How many threads the largest job needs. The other jobs need no more.
    pub fn job_size(&self) -> u32 {
        let (mut most, mut i) = (0, 0);
        while i < self.pictures.count {
            let area = &self.pictures.jobs[i as usize].area;
            most = max(most, area.w * area.h);
            i += 1;
        }
        most as u32
    }

    /// All jobs have been done. If there are new ones after this, they must be done before
    /// anything else happens.
    pub fn jobs_done(&mut self) {
        self.pictures.count = 0;
        if self.next_task() {
            return;
        }
        if self.pictures.reading != 0 {
            self.pictures.percent = self.scratch.reader.percent();
            if self.scratch.reader.over != 0 {
                self.end_reading(self.scratch.reader.is_damaged());
            }
        }
        self.pictures.blocks = 0;
        self.close_picture(self.pictures.passing.wrapping_sub(1));
        self.pictures.passing = 0;
    }

    /// The colours of one picture, for tests.
    pub fn colours(&self, number: u32) -> &[u32] {
        let whole = self.picture(number);
        &self.pixels[number as usize % PICTURES][..(whole.w * whole.h) as usize]
    }

    pub fn check_pictures(&self) -> Result<(), &'static str> {
        let mine = &self.pictures;
        let mut i = 0;
        while i < PICTURES {
            let one = &mine.table[i];
            let empty = one.width == 0 && one.height == 0;
            let good = is_size(one.width, one.height);
            if one.owner == 0 && !empty || one.owner != 0 && !good {
                return Err("a picture has the wrong size");
            }
            if one.owner == 0 && mine.reading == i as u32 + 1 {
                return Err("a picture that is gone is being read");
            }
            if one.owner >= 2 && self.window(one.owner - 2).open == 0 {
                return Err("a picture has lost its window");
            }
            i += 1;
        }
        if mine.wallpaper != 0 && self.picture(self.wallpaper()).w == 0 {
            return Err("the wallpaper is gone");
        }
        if mine.copied != 0 && self.picture(self.copied_picture()).w == 0 {
            return Err("the copied picture is gone");
        }
        if mine.count as usize > JOBS { Err("too many jobs") } else { Ok(()) }
    }
}

impl Job {
    pub const NOTHING: Job = Job {
        kind: Kind::Fill,
        to: 0,
        from: 0,
        third: 0,
        start: 0,
        area: Rect::new(0, 0, 0, 0),
        place: Rect::new(0, 0, 0, 0),
        source: Rect::new(0, 0, 0, 0),
        colour: 0,
        width: 0,
        bits: 0,
        down: 0,
        to_wide: 0,
        from_wide: 0,
    };

    /// Where a pixel starts in the file.
    const fn in_file(&self, x: i32, y: i32) -> usize {
        let row = if self.down != 0 { y } else { self.area.h - 1 - y };
        self.colour as usize
            + row as usize * self.width as usize
            + x as usize * bits_in_file(self.bits) as usize / 8
    }
}

const BUSY: Words = words!("Another picture is being read or saved. Try again.");
const NO_ROOM: Words = words!("There is no room for another picture. Close one first.");

/// True if a picture can have this size.
pub fn is_size(width: i32, height: i32) -> bool {
    let fits = |side: i32| side >= 1 && side <= SIDE as i32;
    fits(width) && fits(height) && width * height <= AREA as i32
}

/// 15 stands for 16 bits of which one is not used.
const fn bits_in_file(bits: u32) -> u32 {
    if bits == 15 { 16 } else { bits }
}

fn ends_with(name: &[u8], ending: &[u8]) -> bool {
    let (len, end) = (name.len(), ending.len());
    len > end && chos_shell::text::same_word(&name[len - end..], ending)
}

/// The colour of a pixel in a `.bmp` file.
fn from_file(job: &Job, byte: impl Fn(usize) -> u32, x: i32, y: i32) -> u32 {
    let at = job.in_file(x, y);
    let two = |at: usize| byte(at) | byte(at + 1) << 8;
    // Five or six bits become eight: the highest ones are repeated.
    let wide = |value: u32, bits: u32| {
        let value = value & ((1 << bits) - 1);
        value << (8 - bits) | value >> (2 * bits - 8)
    };
    match job.bits {
        15 => {
            let all = two(at);
            wide(all >> 10, 5) << 16 | wide(all >> 5, 5) << 8 | wide(all, 5)
        }
        16 => {
            let all = two(at);
            wide(all >> 11, 5) << 16 | wide(all >> 5, 6) << 8 | wide(all, 5)
        }
        24 | 32 => two(at) | byte(at + 2) << 16,
        bits => {
            let shift = 8 - bits - x as u32 * bits % 8;
            let number = byte(at) >> shift & ((1 << bits) - 1);
            let list = &job.source;
            if number >= list.y as u32 {
                return 0;
            }
            let at = list.x as usize + 4 * number as usize;
            two(at) | byte(at + 2) << 16
        }
    }
}

/// Does job `number` for its pixel number `i`. All threads of the GPU run this at once.
///
/// # Safety
/// `state` must be valid, and no two threads may have the same `i`. Nothing else may use the
/// state until all are done. `screen` must be the picture of the whole screen if a job copies
/// it, and `font` is the font file.
pub unsafe fn work(state: *mut State, number: u32, i: u32, screen: *const u32, font: &[u32]) {
    // SAFETY: while the jobs run, nobody changes `pictures`.
    let pictures = unsafe { &*core::ptr::addr_of!((*state).pictures) };
    if number >= pictures.count {
        return;
    }
    let job = &pictures.jobs[number as usize];
    let area = &job.area;
    if i >= (area.w * area.h) as u32 {
        return;
    }
    let (x, y) = (area.x + i as i32 % area.w, area.y + i as i32 / area.w);
    let to = job.to as usize % PICTURES;
    if matches!(job.kind, Kind::Pack | Kind::Place | Kind::Unpack | Kind::Above | Kind::Read) {
        // SAFETY: the caller promises the same.
        return unsafe { work_on_file(state, pictures, job, i as usize) };
    }
    if job.kind as u32 >= Kind::Brush as u32 {
        // SAFETY: the caller promises the same.
        return unsafe { canvas::work(state, pictures, job, i, font) };
    }
    // SAFETY: `area` is inside the picture, and only this thread has this pixel. `pixels` is
    // never borrowed as a whole, because the other threads are writing to it.
    let pixel = unsafe {
        let start = core::ptr::addr_of_mut!((*state).pixels).cast::<u32>();
        start.add(to * AREA + (y * job.to_wide + x) as usize)
    };
    let colour = match job.kind {
        Kind::Fill => job.colour & 0xff_ffff,
        Kind::Line => {
            if !is_on_line(job, x, y) {
                return;
            }
            job.colour & 0xff_ffff
        }
        Kind::Copy => {
            let from = job.from as usize % PICTURES;
            let wide = job.from_wide;
            // SAFETY: a job never copies a picture to itself, so nobody writes to this one.
            let pixels = unsafe { &*core::ptr::addr_of!((*state).pixels[from]) };
            let source = &job.source;
            if source.w == job.place.w && source.h == job.place.h {
                // Nothing is stretched, so there is nothing to work out.
                let (x, y) = (source.x + x - job.place.x, source.y + y - job.place.y);
                // SAFETY: as at the end of this function.
                return unsafe { *pixel = pixels[(y * wide + x) as usize] & 0xff_ffff };
            }
            let place = [(x - job.place.x) as i64, (y - job.place.y) as i64];
            let size = [job.place.w as i64, job.place.h as i64];
            sample(pixels, wide, &job.source, [place[0] * 64, place[1] * 64], size.map(|v| v * 64))
        }
        Kind::Turn => {
            let from = job.from as usize % PICTURES;
            // SAFETY: as for a copy.
            let pixels = unsafe { &*core::ptr::addr_of!((*state).pixels[from]) };
            let [x, y] = match job.bits {
                1 => [area.w - 1 - x, y],
                2 => [x, area.h - 1 - y],
                _ => [y, area.w - 1 - x],
            };
            pixels[(y * job.from_wide + x) as usize] & 0xff_ffff
        }
        // SAFETY: the caller gives the whole screen, and it is as large as `area`.
        Kind::Screen => unsafe { *screen.add(i as usize) },
        Kind::Load => {
            // SAFETY: nobody changes a file while it is read.
            let files = unsafe { &*core::ptr::addr_of!((*state).apps.files) };
            let byte = |at: usize| {
                let place = pictures.places[at / BLOCK % PLACES];
                files.contents(place)[at % BLOCK] as u32
            };
            from_file(job, byte, x, y)
        }
        Kind::Save => {
            let at = job.in_file(x, y);
            // SAFETY: as above.
            let colour = unsafe { *pixel };
            // After the last pixel come the bytes that fill up the row.
            let end = if x == area.w - 1 { job.width - area.w * 3 } else { 0 };
            let mut n = 0;
            while n < 3 + end as usize {
                let byte = if n < 3 { (colour >> (8 * n)) as u8 } else { 0 };
                // SAFETY: the file has room for every pixel, and each byte belongs to one
                // pixel only.
                unsafe { put(state, &pictures.places, at + n, byte) };
                n += 1;
            }
            return;
        }
        // Done above.
        _ => return,
    };
    // SAFETY: see above.
    unsafe { *pixel = colour };
}

/// Writes one byte of a file.
///
/// # Safety
/// `places` must say where the file is, and no other thread may use the same byte.
unsafe fn put(state: *mut State, places: &Places, at: usize, byte: u8) {
    let place = places[at / BLOCK % PLACES] as usize;
    // SAFETY: every place is inside the contents.
    unsafe {
        let contents =
            core::ptr::addr_of_mut!((*state).apps.files).cast::<u8>().add(files::CONTENTS);
        *contents.add(place * BLOCK + at % BLOCK) = byte;
    }
}

/// The jobs for `.png` files. They have a thread for each row or column, or only one.
///
/// # Safety
/// As for [`work`].
unsafe fn work_on_file(state: *mut State, pictures: &Pictures, job: &Job, i: usize) {
    let to = job.to as usize % PICTURES;
    let size = pictures.size;
    // SAFETY: each kind of job keeps its promises: the threads share out the rows or columns,
    // and the file and the scratch belong to the one task that there is.
    unsafe {
        let scratch = core::ptr::addr_of_mut!((*state).scratch);
        let pixels = core::ptr::addr_of_mut!((*state).pixels).cast::<u32>().add(to * AREA);
        match job.kind {
            Kind::Pack => png::pack_row(scratch, pixels, size[0], i),
            Kind::Place => {
                let put = |at: usize, byte: u8| put(state, &pictures.places, at, byte);
                png::place_row(scratch, size[0], i, put);
            }
            Kind::Unpack => {
                let files = &*core::ptr::addr_of!((*state).apps.files);
                let places = &pictures.places;
                let bytes = Bytes { files, places, size: pictures.file_size as usize };
                png::unpack_row(scratch, &bytes, pixels, size, i);
            }
            Kind::Above => png::add_above(scratch, pixels, size, i),
            _ => {
                let files = &*core::ptr::addr_of!((*state).apps.files);
                let reader = &mut *core::ptr::addr_of_mut!((*scratch).reader);
                reader.run(files, scratch, pixels, READ_EACH);
            }
        }
    }
}

/// In whole numbers, so that the GPU and the processor always agree.
fn is_on_line(job: &Job, x: i32, y: i32) -> bool {
    let ends = &job.place;
    let (px, py) = ((x - ends.x) as i64, (y - ends.y) as i64);
    let (dx, dy) = ((ends.w - ends.x) as i64, (ends.h - ends.y) as i64);
    let (along, length) = (px * dx + py * dy, dx * dx + dy * dy);
    let width = job.width as i64 * job.width as i64;
    if along <= 0 {
        4 * (px * px + py * py) <= width
    } else if along >= length {
        let (qx, qy) = (px - dx, py - dy);
        4 * (qx * qx + qy * qy) <= width
    } else {
        let across = px * dy - py * dx;
        4 * across * across <= width * length
    }
}

/// The colour of a pixel when `source`, a part of a picture that is `wide` pixels wide, is
/// stretched to another size: the average of 16 places in it. `at` is the corner of the pixel,
/// and `size` the new size, both in parts of 64. In whole numbers, like [`is_on_line`].
#[inline(always)]
pub fn sample(pixels: &Pixels, wide: i32, source: &Rect, at: [i64; 2], size: [i64; 2]) -> u32 {
    const STEPS: i32 = 4;
    let find = |side: usize, step: i32, from: i32, length: i32| {
        let place = (at[side] + (2 * step as i64 + 1) * 8) * length as i64;
        from + limit(place.div_euclid(size[side]) as i32, 0, length - 1)
    };
    let (mut red, mut green, mut blue) = (0, 0, 0);
    let mut i = 0;
    while i < STEPS * STEPS {
        let x = find(0, i % STEPS, source.x, source.w);
        let y = find(1, i / STEPS, source.y, source.h);
        let colour = pixels[(y * wide + x) as usize];
        red += colour >> 16 & 0xff;
        green += colour >> 8 & 0xff;
        blue += colour & 0xff;
        i += 1;
    }
    let part = |sum: u32| (sum + 8) / 16;
    part(red) << 16 | part(green) << 8 | part(blue)
}

/// Does all waiting jobs on the processor, for the tests. `screen` is as in [`work`].
pub fn finish(state: &mut State, screen: &[u32]) {
    while state.pictures.count > 0 {
        let mut number = 0;
        while number < state.pictures.count {
            let job = state.pictures.jobs[number as usize];
            let is_screen = matches!(job.kind, Kind::Screen);
            assert!(!is_screen || screen.len() == (state.screen_w * state.screen_h) as usize);
            let mut i = 0;
            while i < (job.area.w * job.area.h) as u32 {
                // SAFETY: one thread that does one pixel after the other.
                unsafe { work(state, number, i, screen.as_ptr(), font::file()) };
                i += 1;
            }
            number += 1;
        }
        state.jobs_done();
    }
}
