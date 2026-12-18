//! Settings: how everything looks, notifications, the mouse and the clock. Every choice takes
//! effect at once.
//!
//! This is the one to copy from: it has tabs and one of each of the usual controls, and draws
//! nearly nothing itself. See `parts`, `press` and `set`.

use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, Program, paint_parts};
use crate::control::{CHOSEN, Label, ON, OWN, PASS, Part, Ui, Widget};
use crate::dates;
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, SCALES, Scale};
use crate::icon::Icon;
use crate::state::{DATE_FORMS, DOUBLE_MS, NONE, State as Desktop, TOAST_SECONDS};
use crate::theme::{ACCENTS, Role, TINTS};
use crate::words;
use crate::words::Words;

/// What it remembers. There is only one window of it, so there is one of these.
#[repr(C)]
pub struct State {
    tab: u32,
    /// What came of trying the double click: [`ONCE`], [`TWICE`], or zero.
    tried: u32,
}

pub type Memory = State;

const ONCE: u32 = 1;
const TWICE: u32 = 2;

// The tabs.
const LOOKS: u32 = 0;
const NOTICES: u32 = 1;
const MOUSE: u32 = 2;
const TABS: u32 = 3;

// The numbers of the parts. The tabs come first, from 1. Each choice of a group has the number
// of the group plus its place.
const THEME: u32 = 0x100;
const ACCENT: u32 = 0x200;
const SIZE: u32 = 0x300;
const WALLPAPER: u32 = 0x400;
const GROUPS: [u32; 4] = [THEME, ACCENT, SIZE, WALLPAPER];
const SHOW: u32 = 0x501;
const SECONDS: u32 = 0x502;
const SEND: u32 = 0x503;
const SPEED: u32 = 0x601;
const TRY: u32 = 0x602;
const DATE: u32 = 0x603;
const HALF_DAYS: u32 = 0x604;

pub struct This;

impl Program for This {
    const APP: App = App::Settings;
    const NAME: Words = words!("Settings");
    const WORDS: Words = words!(
        "options personalise theme dark light colour accent size wallpaper notifications mouse clock"
    );
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Settings;
    const SIZE: [i32; 2] = [700, 492];
    const SMALLEST: [i32; 2] = [560, 240];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const PAGE: bool = true;
    const ON_BAR: bool = true;
    const ON_START: bool = true;

    fn start(state: &mut Desktop, _slot: u32) {
        state.apps.settings.tab = LOOKS;
        state.apps.settings.tried = 0;
    }

    fn parts(state: &Desktop, _slot: u32, page: Rect, ui: &mut Ui) {
        let scale = state.scale();
        let tab = state.apps.settings.tab;
        let mut i = 0;
        while i < TABS {
            let part = Part::new(Widget::Tab, i + 1, tab_place(scale, page, i));
            // The Tab key stops at the open one, and the arrow keys change it.
            ui.add(part.when(tab == i, CHOSEN).when(tab != i, PASS), tab_name(i));
            i += 1;
        }
        match tab {
            LOOKS => look_parts(state, page, ui),
            NOTICES => notice_parts(state, page, ui),
            MOUSE => mouse_parts(state, page, ui),
            _ => {}
        }
    }

    fn draw(state: &Desktop, slot: u32, page: Rect, p: &mut Painter) {
        draw(state, page, p);
        paint_parts::<Self>(state, slot, page, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        match id {
            SEND => state.notify(
                App::Settings,
                words!("This is a notification").bytes(),
                words!("It is also in the list that opens from the clock.").bytes(),
            ),
            TRY => {
                if state.apps.settings.tried != TWICE {
                    state.apps.settings.tried = ONCE;
                }
                // After a while it can be tried again.
                state.wake_in(slot, 2000);
            }
            1..=TABS => {
                state.apps.settings.tab = id - 1;
                state.window_mut(slot).scroll = 0;
            }
            _ => choose(state, id & !0xff, id & 0xff),
        }
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        let habits = &mut state.habits;
        match id {
            SHOW => habits.quiet = (value == 0) as u32,
            SECONDS => habits.toast_seconds = value as u32,
            SPEED => habits.double_ms = value as u32,
            DATE if (value as u32) < DATE_FORMS => habits.date_form = value as u32,
            HALF_DAYS => habits.half_days = (value != 0) as u32,
            _ => {}
        }
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        if id == DATE { DATE_FORMS } else { 0 }
    }

    fn option(state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        // Show today, or some day if the date is not known.
        let minutes = if state.minutes > 0 { state.minutes } else { 20_805 * 24 * 60 };
        dates::short(minutes, number, out);
    }

    fn event(state: &mut Desktop, _slot: u32, input: &Input) {
        // The second press of a double click has the code 1.
        if matches!(input.act, Act::Press) && input.part == TRY && input.code == 1 {
            state.apps.settings.tried = TWICE;
        }
    }

    fn wake(state: &mut Desktop, _slot: u32) {
        state.apps.settings.tried = 0;
        state.changed = 1;
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        let scale = state.scale();
        let cards = card_count(state.apps.settings.tab) as i32;
        scale.px(TOP) + cards * scale.px(CARD + GAP) + scale.px(PAD - GAP)
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.settings;
        if me.tab < TABS && me.tried <= TWICE { Ok(()) } else { Err("settings shows nothing") }
    }
}

// ---- Where things are ----

const PAD: i32 = 24;
const TOP: i32 = 72;
const CARD: i32 = 76;
const GAP: i32 = 8;

const fn tab_name(tab: u32) -> Words {
    match tab {
        LOOKS => words!("Personalise"),
        NOTICES => words!("Notifications"),
        _ => words!("Mouse and clock"),
    }
}

fn tab_place(scale: Scale, page: Rect, tab: u32) -> Rect {
    let w = scale.px(150);
    let x = page.x + scale.px(PAD - 12) + tab as i32 * w;
    Rect::new(x, page.y + scale.px(18), w, scale.px(38))
}

const fn card_count(tab: u32) -> u32 {
    if tab == NOTICES { 3 } else { 4 }
}

/// The box of one setting.
fn card(scale: Scale, page: Rect, number: u32) -> Rect {
    let pad = scale.px(PAD);
    let y = page.y + scale.px(TOP) + number as i32 * scale.px(CARD + GAP);
    Rect::new(page.x + pad, y, page.w - 2 * pad, scale.px(CARD))
}

/// The place for a control at the right end of a card.
fn control(scale: Scale, page: Rect, number: u32, w: i32, h: i32) -> Rect {
    let card = card(scale, page, number);
    let (w, h) = (scale.px(w), scale.px(h));
    Rect::new(card.right() - scale.px(16) - w, card.y + (card.h - h) / 2, w, h)
}

// ---- Personalise ----

/// The place after our own wallpapers, for a picture that the owner chose in Files.
const OWN_PICTURE: u32 = TINTS.len() as u32;

fn items(state: &Desktop, group: u32) -> u32 {
    match group {
        WALLPAPER if state.wallpaper() != NONE => OWN_PICTURE + 1,
        THEME => 2,
        ACCENT => ACCENTS.len() as u32,
        SIZE => SCALES.len() as u32,
        _ => TINTS.len() as u32,
    }
}

/// Where one choice of a group is.
fn choice(state: &Desktop, page: Rect, group: u32, item: u32) -> Rect {
    let scale = state.scale();
    let card = card(scale, page, (group >> 8) - 1);
    let count = items(state, group) as i32;
    let (w, h, gap) = match group {
        THEME => (88, 32, 0),
        ACCENT => (28, 28, 8),
        SIZE => (72, 32, 0),
        _ if count as u32 > OWN_PICTURE => (46, 40, 8),
        _ => (60, 40, 8),
    };
    let (w, h, gap) = (scale.px(w), scale.px(h), scale.px(gap));
    let left = card.right() - scale.px(16) - count * w - (count - 1) * gap;
    Rect::new(left + item as i32 * (w + gap), card.y + (card.h - h) / 2, w, h)
}

fn chosen(state: &Desktop, group: u32) -> u32 {
    let look = &state.look;
    match group {
        WALLPAPER if state.wallpaper() != NONE => OWN_PICTURE,
        THEME => look.dark,
        ACCENT => look.accent,
        SIZE => look.scale,
        _ => look.tint,
    }
}

fn choose(state: &mut Desktop, group: u32, item: u32) {
    match group {
        THEME => state.look.dark = item,
        ACCENT => state.look.accent = item,
        SIZE => state.set_scale(item),
        WALLPAPER if item < OWN_PICTURE => {
            state.look.tint = item;
            state.drop_wallpaper();
        }
        _ => {}
    }
}

const fn item_name(group: u32, item: u32) -> Words {
    match group {
        THEME if item == 0 => words!("Light"),
        THEME => words!("Dark"),
        ACCENT => ACCENTS[item as usize].name,
        SIZE => match item {
            0 => words!("100%"),
            1 => words!("125%"),
            _ => words!("150%"),
        },
        _ if item == OWN_PICTURE => words!("Your picture"),
        _ => TINTS[item as usize].name,
    }
}

const fn group_name(group: u32) -> Words {
    match group {
        THEME => words!("Theme"),
        ACCENT => words!("Accent colour"),
        SIZE => words!("Size of everything"),
        _ => words!("Wallpaper"),
    }
}

fn look_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let mut i = 0;
    while i < GROUPS.len() {
        let group = GROUPS[i];
        let now = chosen(state, group);
        let mut item = 0;
        while item < items(state, group) {
            let place = choice(state, page, group, item);
            let part = Part::new(Widget::Option, group + item, place)
                .when(item == now, CHOSEN)
                .when(item != now, PASS)
                .with(OWN);
            ui.add_with(part, item_name(group, item).bytes(), group_name(group).bytes());
            item += 1;
        }
        i += 1;
    }
}

// ---- Notifications ----

fn notice_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let (scale, habits) = (state.scale(), &state.habits);
    let show = Part::new(Widget::Switch, SHOW, control(scale, page, 0, 84, 32));
    ui.add(show.when(habits.quiet == 0, ON), words!("Show notifications"));

    let [low, high] = TOAST_SECONDS;
    let seconds = Part::new(Widget::Number, SECONDS, control(scale, page, 1, 168, 32));
    let mut text = Label::new();
    text.number(habits.toast_seconds as u64);
    text.add(b" seconds");
    let seconds = seconds.value(habits.toast_seconds as i32, low, high, 1);
    ui.add_with(seconds, b"Time on the screen", text.bytes());

    let send = Part::new(Widget::Button, SEND, control(scale, page, 2, 120, 32));
    ui.add(send, words!("Send one"));
}

// ---- Mouse and clock ----

fn mouse_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let (scale, habits) = (state.scale(), &state.habits);
    let [low, high] = DOUBLE_MS;
    let speed = Part::new(Widget::Slider, SPEED, control(scale, page, 0, 220, 32));
    let mut text = Label::new();
    text.number(habits.double_ms as u64);
    text.add(b" ms");
    let speed = speed.value(habits.double_ms as i32, low, high, 50);
    ui.add_with(speed, b"Time for a double click", text.bytes());

    let test = Part::new(Widget::Button, TRY, control(scale, page, 1, 160, 32));
    ui.add(test, words!("Double-click here"));

    let date = Part::new(Widget::Choice, DATE, control(scale, page, 2, 160, 32));
    let mut now = Label::new();
    This::option(state, 0, DATE, habits.date_form, &mut now);
    let date = date.value(habits.date_form as i32, 0, DATE_FORMS as i32 - 1, 1);
    ui.add_with(date, b"Date on the taskbar", now.bytes());

    let half = Part::new(Widget::CheckBox, HALF_DAYS, control(scale, page, 3, 160, 32));
    ui.add(half.when(habits.half_days != 0, ON), words!("Show am and pm"));
}

// ---- Drawing ----

/// What stands at the left of a card: the name of the setting, and what it is now.
fn label(state: &Desktop, tab: u32, number: u32, about: &mut Text<64>) -> Words {
    let habits = &state.habits;
    match (tab, number) {
        (LOOKS, 2) => {
            about.add(b"Text, buttons and windows");
            group_name(SIZE)
        }
        (LOOKS, _) => {
            let group = GROUPS[number as usize];
            about.add(item_name(group, chosen(state, group)).bytes());
            group_name(group)
        }
        (NOTICES, 0) => {
            about.add(if habits.quiet == 0 {
                b"They pop up above the clock".as_slice()
            } else {
                b"They go to the list behind the clock"
            });
            words!("Show notifications")
        }
        (NOTICES, 1) => {
            about.add(b"Then they go to the list");
            words!("Time on the screen")
        }
        (NOTICES, _) => {
            about.add(b"See what one looks like");
            words!("Try it")
        }
        (_, 0) => {
            about.number(habits.double_ms as u64);
            about.add(b" ms between the two clicks");
            words!("Time for a double click")
        }
        (_, 1) => {
            about.add(match state.apps.settings.tried {
                ONCE => b"That was a single click".as_slice(),
                TWICE => b"That was a double click",
                _ => b"See if it is fast enough",
            });
            words!("Try it")
        }
        (_, 2) => {
            about.add(b"How the clock shows it");
            words!("Date on the taskbar")
        }
        _ => {
            about.add(b"Instead of 24 hours");
            words!("Clock")
        }
    }
}

fn draw(state: &Desktop, page: Rect, p: &mut Painter) {
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let tab = state.apps.settings.tab;
    let mut i = 0;
    while i < card_count(tab) {
        let card = card(p.scale, page, i);
        p.fill(card, p.px(8), p.colour(Role::Card));
        p.outline(card, p.px(8), 1.0, p.colour(Role::Outline));
        let mut about = Text::<64>::new();
        let name = label(state, tab, i, &mut about);
        let left = card.x + p.px(16);
        let right = if tab == LOOKS {
            choice(state, page, GROUPS[i as usize], 0).x
        } else {
            card.right() - p.px(236)
        };
        let line = Rect::new(left, card.y + p.px(16), right - left - p.px(12), p.px(22));
        p.text(Face::Strong, line, Align::Left, name, text);
        p.text(Face::Caption, line.moved(0, line.h), Align::Left, about.bytes(), quiet);
        i += 1;
    }
    let mut i = 0;
    while tab == LOOKS && i < GROUPS.len() {
        let group = GROUPS[i];
        let first = choice(state, page, group, 0);
        if group == THEME || group == SIZE {
            // One box around all the choices of the group.
            let all = Rect { w: first.w * items(state, group) as i32, ..first }.inset(-p.px(2));
            p.fill(all, p.px(7), p.colour(Role::Page));
            p.outline(all, p.px(7), 1.0, p.colour(Role::Outline));
        }
        let mut item = 0;
        while item < items(state, group) {
            let place = choice(state, page, group, item);
            let on = chosen(state, group) == item;
            draw_choice(state, group, item, place, on, p);
            item += 1;
        }
        i += 1;
    }
}

fn draw_choice(state: &Desktop, group: u32, item: u32, place: Rect, on: bool, p: &mut Painter) {
    let hovered = p.over(&place);
    let round = if group == ACCENT { place.h / 2 } else { p.px(5) };
    match group {
        THEME | SIZE => {
            let ink = if on { p.look.on_accent() } else { p.colour(Role::Text) };
            if on {
                p.fill(place, round, p.look.accent());
            } else if hovered {
                p.fill(place, round, p.colour(Role::Hover));
            }
            p.text(Face::Body, place, Align::Middle, item_name(group, item), ink);
        }
        ACCENT => {
            p.fill(place, round, p.look.accent_number(item));
            if on {
                let size = place.h * 5 / 8;
                p.icon(Icon::Tick, place.middle(size, size), 3.0, p.look.on_accent());
            }
        }
        _ => {
            if item == OWN_PICTURE {
                p.picture(place, round, state.wallpaper());
            } else {
                p.scene(place, round, item);
            }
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
    if hovered && !on && (group == ACCENT || group == WALLPAPER) {
        p.outline(place.inset(-p.px(3)), round + p.px(3), p.px(1) as f32, p.colour(Role::Quiet));
    }
}
