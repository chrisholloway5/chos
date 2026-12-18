//! Unpacks "deflate" data (RFC 1951), which is what is inside a PNG file.
//!
//! One thread does it in many small steps: [`Inflate::run`] stops after a while and goes on
//! next time. Damaged data can give wrong bytes or end early, but every loop here ends and
//! nothing is read or written outside its place.

/// Where the packed bytes come from.
pub trait Source {
    /// The next byte, or [`END`].
    fn next(&mut self) -> u32;
}

pub const END: u32 = u32::MAX;

/// Where the unpacked bytes go.
pub trait Sink {
    /// Returns false once it needs no more.
    fn put(&mut self, byte: u8) -> bool;
    /// The byte that was put there `distance` bytes ago, from 1 to [`WINDOW`].
    fn back(&mut self, distance: u32) -> u8;
}

/// How far back a copy can reach.
pub const WINDOW: usize = 32 * 1024;

/// What it is doing now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    /// The head of the next block comes.
    Head = 0,
    /// Plain bytes.
    Plain = 1,
    Codes = 2,
    Done = 3,
    Broken = 4,
}

/// The bits that were read but not used yet.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Bits {
    bits: u64,
    count: u32,
    /// How many of them are made up, because the data ended.
    missing: u32,
}

impl Bits {
    pub const NONE: Bits = Bits { bits: 0, count: 0, missing: 0 };

    /// Makes sure that there are at least 32.
    #[inline(always)]
    fn fill<S: Source>(&mut self, source: &mut S) {
        while self.count <= 32 {
            let byte = if self.missing > 0 { END } else { source.next() };
            if byte == END {
                self.missing += 8;
            } else {
                self.bits |= (byte as u64) << self.count;
            }
            self.count += 8;
        }
    }

    #[inline(always)]
    fn drop(&mut self, count: u32) {
        self.bits >>= count;
        self.count -= count;
    }

    /// True if more was used than there was.
    #[inline(always)]
    pub const fn ran_out(&self) -> bool {
        self.count < self.missing
    }

    /// The next `count` bits, at most 16.
    #[inline(always)]
    pub fn take<S: Source>(&mut self, source: &mut S, count: u32) -> u32 {
        if self.count < count {
            self.fill(source);
        }
        let value = self.bits as u32 & ((1 << count) - 1);
        self.drop(count);
        value
    }

    /// Goes on at the start of the next whole byte.
    pub fn skip_to_byte(&mut self) {
        self.drop(self.count % 8);
    }

    /// The next code of the fixed table that the format defines.
    pub fn fixed<S: Source>(&mut self, source: &mut S) -> u32 {
        // Codes are written from their highest bit on, unlike numbers.
        let first = self.take(source, 7).reverse_bits() >> 25;
        if first < 24 {
            return 256 + first;
        }
        let code = first << 1 | self.take(source, 1);
        if code < 192 {
            return code - 48;
        }
        if code < 200 {
            return code - 192 + 280;
        }
        (code << 1 | self.take(source, 1)) - 400 + 144
    }

    /// How long a copy is. `symbol` is from 257 on. Zero if it means nothing.
    #[inline(always)]
    pub fn length<S: Source>(&mut self, source: &mut S, symbol: u32) -> u32 {
        let symbol = symbol - 257;
        match symbol {
            0..8 => symbol + 3,
            28 => 258,
            8..28 => {
                let more = symbol / 4 - 1;
                ((4 + symbol % 4) << more) + 3 + self.take(source, more)
            }
            _ => 0,
        }
    }

    /// How far back it starts. Zero if the symbol means nothing.
    #[inline(always)]
    pub fn distance<S: Source>(&mut self, source: &mut S, symbol: u32) -> u32 {
        match symbol {
            0..4 => symbol + 1,
            4..30 => {
                let more = symbol / 2 - 1;
                ((2 + symbol % 2) << more) + 1 + self.take(source, more)
            }
            _ => 0,
        }
    }
}

/// Codes of at most this many bits are looked up at once.
const QUICK: u32 = 9;
const SYMBOLS: usize = 288;

/// One set of codes.
#[repr(C)]
struct Codes {
    /// For the next bits: the symbol times 16, plus how many bits it takes. Zero if the code
    /// is longer.
    quick: [u16; 1 << QUICK],
    /// How many codes there are of each length.
    count: [u16; 16],
    /// The symbols, sorted by code.
    symbols: [u16; SYMBOLS],
}

/// What [`Codes::build`] found.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Fit {
    /// Every code means something.
    Full = 0,
    /// Some codes mean nothing.
    Loose = 1,
    /// Some codes mean two things.
    Over = 2,
}

impl Codes {
    /// Makes the codes from the length of each. Zero means that the symbol has none.
    fn build(&mut self, lengths: &[u8; LENGTHS], from: usize, len: usize) -> Fit {
        let mut i = 0;
        while i < 16 {
            self.count[i] = 0;
            i += 1;
        }
        let mut i = 0;
        while i < len {
            self.count[lengths[from + i] as usize & 15] += 1;
            i += 1;
        }
        self.count[0] = 0;
        let (mut left, mut size) = (1i32, 1);
        let mut start = [0u16; 16];
        let mut code = [0u32; 16];
        while size < 16 {
            left = left * 2 - self.count[size] as i32;
            if left < 0 {
                return Fit::Over;
            }
            if size < 15 {
                start[size + 1] = start[size] + self.count[size];
                code[size + 1] = (code[size] + self.count[size] as u32) << 1;
            }
            size += 1;
        }
        let mut i = 0;
        while i < 1 << QUICK {
            self.quick[i] = 0;
            i += 1;
        }
        let mut symbol = 0;
        while symbol < len {
            let size = lengths[from + symbol] as usize & 15;
            if size != 0 {
                self.symbols[start[size] as usize] = symbol as u16;
                start[size] += 1;
                let bits = code[size].reverse_bits() >> (32 - size);
                code[size] += 1;
                if size as u32 <= QUICK {
                    let mut at = bits as usize;
                    while at < 1 << QUICK {
                        self.quick[at] = (symbol << 4 | size) as u16;
                        at += 1 << size;
                    }
                }
            }
            symbol += 1;
        }
        if left == 0 { Fit::Full } else { Fit::Loose }
    }

    /// How many symbols have a code of one bit. If that is all there is, the set may be loose.
    fn is_single(&self) -> bool {
        let (mut more, mut i) = (0, 2);
        while i < 16 {
            more += self.count[i];
            i += 1;
        }
        more == 0
    }

    /// The next symbol, or [`END`] if the bits mean nothing.
    #[inline(always)]
    fn next<S: Source>(&self, bits: &mut Bits, source: &mut S) -> u32 {
        if bits.count < 16 {
            bits.fill(source);
        }
        let quick = self.quick[bits.bits as usize & ((1 << QUICK) - 1)] as u32;
        if quick != 0 {
            bits.drop(quick & 15);
            return quick >> 4;
        }
        // A long one, bit by bit.
        let (mut code, mut first, mut index) = (0, 0, 0);
        let mut size = 1;
        while size < 16 {
            code |= (bits.bits >> (size - 1)) as u32 & 1;
            let count = self.count[size] as u32;
            if code < first + count {
                bits.drop(size as u32);
                return self.symbols[(index + code - first) as usize % SYMBOLS] as u32;
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
            size += 1;
        }
        END
    }
}

/// Room for the lengths of both sets of codes.
const LENGTHS: usize = 288 + 32;

/// What changes with every byte. One thread of the GPU waits long for its memory, so this is
/// copied out of it while the bytes come, and everything here is small enough to stay in
/// registers.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Now {
    mode: Mode,
    /// 1 if this is the last block.
    last: u32,
    bits: Bits,
    /// How many plain bytes, or bytes of a copy, are still to come.
    left: u32,
    /// How far back the copy starts.
    far: u32,
    /// How many bytes have come out, up to [`WINDOW`].
    out: u32,
    _pad: u32,
}

#[repr(C)]
pub struct Inflate {
    now: Now,
    letters: Codes,
    places: Codes,
    lengths: [u8; LENGTHS],
}

impl Inflate {
    pub fn start(&mut self) {
        self.now =
            Now { mode: Mode::Head, last: 0, bits: Bits::NONE, left: 0, far: 0, out: 0, _pad: 0 };
    }

    pub fn mode(&self) -> Mode {
        self.now.mode
    }

    /// Goes on for about `budget` bytes. Stops early when it is done or the data is broken.
    #[inline(always)]
    pub fn run<S: Source + Copy, T: Sink>(&mut self, source: &mut S, sink: &mut T, budget: u32) {
        let mut now = self.now;
        let mut spent = 0;
        while spent < budget {
            spent += 1;
            match now.mode {
                Mode::Head => {
                    // Copies, because what another function can change has to be in memory.
                    let (mut its_now, mut its_source) = (now, *source);
                    self.head(&mut its_now, &mut its_source);
                    now = its_now;
                    *source = its_source;
                    // Making the tables takes as long as many bytes do.
                    spent += 1000;
                }
                Mode::Plain | Mode::Codes if now.left > 0 => {
                    let byte = if matches!(now.mode, Mode::Plain) {
                        now.bits.take(source, 8) as u8
                    } else {
                        sink.back(now.far)
                    };
                    now.left -= 1;
                    now.put(sink, byte);
                }
                Mode::Plain => now.end_block(),
                Mode::Codes => {
                    let symbol = self.letters.next(&mut now.bits, source);
                    if symbol < 256 {
                        now.put(sink, symbol as u8);
                    } else if symbol == 256 {
                        now.end_block();
                    } else if symbol == END {
                        now.mode = Mode::Broken;
                    } else {
                        now.left = now.bits.length(source, symbol);
                        let place = self.places.next(&mut now.bits, source);
                        now.far = now.bits.distance(source, place);
                        if now.left == 0 || now.far == 0 || now.far > now.out {
                            now.mode = Mode::Broken;
                        }
                    }
                }
                Mode::Done | Mode::Broken => break,
            }
            if now.bits.ran_out() {
                now.mode = Mode::Broken;
            }
        }
        self.now = now;
    }

    /// The number after the packed data, with its highest byte first.
    pub fn last_number<S: Source>(&mut self, source: &mut S) -> u32 {
        let bits = &mut self.now.bits;
        bits.skip_to_byte();
        let high = bits.take(source, 16).swap_bytes() >> 16;
        high << 16 | bits.take(source, 16).swap_bytes() >> 16
    }

    #[inline(never)]
    fn head<S: Source>(&mut self, now: &mut Now, source: &mut S) {
        now.last = now.bits.take(source, 1);
        let good = match now.bits.take(source, 2) {
            0 => {
                now.bits.skip_to_byte();
                now.left = now.bits.take(source, 16);
                now.mode = Mode::Plain;
                now.left ^ 0xffff == now.bits.take(source, 16)
            }
            kind => {
                now.mode = Mode::Codes;
                kind == 1 && self.fixed_codes() || kind == 2 && self.read_codes(now, source)
            }
        };
        if !good {
            now.mode = Mode::Broken;
        }
    }

    fn fixed_codes(&mut self) -> bool {
        let mut i = 0;
        while i < LENGTHS {
            self.lengths[i] = match i {
                0..144 => 8,
                144..256 => 9,
                256..280 => 7,
                280..288 => 8,
                _ => 5,
            };
            i += 1;
        }
        self.letters.build(&self.lengths, 0, 288);
        self.places.build(&self.lengths, 288, 30);
        true
    }

    /// The lengths of the codes are packed as well, with codes that come first.
    fn read_codes<S: Source>(&mut self, now: &mut Now, source: &mut S) -> bool {
        const ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
        let letters = now.bits.take(source, 5) as usize + 257;
        let places = now.bits.take(source, 5) as usize + 1;
        let count = now.bits.take(source, 4) as usize + 4;
        if letters > 286 || places > 30 {
            return false;
        }
        let mut i = 0;
        while i < 19 {
            self.lengths[ORDER[i] as usize] =
                if i < count { now.bits.take(source, 3) as u8 } else { 0 };
            i += 1;
        }
        if self.letters.build(&self.lengths, 0, 19) as u32 != Fit::Full as u32 {
            return false;
        }
        let mut at = 0;
        while at < letters + places {
            let symbol = self.letters.next(&mut now.bits, source);
            if symbol < 16 {
                self.lengths[at] = symbol as u8;
                at += 1;
                continue;
            }
            let (length, times) = match symbol {
                16 if at > 0 => (self.lengths[at - 1], 3 + now.bits.take(source, 2)),
                17 => (0, 3 + now.bits.take(source, 3)),
                18 => (0, 11 + now.bits.take(source, 7)),
                _ => return false,
            };
            let end = at + times as usize;
            if end > letters + places {
                return false;
            }
            while at < end {
                self.lengths[at] = length;
                at += 1;
            }
        }
        // A block that cannot end is wrong.
        if self.lengths[256] == 0 {
            return false;
        }
        let fit = self.letters.build(&self.lengths, 0, letters);
        if fit as u32 == Fit::Over as u32
            || fit as u32 == Fit::Loose as u32 && !self.letters.is_single()
        {
            return false;
        }
        let fit = self.places.build(&self.lengths, letters, places);
        fit as u32 == Fit::Full as u32 || fit as u32 == Fit::Loose as u32 && self.places.is_single()
    }
}

impl Now {
    #[inline(always)]
    fn put<T: Sink>(&mut self, sink: &mut T, byte: u8) {
        self.out += (self.out < WINDOW as u32) as u32;
        if !sink.put(byte) {
            self.mode = Mode::Done;
        }
    }

    fn end_block(&mut self) {
        self.mode = if self.last != 0 { Mode::Done } else { Mode::Head };
    }
}
