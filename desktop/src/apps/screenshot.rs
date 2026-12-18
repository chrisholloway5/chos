//! Screenshot: takes a picture of the whole screen, of one window, or of any area of it.
//!
//! The processor hands over a clean picture of the screen when it is asked for one, see
//! [`Desktop::screen_is_ready`]. For an area or a window, that picture then stays still on the
//! screen while the owner chooses, see `snip.rs`.
//!
//! The shortcuts work without its window. What they take goes to the clipboard, and a
//! notification says so and opens the window.

pub mod snip;

use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, Program, paint};
use crate::control::{CHOSEN, Label, MAIN, OFF, OWN, PASS, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, max};
use crate::icon::Icon;
use crate::pictures::FOR_SHOT;
use crate::state::{CTRL, NONE, Popup, State as Desktop, WINDOWS};
use crate::theme::Role;
use crate::toolbar::{self, Tool};
use crate::words;
use crate::words::Words;

// What to take a picture of.
pub const AREA: u32 = 0;
pub const WINDOW: u32 = 1;
pub const WHOLE: u32 = 2;
/// A window that is known already.
const THIS_WINDOW: u32 = 3;

// The numbers of its parts. The first three are the choices above, plus one.
const DELAY: u32 = 4;
const NEW: u32 = 5;
const COPY: u32 = 6;
const SAVE: u32 = 7;
const EDIT: u32 = 8;
const VIEW: u32 = 9;

/// The choices of the delay, in seconds.
const DELAYS: [u32; 4] = [0, 3, 5, 10];

/// What it remembers. All zero bytes must be a valid start.
#[repr(C)]
pub struct State {
    /// What the window offers to take, and how long it waits before that, as a place in
    /// [`DELAYS`].
    how: u32,
    delay: u32,
    /// The seconds that are left, or zero if it is not counting.
    left: u32,
    /// 1 while it waits for a picture of the screen, what of, and which window.
    wants: u32,
    what: u32,
    about: u32,
    /// 1 if the window asked for it. It is out of the way until the picture is taken.
    from_window: u32,
    /// The last picture it took, plus one, or zero.
    shot: u32,
    /// The whole screen while the owner chooses a part of it, plus one, or zero.
    screen: u32,
    snip: snip::Snip,
    message: Text<120>,
}

/// There is only one window of it, and the shortcuts use the same memory.
pub type Memory = State;

pub struct This;

impl Program for This {
    const APP: App = App::Screenshot;
    const NAME: Words = words!("Screenshot");
    const WORDS: Words = words!("snip capture screen picture grab");
    const GROUP: Group = Group::Pictures;
    const ICON: Icon = Icon::Screenshot;
    const SIZE: [i32; 2] = [680, 500];
    const SMALLEST: [i32; 2] = [420, 320];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;

    fn start(state: &mut Desktop, _slot: u32) {
        // The last picture stays, because a notification may have opened the window for it.
        state.apps.screenshot.left = 0;
    }

    fn parts(state: &Desktop, _slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        match id {
            1..=3 => state.apps.screenshot.how = id - 1,
            NEW => begin(state, slot),
            COPY => {
                let number = shot(state);
                let done = state.copy_to_clipboard(number, state.picture(number));
                let text = if done { COPIED } else { NO_ROOM };
                state.apps.screenshot.message.set(text.bytes());
            }
            SAVE => save(state),
            EDIT => paint::open_copy(state, shot(state)),
            _ => {}
        }
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if id == DELAY && (value as u32) < DELAYS.len() as u32 {
            state.apps.screenshot.delay = value as u32;
        }
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        if id == DELAY { DELAYS.len() as u32 } else { 0 }
    }

    fn option(_state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        delay_words(number, out);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        if !matches!(input.act, Act::Key) {
            return;
        }
        let ctrl = state.held & CTRL != 0;
        let seen = shot(state) != NONE;
        match input.code {
            key::ENTER => begin(state, slot),
            key::ESCAPE => state.apps.screenshot.left = 0,
            _ if !ctrl => {}
            code if code == b'N' as u32 => begin(state, slot),
            code if code == b'C' as u32 && seen => This::press(state, slot, COPY),
            code if code == b'S' as u32 && seen => This::press(state, slot, SAVE),
            _ => {}
        }
    }

    /// Another second is over.
    fn wake(state: &mut Desktop, slot: u32) {
        if state.apps.screenshot.left == 0 {
            return;
        }
        state.changed = 1;
        state.apps.screenshot.left -= 1;
        if state.apps.screenshot.left > 0 {
            state.wake_in(slot, 1000);
        } else {
            hide_and_ask(state, slot);
        }
    }

    fn closed(state: &mut Desktop, _slot: u32) {
        let old = shot(state);
        state.close_picture(old);
        let me = &mut state.apps.screenshot;
        me.shot = 0;
        me.left = 0;
        me.message.clear();
        // What was asked for already goes to the clipboard.
        me.from_window = 0;
    }
}

const COPIED: Words = words!("Copied. Paint can paste it.");
const NO_ROOM: Words = words!("There is no room for another picture. Close one first.");

/// Its part of [`Desktop::check`], which matters also when there is no window.
pub fn check(state: &Desktop) -> Result<(), &'static str> {
    let me = &state.apps.screenshot;
    if me.shot != 0 && state.picture(me.shot - 1).w == 0 {
        return Err("Screenshot shows a picture that is gone");
    }
    let choosing = matches!(state.popup, Popup::Snip);
    if choosing != (me.screen != 0) || choosing && state.picture(me.screen - 1).w == 0 {
        return Err("there is nothing to choose an area of");
    }
    if me.how > WHOLE || me.delay as usize >= DELAYS.len() {
        return Err("Screenshot has a wrong choice");
    }
    Ok(())
}

/// The last picture, or [`NONE`].
fn shot(state: &Desktop) -> u32 {
    state.apps.screenshot.shot.wrapping_sub(1)
}

// ---- Taking a picture ----

/// The button in the window: starts counting, or stops it.
fn begin(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.screenshot;
    me.message.clear();
    if me.left > 0 {
        me.left = 0;
        return;
    }
    me.left = DELAYS[me.delay as usize % DELAYS.len()];
    if me.left > 0 {
        state.wake_in(slot, 1000);
    } else {
        hide_and_ask(state, slot);
    }
}

fn hide_and_ask(state: &mut Desktop, slot: u32) {
    if state.apps.screenshot.wants != 0 || matches!(state.popup, Popup::Snip) {
        return;
    }
    state.minimise(slot);
    state.apps.screenshot.from_window = 1;
    ask(state, state.apps.screenshot.how, NONE);
}

/// One of the shortcuts. `what` is [`AREA`], [`WINDOW`] or [`WHOLE`].
pub fn take(state: &mut Desktop, what: u32) {
    if state.apps.screenshot.wants == 0 && !matches!(state.popup, Popup::Snip) {
        state.apps.screenshot.from_window = 0;
        ask(state, what, NONE);
    }
}

/// The same for the window in use.
pub fn take_active(state: &mut Desktop) {
    let slot = state.active;
    if slot == NONE {
        state.notice(b"No window is in use.");
    } else if state.apps.screenshot.wants == 0 && !matches!(state.popup, Popup::Snip) {
        state.apps.screenshot.from_window = 0;
        ask(state, THIS_WINDOW, slot);
    }
}

fn ask(state: &mut Desktop, what: u32, about: u32) {
    let me = &mut state.apps.screenshot;
    me.wants = 1;
    me.what = what;
    me.about = about;
    state.pictures.wants_screen |= FOR_SHOT;
    state.changed = 1;
}

/// A clean picture of the whole screen is there, or [`NONE`] if there is no room for it.
pub fn screen_is_ready(state: &mut Desktop, number: u32) {
    let me = &mut state.apps.screenshot;
    let (what, about) = (me.what, me.about);
    me.wants = 0;
    if number == NONE {
        state.notice(NO_ROOM.bytes());
        return come_back(state);
    }
    match what {
        WHOLE => finish(state, number, state.picture(number)),
        THIS_WINDOW => {
            let there = about != NONE && state.shows(about);
            let area = if there { state.window(about).area } else { Rect::default() };
            finish(state, number, area.meet(&state.picture(number)));
        }
        _ => {
            state.apps.screenshot.screen = number + 1;
            snip::start(state, what);
        }
    }
}

/// Keeps an area of the picture of the screen, and shows it or says where it is. If it is
/// empty, the window has gone.
fn finish(state: &mut Desktop, screen: u32, area: Rect) {
    state.apps.screenshot.screen = 0;
    if matches!(state.popup, Popup::Snip) {
        state.popup = Popup::None;
    }
    // Not before its copies are made.
    state.pictures.passing = screen + 1;
    if area.w <= 0 || area.h <= 0 {
        state.notice(b"There was nothing to take a picture of.");
        return come_back(state);
    }
    let new = state.keep_copy(screen, area);
    if new == NONE {
        state.notice(NO_ROOM.bytes());
        return come_back(state);
    }
    let old = shot(state);
    state.close_picture(old);
    state.apps.screenshot.shot = new + 1;
    let copied = state.copy_to_clipboard(screen, area);
    let me = &mut state.apps.screenshot;
    me.message.set(if copied { b"Copied, but not in a file yet." } else { b"Not in a file yet." });
    if me.from_window == 0 {
        let text: &[u8] = b"Click here to save or change it.";
        let title: &[u8] = if copied { b"Screenshot copied" } else { b"Screenshot taken" };
        state.notify(App::Screenshot, title, text);
    }
    come_back(state);
}

/// Nothing was chosen.
fn cancel(state: &mut Desktop) {
    let screen = state.apps.screenshot.screen.wrapping_sub(1);
    state.apps.screenshot.screen = 0;
    if matches!(state.popup, Popup::Snip) {
        state.popup = Popup::None;
    }
    state.close_picture(screen);
    come_back(state);
}

/// Shows the window again, if it was put out of the way for this.
fn come_back(state: &mut Desktop) {
    state.changed = 1;
    if state.apps.screenshot.from_window == 0 {
        return;
    }
    state.apps.screenshot.from_window = 0;
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        let window = state.window(slot);
        if window.open != 0 && matches!(window.app, App::Screenshot) {
            state.focus(slot);
        }
        slot += 1;
    }
}

/// Called after every event. If something else has closed the choosing, the picture of the
/// screen goes away too.
pub fn settle(state: &mut Desktop) {
    if state.apps.screenshot.screen != 0 && !matches!(state.popup, Popup::Snip) {
        cancel(state);
    }
}

fn save(state: &mut Desktop) {
    let mut name = Text::<64>::new();
    let saved = state.save_new(shot(state), &mut name);
    let message = &mut state.apps.screenshot.message;
    match saved {
        Ok(()) => {
            message.set(name.bytes());
            message.add(b" saved in Pictures. Shutting down erases all files.");
        }
        Err(error) => message.set(error),
    }
}

// ---- Its window ----

struct Plan {
    /// The three choices share this.
    choices: Rect,
    delay: Rect,
    new: Rect,
    tools: Rect,
    view: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let (pad, gap, row) = (scale.px(12), scale.px(8), scale.px(32));
    let (delay, new) = (scale.px(124), scale.px(104));
    let first = Rect::new(body.x + pad, body.y + pad, body.w - 2 * pad, row);
    let wide = first.w - delay - new - 2 * gap;
    // In a narrow window, they take two rows.
    let narrow = wide < scale.px(330);
    let second = if narrow { first.moved(0, row + gap) } else { first };
    let choices = Rect { w: if narrow { first.w } else { scale.px(330) }, ..first };
    let new = Rect { x: second.right() - new, w: new, ..second };
    let tools = Rect::new(body.x + scale.px(6), second.bottom() + gap, body.w - pad, row);
    let foot = Rect::new(body.x, body.bottom() - scale.px(26), body.w, scale.px(26));
    let top = tools.bottom() + scale.px(4);
    Plan {
        choices,
        delay: Rect { x: new.x - gap - delay, w: delay, ..second },
        new,
        tools,
        view: Rect::new(body.x, top, body.w, max(foot.y - top, 0)),
        foot,
    }
}

pub const fn what_name(what: u32) -> Words {
    match what {
        AREA => words!("Area"),
        WINDOW => words!("One window"),
        _ => words!("Whole screen"),
    }
}

fn delay_words(number: u32, out: &mut Label) {
    let seconds = DELAYS[number as usize % DELAYS.len()];
    if seconds == 0 {
        out.add(b"No delay");
    } else {
        out.number(seconds as u64);
        out.add(b" seconds");
    }
}

fn tools(state: &Desktop) -> [Tool; 3] {
    let seen = shot(state) != NONE;
    [
        Tool::new(COPY, Icon::Copy, words!("Copy"), seen).named(),
        Tool::new(SAVE, Icon::Save, words!("Save in Pictures"), seen).named(),
        Tool::new(EDIT, Icon::Brush, words!("Edit in Paint"), seen).named(),
    ]
}

fn parts(state: &Desktop, body: Rect, ui: &mut Ui) {
    let me = &state.apps.screenshot;
    let plan = plan(state.scale(), body);
    let counting = me.left > 0;
    let mut what = AREA;
    while what <= WHOLE {
        let w = plan.choices.w / 3;
        let area = Rect { x: plan.choices.x + what as i32 * w, w, ..plan.choices };
        let part = Part::new(Widget::Option, what + 1, area);
        let part = part.when(what == me.how, CHOSEN).when(what != me.how, PASS);
        ui.add_with(part.when(counting, OFF), what_name(what).bytes(), b"what to take");
        what += 1;
    }
    let mut delay = Label::new();
    delay_words(me.delay, &mut delay);
    let part = Part::new(Widget::Choice, DELAY, plan.delay);
    let part = part.value(me.delay as i32, 0, DELAYS.len() as i32 - 1, 1);
    ui.add_with(part.when(counting, OFF), b"Delay", delay.bytes());
    let name = if counting { words!("Stop") } else { words!("New") };
    ui.add(Part::new(Widget::Button, NEW, plan.new).with(MAIN), name);
    toolbar::parts(state, plan.tools, &tools(state), ui);

    let mut about = Label::new();
    if ui.reads() {
        says(state, &mut about);
    }
    let view = Part::new(Widget::Note, VIEW, plan.view).with(OWN);
    ui.add_with(view, b"The last screenshot", about.bytes());
}

/// What is in the middle of the window, in words.
fn says(state: &Desktop, out: &mut Label) {
    let left = state.apps.screenshot.left;
    let whole = state.picture(shot(state));
    if left > 0 {
        out.add(b"Taking a picture in ");
        out.number(left as u64);
        out.add(if left == 1 { b" second" } else { b" seconds" });
    } else if whole.w > 0 {
        size_words(whole.w, whole.h, out);
    } else {
        out.add(b"Nothing taken yet");
    }
}

fn size_words(w: i32, h: i32, out: &mut Label) {
    out.number(w as u64);
    out.add(words!(" × ").bytes());
    out.number(h as u64);
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.screenshot;
    let plan = plan(p.scale, body);
    let mut about = Label::new();
    says(state, &mut about);
    p.fill(plan.view, 0, p.colour(Role::Card));
    let whole = state.picture(shot(state));
    let room = plan.view.inset(p.px(12));
    if me.left > 0 || whole.w == 0 {
        let line = p.line_height(Face::Subtitle);
        let middle = room.middle(room.w, line);
        p.text(Face::Subtitle, middle, Align::Middle, about.bytes(), p.colour(Role::Text));
        let below = middle.moved(0, line + p.px(4));
        let hint: &[u8] =
            if me.left > 0 { b"Get everything ready now." } else { b"Win+Shift+S works anywhere." };
        p.text(Face::Body, below, Align::Middle, hint, p.colour(Role::Quiet));
    } else if room.w > 0 && room.h > 0 {
        let (w, h) = if whole.w <= room.w && whole.h <= room.h {
            (whole.w, whole.h)
        } else if whole.w * room.h > whole.h * room.w {
            (room.w, max(whole.h * room.w / whole.w, 1))
        } else {
            (max(whole.w * room.h / whole.h, 1), room.h)
        };
        let place = room.middle(w, h);
        p.shadow(place.moved(0, p.px(2)), 0, p.px(10), p.colour(Role::Shadow));
        p.picture(place, 0, shot(state));
        p.outline(place, 0, 1.0, p.colour(Role::Outline));
    }
    let size: &[u8] = if whole.w > 0 && me.left == 0 { about.bytes() } else { b"" };
    let under = toolbar::under(state, plan.tools, &tools(state), p);
    let left = if under.bytes().is_empty() { me.message.bytes() } else { under.bytes() };
    toolbar::foot(p, plan.foot, left, size);
    super::paint_parts::<This>(state, slot, body, p);
}
