//! A question inside a window. Everything else in that window waits for the answer.

use crate::apps::{Act, Input};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, min};
use crate::state::NONE;
use crate::theme::Role;
use crate::words::Words;

/// The question on screen. All zero bytes means there is none.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Ask {
    /// Which question it is. The app gives these numbers a meaning. Zero for none.
    pub about: u32,
    /// The button that Enter presses.
    choice: u32,
    /// The button the mouse went down on, plus one.
    pressed: u32,
}

fn panel(scale: Scale, body: Rect) -> Rect {
    let w = min(scale.px(420), body.w - scale.px(16));
    let h = min(scale.px(166), body.h - scale.px(8));
    body.middle(w, h)
}

/// The strip at the bottom of the panel that holds the buttons.
fn foot(scale: Scale, panel: Rect) -> Rect {
    let h = scale.px(64);
    Rect { y: panel.bottom() - h, h, ..panel }
}

fn button(scale: Scale, body: Rect, count: u32, number: u32) -> Rect {
    let panel = panel(scale, body);
    let (pad, gap, h) = (scale.px(20), scale.px(8), scale.px(32));
    let w = min(scale.px(116), (panel.w - 2 * pad - 2 * gap) / 3);
    let after = (count - 1 - number) as i32;
    let x = panel.right() - pad - w - after * (w + gap);
    Rect::new(x, panel.bottom() - scale.px(16) - h, w, h)
}

impl Ask {
    pub fn open(&mut self, about: u32) {
        *self = Ask { about, choice: 0, pressed: 0 };
    }

    pub fn close(&mut self) {
        self.about = 0;
    }

    pub fn is_open(&self) -> bool {
        self.about != 0
    }

    /// Returns the number of the button that was chosen, or [`NONE`]. The first button
    /// is the usual answer, and the last one means "no". `body` is the inside of the
    /// window, starting at 0, 0.
    pub fn event(&mut self, scale: Scale, body: Rect, count: u32, input: &Input) -> u32 {
        let mut under = NONE;
        let mut i = 0;
        while i < count {
            if button(scale, body, count, i).contains(input.x, input.top) {
                under = i;
            }
            i += 1;
        }
        match input.act {
            Act::Press => self.pressed = under.wrapping_add(1),
            Act::Release => {
                let pressed = self.pressed;
                self.pressed = 0;
                if under != NONE && under + 1 == pressed {
                    return under;
                }
            }
            Act::Key => match input.code {
                key::ENTER => return self.choice,
                key::ESCAPE => return count - 1,
                key::RIGHT | key::TAB => self.choice = (self.choice + 1) % count,
                key::LEFT => self.choice = (self.choice + count - 1) % count,
                _ => {}
            },
            Act::Drag | Act::Char | Act::Menu => {}
        }
        NONE
    }

    pub fn draw(&self, p: &mut Painter, body: Rect, title: &[u8], text: &[u8], buttons: &[Words]) {
        p.fill(body, 0, 0x4d000000);
        let panel = panel(p.scale, body);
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
        p.text(Face::Body, below, Align::Left, text, p.colour(Role::Quiet));
        let count = buttons.len() as u32;
        let mut i = 0;
        while i < count {
            let place = button(p.scale, body, count, i);
            p.button(place, buttons[i as usize], self.choice == i, self.pressed == i + 1);
            i += 1;
        }
    }
}
