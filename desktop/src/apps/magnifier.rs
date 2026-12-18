//! Magnifier: shows what is around the pointer or the typing mark, up to eight times as large.
//!
//! It stays on top and looks through itself: the part that it shows comes from the same
//! shapes as the rest of the picture, without its own. See `Lens` in `list.rs`. That makes it
//! as quick as the screen itself, and it can never show itself in itself.

use crate::apps::{App, Group, Program};
use crate::control::{Label, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max};
use crate::icon::Icon;
use crate::state::{NONE, State as Desktop, WINDOWS};
use crate::theme::Role;
use crate::words;
use crate::words::Words;

// The numbers of its parts.
const ZOOM: u32 = 1;
const VIEW: u32 = 2;

/// The smallest and the largest zoom.
const LEAST: i32 = 2;
const MOST: i32 = 8;

/// What it remembers. All zero bytes must be a valid start.
#[repr(C)]
pub struct State {
    /// How many times as large, less [`LEAST`].
    zoom: i32,
    /// 1 if the keyboard was used last, so that the typing mark matters and not the pointer.
    typing: u32,
}

pub type Memory = State;

pub struct This;

impl Program for This {
    const APP: App = App::Magnifier;
    const NAME: Words = words!("Magnifier");
    const WORDS: Words = words!("zoom enlarge lens larger");
    const GROUP: Group = Group::Ease;
    const ICON: Icon = Icon::Magnifier;
    const SIZE: [i32; 2] = [560, 360];
    const SMALLEST: [i32; 2] = [260, 200];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const ON_TOP: bool = true;
    const TAKES_KEYS: bool = false;

    /// It opens in the corner at the top on the right, where little is in its way.
    fn start(state: &mut Desktop, slot: u32) {
        let gap = state.px(12);
        let area = state.window(slot).area;
        let area = Rect { x: max(state.work().w - area.w - gap, 0), y: gap, ..area };
        let area = state.keep_reachable(App::Magnifier, area);
        let window = state.window_mut(slot);
        window.area = area;
        window.free = area;
    }

    fn parts(state: &Desktop, _slot: u32, body: Rect, ui: &mut Ui) {
        let scale = state.scale();
        let now = zoom(state);
        let mut about = Label::new();
        about.number(now as u64 * 100);
        about.push(b'%');
        let part = Part::new(Widget::Number, ZOOM, control(scale, body));
        ui.add_with(part.value(now, LEAST, MOST, 1), b"Zoom", about.bytes());
        let view = Part::new(Widget::Note, VIEW, view(scale, body)).with(OWN);
        ui.add(view, words!("What is around the pointer or the typing mark, enlarged"));
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        let view = view(p.scale, body);
        // The lens comes in place of this, but not in the small copies of the window.
        p.fill(view, 0, p.colour(Role::Card));
        p.outline(view.inset(-1), 0, 1.0, p.colour(Role::Outline));
        let control = control(p.scale, body);
        let x = control.right() + p.px(12);
        let hint = Rect { x, w: body.right() - p.px(8) - x, ..control };
        let words = words!("Win+Plus and Win+Minus. Win+Esc closes it.");
        // All of it or nothing, because half a hint helps nobody.
        if p.width(Face::Caption, words) <= hint.w {
            p.text(Face::Caption, hint, Align::Left, words, p.colour(Role::Quiet));
        }
        super::paint_parts::<This>(state, slot, body, p);
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if id == ZOOM {
            set_zoom(state, value);
        }
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let right = matches!(zoom(state), LEAST..=MOST);
        if right { Ok(()) } else { Err("Magnifier enlarges too much") }
    }
}

fn zoom(state: &Desktop) -> i32 {
    state.apps.magnifier.zoom + LEAST
}

fn set_zoom(state: &mut Desktop, zoom: i32) {
    state.apps.magnifier.zoom = limit(zoom, LEAST, MOST) - LEAST;
}

// ---- Where things are ----

fn control(scale: Scale, body: Rect) -> Rect {
    Rect::new(body.x + scale.px(8), body.y + scale.px(4), scale.px(140), scale.px(32))
}

fn view(scale: Scale, body: Rect) -> Rect {
    let (pad, top) = (scale.px(8), scale.px(40));
    let (w, h) = (body.w - 2 * pad, body.h - top - pad);
    Rect::new(body.x + pad, body.y + top, max(w, 0), max(h, 0))
}

// ---- The lens ----

/// Its window was just drawn, and is made of the shapes from `first` on.
pub fn put_lens(state: &Desktop, slot: u32, first: u32, p: &mut Painter) {
    p.lens(view(state.scale(), state.body(slot)), zoom(state), first);
}

/// Everything was drawn, so it is known where the typing mark is. Points the lens at that or
/// at the pointer.
pub fn aim(state: &Desktop, p: &mut Painter) {
    let pointer = [state.pointer_x, state.pointer_y];
    p.aim_lens(if state.apps.magnifier.typing != 0 {
        p.mark().unwrap_or(pointer)
    } else {
        pointer
    });
}

/// The pointer moved, or a key went down.
pub fn follow(state: &mut Desktop, typing: bool) {
    state.apps.magnifier.typing = typing as u32;
}

// ---- The shortcuts ----

/// Its window, or [`NONE`].
fn find(state: &Desktop) -> u32 {
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.window(slot).open != 0 && matches!(state.window(slot).app, App::Magnifier) {
            return slot;
        }
        slot += 1;
    }
    NONE
}

/// Enlarges more, or less. The first time, it only opens.
pub fn nudge(state: &mut Desktop, by: i32) {
    let slot = find(state);
    if slot != NONE && state.shows(slot) {
        set_zoom(state, zoom(state) + by);
    } else if by > 0 {
        state.open(App::Magnifier);
    }
}

pub fn put_away(state: &mut Desktop) {
    let slot = find(state);
    if slot != NONE {
        state.close(slot);
    }
}
