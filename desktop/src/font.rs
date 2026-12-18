//! Letters as small grey pictures, one set for each size they are used at.
//!
//! `examples/fonts.rs` makes `assets/font.bin`. The same bytes are read by the
//! GPU and by the tests.

use crate::geom::SCALES;

/// The text styles of the design. Sizes are in pixels at 100%.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Face {
    /// 12, for labels and small print.
    Caption = 0,
    /// 14, for almost everything.
    Body = 1,
    /// 14, heavier.
    Strong = 2,
    /// 20, heavier.
    Subtitle = 3,
    /// 28, heavier.
    Title = 4,
    /// 14, every letter equally wide. For the terminal and for code.
    Mono = 5,
}

pub const FACES: usize = 6;
pub const SETS: usize = FACES * SCALES.len();

/// Every character that can be shown, after the 95 plain ASCII ones.
pub const EXTRA: [char; 40] = [
    '…', '–', '—', '·', '•', '°', '×', '©', '®', '£', '€', '‘', '’', '“', '”', '→', '←', '↑', '↓',
    'é', 'µ', '²', '─', '│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼', '█', '░', '■', '▶', '▼',
    '✓', '\u{fffd}',
];
pub const ASCII: usize = 95;
pub const CHARS: usize = ASCII + EXTRA.len();
/// Shown for a character we have no picture of.
pub const MISSING: u8 = b'?' - b' ';

/// One style at one scale. All sizes are in pixels.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Set {
    /// Position of this set's first glyph.
    pub first: u32,
    /// How many versions of each glyph there are, each shifted a little further
    /// right. They keep the gaps between letters even.
    pub shifts: u16,
    /// From the top of a line to the line the letters stand on.
    pub ascent: i16,
    /// Height of a capital letter.
    pub cap: i16,
    /// Distance between two lines.
    pub line: i16,
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Glyph {
    /// Position of the first pixel.
    pub start: u32,
    pub w: u8,
    pub h: u8,
    /// Where the picture goes, counted from the pen and the base line.
    pub left: i8,
    pub top: i8,
    /// How far the pen moves, in 64ths of a pixel.
    pub advance: u16,
    pub _pad: u16,
}

const _: () = assert!(size_of::<Set>() == 12 && size_of::<Glyph>() == 12);
const WORDS_EACH: usize = 3;

/// The font file: one word with the glyph count, the sets, the glyphs, then one
/// byte for each pixel.
#[derive(Clone, Copy)]
pub struct Font<'a> {
    sets: &'a [Set],
    glyphs: &'a [Glyph],
    pixels: &'a [u8],
}

#[repr(C, align(4))]
struct Aligned<T: ?Sized>(T);

static FILE: &Aligned<[u8]> = &Aligned(*include_bytes!("../assets/font.bin"));

/// The font file, for copying into video memory.
pub fn file() -> &'static [u32] {
    let bytes = &FILE.0;
    // SAFETY: `Aligned` makes the start suitable for `u32`, the length is rounded
    // down, and any bytes make a valid `u32`.
    unsafe { core::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len() / 4) }
}

impl<'a> Font<'a> {
    /// `file` must hold a whole font file. A damaged one gives wrong pictures or
    /// stops the program, but never reads outside `file`.
    pub fn new(file: &'a [u32]) -> Self {
        let count = file[0] as usize;
        let glyphs_at = 1 + SETS * WORDS_EACH;
        let pixels_at = glyphs_at + count * WORDS_EACH;
        let sets = &file[1..glyphs_at];
        let glyphs = &file[glyphs_at..pixels_at];
        let pixels = &file[pixels_at..];
        // SAFETY: both records are 12 bytes of plain numbers with the alignment
        // of `u32`, and the lengths come from slices that were just checked.
        unsafe {
            Font {
                sets: core::slice::from_raw_parts(sets.as_ptr().cast(), SETS),
                glyphs: core::slice::from_raw_parts(glyphs.as_ptr().cast(), count),
                pixels: core::slice::from_raw_parts(pixels.as_ptr().cast(), pixels.len() * 4),
            }
        }
    }

    pub fn set(&self, set: u32) -> &'a Set {
        &self.sets[set as usize]
    }

    /// `quarter` is the position of the pen inside its pixel, from 0 to 3.
    pub fn glyph(&self, set: &Set, code: u8, quarter: u32) -> &'a Glyph {
        let shift = quarter * set.shifts as u32 / 4;
        &self.glyphs[(set.first + shift * CHARS as u32 + code as u32) as usize]
    }

    /// How dark a glyph is at a pixel, from 0 to 255. Zero outside its picture.
    pub fn dark(&self, glyph: &Glyph, x: i32, y: i32) -> u32 {
        let (x, y) = (x - glyph.left as i32, y - glyph.top as i32);
        if x < 0 || y < 0 || x >= glyph.w as i32 || y >= glyph.h as i32 {
            return 0;
        }
        self.pixels[glyph.start as usize + (y * glyph.w as i32 + x) as usize] as u32
    }
}

/// Number of the set for one style at one scale.
pub const fn set_number(face: Face, step: u32) -> u32 {
    face as u32 * SCALES.len() as u32 + step
}

/// Position of a character in a set.
pub fn code(c: u32) -> u8 {
    if c >= ' ' as u32 && c <= '~' as u32 {
        return (c - ' ' as u32) as u8;
    }
    let mut i = 0;
    while i < EXTRA.len() {
        if EXTRA[i] as u32 == c {
            return (ASCII + i) as u8;
        }
        i += 1;
    }
    MISSING
}

/// One character taken from the front of some text.
pub struct Next {
    pub c: u32,
    /// How many bytes it took. Always at least one.
    pub bytes: usize,
}

/// Reads the character at `at`. Damaged text gives the "unknown" character.
pub fn next_char(text: &[u8], at: usize) -> Next {
    let first = text[at] as u32;
    let (bytes, mut c) = if first < 0x80 {
        (1, first)
    } else if first >> 5 == 0b110 {
        (2, first & 0x1f)
    } else if first >> 4 == 0b1110 {
        (3, first & 0x0f)
    } else if first >> 3 == 0b11110 {
        (4, first & 0x07)
    } else {
        return Next { c: 0xfffd, bytes: 1 };
    };
    if at + bytes > text.len() {
        return Next { c: 0xfffd, bytes: 1 };
    }
    let mut i = 1;
    while i < bytes {
        let more = text[at + i] as u32;
        if more >> 6 != 0b10 {
            return Next { c: 0xfffd, bytes: 1 };
        }
        c = c << 6 | (more & 0x3f);
        i += 1;
    }
    Next { c, bytes }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_read_one_character_at_a_time() {
        let text = "a…é\u{1f600}!";
        let mut at = 0;
        for expected in text.chars() {
            let next = next_char(text.as_bytes(), at);
            assert_eq!(next.c, expected as u32);
            at += next.bytes;
        }
        assert_eq!(at, text.len());
        for broken in [&[0xff][..], &[0xe2, 0x80], &[0xc3, b'a'], &[0x80]] {
            assert_eq!(next_char(broken, 0).bytes, 1);
            assert_eq!(next_char(broken, 0).c, 0xfffd);
        }
    }

    #[test]
    fn every_letter_has_a_picture_in_every_size() {
        let font = Font::new(file());
        for number in 0..SETS as u32 {
            let set = font.set(number);
            for c in '!'..='~' {
                let glyph = font.glyph(set, code(c as u32), 0);
                assert!(glyph.w > 0 && glyph.h > 0 && glyph.advance > 0, "{c} in set {number}");
            }
            assert!(set.cap > 0 && set.ascent >= set.cap && set.line > set.ascent);
        }
    }

    #[test]
    fn monospaced_letters_are_whole_pixels_and_equally_wide() {
        let font = Font::new(file());
        for step in 0..SCALES.len() as u32 {
            let set = font.set(set_number(Face::Mono, step));
            let width = font.glyph(set, 0, 0).advance;
            assert_eq!(width % 64, 0);
            for c in 0..CHARS as u8 {
                assert_eq!(font.glyph(set, c, 0).advance, width);
            }
        }
    }
}
