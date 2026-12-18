//! Names: which ones are allowed, and in which order they are kept.
//!
//! `Notes` and `notes` are the same name, and so are `ÉTÉ` and `été`. Two ways to write
//! the same letter (é as one letter, or as e with an accent after it) stay different.

use crate::block::copy;
use crate::error::Error;
use crate::fold_table::RUNS;

/// The longest name, in bytes. Windows and Linux both allow this many.
pub const NAME_MAX: usize = 255;

/// A copy of a name, for when the original may move in memory.
#[repr(C)]
pub struct Name {
    len: u32,
    bytes: [u8; NAME_MAX + 1],
}

impl Name {
    pub fn new(name: &[u8]) -> Self {
        let mut copied = Name { len: 0, bytes: [0; NAME_MAX + 1] };
        copied.set(name);
        copied
    }

    pub fn set(&mut self, name: &[u8]) {
        self.len = copy(&mut self.bytes, name) as u32;
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }
}

/// One character: its Unicode number, and how many bytes it took.
#[derive(Clone, Copy)]
pub struct Letter {
    pub code: u32,
    pub len: u32,
}

/// Reads the character at `at` (UTF-8). A byte that is not valid text counts as one
/// character, with a number that no real one has.
pub fn decode(text: &[u8], at: usize) -> Letter {
    let first = text[at] as u32;
    let bad = Letter { code: 0x11_0000 + first, len: 1 };
    let (len, mut code, smallest);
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
    if text.len() - at < len {
        return bad;
    }
    let mut i = 1;
    while i < len {
        let next = text[at + i] as u32;
        if next & 0xc0 != 0x80 {
            return bad;
        }
        code = code << 6 | (next & 0x3f);
        i += 1;
    }
    let surrogate = (0xd800..0xe000).contains(&code);
    if code < smallest || code > 0x10_ffff || surrogate {
        return bad;
    }
    Letter { code, len: len as u32 }
}

pub const fn lower(byte: u8) -> u8 {
    if byte >= b'A' && byte <= b'Z' { byte + 32 } else { byte }
}

/// The small letter for a capital, in any language.
pub fn fold(code: u32) -> u32 {
    if code < 0x80 {
        return lower(code as u8) as u32;
    }
    let (mut low, mut high) = (0, RUNS.len());
    while low < high {
        let middle = (low + high) / 2;
        if RUNS[middle][1] < code {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    if low < RUNS.len() {
        let [first, _, step, add] = RUNS[low];
        if code >= first && (code - first).is_multiple_of(step) {
            return code.wrapping_add(add);
        }
    }
    code
}

/// Less than, equal to or greater than zero: the order of names in a folder.
pub fn order(a: &[u8], b: &[u8]) -> i32 {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] < 0x80 && b[j] < 0x80 {
            let difference = lower(a[i]) as i32 - lower(b[j]) as i32;
            if difference != 0 {
                return difference;
            }
            (i, j) = (i + 1, j + 1);
        } else {
            let (left, right) = (decode(a, i), decode(b, j));
            let difference = fold(left.code) as i32 - fold(right.code) as i32;
            if difference != 0 {
                return difference;
            }
            (i, j) = (i + left.len as usize, j + right.len as usize);
        }
    }
    (i < a.len()) as i32 - (j < b.len()) as i32
}

pub fn same_name(a: &[u8], b: &[u8]) -> bool {
    order(a, b) == 0
}

/// Checks a name for a new file or folder.
pub fn check_name(name: &[u8]) -> Result<(), Error> {
    if name.is_empty() {
        return Err(Error::BadName);
    }
    if name.len() > NAME_MAX {
        return Err(Error::NameTooLong);
    }
    let mut at = 0;
    while at < name.len() {
        let byte = name[at];
        let letter = decode(name, at);
        let invalid = byte < b' ' || byte == 0x7f || (byte >= 0x80 && letter.len == 1);
        if invalid || is_forbidden(byte) {
            return Err(Error::BadName);
        }
        at += letter.len as usize;
    }
    // This also refuses `.` and `..`.
    let last = name[name.len() - 1];
    if last == b'.' || last == b' ' { Err(Error::BadName) } else { Ok(()) }
}

fn is_forbidden(byte: u8) -> bool {
    matches!(byte, b'/' | b'\\' | b':' | b'*' | b'?' | b'"' | b'<' | b'>' | b'|')
}

/// True for the two characters that separate the parts of a path.
pub fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}
