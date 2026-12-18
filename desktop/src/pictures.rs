//! Pictures: room for a few large ones in video memory, what can be done to them, and reading
//! and writing them as `.bmp` files.
//!
//! One thread is far too slow for a whole picture. So a program only asks for something, such
//! as [`State::fill_picture`]. That makes a [`Job`]. Right after the event, before anything
//! else happens, all threads of the GPU do it together, one pixel each ([`work`]). Single
//! pixels can be read and changed at once, with [`State::pixel`] and [`State::set_pixel`].
//!
//! A picture belongs to a window and goes away with it.

use chos_shell::files::{self, BLOCK, Id, READ, WRITE, blocks_for};
use chos_shell::text::Text;

use crate::apps::{App, ME};
use crate::geom::{Rect, limit, max};
use crate::state::{NONE, State};
use crate::words;
use crate::words::Words;

/// How many pictures there is room for, and how many of them one window can have.
pub const PICTURES: usize = 8;
pub const MOST_EACH: u32 = 3;
/// The largest picture.
pub const WIDE: i32 = 3840;
pub const HIGH: i32 = 2160;
/// How much can be asked for in one event.
pub const JOBS: usize = 16;

/// Blocks of a file with the largest picture in it.
const PLACES: usize = blocks_for(WIDE as usize * HIGH as usize * 4 + 4096);
/// Bytes before the pixels in the files that chos writes.
const HEAD: usize = 54;

/// Belongs to the desktop itself. A window has its position plus two.
const DESKTOP: u32 = 1;

/// The colours of one picture, row by row, as `0x00RRGGBB`.
type Pixels = [u32; (WIDE * HIGH) as usize];
/// All of them. They stand at the very end of [`State`].
pub type Store = [Pixels; PICTURES];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Picture {
    /// Whose it is. Zero if this place is free.
    owner: u32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Kind {
    Fill = 0,
    Line = 1,
    Copy = 2,
    Screen = 3,
    Load = 4,
    Save = 5,
}

/// Something to do for every pixel of an area.
#[derive(Clone, Copy)]
#[repr(C)]
struct Job {
    kind: Kind,
    /// The picture that it changes, or that it saves.
    to: u32,
    /// The picture that it copies from.
    from: u32,
    /// The pixels that may change. Always inside the picture.
    area: Rect,
    /// Where the whole copy goes, also the part that falls outside `area`. Or the two ends of
    /// a line.
    place: Rect,
    /// What is copied.
    source: Rect,
    /// The colour, or where the pixels start in the file.
    colour: u32,
    /// How wide the line is, or how many bytes a row takes in the file.
    width: i32,
    /// Bytes of one pixel in the file.
    bytes: u32,
    /// 1 if the file starts with the row at the top.
    down: u32,
}

#[repr(C)]
pub struct Pictures {
    table: [Picture; PICTURES],
    jobs: [Job; JOBS],
    /// How many jobs there are to do.
    pub count: u32,
    /// Where the contents of the file are that is read or written, and how many blocks it has.
    /// Zero if none is.
    places: [u16; PLACES],
    blocks: u32,
    /// The picture that is the wallpaper, plus one. Zero if it is one of ours.
    wallpaper: u32,
    /// A picture that is only needed until its jobs are done, plus one.
    passing: u32,
    /// 1 if a picture of the screen was asked for.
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
    fn take_picture(&mut self, owner: u32, width: i32, height: i32) -> u32 {
        if width < 1 || height < 1 || width > WIDE || height > HIGH {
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
        if free == NONE || has >= MOST_EACH {
            return NONE;
        }
        self.pictures.table[free as usize] = Picture { owner, width, height };
        free
    }

    pub fn close_picture(&mut self, number: u32) {
        if (number as usize) < PICTURES {
            self.pictures.table[number as usize] = Picture { owner: 0, width: 0, height: 0 };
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
            self.pixels[number as usize][(y * whole.w + x) as usize]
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
    fn add_job(&mut self, job: &Job) -> bool {
        if job.area.w <= 0 || job.area.h <= 0 {
            return true;
        }
        let at = self.pictures.count as usize;
        if at == JOBS {
            return false;
        }
        self.pictures.jobs[at] = *job;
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

    // ---- The screen ----

    /// Saves a picture of the whole screen as soon as everything that was just open on top of
    /// it is gone.
    pub fn save_screen(&mut self) {
        self.pictures.wants_screen = 1;
        self.changed = 1;
    }

    /// A clean picture of the screen is ready, and the threads can copy it now.
    pub fn screen_is_ready(&mut self) {
        if self.pictures.wants_screen == 0 {
            return;
        }
        self.pictures.wants_screen = 0;
        self.changed = 1;
        let area = Rect::new(0, 0, self.screen_w, self.screen_h);
        let number = self.take_picture(DESKTOP, area.w, area.h);
        if number == NONE {
            return self.notice(b"There is no room for another picture.");
        }
        self.add_job(&Job { kind: Kind::Screen, to: number, area, ..Job::NOTHING });
        let mut name = Text::<64>::new();
        let saved = match self.new_picture_file(&mut name) {
            Ok(file) => {
                let saved = self.save_picture(number, file);
                if saved.is_err() {
                    let _ = self.apps.files.remove(ME, file);
                }
                saved
            }
            Err(error) => Err(error.text()),
        };
        self.pictures.passing = number + 1;
        match saved {
            Ok(()) => {
                name.add(b" saved in Pictures");
                self.notify(App::Files, name.bytes(), b"In memory only, until chos shuts down.");
            }
            Err(error) => self.notice(error),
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
            name.add(b".bmp");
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

    // ---- Files ----

    /// Reads a `.bmp` file into a new picture for a window, and returns its number or what is
    /// wrong in words.
    pub fn load_picture(&mut self, slot: u32, file: Id) -> Result<u32, &'static [u8]> {
        self.load(slot + 2, file)
    }

    fn load(&mut self, owner: u32, file: Id) -> Result<u32, &'static [u8]> {
        const UNKNOWN: Words = words!("chos can only show plain .bmp pictures so far.");
        if self.pictures.blocks != 0 {
            return Err(b"Another picture is being read or saved. Try again.");
        }
        let mut head = [0u8; HEAD];
        let Ok(len) = self.apps.files.read(ME, file, 0, &mut head) else {
            return Err(b"This file cannot be read.");
        };
        let number = |at: usize, bytes: usize| {
            let (mut value, mut i) = (0u32, 0);
            while i < bytes {
                value |= (head[at + i] as u32) << (8 * i);
                i += 1;
            }
            value
        };
        if len < HEAD || number(0, 2) != 0x4d42 || number(14, 4) < 40 {
            return Err(UNKNOWN.bytes());
        }
        let (start, bits, packed) = (number(10, 4) as usize, number(28, 2), number(30, 4));
        // 3 says that the order of the colours is given, and for 32 bits it is nearly always
        // the usual one.
        let plain = packed == 0 || packed == 3 && bits == 32;
        if bits != 24 && bits != 32 || !plain {
            return Err(UNKNOWN.bytes());
        }
        let (width, height) = (number(18, 4) as i32, number(22, 4) as i32);
        let down = height < 0;
        let height = height.wrapping_abs();
        if width < 1 || height < 1 || width > WIDE || height > HIGH {
            return Err(b"The picture is too large. The most is 3840 by 2160.");
        }
        let row = (width * bits as i32 / 8 + 3) & !3;
        let size = match self.apps.files.info(file) {
            Ok(info) => info.size as usize,
            Err(_) => 0,
        };
        if start > size || size - start < (row * height) as usize {
            return Err(b"The end of the picture is missing.");
        }
        let Ok(blocks) = self.apps.files.places(ME, file, READ, &mut self.pictures.places) else {
            return Err(b"The file is too large.");
        };
        let number = self.take_picture(owner, width, height);
        if number == NONE {
            return Err(b"There is no room for another picture. Close one first.");
        }
        self.pictures.blocks = blocks as u32;
        let area = Rect::new(0, 0, width, height);
        let job = Job { kind: Kind::Load, to: number, area, width: row, ..Job::NOTHING };
        let (colour, bytes) = (start as u32, bits / 8);
        if self.add_job(&Job { colour, bytes, down: down as u32, ..job }) {
            Ok(number)
        } else {
            self.pictures.blocks = 0;
            self.close_picture(number);
            Err(b"Too much is going on. Try again.")
        }
    }

    /// Writes a picture over a file that is there already.
    pub fn save_picture(&mut self, number: u32, file: Id) -> Result<(), &'static [u8]> {
        let area = self.picture(number);
        if area.w == 0 || self.pictures.blocks != 0 || self.pictures.count as usize == JOBS {
            return Err(b"Another picture is being read or saved. Try again.");
        }
        self.write_picture(number, file).map_err(files::Error::text)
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
        self.add_job(&Job { colour: HEAD as u32, bytes: 3, ..job });
        Ok(())
    }

    /// True if this is the name of a file that can be shown as a picture.
    pub fn is_picture(&self, file: Id) -> bool {
        let name = self.apps.files.name(file);
        let len = name.len();
        len > 4 && chos_shell::text::same_word(&name[len - 4..], b".bmp")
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

    /// All jobs have been done.
    pub fn jobs_done(&mut self) {
        self.pictures.count = 0;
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
            let good = (1..=WIDE).contains(&one.width) && (1..=HIGH).contains(&one.height);
            if one.owner == 0 && !empty || one.owner != 0 && !good {
                return Err("a picture has the wrong size");
            }
            if one.owner >= 2 && self.window(one.owner - 2).open == 0 {
                return Err("a picture has lost its window");
            }
            i += 1;
        }
        if mine.wallpaper != 0 && self.picture(self.wallpaper()).w == 0 {
            return Err("the wallpaper is gone");
        }
        if mine.count as usize > JOBS { Err("too many jobs") } else { Ok(()) }
    }
}

impl Job {
    const NOTHING: Job = Job {
        kind: Kind::Fill,
        to: 0,
        from: 0,
        area: Rect::new(0, 0, 0, 0),
        place: Rect::new(0, 0, 0, 0),
        source: Rect::new(0, 0, 0, 0),
        colour: 0,
        width: 0,
        bytes: 0,
        down: 0,
    };

    /// Where a pixel starts in the file.
    const fn in_file(&self, x: i32, y: i32) -> usize {
        let row = if self.down != 0 { y } else { self.area.h - 1 - y };
        self.colour as usize + row as usize * self.width as usize + x as usize * self.bytes as usize
    }
}

/// Does job `number` for its pixel number `i`. All threads of the GPU run this at once.
///
/// # Safety
/// `state` must be valid, and no two threads may have the same `i`. Nothing else may use the
/// state until all are done. `screen` must be the picture of the whole screen if a job copies
/// it.
pub unsafe fn work(state: *mut State, number: u32, i: u32, screen: *const u32) {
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
    // SAFETY: `area` is inside the picture, and only this thread has this pixel. `pixels` is
    // never borrowed as a whole, because the other threads are writing to it.
    let pixel = unsafe {
        let start = core::ptr::addr_of_mut!((*state).pixels).cast::<u32>();
        let wide = pictures.table[to].width;
        start.add(to * (WIDE * HIGH) as usize + (y * wide + x) as usize)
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
            let wide = pictures.table[from].width;
            // SAFETY: a job never copies a picture to itself, so nobody writes to this one.
            let pixels = unsafe { &*core::ptr::addr_of!((*state).pixels[from]) };
            let place = [(x - job.place.x) as i64, (y - job.place.y) as i64];
            let size = [job.place.w as i64, job.place.h as i64];
            sample(pixels, wide, &job.source, [place[0] * 64, place[1] * 64], size.map(|v| v * 64))
        }
        // SAFETY: the caller gives the whole screen, and it is as large as `area`.
        Kind::Screen => unsafe { *screen.add(i as usize) },
        Kind::Load => {
            let at = job.in_file(x, y);
            // SAFETY: nobody changes a file while it is read.
            let files = unsafe { &*core::ptr::addr_of!((*state).apps.files) };
            let byte = |at: usize| {
                let place = pictures.places[at / BLOCK % PLACES];
                files.contents(place)[at % BLOCK] as u32
            };
            byte(at) | byte(at + 1) << 8 | byte(at + 2) << 16
        }
        Kind::Save => {
            let at = job.in_file(x, y);
            // SAFETY: as above.
            let colour = unsafe { *pixel };
            // After the last pixel come the bytes that fill up the row.
            let end = if x == area.w - 1 { job.width - area.w * 3 } else { 0 };
            let mut n = 0;
            while n < 3 + end as usize {
                let place = pictures.places[(at + n) / BLOCK % PLACES] as usize;
                let byte = if n < 3 { (colour >> (8 * n)) as u8 } else { 0 };
                // SAFETY: the file has room for every pixel, and each byte belongs to one
                // pixel only.
                unsafe {
                    let contents = core::ptr::addr_of_mut!((*state).apps.files)
                        .cast::<u8>()
                        .add(files::CONTENTS);
                    *contents.add(place * BLOCK + (at + n) % BLOCK) = byte;
                }
                n += 1;
            }
            return;
        }
    };
    // SAFETY: see above.
    unsafe { *pixel = colour };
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
    let (count, size) = (state.pictures.count, state.job_size());
    let mut number = 0;
    while number < count {
        let mut i = 0;
        while i < size {
            let is_screen = matches!(state.pictures.jobs[number as usize].kind, Kind::Screen);
            assert!(!is_screen || screen.len() == (state.screen_w * state.screen_h) as usize);
            // SAFETY: one thread that does one pixel after the other.
            unsafe { work(state, number, i, screen.as_ptr()) };
            i += 1;
        }
        number += 1;
    }
    if count > 0 {
        state.jobs_done();
    }
}
