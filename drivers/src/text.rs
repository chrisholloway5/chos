//! Small helpers for bytes and for lines of text.

/// Compares in a loop, because the GPU compiler cannot compare whole arrays.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

pub fn copy(to: &mut [u8], from: &[u8]) {
    let count = if to.len() < from.len() { to.len() } else { from.len() };
    let mut i = 0;
    while i < count {
        to[i] = from[i];
        i += 1;
    }
}

pub fn u16_at(bytes: &[u8], at: usize) -> u16 {
    bytes[at] as u16 | (bytes[at + 1] as u16) << 8
}

pub fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u16_at(bytes, at) as u32 | (u16_at(bytes, at + 2) as u32) << 16
}

pub fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u32_at(bytes, at) as u64 | (u32_at(bytes, at + 4) as u64) << 32
}

/// The part of a name before the zero bytes that fill it up.
pub fn trim(name: &[u8]) -> &[u8] {
    let mut length = 0;
    while length < name.len() && name[length] != 0 {
        length += 1;
    }
    &name[..length]
}

/// One line for the terminal. What does not fit is dropped.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Line {
    length: u32,
    bytes: [u8; Line::MAX],
}

impl Line {
    pub const MAX: usize = 160;

    pub const fn new() -> Self {
        Line { length: 0, bytes: [0; Line::MAX] }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length as usize]
    }

    pub fn clear(&mut self) {
        self.length = 0;
    }

    pub fn push(&mut self, byte: u8) {
        if (self.length as usize) < Self::MAX {
            self.bytes[self.length as usize] = byte;
            self.length += 1;
        }
    }

    pub fn add(&mut self, text: &[u8]) {
        let mut i = 0;
        while i < text.len() {
            self.push(text[i]);
            i += 1;
        }
    }

    /// Adds spaces up to this column, and always at least one.
    pub fn column(&mut self, column: u32) {
        self.push(b' ');
        while self.length < column {
            self.push(b' ');
        }
    }

    pub fn hex(&mut self, value: u64, digits: u32) {
        let mut left = digits;
        while left > 0 {
            left -= 1;
            let digit = (value >> (left * 4)) as u8 & 15;
            self.push(if digit < 10 { b'0' + digit } else { b'a' + digit - 10 });
        }
    }

    /// The same with capital letters, as Windows writes ids.
    pub fn hex_big(&mut self, value: u64, digits: u32) {
        let mut left = digits;
        while left > 0 {
            left -= 1;
            let digit = (value >> (left * 4)) as u8 & 15;
            self.push(if digit < 10 { b'0' + digit } else { b'A' + digit - 10 });
        }
    }

    /// Adds a number, filled up with zeros to at least `width` digits.
    pub fn number(&mut self, value: u64, width: usize) {
        let mut digits = [0u8; 20];
        let mut count = 0;
        let mut left = value;
        while left > 0 || count == 0 || (count < width && count < digits.len()) {
            digits[count] = b'0' + (left % 10) as u8;
            left /= 10;
            count += 1;
        }
        while count > 0 {
            count -= 1;
            self.push(digits[count]);
        }
    }

    /// A version such as 1.4.0, leaving out a last part that is zero.
    pub fn version(&mut self, number: &[u16; 4]) {
        let parts = if number[3] == 0 { 3 } else { 4 };
        let mut i = 0;
        while i < parts {
            if i > 0 {
                self.push(b'.');
            }
            self.number(number[i] as u64, 1);
            i += 1;
        }
    }
}

impl Default for Line {
    fn default() -> Self {
        Self::new()
    }
}
