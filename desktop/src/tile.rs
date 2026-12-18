//! The box of one setting or one fact: a name, a line or two about it, and room for a control
//! at its right end. Programs that show a page of them use this, so that they all look alike.

use crate::control::{CHOSEN, PASS, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, Scale, max};
use crate::theme::Role;
use crate::toolbar;
use crate::words::Words;

/// The height of a box, and the gap under it, at 100%.
pub const HIGH: i32 = 76;
pub const GAP: i32 = 8;

/// The box itself.
pub fn back(p: &mut Painter, area: Rect) {
    p.fill(area, p.px(8), p.colour(Role::Card));
    p.outline(area, p.px(8), 1.0, p.colour(Role::Outline));
}

/// The empty part of a bar that shows how much is used. Edges are as dark as the filled part
/// in strong contrast, so there it is hollow. If not, an empty bar would look full.
pub fn track(p: &mut Painter, bar: Rect) {
    let colour = p.colour(Role::Outline);
    if p.look.contrast != 0 {
        p.outline(bar, bar.h / 2, 1.0, colour);
    } else {
        p.fill(bar, bar.h / 2, colour);
    }
}

/// The words at the left of a box, up to `right`. Returns where they end.
pub fn label(p: &mut Painter, area: Rect, right: i32, name: &[u8], about: &[u8]) -> i32 {
    let left = area.x + p.px(16);
    let line = Rect::new(left, area.y, right - left, p.px(17));
    let two = p.width(Face::Caption, about) > line.w;
    // The words are in the middle, however many lines there are.
    let high = p.px(if two { 22 + 2 * 17 } else { 22 + 17 });
    let top = area.y + (area.h - high) / 2;
    let head = Rect { y: top, h: p.px(22), ..line };
    p.text(Face::Strong, head, Align::Left, name, p.colour(Role::Text));
    let rest = Rect { y: head.bottom(), ..line };
    let lines = wrapped(p, Face::Caption, rest, 2, about, p.colour(Role::Quiet));
    rest.y + lines * rest.h
}

/// Writes text on at most `lines` lines, broken between words. `first` is the place of the
/// first line. What does not fit on the last one ends in "…". Returns how many it used.
pub fn wrapped(
    p: &mut Painter,
    face: Face,
    first: Rect,
    lines: i32,
    text: &[u8],
    colour: u32,
) -> i32 {
    let mut line = 0;
    let mut from = 0;
    while line < lines && from < text.len() {
        let place = first.moved(0, line * first.h);
        line += 1;
        let last = line == lines;
        let to = if last { text.len() } else { from + fitting(p, face, &text[from..], first.w) };
        p.text(face, place, Align::Left, &text[from..to], colour);
        from = to;
        while from < text.len() && text[from] == b' ' {
            from += 1;
        }
    }
    line
}

/// How many lines [`wrapped`] would use.
pub fn lines(p: &Painter, face: Face, w: i32, most: i32, text: &[u8]) -> i32 {
    let (mut line, mut from) = (0, 0);
    while line < most && from < text.len() {
        line += 1;
        from += fitting(p, face, &text[from..], w);
        while from < text.len() && text[from] == b' ' {
            from += 1;
        }
    }
    line
}

/// Writes text in the usual letters, on as many lines as there is room for.
pub fn paragraph(p: &mut Painter, area: Rect, text: &[u8], colour: u32) {
    let first = Rect { h: p.px(20), ..area };
    wrapped(p, Face::Body, first, area.h / first.h, text, colour);
}

/// Two choices next to each other, of which `now` is the chosen one.
pub fn pair(id: u32, area: Rect, now: u32, names: [Words; 2], ui: &mut Ui) {
    let mut i = 0;
    while i < 2 {
        let part = Part::new(Widget::Option, id + i, half(area, i));
        ui.add(part.when(now == i, CHOSEN).when(now != i, PASS), names[i as usize]);
        i += 1;
    }
}

/// The box around them. The choices themselves are drawn over it.
pub fn pair_back(p: &mut Painter, area: Rect) {
    p.fill(area, p.px(5), p.colour(Role::Control));
    p.outline(area, p.px(5), 1.0, p.colour(Role::Outline));
}

fn half(area: Rect, number: u32) -> Rect {
    let w = area.w / 2;
    Rect { x: area.x + number as i32 * w, w, ..area }
}

/// The place for a control at the right end of a box. `w` is how wide it is at 100%.
pub fn control(scale: Scale, card: Rect, w: i32) -> Rect {
    toolbar::from_right(scale, card, w, 0)
}

/// One of the lines about what is chosen in a list, with a name in front of it.
pub fn fact(p: &mut Painter, row: Rect, name: Words, text: &[u8]) {
    let left = p.px(110);
    p.text(Face::Body, Rect { w: left, ..row }, Align::Left, name, p.colour(Role::Quiet));
    let rest = Rect { x: row.x + left, w: max(row.w - left, 0), ..row };
    p.text(Face::Body, rest, Align::Left, text, p.colour(Role::Text));
}

/// The height of such a line at 100%.
pub const FACT: i32 = 22;

/// Where one of them is. `facts` is the place for all.
pub fn fact_row(scale: Scale, facts: Rect, number: u32) -> Rect {
    let (pad, h) = (scale.px(16), scale.px(FACT));
    let y = facts.y + scale.px(12) + number as i32 * h;
    Rect::new(facts.x + pad, y, max(facts.w - 2 * pad, 0), h)
}

/// How many bytes fit in `room` pixels without breaking a word. A word that is too long on
/// its own counts as fitting, or there would be no end to it.
fn fitting(p: &Painter, face: Face, text: &[u8], room: i32) -> usize {
    let (mut end, mut used) = (0, 0);
    while end < text.len() {
        let mut next = end;
        while next < text.len() && text[next] == b' ' {
            next += 1;
        }
        while next < text.len() && text[next] != b' ' {
            next += 1;
        }
        used += p.width(face, &text[end..next]);
        if used > room && end > 0 {
            return end;
        }
        end = next;
    }
    end
}
