//! Choosing what to take a picture of, on a picture of the screen that stands still.
//!
//! With the mouse: drag over an area, or click a window. With the keyboard: the arrow keys move
//! the cross, Enter puts the first corner there and then the second one.

use super::{AREA, THIS_WINDOW, WHOLE, WINDOW, what_name};
use crate::control::{CHOSEN, Label, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::{Event, Kind, key};
use crate::font::Face;
use crate::geom::{Rect, limit, max, min};
use crate::icon::Icon;
use crate::pictures;
use crate::state::{CTRL, NONE, Popup, SHIFT, Spot, State as Desktop, Target};
use crate::theme::{Role, WHITE};
use crate::words;
use crate::words::Words;

/// The parts on top. The first three are the choices, plus one.
const STOP: u32 = 4;

/// An area this small was only a click.
const LEAST: i32 = 3;

#[repr(C)]
pub struct Snip {
    /// What is chosen: an area, a window or the whole screen.
    what: u32,
    /// The cross, and the corner where the area starts.
    at: [i32; 2],
    from: [i32; 2],
    /// 1 if the first corner is set, 2 while the mouse drags.
    marked: u32,
    /// The window that would be taken, or [`NONE`].
    under: u32,
    /// 1 while the left button is down, and the part it went down on, or zero.
    down: u32,
    pressed: u32,
}

/// The picture of the screen is there.
pub fn start(state: &mut Desktop, what: u32) {
    let at = [state.pointer_x, state.pointer_y];
    state.cancel_drag();
    state.popup = Popup::Snip;
    state.changed = 1;
    let me = &mut state.apps.screenshot.snip;
    *me = Snip { what, at, from: at, marked: 0, under: NONE, down: 0, pressed: 0 };
    look_under(state);
}

fn at_window(state: &Desktop, [x, y]: [i32; 2]) -> u32 {
    let mut i = state.count;
    while i > 0 {
        i -= 1;
        let slot = state.order[i as usize];
        if state.shows(slot) && state.window(slot).area.contains(x, y) {
            return slot;
        }
    }
    NONE
}

fn look_under(state: &mut Desktop) {
    let under = at_window(state, state.apps.screenshot.snip.at);
    state.apps.screenshot.snip.under = under;
}

fn screen(state: &Desktop) -> Rect {
    Rect::new(0, 0, state.screen_w, state.screen_h)
}

/// The part of the screen that would be taken now. Empty if there is none yet.
fn area(state: &Desktop) -> Rect {
    let me = &state.apps.screenshot.snip;
    match me.what {
        WHOLE => screen(state),
        WINDOW if me.under != NONE => state.window(me.under).area.meet(&screen(state)),
        AREA if me.marked != 0 => {
            let (x, y) = (min(me.at[0], me.from[0]), min(me.at[1], me.from[1]));
            let (right, bottom) = (max(me.at[0], me.from[0]), max(me.at[1], me.from[1]));
            Rect::new(x, y, right - x + 1, bottom - y + 1)
        }
        _ => Rect::default(),
    }
}

/// Everything that happens while choosing. Returns false if it is for the desktop.
pub fn event(state: &mut Desktop, e: &Event) -> bool {
    if matches!(e.kind, Kind::Move | Kind::Down | Kind::Up) {
        state.pointer_x = limit(e.x, 0, state.screen_w - 1);
        state.pointer_y = limit(e.y, 0, state.screen_h - 1);
        let at = [state.pointer_x, state.pointer_y];
        let me = &mut state.apps.screenshot.snip;
        // The button goes down where the mouse is, also if it is the keyboard's turn.
        me.at = at;
        look_under(state);
    }
    match e.kind {
        Kind::Move | Kind::Wheel => {}
        Kind::Down if e.code == 0 => {
            state.by_keyboard = 0;
            let on = state.hit(state.pointer_x, state.pointer_y);
            let me = &mut state.apps.screenshot.snip;
            me.down = 1;
            me.pressed = on.edges;
            if on.edges == 0 && me.what == AREA {
                me.from = me.at;
                me.marked = 2;
            }
        }
        Kind::Up if e.code == 0 => released(state),
        Kind::Up if e.code == 1 => super::cancel(state),
        Kind::Char if e.code == ' ' as u32 => enter(state),
        Kind::KeyDown if !matches!(e.code, key::CTRL | key::SHIFT | key::ALT | key::SUPER) => {
            state.by_keyboard = 1;
            press_key(state, e.code);
        }
        Kind::Down | Kind::Up | Kind::Char => {}
        _ => return false,
    }
    true
}

fn released(state: &mut Desktop) {
    let on = state.hit(state.pointer_x, state.pointer_y);
    let me = &mut state.apps.screenshot.snip;
    let (down, pressed) = (me.down, me.pressed);
    me.down = 0;
    me.pressed = 0;
    if down == 0 {
        return;
    }
    if pressed != 0 {
        if on.edges == pressed {
            press(state, pressed);
        }
        return;
    }
    if me.what != AREA {
        return choose(state);
    }
    let area = area(state);
    if area.w > LEAST || area.h > LEAST {
        choose(state);
    } else {
        state.apps.screenshot.snip.marked = 0;
    }
}

fn press(state: &mut Desktop, id: u32) {
    if id == STOP {
        return super::cancel(state);
    }
    set_what(state, id - 1);
    if id - 1 == WHOLE {
        choose(state);
    }
}

fn set_what(state: &mut Desktop, what: u32) {
    state.apps.screenshot.snip.what = what;
    state.apps.screenshot.snip.marked = 0;
    look_under(state);
}

/// Takes what is marked.
fn choose(state: &mut Desktop) {
    let area = area(state);
    let me = &state.apps.screenshot;
    let (number, slot) = (me.screen.wrapping_sub(1), me.snip.under);
    if area.w == 0 || number == NONE {
        return;
    }
    if me.snip.what != WINDOW {
        return super::finish(state, number, area);
    }
    // Something may cover a part of it, so it comes to the front for another picture.
    let from_window = me.from_window;
    state.apps.screenshot.from_window = 0;
    super::cancel(state);
    state.focus(slot);
    state.apps.screenshot.from_window = from_window;
    super::ask(state, THIS_WINDOW, slot);
}

fn enter(state: &mut Desktop) {
    let me = &mut state.apps.screenshot.snip;
    if me.what == AREA && me.marked == 0 {
        me.from = me.at;
        me.marked = 1;
    } else {
        choose(state);
    }
}

fn press_key(state: &mut Desktop, code: u32) {
    let what = state.apps.screenshot.snip.what;
    let back = state.held & SHIFT != 0;
    match code {
        key::ESCAPE => super::cancel(state),
        key::ENTER => enter(state),
        key::TAB => set_what(state, (what + if back { 2 } else { 1 }) % 3),
        key::LEFT | key::RIGHT | key::UP | key::DOWN if what == WINDOW => {
            next_window(state, matches!(code, key::LEFT | key::UP));
        }
        key::LEFT => step(state, -1, 0),
        key::RIGHT => step(state, 1, 0),
        key::UP => step(state, 0, -1),
        key::DOWN => step(state, 0, 1),
        _ => {}
    }
}

/// Moves the cross. Small steps with Ctrl, and large ones with Shift.
fn step(state: &mut Desktop, x: i32, y: i32) {
    let by = match state.held & (CTRL | SHIFT) {
        0 => state.px(10),
        CTRL => 1,
        _ => state.px(50),
    };
    let (w, h) = (state.screen_w, state.screen_h);
    let me = &mut state.apps.screenshot.snip;
    me.at = [limit(me.at[0] + x * by, 0, w - 1), limit(me.at[1] + y * by, 0, h - 1)];
}

/// Goes through the windows from front to back, or the other way.
fn next_window(state: &mut Desktop, back: bool) {
    let count = state.count;
    let under = state.apps.screenshot.snip.under;
    let mut place = 0;
    while place < count && state.order[place as usize] != under {
        place += 1;
    }
    let mut tries = 0;
    while tries < count {
        place = if back {
            if place + 1 < count { place + 1 } else { 0 }
        } else if place == 0 {
            count - 1
        } else {
            place - 1
        };
        let slot = state.order[place as usize];
        if state.shows(slot) {
            state.apps.screenshot.snip.under = slot;
            return;
        }
        tries += 1;
    }
}

// ---- What is on the screen ----

fn panel(state: &Desktop) -> Rect {
    let w = min(state.px(440), state.screen_w - state.px(16));
    Rect::new((state.screen_w - w) / 2, state.px(12), w, state.px(76))
}

fn hint(state: &Desktop) -> Words {
    let me = &state.apps.screenshot.snip;
    match me.what {
        WINDOW if me.under == NONE => words!("There is no window here. Point at one."),
        WINDOW => words!("Click a window, or use the arrow keys and Enter."),
        WHOLE => words!("Click anywhere or press Enter."),
        _ if me.marked == 1 => words!("Move to the other corner and press Enter."),
        _ => words!("Drag over an area, or use the arrow keys and Enter."),
    }
}

fn target(id: u32) -> Target {
    Target { spot: Spot::Snip, index: 0, edges: id }
}

/// The only things on the screen that can be used now.
pub fn parts(state: &Desktop, ui: &mut Ui) {
    let me = &state.apps.screenshot.snip;
    let whole = Part::at(target(0), Widget::Picture, screen(state));
    if !ui.open(whole, words!("Choose what to take a picture of")) {
        return;
    }
    // While the mouse drags, the panel must not be in its way.
    if me.marked != 2 {
        controls(state, ui);
    }
    if ui.reads() {
        let mut about = Label::new();
        let area = area(state);
        if area.w > 0 {
            place_words(&area, &mut about);
        } else {
            about.add(b"nothing yet");
        }
        ui.add_with(Part::at(target(5), Widget::Note, area), b"Marked", about.bytes());
        ui.add(Part::at(target(6), Widget::Note, panel(state)), hint(state));
    }
    ui.close();
}

fn controls(state: &Desktop, ui: &mut Ui) {
    let (pad, panel) = (state.px(8), panel(state));
    let row = Rect { x: panel.x + pad, y: panel.y + pad, w: panel.w - 2 * pad, h: state.px(32) };
    let stop = Rect { x: row.right() - state.px(36), w: state.px(36), ..row };
    let w = (row.w - stop.w - pad) / 3;
    let mut what = AREA;
    while what <= WHOLE {
        let area = Rect { x: row.x + what as i32 * w, w, ..row };
        let part = Part::at(target(what + 1), Widget::Option, area);
        let chosen = state.apps.screenshot.snip.what == what;
        ui.add(part.when(chosen, CHOSEN), what_name(what));
        what += 1;
    }
    let part = Part::at(target(STOP), Widget::Button, stop);
    ui.add(part.icon(Icon::Cross), words!("Stop"));
}

/// Such as `300 × 200 at 40, 50`.
fn place_words(area: &Rect, out: &mut Label) {
    pictures::say_size(area.w, area.h, out);
    out.add(b" at ");
    out.number(area.x as u64);
    out.add(b", ");
    out.number(area.y as u64);
}

pub fn draw(state: &Desktop, p: &mut Painter) {
    const DIM: u32 = 0x66000000;
    let me = &state.apps.screenshot;
    let (whole, area) = (screen(state), area(state));
    p.picture(whole, 0, me.screen.wrapping_sub(1));
    if area.w == 0 {
        p.fill(whole, 0, DIM);
    } else {
        let below = whole.h - area.bottom();
        p.fill(Rect { h: area.y, ..whole }, 0, DIM);
        p.fill(Rect { y: area.bottom(), h: below, ..whole }, 0, DIM);
        p.fill(Rect { x: 0, w: area.x, ..area }, 0, DIM);
        p.fill(Rect { x: area.right(), w: whole.w - area.right(), ..area }, 0, DIM);
        p.outline(area.inset(-p.px(1)), 0, p.px(2) as f32, p.look.accent());
        size_tag(&whole, &area, p);
    }
    if me.snip.marked != 2 {
        let panel = panel(state);
        p.shadow(panel.moved(0, p.px(4)), p.px(8), p.px(20), p.colour(Role::Shadow));
        p.fill(panel, p.px(8), p.colour(Role::Page));
        p.outline(panel, p.px(8), 1.0, p.colour(Role::Edge));
        let line = Rect { y: panel.y + p.px(44), h: p.px(28), ..panel };
        let ink = p.colour(Role::Quiet);
        p.text(Face::Caption, line.inset(p.px(4)), Align::Middle, hint(state), ink);
        p.mouse = [state.pointer_x, state.pointer_y];
        controls(state, &mut Ui::paint(p, me.snip.pressed));
    }
    let on = state.hit(state.pointer_x, state.pointer_y);
    if me.snip.what != AREA || on.edges != 0 && state.by_keyboard == 0 {
        p.arrow(state.pointer_x, state.pointer_y, state.pointer_size());
    } else {
        cross(me.snip.at, state.pointer_size(), p);
    }
}

/// How large the area is, above it or else inside it.
fn size_tag(whole: &Rect, area: &Rect, p: &mut Painter) {
    let mut words = Label::new();
    pictures::say_size(area.w, area.h, &mut words);
    let (w, h, gap) = (p.width(Face::Caption, words.bytes()) + p.px(16), p.px(24), p.px(6));
    let y = if area.y >= h + gap { area.y - h - gap } else { area.y + gap };
    let tag = Rect::new(limit(area.x, 0, whole.w - w), min(y, whole.h - h), w, h);
    p.fill(tag, p.px(4), 0xd0202020);
    p.text(Face::Caption, tag, Align::Middle, words.bytes(), WHITE);
}

/// `percent` is how large it is at 100%.
fn cross([x, y]: [i32; 2], percent: i32, p: &mut Painter) {
    let (long, thin) = (p.px(12 * percent) / 100, max(p.px(percent) / 100, 1));
    let lines = |out: i32| {
        [
            Rect::new(x - long - out, y - out, 2 * long + thin + 2 * out, thin + 2 * out),
            Rect::new(x - out, y - long - out, thin + 2 * out, 2 * long + thin + 2 * out),
        ]
    };
    let (dark, light) = (lines(1), lines(0));
    p.fill(dark[0], 0, 0xc0000000);
    p.fill(dark[1], 0, 0xc0000000);
    p.fill(light[0], 0, WHITE);
    p.fill(light[1], 0, WHITE);
}
