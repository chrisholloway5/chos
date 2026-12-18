//! Packs one row of a picture as "deflate" data (RFC 1951). Files of any kind are packed by
//! `chos_shell::pack::deflate`, which packs better but is for one thread.
//!
//! Each row is packed on its own, by a thread of its own, so that a large picture takes no
//! longer than a small one. It ends on a whole byte, so the packed rows can follow each other
//! in a file, and every program can read them.

use chos_shell::pack::inflate::{Bits, Source};

/// More than a packed row can be longer than a plain one.
pub const EXTRA: usize = 16;
/// The shortest piece that is worth repeating, and the longest that can be.
const SHORT: usize = 3;
const LONG: usize = 258;

/// Writes single bits to bytes.
struct Writer {
    to: *mut u8,
    len: usize,
    room: usize,
    bits: u64,
    count: u32,
}

impl Writer {
    fn put(&mut self, value: u32, count: u32) {
        self.bits |= (value as u64) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.byte(self.bits as u8);
            self.bits >>= 8;
            self.count -= 8;
        }
    }

    fn byte(&mut self, byte: u8) {
        if self.len < self.room {
            // SAFETY: whoever made this gave it that much room.
            unsafe { *self.to.add(self.len) = byte };
        }
        self.len += 1;
    }

    /// Codes are written from their highest bit on, unlike numbers.
    fn code(&mut self, code: u32, count: u32) {
        self.put(code.reverse_bits() >> (32 - count), count);
    }

    /// A symbol from the table that the format defines.
    fn symbol(&mut self, symbol: u32) {
        match symbol {
            0..144 => self.code(48 + symbol, 8),
            144..256 => self.code(400 + symbol - 144, 9),
            256..280 => self.code(symbol - 256, 7),
            _ => self.code(192 + symbol - 280, 8),
        }
    }

    fn repeat(&mut self, length: usize, distance: usize) {
        let l = length as u32 - 3;
        if length == LONG {
            self.symbol(285);
        } else if l < 8 {
            self.symbol(257 + l);
        } else {
            let more = l.ilog2() - 2;
            self.symbol(257 + 4 * more + (l >> more));
            self.put(l & ((1 << more) - 1), more);
        }
        let d = distance as u32 - 1;
        if d < 4 {
            self.code(d, 5);
        } else {
            let more = d.ilog2() - 1;
            self.code(2 * more + (d >> more), 5);
            self.put(d & ((1 << more) - 1), more);
        }
    }
}

/// Packs `len` bytes, at most 65,535, and returns how long they are now.
///
/// # Safety
/// `from` must have `len` bytes, and `to` room for [`EXTRA`] more than that. Nobody else may
/// write to either.
pub unsafe fn pack(from: *const u8, len: usize, to: *mut u8) -> usize {
    // SAFETY: the caller gives that many bytes.
    let from = unsafe { core::slice::from_raw_parts(from, len) };
    let mut out = Writer { to, len: 0, room: len + EXTRA, bits: 0, count: 0 };
    // Where a piece that starts in the same way was last seen, plus one.
    let mut seen = [0u16; 256];
    // Not the last block, and the codes are from the table.
    out.put(0b010, 3);
    let mut at = 0;
    while at < len && out.len <= len {
        let (mut best, mut far) = (0, 0);
        if at + SHORT <= len {
            let place = hash(from, at);
            let old = seen[place] as usize;
            seen[place] = at as u16 + 1;
            let mut try_at = |distance: usize| {
                let same = matching(from, at, distance);
                if same > best {
                    best = same;
                    far = distance;
                }
            };
            try_at(1);
            try_at(3);
            if old != 0 {
                try_at(at + 1 - old);
            }
        }
        if best >= SHORT {
            out.repeat(best, far);
            at += best;
        } else {
            out.symbol(from[at] as u32);
            at += 1;
        }
    }
    out.symbol(256);
    // An empty plain block ends on a whole byte.
    out.put(0, 3);
    if out.count > 0 {
        out.put(0, 8 - out.count);
    }
    out.put(0, 16);
    out.put(0xffff, 16);
    if out.len > len + 5 {
        // Packing does not help here.
        out.len = 0;
        out.put(0, 8);
        out.put(len as u32, 16);
        out.put(!(len as u32) & 0xffff, 16);
        let mut i = 0;
        while i < len {
            out.byte(from[i]);
            i += 1;
        }
    }
    out.len
}

fn hash(from: &[u8], at: usize) -> usize {
    let three = from[at] as u32 | (from[at + 1] as u32) << 8 | (from[at + 2] as u32) << 16;
    (three.wrapping_mul(0x9e37_79b1) >> 24) as usize
}

/// How many bytes from `at` on are the same as those `distance` before them.
fn matching(from: &[u8], at: usize, distance: usize) -> usize {
    if distance > at {
        return 0;
    }
    let mut same = 0;
    while same < LONG && at + same < from.len() && from[at + same] == from[at + same - distance] {
        same += 1;
    }
    same
}

/// Unpacks a row that [`pack`] made. Returns false if it is anything else.
///
/// # Safety
/// `to` must have room for `len` bytes, and nobody else may use them.
pub unsafe fn unpack<S: Source>(source: &mut S, to: *mut u8, len: usize) -> bool {
    let mut bits = Bits::NONE;
    let mut at = 0;
    // One block with the row and perhaps an empty one behind it.
    let mut block = 0;
    while block < 2 {
        let head = bits.take(source, 3);
        if head == 0 {
            bits.skip_to_byte();
            let count = bits.take(source, 16);
            if count ^ 0xffff != bits.take(source, 16) || count as usize > len - at {
                return false;
            }
            let mut i = 0;
            while i < count {
                // SAFETY: `at` is less than `len`.
                unsafe { *to.add(at) = bits.take(source, 8) as u8 };
                at += 1;
                i += 1;
            }
        } else if head == 0b010 && at == 0 {
            loop {
                let symbol = bits.fixed(source);
                if symbol == 256 {
                    break;
                }
                if at >= len || bits.ran_out() {
                    return false;
                }
                if symbol < 256 {
                    // SAFETY: as above.
                    unsafe { *to.add(at) = symbol as u8 };
                    at += 1;
                    continue;
                }
                let length = bits.length(source, symbol) as usize;
                let place = bits.take(source, 5).reverse_bits() >> 27;
                let far = bits.distance(source, place) as usize;
                if length == 0 || far == 0 || far > at || length > len - at {
                    return false;
                }
                let mut i = 0;
                while i < length {
                    // SAFETY: as above, and `far` is at most `at`.
                    unsafe { *to.add(at) = *to.add(at - far) };
                    at += 1;
                    i += 1;
                }
            }
        } else {
            return false;
        }
        block += if head == 0 { 2 } else { 1 };
    }
    at == len && !bits.ran_out()
}
