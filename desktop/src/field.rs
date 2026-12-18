//! A box for one line of text, with what people expect from one: selecting, copying,
//! pasting and moving by words.

use chos_shell::files::PATH_TEXT;
use chos_shell::text::{Text, encode, is_middle, is_separator};

use crate::clipboard::Clipboard;
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, max, min};
use crate::metrics::Metrics;
use crate::state::{CTRL, SHIFT};
use crate::theme::{Role, fade};

#[repr(C)]
pub struct Field {
    text: Text<PATH_TEXT>,
    /// Where typing goes, in bytes.
    at: u32,
    /// The other end of the selection. Equal to `at` if there is none.
    anchor: u32,
}

/// Space between the edge of the box and the text, at 100%.
const PAD: i32 = 8;

impl Field {
    pub fn bytes(&self) -> &[u8] {
        self.text.bytes()
    }

    /// Where typing goes, in bytes.
    pub fn at(&self) -> usize {
        self.at as usize
    }

    pub fn set(&mut self, text: &[u8]) {
        self.text.set(text);
        self.select(self.text.len(), self.text.len());
    }

    pub fn select(&mut self, from: usize, to: usize) {
        self.anchor = from as u32;
        self.at = to as u32;
    }

    fn selection(&self) -> (usize, usize) {
        let (a, b) = (self.at as usize, self.anchor as usize);
        if a < b { (a, b) } else { (b, a) }
    }

    /// Puts text in place of a part. Does nothing if it does not fit.
    fn replace(&mut self, from: usize, to: usize, text: &[u8]) {
        if text.len() <= self.text.room() + (to - from) {
            self.text.delete(from, to);
            self.text.insert(from, text);
            self.select(from + text.len(), from + text.len());
        }
    }

    pub fn typed(&mut self, code: u32) {
        let mut bytes = [0u8; 4];
        let len = encode(code, &mut bytes);
        let (from, to) = self.selection();
        self.replace(from, to, &bytes[..len]);
    }

    fn left_of(&self, at: usize) -> usize {
        let mut to = at;
        while to > 0 {
            to -= 1;
            if !is_middle(self.bytes()[to]) {
                break;
            }
        }
        to
    }

    fn right_of(&self, at: usize) -> usize {
        let mut to = at;
        while to < self.text.len() {
            to += 1;
            if to == self.text.len() || !is_middle(self.bytes()[to]) {
                break;
            }
        }
        to
    }

    fn is_gap(&self, at: usize) -> bool {
        let byte = self.bytes()[at];
        byte == b' ' || is_separator(byte)
    }

    fn word_left(&self) -> usize {
        let mut to = self.at as usize;
        while to > 0 && self.is_gap(to - 1) {
            to -= 1;
        }
        while to > 0 && !self.is_gap(to - 1) {
            to -= 1;
        }
        to
    }

    fn word_right(&self) -> usize {
        let mut to = self.at as usize;
        while to < self.text.len() && !self.is_gap(to) {
            to += 1;
        }
        while to < self.text.len() && self.is_gap(to) {
            to += 1;
        }
        to
    }

    /// Handles the keys that edit a line. Enter and Escape are up to the caller.
    pub fn key(&mut self, code: u32, held: u32, clipboard: &mut Clipboard) {
        const A: u32 = b'A' as u32;
        const C: u32 = b'C' as u32;
        const X: u32 = b'X' as u32;
        const V: u32 = b'V' as u32;
        let (ctrl, shift) = (held & CTRL != 0, held & SHIFT != 0);
        let (from, to) = self.selection();
        let at = self.at as usize;
        let goal = match code {
            key::LEFT if from != to && !shift => from,
            key::RIGHT if from != to && !shift => to,
            key::LEFT | key::BACKSPACE if ctrl => self.word_left(),
            key::RIGHT | key::DELETE if ctrl => self.word_right(),
            key::LEFT | key::BACKSPACE => self.left_of(at),
            key::RIGHT | key::DELETE => self.right_of(at),
            key::HOME => 0,
            key::END => self.text.len(),
            A if ctrl => return self.select(0, self.text.len()),
            C | X if ctrl => {
                if from != to {
                    clipboard.set(&self.bytes()[from..to]);
                    if code == X {
                        self.replace(from, to, &[]);
                    }
                }
                return;
            }
            V if ctrl => return self.paste(clipboard),
            _ => return,
        };
        if code == key::BACKSPACE || code == key::DELETE {
            if from != to {
                self.replace(from, to, &[]);
            } else if goal < at {
                self.replace(goal, at, &[]);
            } else {
                self.replace(at, goal, &[]);
            }
            return;
        }
        self.at = goal as u32;
        if !shift {
            self.anchor = self.at;
        }
    }

    /// Only the first line is used, because the box has only one.
    fn paste(&mut self, clipboard: &Clipboard) {
        let text = clipboard.text();
        let mut len = 0;
        while len < text.len() && len <= PATH_TEXT && text[len] >= b' ' {
            len += 1;
        }
        let (from, to) = self.selection();
        self.replace(from, to, &text[..len]);
    }

    /// How far the text is pushed to the left, so that the typing mark is in view.
    fn pushed(&self, metrics: &Metrics, scale: Scale, area: Rect) -> i32 {
        let room = area.w - 2 * scale.px(PAD) - 2;
        max(metrics.width(scale, &self.bytes()[..self.at as usize]) - room, 0)
    }

    /// The mouse went down at `x`, or moved there while down.
    pub fn press(&mut self, metrics: &Metrics, scale: Scale, area: Rect, x: i32, select: bool) {
        let x = x - area.x - scale.px(PAD) + self.pushed(metrics, scale, area);
        self.at = metrics.nearest(scale, self.bytes(), x) as u32;
        if !select {
            self.anchor = self.at;
        }
    }

    /// `mark` says whether the typing mark shows just now.
    pub fn draw(&self, p: &mut Painter, metrics: &Metrics, area: Rect, mark: bool) {
        self.draw_one(p, metrics, area, mark, true);
    }

    /// One of several. `here` says whether the keyboard is in this one.
    pub fn draw_one(&self, p: &mut Painter, metrics: &Metrics, area: Rect, mark: bool, here: bool) {
        p.fill(area, p.px(5), p.colour(Role::Control));
        let edge = if here { p.look.accent() } else { p.colour(Role::Outline) };
        p.outline(area, p.px(5), p.px(1) as f32, edge);
        let old = p.narrow(area.inset(p.px(2)));
        let left = area.x + p.px(PAD) - self.pushed(metrics, p.scale, area);
        let (from, to) = self.selection();
        let high = min(p.px(20), area.h - p.px(4));
        let line = Rect { y: area.y + (area.h - high) / 2, h: high, ..area };
        if from != to && here {
            let x = left + p.width(Face::Body, &self.bytes()[..from]);
            let right = left + p.width(Face::Body, &self.bytes()[..to]);
            p.fill(Rect { x, w: right - x, ..line }, 0, fade(p.look.accent(), 35));
        }
        // So wide that the text is never shortened. The clip cuts it off instead.
        let place = Rect { x: left, w: 1 << 14, ..area };
        p.text(Face::Body, place, Align::Left, self.bytes(), p.colour(Role::Text));
        if here {
            let x = left + p.width(Face::Body, &self.bytes()[..self.at as usize]);
            let place = Rect { x, w: p.px(1), ..line };
            p.mark_at(place);
            if mark {
                p.fill(place, 0, p.colour(Role::Text));
            }
        }
        p.widen(old);
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let len = self.text.len();
        let whole = |at: u32| {
            let at = at as usize;
            at == len || at < len && !is_middle(self.bytes()[at])
        };
        if whole(self.at) && whole(self.anchor) { Ok(()) } else { Err("a text box lost its place") }
    }
}
