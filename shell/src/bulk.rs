//! Copying, counting and searching long stretches of text, eight bytes at a time.
//!
//! One thread of the GPU takes as long for a byte as for eight of them. Only the first and
//! last few bytes go one by one, because eight can only be read at once from an address
//! that is a multiple of eight.

const LOW: u64 = 0x0101_0101_0101_0101;
/// The top bit of each byte. The functions that judge eight bytes answer with these bits.
pub const ALL: u64 = 0x80 * LOW;

/// Whether eight bytes can be read at once `i` bytes after `start`.
#[inline(always)]
fn even(start: *const u8, i: usize) -> bool {
    (start as usize + i) & 7 == 0
}

/// Reads eight bytes.
///
/// # Safety
/// They must be readable, and `from` a multiple of eight.
#[inline(always)]
unsafe fn eight(from: *const u8) -> u64 {
    // SAFETY: as promised by the caller.
    unsafe { from.cast::<u64>().read() }
}

/// Copies from the first byte to the last.
///
/// # Safety
/// Both places must be valid for `count` bytes. They may overlap if `to` is the lower one.
unsafe fn up(to: *mut u8, from: *const u8, count: usize) {
    let mut i = 0;
    // SAFETY: every byte is below `count`. When eight are read, they start at or after `from`
    // and end at or before its end: `i` is at least 8 and `i + 16` at most `count`. If the
    // places overlap, only bytes that were read before are written over.
    unsafe {
        if count >= 32 {
            while i < 8 || !even(to, i) {
                *to.add(i) = *from.add(i);
                i += 1;
            }
            let off = (from as usize + i) % 8;
            if off == 0 {
                while i + 8 <= count {
                    to.add(i).cast::<u64>().write(eight(from.add(i)));
                    i += 8;
                }
            } else {
                let shift = 8 * off as u32;
                let mut low = eight(from.add(i - off));
                while i + 16 <= count {
                    let high = eight(from.add(i - off + 8));
                    to.add(i).cast::<u64>().write(low >> shift | high << (64 - shift));
                    low = high;
                    i += 8;
                }
            }
        }
        while i < count {
            *to.add(i) = *from.add(i);
            i += 1;
        }
    }
}

/// Copies from the last byte to the first.
///
/// # Safety
/// Both places must be valid for `count` bytes. They may overlap if `to` is the higher one.
unsafe fn down(to: *mut u8, from: *const u8, count: usize) {
    let mut i = count;
    // SAFETY: the same as in `up`, seen from the other end.
    unsafe {
        if count >= 32 {
            while count - i < 8 || !even(to, i) {
                i -= 1;
                *to.add(i) = *from.add(i);
            }
            let off = (from as usize + i) % 8;
            if off == 0 {
                while i >= 8 {
                    i -= 8;
                    to.add(i).cast::<u64>().write(eight(from.add(i)));
                }
            } else {
                let shift = 8 * off as u32;
                let mut high = eight(from.add(i - off));
                while i >= 16 {
                    i -= 8;
                    let low = eight(from.add(i - off));
                    to.add(i).cast::<u64>().write(low >> shift | high << (64 - shift));
                    high = low;
                }
            }
        }
        while i > 0 {
            i -= 1;
            *to.add(i) = *from.add(i);
        }
    }
}

/// Copies as much as fits and returns how much that was.
pub fn copy(to: &mut [u8], from: &[u8]) -> usize {
    let count = if to.len() < from.len() { to.len() } else { from.len() };
    // SAFETY: both are at least that long, and they cannot overlap.
    unsafe { up(to.as_mut_ptr(), from.as_ptr(), count) };
    count
}

/// Moves `count` bytes inside `bytes`. The two places may overlap.
pub fn shift(bytes: &mut [u8], from: usize, to: usize, count: usize) {
    assert!(count <= bytes.len() && from <= bytes.len() - count && to <= bytes.len() - count);
    let all = bytes.as_mut_ptr();
    // SAFETY: both places are inside `bytes`, and each way is used for its own overlap.
    unsafe {
        if to < from {
            up(all.add(to), all.add(from), count);
        } else {
            down(all.add(to), all.add(from), count);
        }
    }
}

// ---- Judging eight bytes ----

/// Which bytes are `byte`.
#[inline(always)]
pub fn is(eight: u64, byte: u8) -> u64 {
    let x = eight ^ (byte as u64 * LOW);
    !(((x & !ALL) + !ALL) | x) & ALL
}

/// Which bytes are from `first` to `last`, which are both below 0x7f.
#[inline(always)]
fn between(eight: u64, first: u8, last: u8) -> u64 {
    let x = eight | ALL;
    (x - first as u64 * LOW) & !(x - (last as u64 + 1) * LOW) & !eight & ALL
}

/// Which bytes are ASCII letters, digits, `_`, or a part of any other letter.
#[inline(always)]
pub fn in_words(eight: u64) -> u64 {
    let letters = between(eight | (0x20 * LOW), b'a', b'z');
    letters | between(eight, b'0', b'9') | is(eight, b'_') | eight & ALL
}

/// Which bytes are a space, a tab or the end of a line.
#[inline(always)]
pub fn blank(eight: u64) -> u64 {
    is(eight, b' ') | is(eight, b'\t') | is(eight, b'\n') | is(eight, b'\r')
}

/// Which bytes are letters of one byte and one column, or 0x7f.
#[inline(always)]
pub fn plain(eight: u64) -> u64 {
    // From 0x20 to 0x7f: one of the two bits for 0x20 and 0x40 is set, and the top one not.
    (eight << 1 | eight << 2) & !eight & ALL
}

// ---- Searching and counting ----

/// How many bytes at the start are all wanted. `wanted` judges eight at a time, as above.
pub fn run(bytes: &[u8], wanted: impl Fn(u64) -> u64) -> usize {
    let (start, len) = (bytes.as_ptr(), bytes.len());
    let mut i = 0;
    while i < len {
        // SAFETY: there are eight more bytes, and the address is checked.
        if len - i >= 8 && even(start, i) {
            let not = !wanted(unsafe { eight(start.add(i)) }) & ALL;
            if not != 0 {
                return i + not.trailing_zeros() as usize / 8;
            }
            i += 8;
        } else {
            if wanted(bytes[i] as u64) & 0x80 == 0 {
                return i;
            }
            i += 1;
        }
    }
    len
}

/// The same at the end.
pub fn run_back(bytes: &[u8], wanted: impl Fn(u64) -> u64) -> usize {
    let (start, len) = (bytes.as_ptr(), bytes.len());
    let mut i = len;
    while i > 0 {
        // SAFETY: there are eight bytes before this one, and the address is checked.
        if i >= 8 && even(start, i) {
            let not = !wanted(unsafe { eight(start.add(i - 8)) }) & ALL;
            if not != 0 {
                return len - i + not.leading_zeros() as usize / 8;
            }
            i -= 8;
        } else {
            if wanted(bytes[i - 1] as u64) & 0x80 == 0 {
                return len - i;
            }
            i -= 1;
        }
    }
    len
}

/// How many bytes are `byte`.
pub fn count(bytes: &[u8], byte: u8) -> usize {
    let (start, len) = (bytes.as_ptr(), bytes.len());
    let (mut i, mut found) = (0, 0);
    while i < len {
        // SAFETY: there are eight more bytes, and the address is checked.
        if len - i >= 8 && even(start, i) {
            found += is(unsafe { eight(start.add(i)) }, byte).count_ones() as usize;
            i += 8;
        } else {
            found += (bytes[i] == byte) as usize;
            i += 1;
        }
    }
    found
}
