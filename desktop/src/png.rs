//! PNG files: reading them, whoever made them, and writing them.
//!
//! There are two ways to read one. A file that chos wrote has every row packed on its own, so
//! all threads of the GPU unpack one row each, see [`unpack_row`]. Any other file can only be
//! read from front to back, so one thread does a little of it at each tick, see [`Reader`].
//!
//! Nothing in a file is trusted. A damaged one gives a damaged picture or a message, but never
//! a place outside the file or the picture, and never a loop that does not end.

use chos_shell::files::{BLOCK, Files, blocks_for};

use crate::deflate::{self, EXTRA};
use crate::geom::{Rect, max};
use crate::inflate::{END, Inflate, Mode, Sink, Source, WINDOW};
use crate::pictures::PICTURES;
use crate::words;
use crate::words::Words;

/// The longest side of a picture, and the most pixels that it can have.
pub const SIDE: usize = 3840;
pub const AREA: usize = 3840 * 2160;
pub const TOO_LARGE: Words = words!("The picture is too large. The most is 3840 by 2160.");

/// Blocks of the largest file that can be read or written.
pub const PLACES: usize = blocks_for(AREA * 4 + 64 * 1024);
/// The longest row: four colours of two bytes each.
const LINE: usize = SIDE * 8;

/// Where the bytes of a file are.
pub type Places = [u16; PLACES];

/// A file that the caller may read.
#[derive(Clone, Copy)]
pub struct Bytes<'a> {
    pub files: &'a Files,
    pub places: &'a Places,
    pub size: usize,
}

impl Bytes<'_> {
    /// Zero after the end.
    #[inline(always)]
    pub fn get(&self, at: usize) -> u8 {
        if at < self.size && at / BLOCK < PLACES {
            self.files.contents(self.places[at / BLOCK])[at % BLOCK]
        } else {
            0
        }
    }

    /// A number with its highest byte first.
    fn number(&self, at: usize) -> u32 {
        let (mut value, mut i) = (0, 0);
        while i < 4 {
            value = value << 8 | self.get(at + i) as u32;
            i += 1;
        }
        value
    }
}

// ---- Check sums ----

const CRC_START: u32 = u32::MAX;
const CRC: [u32; 16] = {
    let (mut table, mut i) = ([0; 16], 0);
    while i < 16 {
        let (mut value, mut bit) = (i as u32, 0);
        while bit < 4 {
            value = if value & 1 != 0 { value >> 1 ^ 0xedb8_8320 } else { value >> 1 };
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
};

const fn crc(old: u32, byte: u8) -> u32 {
    let half = old >> 4 ^ CRC[((old ^ byte as u32) & 15) as usize];
    half >> 4 ^ CRC[((half ^ byte as u32 >> 4) & 15) as usize]
}

/// True if a part of a file, with this many bytes of contents, ends with the right sum.
fn is_sound(bytes: &Bytes, at: usize, len: usize) -> bool {
    let (mut sum, mut i) = (CRC_START, 4);
    while i < len + 8 {
        sum = crc(sum, bytes.get(at + i));
        i += 1;
    }
    !sum == bytes.number(at + i)
}

/// The sum that zlib data ends with is worked out with numbers below this.
const ADLER: u64 = 65_521;

// ---- What is in a file ----

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
const IHDR: u32 = name(b"IHDR");
const PLTE: u32 = name(b"PLTE");
const TRNS: u32 = name(b"tRNS");
const IDAT: u32 = name(b"IDAT");
const IEND: u32 = name(b"IEND");
/// Only chos writes this part: where the packed data of each row starts. The small and large
/// letters tell other programs that they may ignore it, and must not keep it if they change
/// the picture.
const ROWS: u32 = name(b"chRW");
/// Where that part starts.
const ROWS_AT: usize = 33;

const fn name(text: &[u8; 4]) -> u32 {
    (text[0] as u32) << 24 | (text[1] as u32) << 16 | (text[2] as u32) << 8 | text[3] as u32
}

/// The kinds of colour.
const GREY: u32 = 0;
const COLOUR: u32 = 2;
const PALETTE: u32 = 3;
const GREY_CLEAR: u32 = 4;
const COLOUR_CLEAR: u32 = 6;

const NO_PNG: Words = words!("This is not a picture that chos can read.");
pub const DAMAGED: Words = words!("This picture is damaged.");

pub fn is_png(head: &[u8]) -> bool {
    let mut i = 0;
    while i < SIGNATURE.len() {
        if i >= head.len() || head[i] != SIGNATURE[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The picture that is being read, and how far it is.
#[repr(C)]
struct Rows {
    /// Already laid over white.
    palette: [u32; 256],
    shape: Shape,
    place: Place,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Shape {
    /// The colour that is clear, if there is one.
    key: [u32; 3],
    has_key: u32,
    width: i32,
    height: i32,
    /// Bits of one part of a colour.
    depth: u32,
    kind: u32,
    /// Bytes of a pixel, but at least one.
    bytes: u32,
    /// 1 for a picture that comes in seven passes, each with some of the pixels.
    woven: u32,
}

/// Where the next byte belongs. All that changes with every byte is in here, so that it can
/// stay in registers, see [`crate::inflate::Now`].
#[derive(Clone, Copy)]
#[repr(C)]
struct Place {
    pass: u32,
    /// The first pixel of this pass, the steps between them, and how many there are.
    grid: Rect,
    across: i32,
    down: i32,
    /// Bytes of a row in this pass.
    row: u32,
    /// The next byte of the row, where 0 is the one before it that says how it is written.
    at: u32,
    filter: u32,
    /// The next pixel, and the bytes of it that are there.
    x: i32,
    y: i32,
    part: u32,
    /// 1 when every pixel is there, 2 when even more came.
    done: u32,
    /// 1 once something made no sense.
    wrong: u32,
    /// All bytes so far, and the sums for the check at the end.
    count: u32,
    sums: [u64; 2],
    /// The last eight bytes that came out, and the last eight of this row and of the one above
    /// it. The newest is the lowest.
    came: u64,
    line: u64,
    above: u64,
    /// The eight bytes of the row above around this one.
    upper: u64,
}

/// How far the packed data has been read.
#[repr(C)]
struct Feed {
    at: u32,
    /// Bytes left in this part of the file.
    left: u32,
    size: u32,
    places: Places,
}

/// Reads a file from front to back, a little at a time.
#[repr(C)]
pub struct Reader {
    /// 1 once the two bytes before the data have been read.
    begun: u32,
    /// 1 once there is nothing more to read.
    pub over: u32,
    feed: Feed,
    rows: Rows,
    inflate: Inflate,
}

/// Room for what is needed only while a picture is read or written.
#[repr(C)]
pub struct Scratch {
    pub reader: Reader,
    /// 1 for each picture where a colour came further the last time, see `canvas.rs`.
    pub grew: [u32; PICTURES],
    rows: [Row; SIDE],
    /// Plain rows one after the other, and packed ones.
    plain: [u8; AREA * 3 + SIDE],
    packed: [u8; AREA * 3 + SIDE * (1 + EXTRA)],
    /// The newest bytes, and two rows of them, eight in each number. The first is the highest.
    window: [u64; WINDOW / 8],
    lines: [[u64; LINE / 8]; 2],
}

/// What a thread found out about its row.
#[derive(Clone, Copy)]
#[repr(C)]
struct Row {
    /// Where it goes in the file, and how long it is there.
    at: u32,
    len: u32,
    crc: u32,
    sums: [u32; 2],
    state: u32,
}

const BAD: u32 = 0;
const READY: u32 = 1;
/// It only says how it is different from the row above.
const FROM_ABOVE: u32 = 2;

/// Pixels in a row of a pass, or rows in it.
fn steps(size: i32, first: i32, step: i32) -> i32 {
    max((size - first + step - 1) / step, 0)
}

impl Reader {
    /// Looks at the start of a file, and gets ready to read the rest. `places` says where it
    /// is. Returns the size of the picture, or what is wrong with it.
    pub fn open(
        &mut self,
        files: &Files,
        places: &Places,
        size: usize,
    ) -> Result<[i32; 2], &'static [u8]> {
        let mut i = 0;
        while i < blocks_for(size) && i < PLACES {
            self.feed.places[i] = places[i];
            i += 1;
        }
        let bytes = Bytes { files, places: &self.feed.places, size };
        if bytes.number(8) != 13 || bytes.number(12) != IHDR || !is_sound(&bytes, 8, 13) {
            return Err(DAMAGED.bytes());
        }
        let (width, height) = (bytes.number(16), bytes.number(20));
        let (depth, kind) = (bytes.get(24) as u32, bytes.get(25) as u32);
        let parts = match kind {
            GREY | PALETTE => 1,
            GREY_CLEAR => 2,
            COLOUR => 3,
            COLOUR_CLEAR => 4,
            _ => return Err(NO_PNG.bytes()),
        };
        let fits = match depth {
            1 | 2 | 4 => parts == 1,
            8 => true,
            16 => kind != PALETTE,
            _ => false,
        };
        if !fits || bytes.get(26) != 0 || bytes.get(27) != 0 || bytes.get(28) > 1 {
            return Err(NO_PNG.bytes());
        }
        if width == 0 || height == 0 {
            return Err(DAMAGED.bytes());
        }
        if width > SIDE as u32 || height > SIDE as u32 || (width * height) as usize > AREA {
            return Err(TOO_LARGE.bytes());
        }
        let rows = &mut self.rows;
        rows.shape = Shape {
            key: [0; 3],
            has_key: 0,
            width: width as i32,
            height: height as i32,
            depth,
            kind,
            bytes: max((parts * depth / 8) as i32, 1) as u32,
            woven: bytes.get(28) as u32,
        };
        let mut i = 0;
        while i < 256 {
            rows.palette[i] = 0;
            i += 1;
        }
        self.feed.size = size as u32;
        self.feed.at = find_data(rows, &bytes)?;
        self.feed.left = bytes.number(self.feed.at as usize - 8);
        rows.place.start(&rows.shape);
        self.begun = 0;
        self.over = 0;
        self.inflate.start();
        Ok([width as i32, height as i32])
    }

    /// Goes on for about `budget` bytes, unless there is nothing more to read.
    ///
    /// # Safety
    /// `pixels` must have room for the picture, and nobody else may use it or `scratch`.
    pub unsafe fn run(
        &mut self,
        files: &Files,
        scratch: *mut Scratch,
        pixels: *mut u32,
        budget: u32,
    ) {
        if self.over == 0 {
            // SAFETY: the caller promises the same.
            self.over = unsafe { self.read_on(files, scratch, pixels, budget) } as u32;
        }
    }

    /// # Safety
    /// As for [`Reader::run`].
    unsafe fn read_on(
        &mut self,
        files: &Files,
        scratch: *mut Scratch,
        pixels: *mut u32,
        budget: u32,
    ) -> bool {
        // SAFETY: nobody else uses them.
        let (window, lines) = unsafe { (&mut (*scratch).window, &mut (*scratch).lines) };
        let (places, size) = (&self.feed.places, self.feed.size);
        let (at, left) = (self.feed.at, self.feed.left);
        let mut source = Packed { files, places, size, at, left, word: 0, word_at: 0 };
        let Rows { palette, shape, place } = &mut self.rows;
        let mut sink = Unpacked {
            palette,
            shape: *shape,
            place: *place,
            window,
            lines,
            pixels,
            word: 0,
            word_at: u32::MAX,
        };
        let mut sound = true;
        if self.begun == 0 {
            self.begun = 1;
            let (a, b) = (source.next(), source.next());
            // The only way to pack that there is, and nothing that had to be there before.
            sound = a & 15 == 8 && b & 32 == 0 && a < 256 && b < 256 && (a << 8 | b) % 31 == 0;
        }
        if sound {
            self.inflate.run(&mut source, &mut sink, budget);
        }
        let (mut now, mut over) = (sink.place, !sound);
        match self.inflate.mode() {
            Mode::Broken => {
                sound = false;
                over = true;
            }
            Mode::Done => {
                let sum = self.inflate.last_number(&mut source);
                let [a, b] = now.sums;
                // If more came than was needed, the sum is somewhere else.
                let is_right = sum as u64 == (((b % ADLER) << 16) | (a % ADLER));
                sound = now.done == 2 || now.done == 1 && is_right;
                over = true;
            }
            _ => {}
        }
        now.wrong |= !sound as u32;
        *place = now;
        self.feed.at = source.at;
        self.feed.left = source.left;
        over
    }

    /// True if some of the picture was wrong or missing.
    pub fn is_damaged(&self) -> bool {
        self.rows.place.wrong != 0
    }

    /// How much of the file has been read, out of 100.
    pub fn percent(&self) -> u32 {
        (self.feed.at as u64 * 100 / max(self.feed.size as i32, 1) as u64) as u32
    }

    /// True if chos wrote this file, so the rows can be read all at once.
    pub fn is_ours(&self, files: &Files) -> bool {
        let shape = &self.rows.shape;
        let bytes = Bytes { files, places: &self.feed.places, size: self.feed.size as usize };
        shape.kind == COLOUR
            && shape.depth == 8
            && shape.woven == 0
            && bytes.number(ROWS_AT) == 4 * shape.height as u32
            && bytes.number(ROWS_AT + 4) == ROWS
    }
}

/// Goes to the packed data, and takes the colours with it that come before that.
fn find_data(rows: &mut Rows, bytes: &Bytes) -> Result<u32, &'static [u8]> {
    const MOST: u32 = 300;
    let (mut at, mut count) = (ROWS_AT, 0);
    let mut has_palette = false;
    while count < MOST && at + 12 <= bytes.size {
        let (len, kind) = (bytes.number(at) as usize, bytes.number(at + 4));
        if len > bytes.size {
            return Err(DAMAGED.bytes());
        }
        match kind {
            IDAT if rows.shape.kind == PALETTE && !has_palette => return Err(DAMAGED.bytes()),
            IDAT => return Ok(at as u32 + 8),
            IEND => return Err(DAMAGED.bytes()),
            PLTE if rows.shape.kind == PALETTE => {
                if len % 3 != 0 || len > 768 || !is_sound(bytes, at, len) {
                    return Err(DAMAGED.bytes());
                }
                has_palette = true;
                let mut i = 0;
                while i < len / 3 {
                    rows.palette[i] = bytes.number(at + 8 + 3 * i) >> 8;
                    i += 1;
                }
            }
            TRNS if len <= 256 => {
                if !is_sound(bytes, at, len) {
                    return Err(DAMAGED.bytes());
                }
                clear_colours(rows, bytes, at + 8, len);
            }
            _ => {}
        }
        at += len + 12;
        count += 1;
    }
    Err(DAMAGED.bytes())
}

/// Reads which colours can be seen through.
fn clear_colours(rows: &mut Rows, bytes: &Bytes, at: usize, len: usize) {
    if rows.shape.kind == PALETTE {
        let mut i = 0;
        while i < len {
            let colour = rows.palette[i];
            let solid = bytes.get(at + i) as u32;
            rows.palette[i] =
                over_white(colour >> 16 & 255, colour >> 8 & 255, colour & 255, solid);
            i += 1;
        }
        return;
    }
    let parts = if rows.shape.kind == GREY { 1 } else { 3 };
    if len == 2 * parts {
        rows.shape.has_key = 1;
        let mut i = 0;
        while i < parts {
            // Only as many bits count as a colour has, whatever the others say.
            rows.shape.key[i] = bytes.number(at + 2 * i) >> 16 & ((1 << rows.shape.depth) - 1);
            i += 1;
        }
    }
}

/// Lays a colour that can be seen through over white. chos keeps no such colours.
fn over_white(red: u32, green: u32, blue: u32, solid: u32) -> u32 {
    let mix = |part: u32| (part * solid + 255 * (255 - solid) + 127) / 255;
    mix(red) << 16 | mix(green) << 8 | mix(blue)
}

impl Place {
    const START: Place = Place {
        pass: 0,
        grid: Rect::new(0, 0, 1, 1),
        across: 0,
        down: 0,
        row: 0,
        at: 0,
        filter: 0,
        x: 0,
        y: 0,
        part: 0,
        done: 0,
        wrong: 0,
        count: 0,
        sums: [1, 0],
        came: 0,
        line: 0,
        above: 0,
        upper: 0,
    };

    /// Gets ready for the first pixel.
    fn start(&mut self, shape: &Shape) {
        *self = Place::START;
        if shape.woven != 0 {
            self.start_pass(shape);
        } else {
            self.across = shape.width;
            self.down = shape.height;
            self.start_grid(shape);
        }
    }

    /// Goes to the next pass that has any pixels.
    fn start_pass(&mut self, shape: &Shape) {
        while self.pass < 7 {
            let (x, y, w, h) = match self.pass {
                0 => (0, 0, 8, 8),
                1 => (4, 0, 8, 8),
                2 => (0, 4, 4, 8),
                3 => (2, 0, 4, 4),
                4 => (0, 2, 2, 4),
                5 => (1, 0, 2, 2),
                _ => (0, 1, 1, 2),
            };
            self.grid = Rect::new(x, y, w, h);
            self.across = steps(shape.width, x, w);
            self.down = steps(shape.height, y, h);
            self.pass += 1;
            if self.across > 0 && self.down > 0 {
                return self.start_grid(shape);
            }
        }
        self.done = 1;
    }

    fn start_grid(&mut self, shape: &Shape) {
        let parts = match shape.kind {
            GREY | PALETTE => 1,
            GREY_CLEAR => 2,
            COLOUR => 3,
            _ => 4,
        };
        self.row = (self.across as u32 * parts * shape.depth).div_ceil(8);
        self.y = 0;
        self.start_row();
    }

    fn start_row(&mut self) {
        self.at = 0;
        self.x = 0;
        self.part = 0;
        self.line = 0;
        self.above = 0;
        self.sums[0] %= ADLER;
        self.sums[1] %= ADLER;
    }

    fn end_row(&mut self, shape: &Shape) {
        self.y += 1;
        if self.y < self.down {
            self.start_row();
        } else if shape.woven != 0 {
            self.start_pass(shape);
        } else {
            self.done = 1;
        }
    }
}

/// The packed data of a file, which can be in many parts.
#[derive(Clone, Copy)]
struct Packed<'a> {
    files: &'a Files,
    places: &'a Places,
    size: u32,
    at: u32,
    left: u32,
    /// The eight bytes of memory that were read last, and where they are.
    word: u64,
    word_at: usize,
}

impl Packed<'_> {
    /// Goes to the next part. Returns false if there is none.
    #[inline(never)]
    fn next_part(&mut self) -> bool {
        // Nobody writes this many parts with nothing in them, and the search must end.
        const MOST: u32 = 16;
        let bytes = Bytes { files: self.files, places: self.places, size: self.size as usize };
        let mut empty = 0;
        while self.left == 0 {
            // Four bytes end a part, and eight begin the next.
            let at = self.at as usize + 4;
            if empty == MOST || at + 8 > bytes.size || bytes.number(at + 4) != IDAT {
                return false;
            }
            self.left = bytes.number(at);
            self.at = at as u32 + 8;
            empty += 1;
        }
        true
    }
}

impl Source for Packed<'_> {
    #[inline(always)]
    fn next(&mut self) -> u32 {
        if self.left == 0 {
            let mut copy = *self;
            let more = copy.next_part();
            *self = copy;
            if !more {
                return END;
            }
        }
        if self.at >= self.size {
            return END;
        }
        let at = self.at as usize;
        self.left -= 1;
        self.at += 1;
        let block = self.files.contents(self.places[at / BLOCK % PLACES]);
        let place = &raw const block[at % BLOCK] as usize;
        if place / 8 != self.word_at {
            self.word_at = place / 8;
            // SAFETY: the contents lie in the middle of the state, so there is memory for all
            // eight bytes around this one, and any bytes are a valid number.
            self.word = unsafe { *((place / 8 * 8) as *const u64) };
        }
        (self.word >> (place % 8 * 8)) as u32 & 255
    }
}

struct Unpacked<'a> {
    palette: &'a [u32; 256],
    shape: Shape,
    place: Place,
    window: &'a mut [u64; WINDOW / 8],
    lines: &'a mut [[u64; LINE / 8]; 2],
    pixels: *mut u32,
    /// The eight bytes of the window that were read last, and which those are.
    word: u64,
    word_at: u32,
}

impl Unpacked<'_> {
    /// Says what colour the next pixel of the row has.
    #[inline(always)]
    fn plot(&mut self, colour: u32) {
        let place = &mut self.place;
        if place.x < place.across {
            let x = place.grid.x + place.x * place.grid.w;
            let y = place.grid.y + place.y * place.grid.h;
            // SAFETY: the place is inside the picture, and the caller of `run` promised that
            // there is room for all of it.
            unsafe { *self.pixels.add((y * self.shape.width + x) as usize) = colour };
            place.x += 1;
        }
    }

    /// Another byte of the row is there.
    #[inline(always)]
    fn show(&mut self) {
        let shape = self.shape;
        let line = self.place.line;
        if shape.depth < 8 {
            let mask = (1 << shape.depth) - 1;
            let mut shift = 8;
            while shift > 0 {
                shift -= shape.depth;
                let value = line as u32 >> shift & mask;
                self.plot(if shape.kind == PALETTE {
                    self.palette[value as usize]
                } else if shape.has_key != 0 && value == shape.key[0] {
                    0xff_ffff
                } else {
                    value * 255 / mask * 0x01_0101
                });
            }
            return;
        }
        self.place.part += 1;
        if self.place.part < shape.bytes {
            return;
        }
        self.place.part = 0;
        // The last byte is the lowest. Of two bytes, the first one says enough.
        let wide = shape.depth / 8;
        let all = shape.bytes / wide;
        let exact = |i: u32| {
            let low = line >> ((all - 1 - i) * wide * 8);
            if wide == 2 { low as u32 & 0xffff } else { low as u32 & 0xff }
        };
        let part = |i: u32| if wide == 2 { exact(i) >> 8 } else { exact(i) };
        let key = shape.key;
        self.plot(match shape.kind {
            GREY if shape.has_key != 0 && exact(0) == key[0] => 0xff_ffff,
            GREY => part(0) * 0x01_0101,
            PALETTE => self.palette[part(0) as usize % 256],
            GREY_CLEAR => over_white(part(0), part(0), part(0), part(1)),
            COLOUR
                if shape.has_key != 0
                    && exact(0) == key[0]
                    && exact(1) == key[1]
                    && exact(2) == key[2] =>
            {
                0xff_ffff
            }
            COLOUR => part(0) << 16 | part(1) << 8 | part(2),
            _ => over_white(part(0), part(1), part(2), part(3)),
        });
    }
}

impl Sink for Unpacked<'_> {
    #[inline(always)]
    fn back(&mut self, distance: u32) -> u8 {
        if distance <= 8 {
            return (self.place.came >> ((distance - 1) * 8)) as u8;
        }
        // Whole words are in the window already.
        let from = self.place.count.wrapping_sub(distance);
        if from / 8 != self.word_at {
            self.word_at = from / 8;
            self.word = self.window[from as usize / 8 % (WINDOW / 8)];
        }
        (self.word >> ((7 - from % 8) * 8)) as u8
    }

    #[inline(always)]
    fn put(&mut self, byte: u8) -> bool {
        if self.place.done != 0 {
            self.place.done = 2;
            return false;
        }
        let count = self.place.count;
        self.place.came = self.place.came << 8 | byte as u64;
        if count % 8 == 7 {
            self.window[count as usize / 8 % (WINDOW / 8)] = self.place.came;
        }
        self.place.count = count.wrapping_add(1);
        self.place.sums[0] += byte as u64;
        self.place.sums[1] += self.place.sums[0];
        if self.place.at == 0 {
            self.place.filter = byte as u32;
            self.place.wrong |= (byte > 4) as u32;
            self.place.at = 1;
            return true;
        }
        // This row and the one above take turns.
        let this = self.place.y as usize % 2;
        let i = self.place.at as usize - 1;
        if i.is_multiple_of(8) {
            self.place.upper = if self.place.y > 0 { self.lines[1 - this][i / 8] } else { 0 };
        }
        let far = (self.shape.bytes - 1) * 8;
        let left = (self.place.line >> far) as i32 & 255;
        let corner = (self.place.above >> far) as i32 & 255;
        let above = (self.place.upper >> ((7 - i % 8) * 8)) as i32 & 255;
        self.place.above = self.place.above << 8 | above as u64;
        let guess = match self.place.filter {
            1 => left,
            2 => above,
            3 => (left + above) / 2,
            4 => nearest(left, above, corner),
            _ => 0,
        };
        self.place.line = self.place.line << 8 | byte.wrapping_add(guess as u8) as u64;
        self.place.at += 1;
        let ends = self.place.at > self.place.row;
        if i % 8 == 7 || ends {
            self.lines[this][i / 8] = self.place.line << ((7 - i % 8) * 8);
        }
        self.show();
        if ends {
            let mut place = self.place;
            place.end_row(&self.shape);
            self.place = place;
        }
        true
    }
}

/// The one of the three that is nearest to `left + above - corner`.
fn nearest(left: i32, above: i32, corner: i32) -> i32 {
    let (a, b) = ((above - corner).abs(), (left - corner).abs());
    let c = (left + above - 2 * corner).abs();
    if a <= b && a <= c {
        left
    } else if b <= c {
        above
    } else {
        corner
    }
}

// ---- Files that chos writes ----

/// Where row `y` starts in [`Scratch`], plain and packed.
const fn plain_at(width: i32, y: usize) -> usize {
    y * (width as usize * 3 + 1)
}

const fn packed_at(width: i32, y: usize) -> usize {
    y * (width as usize * 3 + 1 + EXTRA)
}

/// Bytes before and after the contents of a part, and those before them alone.
const AROUND: usize = 12;
const HEAD: usize = 8;

/// Where the first row starts. Before it come where all the rows are, and the two bytes that
/// begin the data, in a part of their own.
const fn first_row(height: i32) -> usize {
    ROWS_AT + AROUND + 4 * height as usize + AROUND + 2
}

/// No file with a picture of this size gets longer.
pub const fn most(width: i32, height: i32) -> usize {
    let row = AROUND + 1 + width as usize * 3 + EXTRA;
    first_row(height) + height as usize * row + AROUND + 9 + AROUND
}

/// Packs row `y`. One thread for each row.
///
/// # Safety
/// `pixels` must be a picture of this size that nobody changes, and `scratch` must be used for
/// this only.
pub unsafe fn pack_row(scratch: *mut Scratch, pixels: *const u32, width: i32, y: usize) {
    let (w, y) = (width as usize, y % SIDE);
    let len = w * 3 + 1;
    // SAFETY: this row is this thread's own, and there is room for all rows of a picture.
    let (plain, packed, row) = unsafe {
        let plain = (&raw mut (*scratch).plain).cast::<u8>().add(plain_at(width, y));
        let packed = (&raw mut (*scratch).packed).cast::<u8>().add(packed_at(width, y));
        (plain, packed, &raw mut (*scratch).rows[y])
    };
    // The pixel at `x` in this row, or `up` rows above it.
    // SAFETY: the place is inside the picture.
    let pixel = |x: usize, up: usize| unsafe {
        if up > y { 0 } else { *pixels.add((y - up) * w + x) & 0xff_ffff }
    };
    // Which neighbour says most about a pixel: the one to the left or the one above?
    let (mut left, mut above) = (0, 0);
    let (mut x, mut before) = (0, 0);
    while x < w {
        let now = pixel(x, 0);
        left += distance(now, before);
        above += distance(now, pixel(x, 1));
        before = now;
        x += 1;
    }
    let up = above <= left;
    let (mut a, mut b) = (0u64, 0u64);
    let mut put = |at: usize, byte: u32| {
        // SAFETY: there is room for the whole row.
        unsafe { *plain.add(at) = byte as u8 };
        a += byte as u8 as u64;
        b += a;
    };
    put(0, if up { 2 } else { 1 });
    let (mut x, mut before) = (0, 0);
    while x < w {
        let now = pixel(x, 0);
        let other = if up { pixel(x, 1) } else { before };
        put(3 * x + 1, (now >> 16).wrapping_sub(other >> 16));
        put(3 * x + 2, (now >> 8).wrapping_sub(other >> 8));
        put(3 * x + 3, now.wrapping_sub(other));
        before = now;
        x += 1;
    }
    let sums = [(a % ADLER) as u32, (b % ADLER) as u32];
    // SAFETY: there is room for the row and what may be added to it.
    let packed_len = unsafe { deflate::pack(plain, len, packed) };
    let mut sum = CRC_START;
    let mut i = 0;
    while i < 4 {
        sum = crc(sum, (IDAT >> (24 - 8 * i)) as u8);
        i += 1;
    }
    let mut i = 0;
    while i < packed_len {
        // SAFETY: as above.
        sum = crc(sum, unsafe { *packed.add(i) });
        i += 1;
    }
    // SAFETY: this row is this thread's own.
    unsafe { *row = Row { at: 0, len: packed_len as u32, crc: !sum, sums, state: READY } };
}

/// How different two colours are.
fn distance(a: u32, b: u32) -> u32 {
    let part = |shift: u32| (a >> shift & 255).abs_diff(b >> shift & 255);
    part(16) + part(8) + part(0)
}

/// Writes the parts of a file that are not rows, after all rows have been packed. `put` writes
/// one byte. Returns how long the file is.
pub fn finish(scratch: &mut Scratch, width: i32, height: i32, put: impl FnMut(usize, u8)) -> usize {
    let mut out = Parts { at: 0, sum: 0, put };
    let mut i = 0;
    while i < 8 {
        out.byte(SIGNATURE[i]);
        i += 1;
    }
    out.start(13, IHDR);
    out.number(width as u32);
    out.number(height as u32);
    out.byte(8);
    out.byte(COLOUR as u8);
    out.byte(0);
    out.byte(0);
    out.byte(0);
    out.end();

    out.start(4 * height as u32, ROWS);
    let mut at = first_row(height);
    let (mut a, mut b) = (1u64, 0u64);
    let len = width as u64 * 3 + 1;
    let mut y = 0;
    while y < height as usize {
        let row = &mut scratch.rows[y % SIDE];
        row.at = at as u32;
        out.number(at as u32);
        at += row.len as usize + AROUND;
        b = (b + len * a + row.sums[1] as u64) % ADLER;
        a = (a + row.sums[0] as u64) % ADLER;
        y += 1;
    }
    out.end();
    out.start(2, IDAT);
    out.byte(0x78);
    out.byte(1);
    out.end();

    // The rows go here. After them come an empty last block and the sum of everything.
    out.at = at;
    out.start(9, IDAT);
    out.byte(1);
    out.byte(0);
    out.byte(0);
    out.byte(255);
    out.byte(255);
    out.number((b << 16 | a) as u32);
    out.end();
    out.start(0, IEND);
    out.end();
    out.at
}

/// Writes parts of a file with their sums.
struct Parts<F: FnMut(usize, u8)> {
    at: usize,
    sum: u32,
    put: F,
}

impl<F: FnMut(usize, u8)> Parts<F> {
    fn byte(&mut self, byte: u8) {
        (self.put)(self.at, byte);
        self.sum = crc(self.sum, byte);
        self.at += 1;
    }

    fn number(&mut self, value: u32) {
        let mut i = 0;
        while i < 4 {
            self.byte((value >> (24 - 8 * i)) as u8);
            i += 1;
        }
    }

    fn start(&mut self, len: u32, name: u32) {
        self.number(len);
        self.sum = CRC_START;
        self.number(name);
    }

    fn end(&mut self) {
        self.number(!self.sum);
    }
}

/// Puts packed row `y` where it belongs in the file, as [`finish`] said. One thread for each
/// row. `put` writes one byte.
///
/// # Safety
/// All rows must have been packed, and nobody may change `scratch`.
pub unsafe fn place_row(
    scratch: *const Scratch,
    width: i32,
    y: usize,
    mut put: impl FnMut(usize, u8),
) {
    let y = y % SIDE;
    // SAFETY: the caller promises that nobody writes here now.
    let (packed, row) = unsafe {
        let packed = (&raw const (*scratch).packed).cast::<u8>().add(packed_at(width, y));
        (packed, (*scratch).rows[y])
    };
    let (at, len) = (row.at as usize, row.len as usize);
    let mut i = 0;
    while i < 4 {
        let shift = 24 - 8 * i;
        put(at + i, (row.len >> shift) as u8);
        put(at + 4 + i, (IDAT >> shift) as u8);
        put(at + HEAD + len + i, (row.crc >> shift) as u8);
        i += 1;
    }
    let mut i = 0;
    while i < len {
        // SAFETY: the row is this long.
        put(at + HEAD + i, unsafe { *packed.add(i) });
        i += 1;
    }
}

/// The packed bytes of one row in a file.
struct OneRow<'a> {
    bytes: &'a Bytes<'a>,
    at: usize,
    end: usize,
}

impl Source for OneRow<'_> {
    fn next(&mut self) -> u32 {
        if self.at >= self.end {
            return END;
        }
        self.at += 1;
        self.bytes.get(self.at - 1) as u32
    }
}

/// Unpacks row `y` of a file that chos wrote. One thread for each row. What is left to do
/// after that is [`add_above`].
///
/// # Safety
/// `pixels` must have room for the picture, and nobody else may use it or `scratch`.
pub unsafe fn unpack_row(
    scratch: *mut Scratch,
    bytes: &Bytes,
    pixels: *mut u32,
    size: [i32; 2],
    y: usize,
) {
    let [width, height] = size;
    let (len, y) = (width as usize * 3 + 1, y % SIDE);
    // SAFETY: this row is this thread's own.
    let (plain, state) = unsafe {
        let plain = (&raw mut (*scratch).plain).cast::<u8>().add(plain_at(width, y));
        (plain, &raw mut (*scratch).rows[y].state)
    };
    // SAFETY: as above, and there is room for the whole row.
    unsafe {
        *state = BAD;
        if !unpack_plain(bytes, plain, len, height, y) {
            return;
        }
    }
    // SAFETY: as above.
    let byte = |at: usize| unsafe { *plain.add(at) } as u32;
    let filter = byte(0);
    if filter != 1 && filter != 2 {
        return;
    }
    let (mut x, mut before) = (0, 0);
    while x < width as usize {
        let mut colour = byte(3 * x + 1) << 16 | byte(3 * x + 2) << 8 | byte(3 * x + 3);
        if filter == 1 {
            colour = add(colour, before);
            before = colour;
        }
        // SAFETY: this row of the picture is this thread's own as well.
        unsafe { *pixels.add(y * width as usize + x) = colour };
        x += 1;
    }
    // SAFETY: as above.
    unsafe { *state = if filter == 1 { READY } else { FROM_ABOVE } };
}

/// Returns false if the row is not exactly as chos writes it.
///
/// # Safety
/// `plain` must have room for `len` bytes.
unsafe fn unpack_plain(bytes: &Bytes, plain: *mut u8, len: usize, height: i32, y: usize) -> bool {
    let place = |y: usize| bytes.number(ROWS_AT + HEAD + 4 * y) as usize;
    let at = place(y);
    // The rows must follow each other, so that other programs see the same picture.
    if y == 0 && at != first_row(height) || at + AROUND > bytes.size {
        return false;
    }
    let packed = bytes.number(at) as usize;
    let next = at + packed + AROUND;
    let follows = y + 1 == height as usize || place(y + 1) == next;
    if packed > len + EXTRA || next > bytes.size || !follows {
        return false;
    }
    if bytes.number(at + 4) != IDAT || !is_sound(bytes, at, packed) {
        return false;
    }
    let mut source = OneRow { bytes, at: at + HEAD, end: at + HEAD + packed };
    // SAFETY: the caller promises that there is room.
    unsafe { deflate::unpack(&mut source, plain, len) }
}

/// Adds each part of two colours.
fn add(a: u32, b: u32) -> u32 {
    (a & 0xff_00ff).wrapping_add(b & 0xff_00ff) & 0xff_00ff
        | (a & 0xff00).wrapping_add(b & 0xff00) & 0xff00
}

/// True if every row could be unpacked.
pub fn all_ready(scratch: &Scratch, height: i32) -> bool {
    let mut y = 0;
    while y < height as usize {
        if scratch.rows[y % SIDE].state == BAD {
            return false;
        }
        y += 1;
    }
    true
}

/// Finishes the rows that only say how they are different from the one above. One thread for
/// each column.
///
/// # Safety
/// All rows must be ready, and nobody else may use this column.
pub unsafe fn add_above(scratch: *const Scratch, pixels: *mut u32, size: [i32; 2], x: usize) {
    let (mut y, mut above) = (0, 0);
    while y < size[1] as usize {
        // SAFETY: the place is inside the picture, and nobody writes to the rows now.
        unsafe {
            let pixel = pixels.add(y * size[0] as usize + x);
            if (*scratch).rows[y % SIDE].state == FROM_ABOVE {
                *pixel = add(*pixel, above);
            }
            above = *pixel;
        }
        y += 1;
    }
}
