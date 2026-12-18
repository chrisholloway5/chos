//! Unpacks "deflate" data, which is what ZIP and gzip files hold (RFC 1951).
//!
//! It stops after every few hundred bytes, so that it can never hold up the GPU. Give it
//! input with [`Inflater::feed`], call [`Inflater::step`], and take what came out with
//! [`Inflater::out`] before the next step. Any input at all is safe: it can only end in
//! [`Progress::Broken`].

use crate::text::copy;

/// How far back a repeat can reach.
const WINDOW: usize = 32 * 1024;
/// How much input it holds.
pub const INPUT: usize = 512;
/// A step ends after this many bytes. The last repeat can go over it by 257.
const STEP: u32 = 256;
/// The letters and lengths, and the distances.
const SYMBOLS: usize = 288;
const DISTANCES: usize = 32;
/// Codes of up to this many bits are looked up in one go.
const QUICK: u32 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Progress {
    /// Take what came out, and call again.
    More = 0,
    /// It needs more input.
    Hungry,
    Done,
    /// This is not deflate data, or it is damaged or cut off.
    Broken,
}

// Where it has got to.
const HEADER: u32 = 0;
const STORED: u32 = 1;
const CODE_LENGTHS: u32 = 2;
const LENGTHS: u32 = 3;
const PACKED: u32 = 4;
const DONE: u32 = 5;
const BROKEN: u32 = 6;

/// One set of codes. Codes with the same number of bits follow each other.
#[repr(C)]
struct Codes<const N: usize> {
    /// How many codes there are of each length.
    count: [u16; 16],
    /// What they stand for, in the order of the codes.
    symbol: [u16; N],
    /// For the next bits: the length of the code there, and 16 times what it stands for.
    quick: [u16; 1 << QUICK],
}

#[repr(C)]
pub struct Inflater {
    phase: u32,
    last_block: u32,
    /// Bits that were taken from the input but not used yet, the lowest first.
    bits: u64,
    have: u32,
    input_at: u32,
    input_len: u32,
    /// 1 if no more input will come.
    ended: u32,
    pub(super) input: [u8; INPUT],

    /// What is left of a stored block.
    left: u32,
    // The list of code lengths at the start of a block.
    letters: u32,
    distances: u32,
    wanted: u32,
    got: u32,
    lengths: [u8; SYMBOLS + DISTANCES],
    letter_codes: Codes<SYMBOLS>,
    distance_codes: Codes<DISTANCES>,

    /// How many bytes came out so far, and how many of them were taken.
    made: u32,
    taken: u32,
    window: [u8; WINDOW],
}

/// The order in which the lengths of the codes for the lengths are written.
static ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

impl<const N: usize> Codes<N> {
    /// Works out the codes from their lengths. False if there are more than fit, or too few.
    fn build(&mut self, lengths: &[u8]) -> bool {
        self.count = [0; 16];
        let mut i = 0;
        while i < lengths.len() {
            self.count[lengths[i] as usize] += 1;
            i += 1;
        }
        let used = lengths.len() as u32 - self.count[0] as u32;
        self.count[0] = 0;
        let mut left = 1i32;
        let mut starts = [0u16; 16];
        // The first code of each length.
        let mut codes = [0u32; 16];
        let mut bits = 1;
        while bits < 16 {
            left = left * 2 - self.count[bits] as i32;
            if left < 0 {
                return false;
            }
            starts[bits] = starts[bits - 1] + self.count[bits - 1];
            codes[bits] = (codes[bits - 1] + self.count[bits - 1] as u32) * 2;
            bits += 1;
        }
        // Only a single code may leave room for others.
        if left > 0 && (used > 1 || used == 1 && self.count[1] != 1) {
            return false;
        }
        self.quick = [0; 1 << QUICK];
        let mut i = 0;
        while i < lengths.len() {
            let bits = lengths[i] as usize;
            if bits != 0 {
                self.symbol[starts[bits] as usize] = i as u16;
                starts[bits] += 1;
                if bits as u32 <= QUICK {
                    // The codes come with their highest bit first, unlike everything else.
                    let mut at = codes[bits].reverse_bits() >> (32 - bits);
                    while at < 1 << QUICK {
                        self.quick[at as usize] = (i as u16) << 4 | bits as u16;
                        at += 1 << bits;
                    }
                }
                codes[bits] += 1;
            }
            i += 1;
        }
        true
    }

    /// What the next bits stand for, and how many bits that took: 0 if nothing has that code.
    fn read(&self, bits: u64) -> (u32, u32) {
        let quick = self.quick[(bits & ((1 << QUICK) - 1)) as usize] as u32;
        if quick != 0 {
            return (quick >> 4, quick & 15);
        }
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        let mut length = 1;
        while length < 16 {
            code = code << 1 | (bits >> (length - 1)) as u32 & 1;
            let count = self.count[length as usize] as u32;
            if code < first + count {
                return (self.symbol[(index + code - first) as usize] as u32, length);
            }
            index += count;
            first = (first + count) << 1;
            length += 1;
        }
        (0, 0)
    }
}

impl Inflater {
    pub fn start(&mut self) {
        self.phase = HEADER;
        self.last_block = 0;
        self.bits = 0;
        self.have = 0;
        self.input_at = 0;
        self.input_len = 0;
        self.ended = 0;
        self.made = 0;
        self.taken = 0;
    }

    /// Takes up to [`INPUT`] bytes, after [`Progress::Hungry`]. Nothing means the end.
    pub fn feed(&mut self, bytes: &[u8]) {
        let count = copy(&mut self.input, bytes);
        self.filled(count);
    }

    /// The same, after the bytes were put into `input`.
    pub(super) fn filled(&mut self, count: usize) {
        self.input_at = 0;
        self.input_len = count as u32;
        self.ended = (count == 0) as u32;
    }

    /// How many bytes of the input were not needed.
    pub fn unused(&self) -> u32 {
        self.input_len - self.input_at + self.have / 8
    }

    /// A piece of what came out. There can be a second one after [`Inflater::take`].
    pub fn out(&self) -> &[u8] {
        let from = self.taken as usize % WINDOW;
        let count = (self.made - self.taken) as usize;
        let count = if from + count > WINDOW { WINDOW - from } else { count };
        &self.window[from..from + count]
    }

    pub fn take(&mut self, count: usize) {
        self.taken += count as u32;
    }

    fn put(&mut self, byte: u8) {
        self.window[self.made as usize % WINDOW] = byte;
        self.made += 1;
    }

    fn fill(&mut self) {
        while self.have <= 56 && self.input_at < self.input_len {
            self.bits |= (self.input[self.input_at as usize] as u64) << self.have;
            self.input_at += 1;
            self.have += 8;
        }
    }

    fn drop(&mut self, count: u32) {
        self.bits >>= count;
        self.have -= count;
    }

    /// The caller has checked that they are there.
    fn pull(&mut self, count: u32) -> u32 {
        let value = (self.bits & ((1 << count) - 1)) as u32;
        self.drop(count);
        value
    }

    fn broken(&mut self) -> Progress {
        self.phase = BROKEN;
        Progress::Broken
    }

    /// Does a little more. Everything that came out before must have been taken.
    pub fn step(&mut self) -> Progress {
        let from = self.made;
        // Each round uses some input or makes some output, so this ends.
        while self.made - from < STEP {
            self.fill();
            // Nothing needs more than 48 bits at once. Near the end there can be fewer.
            if self.have < 48 && self.ended == 0 && self.phase != DONE && self.phase != BROKEN {
                return Progress::Hungry;
            }
            let good = match self.phase {
                HEADER => self.read_header(),
                STORED => {
                    // After a whole number of bytes, so this is never short by a few bits.
                    if self.left == 0 {
                        self.end_block();
                        true
                    } else if self.have < 8 {
                        false
                    } else {
                        let byte = self.pull(8) as u8;
                        self.put(byte);
                        self.left -= 1;
                        true
                    }
                }
                CODE_LENGTHS => self.read_code_length(),
                LENGTHS => self.read_length(),
                PACKED => self.read_symbol(),
                DONE => return Progress::Done,
                _ => false,
            };
            if !good {
                return self.broken();
            }
        }
        Progress::More
    }

    fn end_block(&mut self) {
        self.phase = if self.last_block != 0 { DONE } else { HEADER };
    }

    fn read_header(&mut self) -> bool {
        if self.have < 3 {
            return false;
        }
        self.last_block = self.pull(1);
        match self.pull(2) {
            0 => {
                let odd = self.have % 8;
                self.drop(odd);
                if self.have < 32 {
                    return false;
                }
                self.left = self.pull(16);
                // Written twice, the second time with every bit the other way round.
                if self.pull(16) != self.left ^ 0xffff {
                    return false;
                }
                self.phase = STORED;
            }
            1 => {
                let mut i = 0;
                while i < SYMBOLS {
                    self.lengths[i] = fixed_length(i);
                    i += 1;
                }
                while i < SYMBOLS + DISTANCES {
                    self.lengths[i] = 5;
                    i += 1;
                }
                self.letters = SYMBOLS as u32;
                self.distances = DISTANCES as u32;
                return self.build();
            }
            2 => {
                if self.have < 14 {
                    return false;
                }
                self.letters = self.pull(5) + 257;
                self.distances = self.pull(5) + 1;
                self.wanted = self.pull(4) + 4;
                self.got = 0;
                if self.letters > 286 || self.distances > 30 {
                    return false;
                }
                let mut i = 0;
                while i < ORDER.len() {
                    self.lengths[i] = 0;
                    i += 1;
                }
                self.phase = CODE_LENGTHS;
            }
            _ => return false,
        }
        true
    }

    fn read_code_length(&mut self) -> bool {
        if self.have < 3 {
            return false;
        }
        self.lengths[ORDER[self.got as usize] as usize] = self.pull(3) as u8;
        self.got += 1;
        if self.got < self.wanted {
            return true;
        }
        self.got = 0;
        self.wanted = self.letters + self.distances;
        self.phase = LENGTHS;
        self.letter_codes.build(&self.lengths[..ORDER.len()])
    }

    /// Reads one length, or how often one is repeated.
    fn read_length(&mut self) -> bool {
        let (symbol, bits) = self.letter_codes.read(self.bits);
        let extra = match symbol {
            16 => 2,
            17 => 3,
            18 => 7,
            _ => 0,
        };
        if bits == 0 || bits + extra > self.have {
            return false;
        }
        self.drop(bits);
        let more = self.pull(extra);
        let (value, times) = match symbol {
            16 if self.got == 0 => return false,
            16 => (self.lengths[self.got as usize - 1], more + 3),
            17 => (0, more + 3),
            18 => (0, more + 11),
            _ => (symbol as u8, 1),
        };
        if self.got + times > self.wanted {
            return false;
        }
        let mut i = 0;
        while i < times {
            self.lengths[(self.got + i) as usize] = value;
            i += 1;
        }
        self.got += times;
        self.got < self.wanted || self.build()
    }

    fn build(&mut self) -> bool {
        self.phase = PACKED;
        let (letters, all) = (self.letters as usize, (self.letters + self.distances) as usize);
        // Without a code for the end, the block could never end.
        self.lengths[256] != 0
            && self.letter_codes.build(&self.lengths[..letters])
            && self.distance_codes.build(&self.lengths[letters..all])
    }

    /// Reads a letter, a repeat of something that came before, or the end of the block.
    fn read_symbol(&mut self) -> bool {
        let (symbol, bits) = self.letter_codes.read(self.bits);
        if bits == 0 || bits > self.have {
            return false;
        }
        self.drop(bits);
        if symbol < 256 {
            self.put(symbol as u8);
            return true;
        }
        if symbol == 256 {
            self.end_block();
            return true;
        }
        let code = symbol - 257;
        if code > 28 {
            return false;
        }
        let (extra, base) = if code < 8 {
            (0, 3 + code)
        } else if code == 28 {
            (0, 258)
        } else {
            let extra = code / 4 - 1;
            (extra, 3 + ((4 + code % 4) << extra))
        };
        if extra > self.have {
            return false;
        }
        let length = base + self.pull(extra);
        let (code, bits) = self.distance_codes.read(self.bits);
        if bits == 0 || bits > self.have || code > 29 {
            return false;
        }
        self.drop(bits);
        let (extra, base) = if code < 4 {
            (0, 1 + code)
        } else {
            let extra = code / 2 - 1;
            (extra, 1 + ((2 + code % 2) << extra))
        };
        if extra > self.have {
            return false;
        }
        let distance = base + self.pull(extra);
        if distance > self.made {
            return false; // From before the beginning.
        }
        let mut i = 0;
        while i < length {
            let byte = self.window[(self.made - distance) as usize % WINDOW];
            self.put(byte);
            i += 1;
        }
        true
    }
}

/// The codes of a block that does not bring its own.
pub(super) fn fixed_length(symbol: usize) -> u8 {
    if symbol < 144 {
        8
    } else if symbol < 256 {
        9
    } else if symbol < 280 {
        7
    } else {
        8
    }
}
