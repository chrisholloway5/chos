//! The sizes of letters, for the half of the desktop that handles events. That half
//! has no font, but it must know which letter a click lands on.

use crate::font::{self, CHARS, Face, Font, SETS, next_char, set_number};
use crate::geom::{SCALES, Scale};

#[repr(C)]
pub struct Metrics {
    /// Width and height of one letter of [`Face::Mono`], in pixels.
    cell: [[i32; 2]; SCALES.len()],
    /// How far the pen moves for each letter of [`Face::Body`], in 64ths of a pixel.
    body: [[u32; CHARS]; SCALES.len()],
    /// The same for every style at every scale, and the distance between two lines.
    all: [[u16; CHARS]; SETS],
    line: [i32; SETS],
}

impl Metrics {
    pub fn start(&mut self, font: &Font) {
        let mut number = 0;
        while number < SETS {
            let set = font.set(number as u32);
            self.line[number] = set.line as i32;
            let mut code = 0;
            while code < CHARS {
                self.all[number][code] = font.glyph(set, code as u8, 0).advance;
                code += 1;
            }
            number += 1;
        }
        let mut step = 0;
        while step < SCALES.len() {
            let set = font.set(set_number(Face::Mono, step as u32));
            self.cell[step] = [font.glyph(set, 0, 0).advance as i32 / 64, set.line as i32];
            let set = font.set(set_number(Face::Body, step as u32));
            let mut code = 0;
            while code < CHARS {
                self.body[step][code] = font.glyph(set, code as u8, 0).advance as u32;
                code += 1;
            }
            step += 1;
        }
    }

    /// How far the pen moves for a letter, in 64ths of a pixel.
    pub fn advance(&self, scale: Scale, letter: u32) -> i32 {
        self.body[scale.step as usize][font::code(letter) as usize] as i32
    }

    /// Width of text in [`Face::Body`], in pixels.
    pub fn width(&self, scale: Scale, text: &[u8]) -> i32 {
        let (mut at, mut pen) = (0, 0);
        while at < text.len() {
            let next = next_char(text, at);
            pen += self.advance(scale, next.c);
            at += next.bytes;
        }
        (pen + 63) / 64
    }

    /// Width of text in any style, in pixels. `set` is from [`set_number`].
    pub fn width_in(&self, set: u32, text: &[u8]) -> i32 {
        let (mut at, mut pen) = (0, 0);
        while at < text.len() {
            let next = next_char(text, at);
            pen += self.all[set as usize][font::code(next.c) as usize] as i32;
            at += next.bytes;
        }
        (pen + 63) / 64
    }

    /// The distance between two lines in any style, in pixels.
    pub fn line(&self, set: u32) -> i32 {
        self.line[set as usize]
    }

    /// The gap between two letters that is nearest to `x`, as a position in `text`.
    pub fn nearest(&self, scale: Scale, text: &[u8], x: i32) -> usize {
        let (mut at, mut pen) = (0, 0);
        while at < text.len() {
            let next = next_char(text, at);
            let wide = self.advance(scale, next.c);
            if x * 64 < pen + wide / 2 {
                break;
            }
            pen += wide;
            at += next.bytes;
        }
        at
    }

    /// Width and height of one letter of the terminal and the editor, in pixels.
    pub fn cell(&self, scale: Scale) -> [i32; 2] {
        self.cell[scale.step as usize]
    }
}
