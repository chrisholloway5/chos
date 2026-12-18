//! A row of buttons at the top of a window for a program that has more of them than fit with
//! their names. The most important ones show their names if there is room.

use crate::control::{CHOSEN, OFF, PASS, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, Scale};
use crate::icon::Icon;
use crate::state::State;
use crate::theme::Role;
use crate::words;
use crate::words::Words;

#[derive(Clone, Copy)]
pub struct Tool {
    /// The number of its part. Zero leaves a gap.
    pub id: u32,
    pub icon: Icon,
    pub name: Words,
    /// True if it should show its name.
    pub named: bool,
    /// True if it can be used now.
    pub can: bool,
}

impl Tool {
    pub const GAP: Tool = Tool::new(0, Icon::Minus, words!(""), false);

    pub const fn new(id: u32, icon: Icon, name: Words, can: bool) -> Tool {
        Tool { id, icon, name, named: false, can }
    }

    pub const fn named(self) -> Tool {
        Tool { named: true, ..self }
    }

    fn wide(&self, state: &State, named: bool) -> i32 {
        let scale = state.scale();
        if self.id == 0 {
            scale.px(10)
        } else if named && self.named {
            scale.px(8 + 16 + 6 + 10) + state.metrics.width(scale, self.name.bytes())
        } else {
            scale.px(36)
        }
    }
}

/// True if the names fit in the row.
fn has_room(state: &State, row: Rect, tools: &[Tool]) -> bool {
    let (mut all, mut i) = (0, 0);
    while i < tools.len() {
        all += tools[i].wide(state, true);
        i += 1;
    }
    all <= row.w
}

/// Lists the buttons from left to right.
pub fn parts(state: &State, row: Rect, tools: &[Tool], ui: &mut Ui) {
    let named = has_room(state, row, tools);
    let (mut x, mut i) = (row.x, 0);
    while i < tools.len() {
        let tool = &tools[i];
        let w = tool.wide(state, named);
        if tool.id != 0 {
            let part = Part::new(Widget::Tool, tool.id, Rect { x, w, ..row });
            ui.add(part.icon(tool.icon).when(!tool.can, OFF), tool.name);
        }
        x += w;
        i += 1;
    }
}

/// The name of the button that the mouse is on, to show somewhere, if the button only shows its
/// icon.
pub fn under(state: &State, row: Rect, tools: &[Tool], p: &Painter) -> Words {
    let named = has_room(state, row, tools);
    let (mut x, mut i) = (row.x, 0);
    while i < tools.len() {
        let tool = &tools[i];
        let w = tool.wide(state, named);
        if tool.id != 0 && p.over(&Rect { x, w, ..row }) {
            return if named && tool.named { words!("") } else { tool.name };
        }
        x += w;
        i += 1;
    }
    words!("")
}

/// The tabs of a window side by side, from the top left of `strip`. Each is `w` wide at 100%.
/// Their parts have the numbers from 1. The Tab key stops at the open one, and the arrow keys
/// change it.
pub fn tabs<F: Fn(u32) -> Words>(
    scale: Scale,
    strip: Rect,
    w: i32,
    now: u32,
    count: u32,
    name: F,
    ui: &mut Ui,
) {
    let (w, h) = (scale.px(w), scale.px(36));
    let mut i = 0;
    while i < count {
        let place = Rect::new(strip.x + i as i32 * w, strip.y, w, h);
        let part = Part::new(Widget::Tab, i + 1, place);
        ui.add(part.when(now == i, CHOSEN).when(now != i, PASS), name(i));
        i += 1;
    }
}

/// A button in the strip at the bottom of a window, `number` places from its left end. `w` is
/// how wide it is at 100%.
pub fn from_left(scale: Scale, strip: Rect, w: i32, number: i32) -> Rect {
    let (w, h) = (scale.px(w), scale.px(32));
    let x = strip.x + scale.px(16) + number * (w + scale.px(8));
    Rect::new(x, strip.y + (strip.h - h) / 2, w, h)
}

/// The same from its right end.
pub fn from_right(scale: Scale, strip: Rect, w: i32, number: i32) -> Rect {
    let (w, h) = (scale.px(w), scale.px(32));
    let x = strip.right() - scale.px(16) - w - number * (w + scale.px(8));
    Rect::new(x, strip.y + (strip.h - h) / 2, w, h)
}

/// The line at the bottom of a window, with something to say on the left and on the right.
pub fn foot(p: &mut Painter, area: Rect, left: &[u8], right: &[u8]) {
    p.fill(area, 0, p.colour(Role::Page));
    p.fill(Rect { h: 1, ..area }, 0, p.colour(Role::Outline));
    let (quiet, pad) = (p.colour(Role::Quiet), p.px(12));
    let inside = Rect { x: area.x + pad, w: area.w - 2 * pad, ..area };
    p.text(Face::Caption, inside, Align::Right, right, quiet);
    let room = Rect { w: inside.w - p.width(Face::Caption, right) - pad, ..inside };
    p.text(Face::Caption, room, Align::Left, left, quiet);
}
