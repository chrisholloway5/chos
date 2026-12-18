//! Settings: theme, accent colour, size and wallpaper. Every choice takes effect
//! at once.

use crate::apps::{Act, Input};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, SCALES, Scale};
use crate::icon::Icon;
use crate::state::{NONE, SHIFT, State as Desktop};
use crate::theme::{ACCENTS, Look, Role, TINTS};
use crate::words;
use crate::words::Words;

#[repr(C)]
pub struct State {
    /// The group the keyboard changes.
    focus: u32,
    /// The choice the left button went down on, plus one. Zero for none.
    pressed: u32,
}

const THEME: u32 = 0;
const ACCENT: u32 = 1;
const SIZE: u32 = 2;
const WALLPAPER: u32 = 3;
const GROUPS: u32 = 4;

/// One of the choices: which group it belongs to, and its place in there.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Choice {
    group: u32,
    item: u32,
}

const fn items(group: u32) -> u32 {
    match group {
        THEME => 2,
        ACCENT => ACCENTS.len() as u32,
        SIZE => SCALES.len() as u32,
        _ => TINTS.len() as u32,
    }
}

const PAD: i32 = 24;
const TOP: i32 = 76;
const CARD: i32 = 76;
const GAP: i32 = 8;

pub fn height(scale: Scale) -> i32 {
    scale.px(TOP) + GROUPS as i32 * scale.px(CARD + GAP) + scale.px(PAD - GAP)
}

/// The card of one group, on a page that starts at 0, 0.
fn card(scale: Scale, width: i32, group: u32) -> Rect {
    let pad = scale.px(PAD);
    let y = scale.px(TOP) + group as i32 * scale.px(CARD + GAP);
    Rect::new(pad, y, width - 2 * pad, scale.px(CARD))
}

/// Where one choice is, on a page that starts at 0, 0.
fn control(scale: Scale, width: i32, choice: Choice) -> Rect {
    let card = card(scale, width, choice.group);
    let (w, h, gap) = match choice.group {
        THEME => (88, 32, 0),
        ACCENT => (28, 28, 8),
        SIZE => (72, 32, 0),
        _ => (60, 40, 8),
    };
    let (w, h, gap) = (scale.px(w), scale.px(h), scale.px(gap));
    let count = items(choice.group) as i32;
    let left = card.right() - scale.px(16) - count * w - (count - 1) * gap;
    Rect::new(left + choice.item as i32 * (w + gap), card.y + (card.h - h) / 2, w, h)
}

fn chosen(look: &Look, group: u32) -> u32 {
    match group {
        THEME => look.dark,
        ACCENT => look.accent,
        SIZE => look.scale,
        _ => look.tint,
    }
}

fn choose(state: &mut Desktop, choice: Choice) {
    match choice.group {
        THEME => state.look.dark = choice.item,
        ACCENT => state.look.accent = choice.item,
        SIZE => state.set_scale(choice.item),
        _ => state.look.tint = choice.item,
    }
}

pub fn start(state: &mut Desktop) {
    state.apps.settings.focus = 0;
    state.apps.settings.pressed = 0;
}

pub fn check(state: &State) -> Result<(), &'static str> {
    if state.focus < GROUPS { Ok(()) } else { Err("settings has an unknown focus") }
}

/// A number for the choice at a place on the page, or [`NONE`].
fn find(state: &Desktop, slot: u32, x: i32, y: i32) -> u32 {
    let width = state.body(slot).w;
    let mut group = 0;
    while group < GROUPS {
        let mut item = 0;
        while item < items(group) {
            if control(state.scale(), width, Choice { group, item }).contains(x, y) {
                return group << 8 | item;
            }
            item += 1;
        }
        group += 1;
    }
    NONE
}

pub fn event(state: &mut Desktop, slot: u32, input: &Input) {
    match input.act {
        Act::Press => {
            let found = find(state, slot, input.x, input.y);
            state.apps.settings.pressed = found.wrapping_add(1);
        }
        Act::Release => {
            let found = find(state, slot, input.x, input.y);
            let pressed = state.apps.settings.pressed;
            state.apps.settings.pressed = 0;
            if found != NONE && found + 1 == pressed {
                let choice = Choice { group: found >> 8, item: found & 0xff };
                state.apps.settings.focus = choice.group;
                choose(state, choice);
            }
        }
        Act::Key => key_down(state, slot, input.code),
        Act::Drag | Act::Char | Act::Menu => {}
    }
}

fn key_down(state: &mut Desktop, slot: u32, code: u32) {
    let group = state.apps.settings.focus;
    let item = chosen(&state.look, group);
    let last = items(group) - 1;
    match code {
        key::LEFT if item > 0 => choose(state, Choice { group, item: item - 1 }),
        key::RIGHT if item < last => choose(state, Choice { group, item: item + 1 }),
        key::TAB | key::DOWN | key::UP => {
            let back = code == key::UP || code == key::TAB && state.held & SHIFT != 0;
            let step = if back { GROUPS - 1 } else { 1 };
            state.apps.settings.focus = (group + step) % GROUPS;
        }
        _ => return,
    }
    // Keep the group that is being changed in view.
    let card = card(state.scale(), state.body(slot).w, state.apps.settings.focus);
    state.scroll_to(slot, card.inset(-state.px(12)));
}

pub fn draw(state: &Desktop, slot: u32, page: Rect, p: &mut Painter) {
    let look = state.look;
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let pad = p.px(PAD);
    let heading = Rect::new(page.x + pad, page.y + p.px(20), page.w - 2 * pad, p.px(40));
    p.text(Face::Title, heading, Align::Left, words!("Personalise"), text);

    let focused = state.by_keyboard != 0 && state.active == slot;
    let mut group = 0;
    while group < GROUPS {
        let card = card(p.scale, page.w, group).moved(page.x, page.y);
        p.fill(card, p.px(8), p.colour(Role::Card));
        p.outline(card, p.px(8), 1.0, p.colour(Role::Outline));

        let (name, about): (Words, Words) = match group {
            THEME => {
                (words!("Theme"), if look.dark != 0 { words!("Dark") } else { words!("Light") })
            }
            ACCENT => (words!("Accent colour"), ACCENTS[look.accent as usize].name),
            SIZE => (words!("Size of everything"), words!("Text, buttons and windows")),
            _ => (words!("Wallpaper"), TINTS[look.tint as usize].name),
        };
        let first = control(p.scale, page.w, Choice { group, item: 0 }).moved(page.x, page.y);
        let left = card.x + p.px(16);
        let label = Rect::new(left, card.y + p.px(16), first.x - left - p.px(12), p.px(22));
        p.text(Face::Strong, label, Align::Left, name, text);
        p.text(Face::Caption, label.moved(0, label.h), Align::Left, about, quiet);

        if group == THEME || group == SIZE {
            // One box around all the choices of the group.
            let all = Rect { w: first.w * items(group) as i32, ..first }.inset(-p.px(2));
            p.fill(all, p.px(7), p.colour(Role::Page));
            p.outline(all, p.px(7), 1.0, p.colour(Role::Outline));
        }
        let mut item = 0;
        while item < items(group) {
            let choice = Choice { group, item };
            let place = control(p.scale, page.w, choice).moved(page.x, page.y);
            let on = chosen(&look, group) == item;
            draw_choice(choice, place, on, p);
            if on && focused && state.apps.settings.focus == group {
                let round = if group == ACCENT { place.h / 2 + p.px(4) } else { p.px(9) };
                p.outline(place.inset(-p.px(4)), round, p.px(2) as f32, text);
            }
            item += 1;
        }
        group += 1;
    }
}

fn draw_choice(choice: Choice, place: Rect, on: bool, p: &mut Painter) {
    let hovered = p.over(&place);
    let round = if choice.group == ACCENT { place.h / 2 } else { p.px(5) };
    match choice.group {
        THEME | SIZE => {
            let mut label = crate::draw::Line::EMPTY;
            if choice.group == SIZE {
                label.number(SCALES[choice.item as usize] as u32, 1);
                label.add(words!("%"));
            } else {
                label.add(if choice.item == 0 { words!("Light") } else { words!("Dark") });
            }
            let ink = if on { p.look.on_accent() } else { p.colour(Role::Text) };
            if on {
                p.fill(place, round, p.look.accent());
            } else if hovered {
                p.fill(place, round, p.colour(Role::Hover));
            }
            p.text(Face::Body, place, Align::Middle, label.bytes(), ink);
        }
        ACCENT => {
            p.fill(place, round, p.look.accent_number(choice.item));
            if on {
                let size = place.h * 5 / 8;
                p.icon(Icon::Tick, place.middle(size, size), 3.0, p.look.on_accent());
            }
        }
        _ => {
            p.scene(place, round, choice.item);
            if on {
                // The tick sits on a spot of its own, so that it shows on any picture.
                let size = p.px(18);
                let spot = place.middle(size, size);
                p.fill(spot, size / 2, p.look.accent());
                p.icon(Icon::Tick, spot.inset(p.px(3)), 3.4, p.look.on_accent());
                p.outline(place, round, p.px(2) as f32, p.look.accent());
            }
        }
    }
    if hovered && !on && (choice.group == ACCENT || choice.group == WALLPAPER) {
        p.outline(place.inset(-p.px(3)), round + p.px(3), p.px(1) as f32, p.colour(Role::Quiet));
    }
}
