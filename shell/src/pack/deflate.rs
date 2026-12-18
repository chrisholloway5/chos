//! Packs data as "deflate", which is what ZIP and gzip files hold (RFC 1951).
//!
//! It looks for things that came before, and then gives short codes to what comes up often.
//! Like [`super::inflate`] it works in small steps: give it input with [`Deflater::feed`],
//! call [`Deflater::step`], and take [`Deflater::out`] before the next step.

use super::inflate::{Progress, fixed_length};
use crate::text::copy;

/// Input is kept in a ring, so that repeats and the current block can still be reached.
const RING: usize = 64 * 1024;
/// How far back a repeat can reach.
const REACH: u32 = 32 * 1024;
const HEADS: usize = 8 * 1024;
const LONGEST: u32 = 258;
/// How many earlier places with the same three bytes are tried, and when one is good enough.
const TRIES: u32 = 12;
const GOOD: u32 = 64;
/// How much may wait to be packed.
const AHEAD: u32 = 2048;
/// How many letters and repeats make a block. Each block has its own codes.
const BLOCK: usize = 8 * 1024;
/// The last two are never used, but they do have a place among the fixed codes.
const LETTERS: usize = 288;
const DISTANCES: usize = 30;
const END: usize = 256;
/// How much comes out in one step at most.
const OUT: usize = 1024;
/// Letters and repeats in one step. Each repeat can be 48 bits.
const STEP: u32 = 128;

// Where it has got to.
const LOOKING: u32 = 0;
const COUNTING: u32 = 1;
const HEADING: u32 = 2;
const WRITING: u32 = 3;
const STORING: u32 = 4;
const DONE: u32 = 5;

/// Codes for some symbols, made from how often each is used.
#[repr(C)]
struct Codes<const N: usize> {
    times: [u32; N],
    bits: [u8; N],
    /// With the first bit lowest, ready to be written.
    code: [u16; N],
}

/// Room for working out codes.
#[repr(C)]
struct Scratch {
    order: [[u16; LETTERS]; 2],
    /// The symbols in order, and then the groups they are put into.
    weight: [u32; 2 * LETTERS],
    parent: [u16; 2 * LETTERS],
    depth: [u8; 2 * LETTERS],
}

#[repr(C)]
pub struct Deflater {
    phase: u32,
    ended: u32,
    /// 1 if this block is the last one.
    last: u32,
    /// Positions count on from one use to the next, so `heads` never has to be wiped.
    filled: u32,
    at: u32,
    /// Where this input started. Nothing before it counts.
    floor: u32,
    /// Where the block started.
    block: u32,
    ring: [u8; RING],
    /// The last place with some three bytes, and for each place the one before it.
    heads: [u32; HEADS],
    chain: [u32; REACH as usize],

    count: u32,
    /// A letter, or the length of a repeat and 65,536 times its distance.
    tokens: [u32; BLOCK],
    letters: Codes<LETTERS>,
    distances: Codes<DISTANCES>,
    scratch: Scratch,
    // The list of code lengths, with repeats in it shortened.
    list: [u16; LETTERS + DISTANCES],
    list_len: u32,
    list_codes: Codes<19>,
    letter_count: u32,
    distance_count: u32,
    /// 1 if the block has codes of its own.
    own: u32,
    written: u32,

    bits: u64,
    have: u32,
    out_len: u32,
    out: [u8; OUT],
}

static ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

impl Scratch {
    /// Sorts the symbols that are used by how often, and returns how many there are.
    fn sort(&mut self, times: &[u32]) -> usize {
        let mut count = 0;
        let mut i = 0;
        while i < times.len() {
            if times[i] != 0 {
                self.order[0][count] = i as u16;
                count += 1;
            }
            i += 1;
        }
        // Merge sorted runs into longer ones.
        let (mut side, mut width) = (0, 1);
        while width < count {
            let mut low = 0;
            while low < count {
                let middle = (low + width).min(count);
                let high = (middle + width).min(count);
                let (mut left, mut right, mut out) = (low, middle, low);
                while out < high {
                    let from = &self.order[side];
                    let first = left < middle
                        && (right >= high
                            || times[from[left] as usize] <= times[from[right] as usize]);
                    let symbol = if first { from[left] } else { from[right] };
                    if first {
                        left += 1;
                    } else {
                        right += 1;
                    }
                    self.order[1 - side][out] = symbol;
                    out += 1;
                }
                low = high;
            }
            side = 1 - side;
            width *= 2;
        }
        if side == 1 {
            let mut i = 0;
            while i < count {
                self.order[0][i] = self.order[1][i];
                i += 1;
            }
        }
        count
    }
}

impl<const N: usize> Codes<N> {
    fn clear(&mut self) {
        self.times = [0; N];
    }

    /// Works out codes of at most `longest` bits ("Huffman"). Always makes two or more,
    /// because some programs cannot read fewer.
    fn build(&mut self, scratch: &mut Scratch, longest: u32) {
        let mut used = 0;
        let mut i = 0;
        while i < N {
            used += (self.times[i] != 0) as u32;
            i += 1;
        }
        i = 0;
        while used < 2 {
            if self.times[i] == 0 {
                self.times[i] = 1;
                used += 1;
            }
            i += 1;
        }
        let count = scratch.sort(&self.times);
        let mut i = 0;
        while i < count {
            scratch.weight[i] = self.times[scratch.order[0][i] as usize];
            i += 1;
        }
        while join(scratch, count) > longest {
            // Codes get shorter if the differences do. The order stays right.
            let mut i = 0;
            while i < count {
                scratch.weight[i] = scratch.weight[i] / 2 + 1;
                i += 1;
            }
        }
        self.bits = [0; N];
        let mut i = 0;
        while i < count {
            self.bits[scratch.order[0][i] as usize] = scratch.depth[i];
            i += 1;
        }
        self.number();
    }

    /// Gives out the codes, shortest first and then in the order of the symbols.
    fn number(&mut self) {
        let mut next = [0u32; 17];
        let mut i = 0;
        while i < N {
            if self.bits[i] != 0 {
                next[self.bits[i] as usize + 1] += 1;
            }
            i += 1;
        }
        let mut length = 1;
        while length < 17 {
            next[length] = (next[length] + next[length - 1]) * 2;
            length += 1;
        }
        let mut i = 0;
        while i < N {
            let bits = self.bits[i] as u32;
            if bits != 0 {
                // `next[n]` was made from the codes shorter than n, times two.
                let code = next[bits as usize];
                next[bits as usize] += 1;
                self.code[i] = (code.reverse_bits() >> (32 - bits)) as u16;
            }
            i += 1;
        }
    }

    fn cost(&self) -> u32 {
        let mut all = 0;
        let mut i = 0;
        while i < N {
            all += self.times[i] * self.bits[i] as u32;
            i += 1;
        }
        all
    }
}

/// Joins the two rarest again and again, which gives each symbol a depth. Returns the largest.
fn join(scratch: &mut Scratch, count: usize) -> u32 {
    let (mut symbol, mut group, mut made) = (0, count, count);
    while made < 2 * count - 1 {
        let mut sum = 0;
        let mut pair = 0;
        while pair < 2 {
            let take_symbol = symbol < count
                && (group >= made || scratch.weight[symbol] <= scratch.weight[group]);
            let from = if take_symbol { symbol } else { group };
            if take_symbol {
                symbol += 1;
            } else {
                group += 1;
            }
            sum += scratch.weight[from];
            scratch.parent[from] = made as u16;
            pair += 1;
        }
        scratch.weight[made] = sum;
        made += 1;
    }
    scratch.depth[made - 1] = 0;
    let mut deepest = 0;
    let mut i = made - 1;
    while i > 0 {
        i -= 1;
        let depth = scratch.depth[scratch.parent[i] as usize] + 1;
        scratch.depth[i] = depth;
        if depth as u32 > deepest {
            deepest = depth as u32;
        }
    }
    deepest
}

/// The symbol for the length of a repeat, how many bits follow it and what they are.
fn length_code(length: u32) -> (usize, u32, u32) {
    let value = length - 3;
    if length == LONGEST {
        (285, 0, 0)
    } else if value < 8 {
        (257 + value as usize, 0, 0)
    } else {
        let extra = 29 - value.leading_zeros();
        let code = 4 * extra + 4 + (value >> extra & 3);
        (257 + code as usize, extra, value & ((1 << extra) - 1))
    }
}

/// The same for a distance.
fn distance_code(distance: u32) -> (usize, u32, u32) {
    let value = distance - 1;
    if value < 4 {
        return (value as usize, 0, 0);
    }
    let extra = 30 - value.leading_zeros();
    let code = 2 * extra + 2 + (value >> extra & 1);
    (code as usize, extra, value & ((1 << extra) - 1))
}

impl Deflater {
    pub fn start(&mut self) {
        // Zero in `heads` means nothing, so nothing starts there.
        if self.filled == 0 || self.filled > 1 << 31 {
            self.filled = 1;
            self.heads = [0; HEADS];
        }
        self.floor = self.filled;
        self.at = self.filled;
        self.ended = 0;
        self.bits = 0;
        self.have = 0;
        self.out_len = 0;
        self.start_block();
    }

    fn start_block(&mut self) {
        self.block = self.at;
        self.count = 0;
        self.letters.clear();
        self.distances.clear();
        self.phase = LOOKING;
    }

    /// How much [`Deflater::feed`] can take now. Always some after [`Progress::Hungry`].
    pub fn room(&self) -> usize {
        (AHEAD - (self.filled - self.at)) as usize
    }

    /// Takes more input, at most [`Deflater::room`]. Nothing means the end.
    pub fn feed(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            self.ended = 1;
        }
        let at = self.filled as usize % RING;
        let first = copy(&mut self.ring[at..], bytes);
        copy(&mut self.ring, &bytes[first..]);
        self.filled += bytes.len() as u32;
    }

    pub fn out(&self) -> &[u8] {
        &self.out[..self.out_len as usize]
    }

    pub fn take(&mut self) {
        self.out_len = 0;
    }

    fn byte(&self, at: u32) -> u8 {
        self.ring[at as usize % RING]
    }

    /// Adds bits to what comes out. There must be room.
    fn write(&mut self, value: u32, count: u32) {
        self.bits |= (value as u64) << self.have;
        self.have += count;
        while self.have >= 8 {
            self.out[self.out_len as usize] = self.bits as u8;
            self.out_len += 1;
            self.bits >>= 8;
            self.have -= 8;
        }
    }

    /// Does a little more. What came out before must have been taken.
    pub fn step(&mut self) -> Progress {
        match self.phase {
            LOOKING => return self.look(),
            COUNTING => self.count_up(),
            HEADING => self.write_heading(),
            WRITING => self.write_tokens(),
            STORING => self.store(),
            _ => return Progress::Done,
        }
        Progress::More
    }

    // ---- Finding repeats ----

    fn look(&mut self) -> Progress {
        let mut work = 0;
        while work < STEP {
            let waiting = self.filled - self.at;
            if self.count as usize == BLOCK || waiting == 0 && self.ended != 0 {
                self.phase = COUNTING;
                return Progress::More;
            }
            if waiting < LONGEST + 2 && self.ended == 0 {
                return Progress::Hungry;
            }
            let (length, distance, tries) = self.find_repeat(waiting);
            let token = if length >= 3 {
                let ((symbol, _, _), (far, _, _)) = (length_code(length), distance_code(distance));
                self.letters.times[symbol] += 1;
                self.distances.times[far] += 1;
                distance << 16 | length
            } else {
                let letter = self.byte(self.at) as u32;
                self.letters.times[letter as usize] += 1;
                letter
            };
            self.tokens[self.count as usize] = token;
            self.count += 1;
            let length = if length >= 3 { length } else { 1 };
            let mut i = 0;
            while i < length {
                self.remember(waiting - i);
                self.at += 1;
                i += 1;
            }
            work += 1 + tries + length / 8;
        }
        Progress::More
    }

    fn place(&self) -> usize {
        let three = (self.byte(self.at) as u32) << 16
            | (self.byte(self.at + 1) as u32) << 8
            | self.byte(self.at + 2) as u32;
        (three.wrapping_mul(0x9e37_79b1) >> 19) as usize
    }

    /// Puts the current place in the lists, if three bytes of it are there.
    fn remember(&mut self, waiting: u32) {
        if waiting >= 3 {
            let place = self.place();
            self.chain[(self.at % REACH) as usize] = self.heads[place];
            self.heads[place] = self.at;
        }
    }

    /// The length and distance of the longest repeat, and about how much work it was.
    fn find_repeat(&self, waiting: u32) -> (u32, u32, u32) {
        if waiting < 3 {
            return (0, 0, 0);
        }
        let most = if waiting < LONGEST { waiting } else { LONGEST };
        let (mut best, mut distance, mut work) = (2, 0, 0);
        let mut earlier = self.heads[self.place()];
        let mut tries = 0;
        while tries < TRIES && earlier >= self.floor && self.at - earlier <= REACH {
            // Only worth it if it can be longer than the best so far.
            if self.byte(earlier + best) == self.byte(self.at + best) {
                let mut length = 0;
                while length < most && self.byte(earlier + length) == self.byte(self.at + length) {
                    length += 1;
                }
                work += length / 8;
                if length > best {
                    best = length;
                    distance = self.at - earlier;
                    if best >= GOOD || best == most {
                        break;
                    }
                }
            }
            let next = self.chain[(earlier % REACH) as usize];
            if next >= earlier {
                break; // This place has been used again since.
            }
            earlier = next;
            tries += 1;
        }
        if distance == 0 { (0, 0, tries) } else { (best, distance, work + tries) }
    }

    // ---- Writing a block ----

    /// Works out the codes, and whether they are worth it.
    fn count_up(&mut self) {
        self.letters.times[END] = 1;
        self.letters.build(&mut self.scratch, 15);
        self.distances.build(&mut self.scratch, 15);
        self.shorten_list();
        self.list_codes.build(&mut self.scratch, 7);

        // What goes between the codes takes the same space either way.
        let mut fixed = 0;
        let mut i = 0;
        while i < LETTERS {
            fixed += self.letters.times[i] * fixed_length(i) as u32;
            i += 1;
        }
        i = 0;
        while i < DISTANCES {
            fixed += self.distances.times[i] * 5;
            i += 1;
        }
        let mut heading = 14 + 19 * 3 + self.list_codes.cost();
        i = 0;
        while i < self.list_len as usize {
            heading += match self.list[i] & 31 {
                16 => 2,
                17 => 3,
                18 => 7,
                _ => 0,
            };
            i += 1;
        }
        let own = heading + self.letters.cost() + self.distances.cost();
        let best = if own < fixed { own } else { fixed };
        let raw = self.at - self.block;
        let last = (self.ended != 0 && self.at == self.filled) as u32;
        self.last = last;
        // A block of more than this is not in the ring any more, and is never worth storing.
        if raw < REACH && raw * 8 + 40 < best {
            self.write(last, 3);
            let odd = self.have % 8;
            if odd != 0 {
                self.write(0, 8 - odd);
            }
            self.write(raw, 16);
            self.write(raw ^ 0xffff, 16);
            self.written = self.block;
            self.phase = STORING;
            return;
        }
        self.own = (own < fixed) as u32;
        self.write(last | if self.own != 0 { 4 } else { 2 }, 3);
        self.written = 0;
        if self.own != 0 {
            self.phase = HEADING;
            return;
        }
        let mut i = 0;
        while i < LETTERS {
            self.letters.bits[i] = fixed_length(i);
            i += 1;
        }
        self.letters.number();
        i = 0;
        while i < DISTANCES {
            self.distances.bits[i] = 5;
            i += 1;
        }
        self.distances.number();
        self.phase = WRITING;
    }

    fn listed(&self, at: usize) -> u8 {
        let letters = self.letter_count as usize;
        if at < letters { self.letters.bits[at] } else { self.distances.bits[at - letters] }
    }

    /// Writes the lengths of all codes as a list, in which repeats are shortened.
    fn shorten_list(&mut self) {
        let mut letters = LETTERS;
        while self.letters.bits[letters - 1] == 0 {
            letters -= 1; // The end of the block is always there, so this stops.
        }
        let mut distances = DISTANCES;
        while distances > 1 && self.distances.bits[distances - 1] == 0 {
            distances -= 1;
        }
        self.letter_count = letters as u32;
        self.distance_count = distances as u32;
        self.list_codes.clear();
        self.list_len = 0;
        let all = letters + distances;
        let mut at = 0;
        while at < all {
            let bits = self.listed(at);
            let mut same = 1;
            let most = if bits == 0 { 138 } else { 7 };
            while at + same < all && same < most && self.listed(at + same) == bits {
                same += 1;
            }
            if bits == 0 && same >= 3 {
                let (symbol, extra) = if same < 11 { (17, same - 3) } else { (18, same - 11) };
                self.add_to_list(symbol, extra);
            } else {
                self.add_to_list(bits as usize, 0);
                if bits != 0 && same >= 4 {
                    self.add_to_list(16, same - 4);
                } else {
                    same = 1;
                }
            }
            at += same;
        }
    }

    fn add_to_list(&mut self, symbol: usize, extra: usize) {
        self.list[self.list_len as usize] = (symbol | extra << 5) as u16;
        self.list_len += 1;
        self.list_codes.times[symbol] += 1;
    }

    /// Writes the codes of the block. That is less than 600 bytes.
    fn write_heading(&mut self) {
        self.write(self.letter_count - 257, 5);
        self.write(self.distance_count - 1, 5);
        self.write(ORDER.len() as u32 - 4, 4);
        let mut i = 0;
        while i < ORDER.len() {
            self.write(self.list_codes.bits[ORDER[i] as usize] as u32, 3);
            i += 1;
        }
        i = 0;
        while i < self.list_len as usize {
            let (symbol, extra) = (self.list[i] as usize & 31, self.list[i] as u32 >> 5);
            self.write(self.list_codes.code[symbol] as u32, self.list_codes.bits[symbol] as u32);
            match symbol {
                16 => self.write(extra, 2),
                17 => self.write(extra, 3),
                18 => self.write(extra, 7),
                _ => {}
            }
            i += 1;
        }
        self.phase = WRITING;
    }

    fn write_letter(&mut self, symbol: usize) {
        self.write(self.letters.code[symbol] as u32, self.letters.bits[symbol] as u32);
    }

    fn write_tokens(&mut self) {
        let mut done = 0;
        while done < STEP {
            if self.written == self.count {
                self.write_letter(END);
                return self.end_block();
            }
            let token = self.tokens[self.written as usize];
            let (length, distance) = (token & 0xffff, token >> 16);
            if distance == 0 {
                self.write_letter(length as usize);
            } else {
                let (symbol, extra, value) = length_code(length);
                self.write_letter(symbol);
                self.write(value, extra);
                let (symbol, extra, value) = distance_code(distance);
                self.write(self.distances.code[symbol] as u32, self.distances.bits[symbol] as u32);
                self.write(value, extra);
            }
            self.written += 1;
            done += 1;
        }
    }

    /// Puts the block in as it is.
    fn store(&mut self) {
        let mut done = 0;
        while done < STEP * 4 {
            if self.written == self.at {
                return self.end_block();
            }
            let byte = self.byte(self.written);
            self.write(byte as u32, 8);
            self.written += 1;
            done += 1;
        }
    }

    fn end_block(&mut self) {
        if self.last == 0 {
            return self.start_block();
        }
        if self.have > 0 {
            self.write(0, 8 - self.have);
        }
        self.phase = DONE;
    }
}
