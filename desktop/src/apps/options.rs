//! Settings Editor: every setting in one list that can be searched, with what it does, what it
//! is normally, and undo. It shows the same table as Settings, see `prefs.rs`.

use chos_shell::files::Style;
use chos_shell::text::Text;

use crate::apps::{self, Act, App, Group, Input, Program, paint_parts};
use crate::control::{Label, OFF, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::geom::{Rect, Scale, max};
use crate::icon::Icon;
use crate::place::finds;
use crate::prefs::{self, COUNT, FINE, Form, NOT_SAVED, Pref};
use crate::state::{CTRL, SHIFT, State as Desktop};
use crate::theme::Role;
use crate::tile;
use crate::words;
use crate::words::Words;

#[repr(C)]
pub struct State {
    search: Field,
}

pub type Memory = State;

// The numbers of the parts.
const SEARCH: u32 = 1;
const UNDO: u32 = 2;
const NORMAL: u32 = 3;
const FILE: u32 = 4;
/// These have the number of the setting added: its control, the button that puts it back, and
/// what is written about it.
const CONTROL: u32 = 0x100;
const BACK: u32 = 0x200;
const NOTE: u32 = 0x300;

const PAD: i32 = 16;
/// The height of the box of one setting.
const CARD: i32 = 90;

pub struct This;

impl Program for This {
    const APP: App = App::Options;
    const NAME: Words = words!("Settings Editor");
    const WORDS: Words = words!("registry advanced gsettings every option all settings undo");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Toggles;
    const SIZE: [i32; 2] = [760, 560];
    const SMALLEST: [i32; 2] = [560, 300];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = SEARCH;

    fn start(state: &mut Desktop, _slot: u32) {
        state.apps.options.search.set(&[]);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let plan = plan(state.scale(), body);
        let me = &state.apps.options;
        let part = Part::new(Widget::Field, SEARCH, plan.search).with(OWN);
        ui.add_with(part, b"Search for a setting", me.search.bytes());
        let undo = Part::new(Widget::Button, UNDO, plan.buttons[0]);
        let mut about = Label::new();
        if let Some(pref) = prefs::last_change(state) {
            about.add(pref.name().bytes());
        }
        ui.add_with(undo.when(!prefs::can_undo(state), OFF), b"Undo", about.bytes());
        let normal = Part::new(Widget::Button, NORMAL, plan.buttons[1]);
        ui.add(normal.when(prefs::is_all_normal(state), OFF), words!("All back to normal"));
        let file = Part::new(Widget::Button, FILE, plan.buttons[2]);
        ui.add(file.when(!has_file(state), OFF), words!("Open the file"));

        let old = ui.narrow(plan.list, true);
        let scroll = state.window(slot).scroll;
        let (mut i, mut row) = (0, 0);
        while i < COUNT && !ui.is_done() {
            let pref = Pref::ALL[i];
            i += 1;
            if is_wanted(state, pref) {
                card_parts(state, pref, card(state.scale(), plan.list, scroll, row), ui);
                row += 1;
            }
        }
        ui.widen(old, true);
        if ui.reads() {
            let mut text = Text::new();
            foot(state, &mut text);
            ui.add(Part::new(Widget::Note, 5, plan.foot).with(OWN), text.bytes());
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
        paint_parts::<Self>(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        match id {
            UNDO => prefs::undo(state),
            NORMAL => prefs::all_normal(state),
            FILE => {
                let file = state.prefs.file;
                apps::open_thing(state, file);
            }
            _ => {
                if let Some(pref) = pref(id.wrapping_sub(BACK)) {
                    pref.set(state, pref.normal());
                    // The button is gone now, so the keyboard goes on to the control.
                    if state.window(slot).focus == id {
                        state.window_mut(slot).focus = CONTROL + pref as u32;
                    }
                }
            }
        }
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if let Some(pref) = pref(id.wrapping_sub(CONTROL)) {
            pref.set(state, value);
        }
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        match pref(id.wrapping_sub(CONTROL)) {
            Some(pref) => pref.range()[1] as u32 + 1,
            None => 0,
        }
    }

    fn option(state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        if let Some(pref) = pref(id.wrapping_sub(CONTROL)) {
            prefs::say_choice(state, pref, number as i32, out);
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        let (scale, held) = (state.scale(), state.held);
        let place = plan(scale, state.body(slot)).search;
        let x = input.x + state.body(slot).x;
        let apps = &mut state.apps;
        let me = &mut apps.options;
        let before = me.search.bytes().len();
        match input.act {
            Act::Press if input.part == SEARCH => {
                me.search.press(&state.metrics, scale, place, x, held & SHIFT != 0);
                return;
            }
            Act::Drag if input.part == SEARCH => {
                me.search.press(&state.metrics, scale, place, x, true);
                return;
            }
            Act::Char => me.search.typed(input.code),
            Act::Key if input.code == key::ESCAPE => me.search.set(&[]),
            Act::Key if input.code == b'Z' as u32 && held & CTRL != 0 => {
                prefs::undo(state);
                return;
            }
            Act::Key => me.search.key(input.code, held, &mut apps.clipboard),
            _ => return,
        }
        if me.search.bytes().len() != before {
            // Other settings are in the list now.
            state.window_mut(slot).scroll = 0;
        }
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        plan(state.scale(), body).list
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        count(state) as i32 * state.px(CARD + tile::GAP) + state.px(4)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        plan(state.scale(), state.body(slot)).search.contains(x, y)
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        state.apps.options.search.check()
    }
}

const fn pref(number: u32) -> Option<Pref> {
    if (number as usize) < COUNT { Some(Pref::ALL[number as usize]) } else { None }
}

/// True if the search finds it, by its name, by what it does or by its name in the file.
fn is_wanted(state: &Desktop, pref: Pref) -> bool {
    let wanted = state.apps.options.search.bytes();
    wanted.is_empty()
        || finds(pref.name().bytes(), wanted)
        || finds(pref.about().bytes(), wanted)
        || finds(pref.key().bytes(), wanted)
}

fn count(state: &Desktop) -> u32 {
    let (mut i, mut count) = (0, 0);
    while i < COUNT {
        count += is_wanted(state, Pref::ALL[i]) as u32;
        i += 1;
    }
    count
}

fn has_file(state: &Desktop) -> bool {
    state.apps.files.is_there(state.prefs.file)
}

// ---- Where things are ----

struct Plan {
    search: Rect,
    buttons: [Rect; 3],
    list: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let pad = scale.px(PAD);
    let (y, h, gap) = (body.y + scale.px(12), scale.px(32), scale.px(8));
    let file = Rect::new(body.right() - pad - scale.px(112), y, scale.px(112), h);
    let normal = Rect::new(file.x - gap - scale.px(144), y, scale.px(144), h);
    let undo = Rect::new(normal.x - gap - scale.px(72), y, scale.px(72), h);
    let top = scale.px(56);
    let low = scale.px(30);
    Plan {
        search: Rect::new(body.x + pad, y, undo.x - gap - body.x - pad, h),
        buttons: [undo, normal, file],
        list: Rect { y: body.y + top, h: max(body.h - top - low, 1), ..body },
        foot: Rect { y: body.bottom() - low, h: low, ..body },
    }
}

/// The box of one setting.
fn card(scale: Scale, list: Rect, scroll: i32, row: i32) -> Rect {
    let pad = scale.px(PAD);
    let y = list.y - scroll + row * scale.px(CARD + tile::GAP);
    Rect::new(list.x + pad, y, list.w - 2 * pad, scale.px(CARD))
}

fn control(scale: Scale, card: Rect) -> Rect {
    let (w, h) = (scale.px(176), scale.px(32));
    Rect::new(card.right() - scale.px(16) - w, card.y + (card.h - h) / 2, w, h)
}

fn back_place(scale: Scale, card: Rect) -> Rect {
    let w = scale.px(80);
    let control = control(scale, card);
    Rect { x: control.x - scale.px(8) - w, w, ..control }
}

fn card_parts(state: &Desktop, pref: Pref, card: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let number = pref as u32;
    if ui.reads() {
        let mut text = Text::<160>::new();
        text.add(pref.about().bytes());
        text.push(b' ');
        small_print(pref, &mut text);
        let note = Part::new(Widget::Note, NOTE + number, card).with(OWN);
        ui.add_with(note, pref.name().bytes(), text.bytes());
    }
    let widget = match pref.form() {
        Form::Switch => Widget::Switch,
        Form::Choice => Widget::Choice,
        Form::Number => Widget::Number,
    };
    let part = Part::new(widget, CONTROL + number, control(scale, card));
    prefs::part(state, pref, part, ui);
    if pref.get(state) != pref.normal() {
        let part = Part::new(Widget::Link, BACK + number, back_place(scale, card));
        ui.add_with(part, b"Put back", pref.name().bytes());
    }
}

/// Its name in the file, and what it is normally.
fn small_print(pref: Pref, out: &mut Text<160>) {
    out.add(pref.key().bytes());
    out.add(b", normally ");
    let mut normal = Label::new();
    pref.say(pref.normal(), &mut normal);
    let mut i = 0;
    while i < normal.len() {
        out.push(normal.bytes()[i].to_ascii_lowercase());
        i += 1;
    }
}

/// Where the settings are kept, or what is wrong with that.
fn foot(state: &Desktop, out: &mut Text<160>) {
    if state.prefs.trouble == NOT_SAVED {
        out.add(b"The settings cannot be saved. The disk may be full.");
    } else if state.prefs.trouble != FINE {
        out.add(b"The file is longer than 4 KB, so it is neither read nor changed.");
    } else if state.prefs.bad_line != 0 && has_file(state) {
        out.add(b"Line ");
        out.number(state.prefs.bad_line as u64);
        out.add(b" of the file makes no sense, so it was passed over.");
    } else if has_file(state) {
        let mut path = Text::new();
        if state.apps.files.path(state.prefs.file, Style::Windows, &mut path).is_ok() {
            out.add(b"Kept in ");
            out.add(path.bytes());
        }
    } else {
        out.add(b"Nothing was changed yet. The first change makes the file.");
    }
}

// ---- Drawing ----

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let plan = plan(p.scale, body);
    let me = &state.apps.options;
    let quiet = p.colour(Role::Quiet);
    let typing = state.active == slot && state.window(slot).focus == 0 && state.caret_on();
    me.search.draw(p, &state.metrics, plan.search, typing);
    if me.search.bytes().is_empty() {
        let hint = Rect { x: plan.search.x + p.px(12), w: plan.search.w - p.px(20), ..plan.search };
        p.text(Face::Body, hint, Align::Left, words!("Search"), quiet);
    }

    let old = p.narrow(plan.list);
    let scroll = state.window(slot).scroll;
    let (mut i, mut row) = (0, 0);
    while i < COUNT {
        let pref = Pref::ALL[i];
        i += 1;
        if !is_wanted(state, pref) {
            continue;
        }
        let card = card(p.scale, plan.list, scroll, row);
        row += 1;
        if p.hidden(&card) {
            continue;
        }
        tile::back(p, card);
        let changed = pref.get(state) != pref.normal();
        let end = if changed { back_place(p.scale, card).x } else { control(p.scale, card).x };
        // The small print has a line of its own below.
        let upper = Rect { h: card.h - p.px(18), ..card };
        let below =
            tile::label(p, upper, end - p.px(12), pref.name().bytes(), pref.about().bytes());
        let mut small = Text::new();
        small_print(pref, &mut small);
        let x = card.x + p.px(16);
        let line = Rect::new(x, below, end - p.px(12) - x, p.px(18));
        p.text(Face::Caption, line, Align::Left, small.bytes(), quiet);
        if changed {
            // A mark in front of what was changed, so that it is easy to find.
            let bar = Rect::new(card.x, card.y + p.px(20), p.px(3), card.h - p.px(40));
            p.fill(bar, p.px(1), p.look.accent());
        }
    }
    if row == 0 {
        let place = Rect { y: plan.list.y + p.px(16), h: p.px(30), ..plan.list };
        p.text(Face::Body, place, Align::Middle, words!("No setting has this in it"), quiet);
    }
    p.widen(old);

    p.fill(Rect { h: 1, ..plan.foot }, 0, p.colour(Role::Outline));
    let inside = Rect { x: plan.foot.x + p.px(PAD), w: plan.foot.w - 2 * p.px(PAD), ..plan.foot };
    let mut found = Text::<32>::new();
    found.number(count(state) as u64);
    found.add(b" of ");
    found.number(COUNT as u64);
    found.add(b" settings");
    p.text(Face::Caption, inside, Align::Right, found.bytes(), quiet);
    let mut text = Text::new();
    foot(state, &mut text);
    let w = inside.w - p.width(Face::Caption, found.bytes()) - p.px(12);
    p.text(Face::Caption, Rect { w, ..inside }, Align::Left, text.bytes(), quiet);
}
