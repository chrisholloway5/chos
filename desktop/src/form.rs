//! Text boxes in the window of a program, for windows that have more than one thing to do.
//! The box with the keyboard is the one that `focus` of the window names.

use crate::apps::{self, Act, Apps, Input};
use crate::clipboard::Clipboard;
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::geom::Rect;
use crate::state::{SHIFT, State};
use crate::theme::Role;
use crate::words::Words;

/// The boxes of a program, by the numbers of their parts.
pub trait Boxes {
    fn get(apps: &mut Apps, id: u32) -> Option<(&mut Field, &mut Clipboard)>;
}

/// Types in a box, or moves in it. Returns false for what has nothing to do with boxes, and
/// for keys such as Enter that mean something for the whole window.
pub fn event<B: Boxes>(state: &mut State, slot: u32, input: &Input) -> bool {
    let focus = state.window(slot).focus;
    match input.act {
        Act::Press | Act::Drag => {
            let area = apps::part(state, slot, input.part).area;
            let scale = state.scale();
            let x = state.body(slot).x + input.x;
            let drag = matches!(input.act, Act::Drag);
            let Some((field, _)) = B::get(&mut state.apps, input.part) else { return false };
            field.press(&state.metrics, scale, area, x, drag || state.held & SHIFT != 0);
            state.window_mut(slot).focus = input.part;
            true
        }
        Act::Char => match B::get(&mut state.apps, focus) {
            Some((field, _)) => {
                field.typed(input.code);
                true
            }
            None => false,
        },
        Act::Key => {
            if matches!(input.code, key::ENTER | key::ESCAPE | key::UP | key::DOWN | key::TAB) {
                return false;
            }
            match B::get(&mut state.apps, focus) {
                Some((field, clipboard)) => {
                    field.key(input.code, state.held, clipboard);
                    true
                }
                None => false,
            }
        }
        _ => false,
    }
}

/// Draws a box. `hint` stands in an empty one that does not have the keyboard.
pub fn draw(
    state: &State,
    slot: u32,
    id: u32,
    field: &Field,
    area: Rect,
    hint: Words,
    p: &mut Painter,
) {
    if state.active == slot && state.window(slot).focus == id {
        return field.draw(p, &state.metrics, area, state.caret_on());
    }
    p.fill(area, p.px(5), p.colour(Role::Control));
    p.outline(area, p.px(5), 1.0, p.colour(Role::Outline));
    p.hover(area, p.px(5), false);
    let inside = Rect { x: area.x + p.px(8), w: area.w - p.px(16), ..area };
    if field.bytes().is_empty() {
        p.text(Face::Body, inside, Align::Left, hint, p.colour(Role::Quiet));
    } else {
        p.text(Face::Body, inside, Align::Left, field.bytes(), p.colour(Role::Text));
    }
}

/// Writes text on as many lines as it needs, between words, as far as there is room.
pub fn paragraph(p: &mut Painter, area: Rect, text: &[u8], colour: u32) {
    let h = p.px(20);
    let mut line = Rect { h, ..area };
    let mut from = 0;
    while from < text.len() && line.bottom() <= area.bottom() {
        // The last line takes all that is left, and is cut off with "…" if it is too long.
        let last = line.bottom() + h > area.bottom();
        let (mut end, mut at) = (text.len(), from);
        while !last && at <= text.len() {
            if at == text.len() || text[at] == b' ' {
                if end != text.len() && p.width(Face::Body, &text[from..at]) > area.w {
                    break;
                }
                end = at;
            }
            at += 1;
        }
        p.text(Face::Body, line, Align::Left, &text[from..end], colour);
        from = end + 1;
        line = line.moved(0, h);
    }
}
