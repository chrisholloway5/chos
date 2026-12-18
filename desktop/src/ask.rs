//! A question inside a window. Everything else in that window waits for the answer.

use crate::control::{MAIN, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, min};
use crate::state::NONE;
use crate::theme::Role;
use crate::tile;
use crate::words::Words;

/// The question on screen. All zero bytes means there is none.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Ask {
    /// Which question it is. The app gives these numbers a meaning. Zero for none.
    pub about: u32,
    /// The button that Enter presses.
    choice: u32,
}

/// The number of the first button. The question itself has the one before it.
const FIRST: u32 = 0xa001;

/// How many lines a text needs at most.
fn lines(text: &[u8]) -> i32 {
    if text.len() <= 64 { 1 } else { min(text.len().div_ceil(50) as i32, 4) }
}

fn panel(scale: Scale, body: Rect, text: &[u8]) -> Rect {
    let w = min(scale.px(420), body.w - scale.px(16));
    let h = min(scale.px(166 + 22 * (lines(text) - 1)), body.h - scale.px(8));
    body.middle(w, h)
}

/// The strip at the bottom of the panel that holds the buttons.
fn foot(scale: Scale, panel: Rect) -> Rect {
    let h = scale.px(64);
    Rect { y: panel.bottom() - h, h, ..panel }
}

fn button(scale: Scale, panel: Rect, count: u32, number: u32) -> Rect {
    let (pad, gap, h) = (scale.px(20), scale.px(8), scale.px(32));
    let w = min(scale.px(116), (panel.w - 2 * pad - 2 * gap) / 3);
    let after = (count - 1 - number) as i32;
    let x = panel.right() - pad - w - after * (w + gap);
    Rect::new(x, panel.bottom() - scale.px(16) - h, w, h)
}

impl Ask {
    pub fn open(&mut self, about: u32) {
        *self = Ask { about, choice: 0 };
    }

    pub fn close(&mut self) {
        self.about = 0;
    }

    pub fn is_open(&self) -> bool {
        self.about != 0
    }

    /// The number of the button with this part number, or [`NONE`]. The first button is the
    /// usual answer, and the last one means "no".
    pub fn answer(&self, id: u32, count: u32) -> u32 {
        let number = id.wrapping_sub(FIRST);
        if number < count { number } else { NONE }
    }

    /// The same for a key.
    pub fn key(&mut self, code: u32, count: u32) -> u32 {
        match code {
            key::ENTER => return self.choice,
            key::ESCAPE => return count - 1,
            key::RIGHT | key::TAB => self.choice = (self.choice + 1) % count,
            key::LEFT => self.choice = (self.choice + count - 1) % count,
            _ => {}
        }
        NONE
    }

    /// The question and its buttons. While it is open, these are the only parts of the window.
    /// `body` is the inside of the window.
    pub fn parts(
        &self,
        scale: Scale,
        body: Rect,
        title: &[u8],
        text: &[u8],
        buttons: &[Words],
        ui: &mut Ui,
    ) {
        let count = buttons.len() as u32;
        let panel = panel(scale, body, text);
        let mut i = 0;
        while i < count {
            let place = button(scale, panel, count, i);
            let part = Part::new(Widget::Button, FIRST + i, place).when(self.choice == i, MAIN);
            ui.add(part, buttons[i as usize]);
            i += 1;
        }
        let whole = Part::new(Widget::Note, FIRST - 1, panel);
        ui.add_with(whole.with(OWN), title, text);
    }

    pub fn draw(
        &self,
        p: &mut Painter,
        body: Rect,
        title: &[u8],
        text: &[u8],
        buttons: &[Words],
        pressed: u32,
    ) {
        p.fill(body, 0, 0x4d000000);
        let panel = panel(p.scale, body, text);
        p.shadow(panel.moved(0, p.px(4)), p.px(8), p.px(20), p.colour(Role::Shadow));
        p.fill(panel, p.px(8), p.colour(Role::Menu));
        let foot = foot(p.scale, panel);
        let old = p.narrow(foot);
        p.fill(panel, p.px(8), p.colour(Role::Page));
        p.fill(Rect { h: 1, ..foot }, 0, p.colour(Role::Outline));
        p.widen(old);
        p.outline(panel, p.px(8), 1.0, p.colour(Role::Edge));
        let inside = panel.inset(p.px(20));
        let heading = Rect { h: p.px(26), ..inside };
        p.text(Face::Strong, heading, Align::Left, title, p.colour(Role::Text));
        let below = Rect { y: heading.bottom() + p.px(6), h: p.px(22), ..inside };
        tile::wrapped(p, Face::Body, below, lines(text), text, p.colour(Role::Quiet));
        let scale = p.scale;
        self.parts(scale, body, title, text, buttons, &mut Ui::paint(p, pressed));
    }
}
