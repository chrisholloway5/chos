//! Text with a fixed size, and small helpers for bytes.

use crate::bulk;

/// Text that holds at most `N` bytes. Whatever does not fit is dropped, so check
/// [`Text::room`] first where that matters.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Text<const N: usize> {
    len: u32,
    bytes: [u8; N],
}

impl<const N: usize> Text<N> {
    pub const fn new() -> Self {
        Text { len: 0, bytes: [0; N] }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn room(&self) -> usize {
        N - self.len as usize
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes[..self.len as usize]
    }

    /// Changes the length. New bytes are whatever was there before, so fill them in.
    pub fn resize(&mut self, len: usize) {
        self.len = if len < N { len as u32 } else { N as u32 };
    }

    pub fn push(&mut self, byte: u8) {
        if (self.len as usize) < N {
            self.bytes[self.len as usize] = byte;
            self.len += 1;
        }
    }

    pub fn add(&mut self, text: &[u8]) {
        let from = self.len as usize;
        self.len += copy(&mut self.bytes[from..], text) as u32;
    }

    pub fn set(&mut self, text: &[u8]) {
        self.len = 0;
        self.add(text);
    }

    /// Makes room for `text` at `at` and puts it there. The caller checks the room.
    pub fn insert(&mut self, at: usize, text: &[u8]) {
        let old = self.len as usize;
        self.resize(old + text.len());
        let mut i = old;
        while i > at {
            i -= 1;
            if i + text.len() < N {
                self.bytes[i + text.len()] = self.bytes[i];
            }
        }
        copy(&mut self.bytes[at..], text);
    }

    /// Takes out the bytes from `from` up to `to`.
    pub fn delete(&mut self, from: usize, to: usize) {
        let len = self.len as usize;
        let mut i = to;
        while i < len {
            self.bytes[from + i - to] = self.bytes[i];
            i += 1;
        }
        self.len -= (to - from) as u32;
    }

    /// Adds spaces until the text is `width` characters long.
    pub fn pad_to(&mut self, wanted: usize) {
        for _ in width(self.bytes())..wanted {
            self.push(b' ');
        }
    }

    pub fn number(&mut self, value: u64) {
        self.number_right(value, 0, b' ');
    }

    /// Adds a number, filled up on the left to at least `width` characters.
    pub fn number_right(&mut self, value: u64, width: usize, fill: u8) {
        let mut digits = [0u8; 20];
        let mut count = 0;
        let mut left = value;
        loop {
            digits[count] = b'0' + (left % 10) as u8;
            left /= 10;
            count += 1;
            if left == 0 {
                break;
            }
        }
        for _ in count..width {
            self.push(fill);
        }
        while count > 0 {
            count -= 1;
            self.push(digits[count]);
        }
    }

    /// Adds a number with commas, such as 1,234,567, filled up on the left.
    pub fn grouped(&mut self, value: u64, width: usize) {
        let mut plain = Text::<20>::new();
        plain.number(value);
        let digits = plain.len();
        for _ in digits + (digits - 1) / 3..width {
            self.push(b' ');
        }
        for i in 0..digits {
            if i > 0 && (digits - i).is_multiple_of(3) {
                self.push(b',');
            }
            self.push(plain.bytes[i]);
        }
    }

    /// Adds a size people can read, such as 1.5K or 12M, filled up on the left.
    pub fn size(&mut self, bytes: u64, width: usize) {
        let mut plain = Text::<24>::new();
        let mut unit = 0;
        let mut whole = bytes;
        let mut tenths = 0;
        while whole >= 1024 && unit < 5 {
            tenths = whole % 1024 * 10 / 1024;
            whole /= 1024;
            unit += 1;
        }
        plain.number(whole);
        if unit > 0 {
            if whole < 10 {
                plain.push(b'.');
                plain.number(tenths);
            }
            plain.push(b"BKMGTP"[unit]);
        }
        for _ in plain.len()..width {
            self.push(b' ');
        }
        self.add(plain.bytes());
    }
}

impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// Copies as much as fits and returns how much that was.
pub fn copy(to: &mut [u8], from: &[u8]) -> usize {
    let count = if to.len() < from.len() { to.len() } else { from.len() };
    if count >= 64 {
        return bulk::copy(to, from);
    }
    let mut i = 0;
    while i < count {
        to[i] = from[i];
        i += 1;
    }
    count
}

pub const fn lower(byte: u8) -> u8 {
    if byte >= b'A' && byte <= b'Z' { byte + 32 } else { byte }
}

pub fn is_letter(byte: u8) -> bool {
    lower(byte) >= b'a' && lower(byte) <= b'z'
}

pub fn is_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

pub fn is_space(byte: u8) -> bool {
    byte == b' ' || matches!(byte, 9..=13)
}

/// True for the two characters that separate the parts of a path.
pub fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && starts_with(a, b)
}

pub fn starts_with(text: &[u8], start: &[u8]) -> bool {
    if text.len() < start.len() {
        return false;
    }
    let mut i = 0;
    while i < start.len() {
        if text[i] != start[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Compares while treating A and a as the same. Only A to Z have a small form here.
pub fn same_word(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && order(a, b) == 0
}

/// Less than, equal to or greater than zero: the order of names in a folder,
/// where A and a are the same.
pub fn order(a: &[u8], b: &[u8]) -> i32 {
    let mut i = 0;
    while i < a.len() && i < b.len() {
        let difference = lower(a[i]) as i32 - lower(b[i]) as i32;
        if difference != 0 {
            return difference;
        }
        i += 1;
    }
    a.len() as i32 - b.len() as i32
}

/// Position of the first `byte`, or the length if there is none.
pub fn find_byte(text: &[u8], byte: u8) -> usize {
    let mut i = 0;
    while i < text.len() && text[i] != byte {
        i += 1;
    }
    i
}

/// Position just after the last `/` or `\`, or 0 if there is none.
pub fn name_start(path: &[u8]) -> usize {
    let mut at = path.len();
    while at > 0 && !is_separator(path[at - 1]) {
        at -= 1;
    }
    at
}

/// Reads a whole number. `None` if there is anything else in the text or it is too big.
pub fn parse_number(text: &[u8]) -> Option<u64> {
    if text.is_empty() {
        return None;
    }
    let mut value = 0u64;
    let mut i = 0;
    while i < text.len() {
        if !is_digit(text[i]) || value > (u64::MAX - 9) / 10 {
            return None;
        }
        value = value * 10 + (text[i] - b'0') as u64;
        i += 1;
    }
    Some(value)
}

/// Shown in place of bytes that are not valid text.
pub const UNKNOWN: u32 = 0xfffd;

/// One character: its Unicode number and how many bytes it took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Letter {
    pub code: u32,
    pub len: u32,
}

/// Reads the character at the start of `text` (UTF-8). Anything invalid becomes
/// [`UNKNOWN`] and takes one byte. The text must not be empty.
pub fn decode(text: &[u8]) -> Letter {
    let bad = Letter { code: UNKNOWN, len: 1 };
    let first = text[0] as u32;
    let len;
    let mut code;
    let smallest;
    if first < 0x80 {
        return Letter { code: first, len: 1 };
    } else if first & 0xe0 == 0xc0 {
        (len, code, smallest) = (2, first & 0x1f, 0x80);
    } else if first & 0xf0 == 0xe0 {
        (len, code, smallest) = (3, first & 0x0f, 0x800);
    } else if first & 0xf8 == 0xf0 {
        (len, code, smallest) = (4, first & 0x07, 0x1_0000);
    } else {
        return bad;
    }
    if text.len() < len {
        return bad;
    }
    let mut i = 1;
    while i < len {
        if !is_middle(text[i]) {
            return bad;
        }
        code = code << 6 | (text[i] & 0x3f) as u32;
        i += 1;
    }
    let surrogate = matches!(code, 0xd800..=0xdfff);
    if code < smallest || code > 0x10_ffff || surrogate {
        return bad;
    }
    Letter { code, len: len as u32 }
}

/// Writes one character as UTF-8 and returns its length, or 0 if it is not one.
pub fn encode(code: u32, out: &mut [u8; 4]) -> usize {
    let tail = |shift: u32| (code >> shift & 0x3f) as u8 | 0x80;
    if code < 0x80 {
        out[0] = code as u8;
        1
    } else if code < 0x800 {
        out[0] = (code >> 6) as u8 | 0xc0;
        out[1] = tail(0);
        2
    } else if code < 0x1_0000 {
        if matches!(code, 0xd800..=0xdfff) {
            return 0;
        }
        out[0] = (code >> 12) as u8 | 0xe0;
        out[1] = tail(6);
        out[2] = tail(0);
        3
    } else if code <= 0x10_ffff {
        out[0] = (code >> 18) as u8 | 0xf0;
        out[1] = tail(12);
        out[2] = tail(6);
        out[3] = tail(0);
        4
    } else {
        0
    }
}

/// True for a byte that continues a character.
pub fn is_middle(byte: u8) -> bool {
    byte & 0xc0 == 0x80
}

/// How many characters the text has, which is also how many columns it takes.
pub fn width(text: &[u8]) -> usize {
    let mut count = 0;
    let mut i = 0;
    while i < text.len() {
        count += !is_middle(text[i]) as usize;
        i += 1;
    }
    count
}
