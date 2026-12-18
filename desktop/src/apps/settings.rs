//! Settings: one place to click for everything that can be set. Every choice takes effect at
//! once. What there is to set, and what each setting is called, is in `prefs.rs`, which the
//! Settings Editor shows as well.
//!
//! This is the one to copy from: it has tabs and one of each of the usual controls, and draws
//! little itself. See `parts`, `press` and `set`.

use chos_shell::files::Style;
use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, MY_NAME, Program, folders, paint_parts};
use crate::clipboard::{HAS_TEXT, NOTHING};
use crate::control::{CHOSEN, Label, OFF, OWN, PASS, Part, Ui, Widget};
use crate::dates;
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, SCALES, Scale, max};
use crate::icon::{self, Icon};
use crate::prefs::{self, Form, Pref};
use crate::state::{NONE, State as Desktop};
use crate::theme::{ACCENTS, Role, TINTS};
use crate::tile;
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

/// The pages, which have their names at the side.
const PAGES: u32 = 10;

// The numbers of the parts. The tabs come first, from 1. Each choice of a group has the number
// of the group plus its place.
const THEME: u32 = 0x100;
const ACCENT: u32 = 0x200;
const SIZE: u32 = 0x300;
const WALLPAPER: u32 = 0x400;
/// The control of a setting has this plus the number of the setting.
const PREFS: u32 = 0x500;
/// The button of a row that is not a setting has this plus the number of the row.
const ROWS: u32 = 0x600;
/// And what is written in such a row has this.
const NOTES: u32 = 0x700;
const ALL: u32 = 0x800;

// The rows that are not settings. Below these, a row is the number of a setting.
const PICTURE: u32 = 100;
const TRY: u32 = 101;
const NOW: u32 = 102;
const LANGUAGE: u32 = 103;
const SEND: u32 = 104;
const ACCOUNT: u32 = 105;
const HOME: u32 = 106;
const PEOPLE: u32 = 107;
const STARTERS: u32 = 108;
const LOSS: u32 = 109;
const COPIED: u32 = 110;
const KEPT: u32 = 111;
const NETWORK: u32 = 112;
const VERSION: u32 = 113;
const MACHINE: u32 = 114;
const LETTERS: u32 = 115;
const GLASS: u32 = 116;
const KEYS: u32 = 117;
const WALL: u32 = 118;
const ROOM: u32 = 119;

const fn tab_name(page: u32) -> Words {
    match page {
        0 => words!("Personalise"),
        1 => words!("Screen"),
        2 => words!("Mouse and keyboard"),
        3 => words!("Time and language"),
        4 => words!("Notifications"),
        5 => words!("Accounts"),
        6 => words!("Start-up"),
        7 => words!("Accessibility"),
        8 => words!("Privacy"),
        _ => words!("About"),
    }
}

const fn tab_icon(page: u32) -> Icon {
    match page {
        0 => Icon::Paint,
        1 => Icon::Monitor,
        2 => Icon::Keys,
        3 => Icon::ClockFace,
        4 => Icon::StickyNote,
        5 => Icon::People,
        6 => Icon::Startup,
        7 => Icon::Magnifier,
        8 => Icon::Security,
        _ => Icon::Information,
    }
}

/// The most rows on a page.
const MOST: usize = 6;
/// Where a page has fewer rows.
const EMPTY: u32 = u32::MAX;

/// What is on each page, from top to bottom.
const PAGE_ROWS: [[u32; MOST]; PAGES as usize] = [
    page(&[Pref::Theme as u32, Pref::Accent as u32, Pref::Size as u32, Pref::Wallpaper as u32]),
    page(&[Pref::Size as u32, PICTURE]),
    page(&[
        Pref::DoubleClick as u32,
        TRY,
        Pref::SwapButtons as u32,
        Pref::WheelSpeed as u32,
        Pref::WheelBack as u32,
        LETTERS,
    ]),
    page(&[NOW, Pref::DateForm as u32, Pref::HalfDays as u32, Pref::Zone as u32, LANGUAGE]),
    page(&[Pref::Notices as u32, Pref::NoticeTime as u32, SEND]),
    page(&[ACCOUNT, HOME, PEOPLE]),
    page(&[STARTERS, LOSS]),
    page(&[
        Pref::Contrast as u32,
        Pref::Size as u32,
        Pref::Pointer as u32,
        Pref::Still as u32,
        GLASS,
        KEYS,
    ]),
    page(&[Pref::FindFiles as u32, COPIED, KEPT, NETWORK, WALL]),
    page(&[VERSION, MACHINE, ROOM]),
];

const fn page(rows: &[u32]) -> [u32; MOST] {
    let mut all = [EMPTY; MOST];
    let mut i = 0;
    while i < rows.len() {
        all[i] = rows[i];
        i += 1;
    }
    all
}

/// The program that a row opens, if it is about one.
const fn row_app(row: u32) -> Option<App> {
    match row {
        PEOPLE => Some(App::Users),
        STARTERS => Some(App::Startup),
        GLASS => Some(App::Magnifier),
        KEYS => Some(App::Keyboard),
        VERSION => Some(App::About),
        MACHINE => Some(App::Info),
        WALL => Some(App::Security),
        ROOM => Some(App::Storage),
        _ => None,
    }
}

/// A row that is only there to open a program is left out while that is not ready.
fn is_shown(row: u32) -> bool {
    match row_app(row) {
        _ if row == EMPTY => false,
        Some(app) => app.is_built(),
        None => true,
    }
}

pub struct This;

impl Program for This {
    const APP: App = App::Settings;
    const NAME: Words = words!("Settings");
    const WORDS: Words = words!(
        "options control panel personalise theme dark light colour accent size wallpaper screen notifications mouse pointer wheel keyboard clock time zone language account start-up accessibility contrast privacy"
    );
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Settings;
    const SIZE: [i32; 2] = [880, 592];
    const SMALLEST: [i32; 2] = [560, 240];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const PAGE: bool = true;
    const ON_BAR: bool = true;
    const ON_START: bool = true;

    fn start(state: &mut Desktop, _slot: u32) {
        state.apps.settings.tab = 0;
        state.apps.settings.tried = 0;
    }

    fn parts(state: &Desktop, _slot: u32, page: Rect, ui: &mut Ui) {
        let scale = state.scale();
        let tab = state.apps.settings.tab;
        let mut i = 0;
        while i < PAGES {
            let part = Part::new(Widget::Tab, i + 1, tab_place(scale, page, i)).with(OWN);
            // The Tab key stops at the open one, and the arrow keys change it.
            ui.add(part.when(tab == i, CHOSEN).when(tab != i, PASS), tab_name(i));
            i += 1;
        }
        let (mut i, mut number) = (0, 0);
        while i < MOST {
            let row = PAGE_ROWS[tab as usize][i];
            i += 1;
            if is_shown(row) {
                row_parts(state, row, card(scale, page, number), ui);
                number += 1;
            }
        }
        if App::Options.is_built() {
            let part = Part::new(Widget::Tool, ALL, all_place(scale, page));
            ui.add(part.icon(Icon::Sliders), words!("All settings"));
        }
    }

    fn draw(state: &Desktop, slot: u32, page: Rect, p: &mut Painter) {
        draw(state, page, p);
        paint_parts::<Self>(state, slot, page, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        match id {
            ALL => state.open(App::Options),
            1..=PAGES => {
                state.apps.settings.tab = id - 1;
                state.window_mut(slot).scroll = 0;
            }
            ROWS..NOTES => row_pressed(state, slot, id - ROWS),
            _ => choose(state, id & !0xff, id & 0xff),
        }
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if let Some(pref) = pref(id.wrapping_sub(PREFS)) {
            pref.set(state, value);
        }
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        match pref(id.wrapping_sub(PREFS)) {
            Some(pref) => pref.range()[1] as u32 + 1,
            None => 0,
        }
    }

    fn option(state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        if let Some(pref) = pref(id.wrapping_sub(PREFS)) {
            prefs::say_choice(state, pref, number as i32, out);
        }
    }

    fn event(state: &mut Desktop, _slot: u32, input: &Input) {
        // The second press of a double click has the code 1.
        if matches!(input.act, Act::Press) && input.part == ROWS + TRY && input.code == 1 {
            state.apps.settings.tried = TWICE;
        }
    }

    fn wake(state: &mut Desktop, _slot: u32) {
        state.apps.settings.tried = 0;
        state.changed = 1;
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        let scale = state.scale();
        // Only the width matters here, so the page can start anywhere.
        let page = Rect::new(0, 0, state.window(slot).area.w, 0);
        let last = card(scale, page, row_count(state.apps.settings.tab) - 1);
        max(last.bottom() + scale.px(PAD), all_place(scale, page).bottom() + scale.px(12))
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.settings;
        if me.tab < PAGES && me.tried <= TWICE { Ok(()) } else { Err("settings shows nothing") }
    }
}

const fn pref(number: u32) -> Option<Pref> {
    if (number as usize) < prefs::COUNT { Some(Pref::ALL[number as usize]) } else { None }
}

// ---- Where things are ----

const PAD: i32 = 16;
/// The height of a name at the side.
const STEP: i32 = 36;

/// True if there is room for the names at the side. If not, there are only icons.
fn is_wide(scale: Scale, page: Rect) -> bool {
    page.w >= scale.px(720)
}

fn side_width(scale: Scale, page: Rect) -> i32 {
    scale.px(if is_wide(scale, page) { 220 } else { 56 })
}

fn tab_place(scale: Scale, page: Rect, tab: u32) -> Rect {
    let pad = scale.px(8);
    let y = page.y + scale.px(18) + tab as i32 * scale.px(STEP);
    Rect::new(page.x + pad, y, side_width(scale, page) - 2 * pad, scale.px(STEP - 2))
}

/// The button under the names.
fn all_place(scale: Scale, page: Rect) -> Rect {
    tab_place(scale, page, PAGES).moved(0, scale.px(8))
}

fn row_count(tab: u32) -> u32 {
    let (mut i, mut count) = (0, 0);
    while i < MOST {
        count += is_shown(PAGE_ROWS[tab as usize][i]) as u32;
        i += 1;
    }
    count
}

/// The box of one setting.
fn card(scale: Scale, page: Rect, number: u32) -> Rect {
    let x = page.x + side_width(scale, page) + scale.px(4);
    // Without names at the side, the name of the page stands above the first box.
    let top = scale.px(if is_wide(scale, page) { 18 } else { 54 });
    let y = page.y + top + number as i32 * scale.px(tile::HIGH + tile::GAP);
    Rect::new(x, y, page.right() - scale.px(PAD) - x, scale.px(tile::HIGH))
}

// ---- Groups of choices ----

/// The place after our own wallpapers, for a picture that the owner chose in Files.
const OWN_PICTURE: u32 = TINTS.len() as u32;

/// The group that shows a setting, or zero if it has one of the usual controls.
const fn group_of(row: u32) -> u32 {
    if row <= Pref::Wallpaper as u32 { (row + 1) << 8 } else { 0 }
}

const fn group_pref(group: u32) -> Pref {
    match group {
        THEME => Pref::Theme,
        ACCENT => Pref::Accent,
        SIZE => Pref::Size,
        _ => Pref::Wallpaper,
    }
}

fn items(state: &Desktop, group: u32) -> u32 {
    match group {
        THEME => 2,
        ACCENT => ACCENTS.len() as u32,
        SIZE => SCALES.len() as u32,
        _ if state.wallpaper() != NONE => OWN_PICTURE + 1,
        _ => OWN_PICTURE,
    }
}

/// Where one choice of a group is.
fn choice(state: &Desktop, card: Rect, group: u32, item: u32) -> Rect {
    let scale = state.scale();
    let count = items(state, group) as i32;
    let (w, h, gap) = match group {
        THEME => (88, 32, 0),
        ACCENT => (28, 28, 8),
        SIZE => (72, 32, 0),
        _ => (46, 40, 8),
    };
    let (w, h, gap) = (scale.px(w), scale.px(h), scale.px(gap));
    let left = card.right() - scale.px(16) - count * w - (count - 1) * gap;
    Rect::new(left + item as i32 * (w + gap), card.y + (card.h - h) / 2, w, h)
}

fn chosen(state: &Desktop, group: u32) -> u32 {
    if group == WALLPAPER && state.wallpaper() != NONE {
        OWN_PICTURE
    } else {
        group_pref(group).get(state) as u32
    }
}

fn choose(state: &mut Desktop, group: u32, item: u32) {
    if (THEME..=WALLPAPER).contains(&group) && (group != WALLPAPER || item < OWN_PICTURE) {
        group_pref(group).set(state, item as i32);
    }
}

fn item_name(group: u32, item: u32, out: &mut Label) {
    if group == WALLPAPER && item == OWN_PICTURE {
        out.add(b"Your picture");
    } else {
        group_pref(group).say(item as i32, out);
    }
}

// ---- One row ----

fn row_parts(state: &Desktop, row: u32, card: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let group = group_of(row);
    if group != 0 {
        let now = chosen(state, group);
        let mut item = 0;
        while item < items(state, group) {
            let part = Part::new(Widget::Option, group + item, choice(state, card, group, item))
                .when(item == now, CHOSEN)
                .when(item != now, PASS)
                .with(OWN);
            let mut name = Label::new();
            if ui.reads() {
                item_name(group, item, &mut name);
            }
            ui.add_with(part, name.bytes(), group_pref(group).name().bytes());
            item += 1;
        }
        return;
    }
    if let Some(pref) = pref(row) {
        let (widget, w) = match pref {
            Pref::DoubleClick | Pref::WheelSpeed => (Widget::Slider, 220),
            Pref::HalfDays => (Widget::CheckBox, 160),
            _ => match pref.form() {
                Form::Switch => (Widget::Switch, 84),
                Form::Choice => (Widget::Choice, 176),
                Form::Number => (Widget::Number, 168),
            },
        };
        prefs::part(state, pref, Part::new(widget, PREFS + row, tile::control(scale, card, w)), ui);
        return;
    }
    if ui.reads() {
        let mut about = About::new();
        let name = row_words(state, row, &mut about);
        // The box says it already, so nothing has to be drawn here.
        let part = Part::new(Widget::Note, NOTES + row, card).with(OWN);
        ui.add_with(part, name.bytes(), about.bytes());
    }
    let button = row_button(row);
    if button.bytes().is_empty() {
        return;
    }
    let off = match row {
        COPIED => state.apps.clipboard.holds() == NOTHING,
        KEPT => state.notes.count == 0,
        _ => false,
    };
    let part = Part::new(Widget::Button, ROWS + row, tile::control(scale, card, 160));
    ui.add(part.when(off, OFF), button);
}

/// The button of a row that is not a setting. Nothing if it has none.
const fn row_button(row: u32) -> Words {
    match row {
        TRY => words!("Double-click here"),
        SEND => words!("Send one"),
        HOME => words!("Show it"),
        COPIED => words!("Forget it"),
        KEPT => words!("Clear the list"),
        PEOPLE | STARTERS | GLASS | KEYS | VERSION | MACHINE | WALL | ROOM => words!("Open"),
        _ => words!(""),
    }
}

fn row_pressed(state: &mut Desktop, slot: u32, row: u32) {
    match row {
        SEND => state.notify(
            App::Settings,
            words!("This is a notification").bytes(),
            words!("Click the clock to find it again.").bytes(),
        ),
        TRY => {
            if state.apps.settings.tried != TWICE {
                state.apps.settings.tried = ONCE;
            }
            // After a while it can be tried again.
            state.wake_in(slot, 2000);
        }
        HOME => {
            let home = state.apps.home;
            let window = state.open_window(App::Files);
            if window != NONE {
                folders::show(state, window, home);
            }
        }
        COPIED => state.apps.clipboard.forget(),
        KEPT => state.clear_notes(),
        _ => {
            if let Some(app) = row_app(row) {
                state.open(app);
            }
        }
    }
}

type About = Text<160>;

/// What stands at the left of a box: a name, and what it is now or what it does.
fn row_words(state: &Desktop, row: u32, about: &mut About) -> Words {
    if let Some(pref) = pref(row) {
        pref_words(state, pref, about);
        return pref.name();
    }
    match row {
        PICTURE => {
            about.number(state.screen_w as u64);
            about.add(words!(" × ").bytes());
            about.number(state.screen_h as u64);
            about.add(b" points. It is as large as the window that shows chos.");
            words!("Picture")
        }
        TRY => {
            about.add(match state.apps.settings.tried {
                ONCE => b"That was a single click".as_slice(),
                TWICE => b"That was a double click",
                _ => b"See if it is fast enough",
            });
            words!("Try it")
        }
        LETTERS => {
            about.add(b"The PC that chos runs on decides which letter each key types.");
            words!("Keyboard layout")
        }
        NOW => {
            if state.minutes == 0 {
                about.add(b"Not known yet");
            } else {
                dates::time(state.minutes, state.habits.half_days != 0, about);
                about.add(b" on ");
                dates::long(state.minutes, about);
                about.add(b". It comes from the PC that chos runs on.");
            }
            words!("Now")
        }
        LANGUAGE => {
            about.add(b"British English. There is no other language yet.");
            words!("Language")
        }
        SEND => {
            about.add(b"See what one looks like");
            words!("Try it")
        }
        ACCOUNT => {
            about.add(MY_NAME.bytes());
            about.add(b". There are no passwords yet.");
            words!("Your name here")
        }
        HOME => {
            let mut path = Text::new();
            if state.apps.files.path(state.apps.home, Style::Windows, &mut path).is_ok() {
                about.add(path.bytes());
            }
            words!("Your folder")
        }
        PEOPLE => {
            let count = state.apps.files.accounts.user_count();
            about.number(count as u64);
            about.add(if count == 1 { b" account".as_slice() } else { b" accounts" });
            about.add(b" on this PC. Nobody can sign in as somebody else yet.");
            App::Users.name()
        }
        STARTERS => {
            let count = state.apps.jobs.startup.count;
            if count == 0 {
                about.add(b"No programs open");
            } else {
                about.number(count as u64);
                about.add(if count == 1 {
                    b" program opens".as_slice()
                } else {
                    b" programs open"
                });
            }
            about.add(b" together with chos.");
            App::Startup.name()
        }
        LOSS => {
            about.add(b"All files and settings are lost, because they are only in memory so far.");
            words!("When you shut down")
        }
        COPIED => {
            let clipboard = &state.apps.clipboard;
            if clipboard.holds() == HAS_TEXT {
                about.number(clipboard.text().len() as u64);
                about.add(b" bytes of text, which any program can paste");
            } else if clipboard.holds() == NOTHING {
                about.add(b"Nothing");
            } else {
                about.number(clipboard.file_count() as u64);
                about.add(b" files or folders");
            }
            words!("Copied last")
        }
        KEPT => {
            about.number(state.notes.count as u64);
            about.add(b" in the list behind the clock");
            words!("Notifications that are kept")
        }
        NETWORK => {
            about.add(b"Nothing. There is no network yet, and nothing counts what you do.");
            words!("What chos sends to others")
        }
        VERSION => {
            about.add(b"Version 0.1, still being built");
            words!("chos")
        }
        MACHINE => {
            about.add(b"The processor, the memory and the graphics card, as they were measured.");
            App::Info.name()
        }
        WALL => {
            about.add(b"What the firewall will let through, once there is a network card.");
            App::Security.name()
        }
        ROOM => {
            about.add(b"What takes up room, and how to get some of it back.");
            App::Storage.name()
        }
        GLASS => {
            about.add(b"Shows what is under the mouse much larger.");
            App::Magnifier.name()
        }
        _ => {
            about.add(b"Type with the mouse.");
            App::Keyboard.name()
        }
    }
}

fn pref_words(state: &Desktop, pref: Pref, about: &mut About) {
    let now = pref.get(state);
    match pref {
        Pref::Theme | Pref::Accent | Pref::Wallpaper => {
            let group = group_of(pref as u32);
            let mut name = Label::new();
            item_name(group, chosen(state, group), &mut name);
            about.add(name.bytes());
        }
        Pref::DoubleClick => {
            about.number(now as u64);
            about.add(b" ms between the two clicks");
        }
        Pref::WheelSpeed => {
            about.number(now as u64);
            about.add(b"% of the normal distance for each step");
        }
        Pref::Notices => about.add(if now != 0 {
            b"They pop up above the clock".as_slice()
        } else {
            b"They go to the list behind the clock"
        }),
        _ => about.add(pref.about().bytes()),
    }
}

// ---- Drawing ----

fn draw(state: &Desktop, page: Rect, p: &mut Painter) {
    let tab = state.apps.settings.tab;
    draw_side(p, page, tab);
    let (mut i, mut number) = (0, 0);
    while i < MOST {
        let row = PAGE_ROWS[tab as usize][i];
        i += 1;
        if !is_shown(row) {
            continue;
        }
        let card = card(p.scale, page, number);
        number += 1;
        tile::back(p, card);
        let mut about = About::new();
        let name = row_words(state, row, &mut about);
        let group = group_of(row);
        let right = if group != 0 {
            choice(state, card, group, 0).x
        } else if pref(row).is_some() {
            card.right() - p.px(236)
        } else if row_button(row).bytes().is_empty() {
            card.right()
        } else {
            card.right() - p.px(176)
        };
        tile::label(p, card, right - p.px(12), name.bytes(), about.bytes());
        if group != 0 {
            draw_group(state, card, group, p);
        }
    }
}

fn draw_side(p: &mut Painter, page: Rect, tab: u32) {
    let wide = is_wide(p.scale, page);
    let mut title = tab;
    let mut i = 0;
    while i < PAGES {
        let place = tab_place(p.scale, page, i);
        if i == tab {
            p.fill(place, p.px(5), p.colour(Role::Chosen));
            let bar = Rect::new(place.x, place.y + p.px(8), p.px(3), place.h - p.px(16));
            p.fill(bar, p.px(1), p.look.accent());
        }
        p.hover(place, p.px(5), false);
        if p.over(&place) {
            title = i;
        }
        let size = p.px(20);
        let left = if wide { place.x + p.px(12) } else { place.x + (place.w - size) / 2 };
        let mark = Rect::new(left, place.y + (place.h - size) / 2, size, size);
        icon::picture(p, tab_icon(i), mark);
        if wide {
            let x = mark.right() + p.px(12);
            let name = Rect { x, w: place.right() - x, ..place };
            p.text(Face::Body, name, Align::Left, tab_name(i), p.colour(Role::Text));
        }
        i += 1;
    }
    if !wide {
        // What the icon under the mouse is called, or else the open page.
        let place = Rect { y: page.y + p.px(18), h: p.px(28), ..card(p.scale, page, 0) };
        p.text(Face::Subtitle, place, Align::Left, tab_name(title), p.colour(Role::Text));
    }
}

fn draw_group(state: &Desktop, card: Rect, group: u32, p: &mut Painter) {
    if group == THEME || group == SIZE {
        // One box around all the choices of the group.
        let first = choice(state, card, group, 0);
        let all = Rect { w: first.w * items(state, group) as i32, ..first }.inset(-p.px(2));
        p.fill(all, p.px(7), p.colour(Role::Page));
        p.outline(all, p.px(7), 1.0, p.colour(Role::Outline));
    }
    let mut item = 0;
    while item < items(state, group) {
        let place = choice(state, card, group, item);
        draw_choice(state, group, item, place, chosen(state, group) == item, p);
        item += 1;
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
            let mut name = Label::new();
            item_name(group, item, &mut name);
            p.text(Face::Body, place, Align::Middle, name.bytes(), ink);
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
