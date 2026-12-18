//! System Information: everything known about this PC on one page. Each line was measured or
//! counted, or is how chos was built. What nobody measured says "Not known".

use chos_shell::files::{BLOCK, BLOCKS, ENTRIES};
use chos_shell::text::Text;

use crate::apps::{Act, App, COUNT, Group, Input, Program, paint_parts};
use crate::control::{OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, max};
use crate::icon::{Icon, WEIGHT};
use crate::machine;
use crate::place::Action;
use crate::state::{CTRL, State};
use crate::theme::Role;
use crate::tile;
use crate::words;
use crate::words::{Words, amount};

/// It remembers nothing.
pub type Memory = [u32; 0];

/// What stands behind the name of a line.
type Value = Text<128>;

const GROUPS: usize = 6;
/// The number of the first line of each group, and of the one after the last.
const STARTS: [u32; GROUPS + 1] = [0, 5, 11, 16, 19, 22, 25];
const LINES: u32 = STARTS[GROUPS];
const GROUP_NAMES: [Words; GROUPS] = [
    words!("chos"),
    words!("Graphics card"),
    words!("Processor and memory"),
    words!("Picture"),
    words!("Files"),
    words!("Connections"),
];
const GROUP_ICONS: [Icon; GROUPS] =
    [Icon::Mark, Icon::Chart, Icon::Computer, Icon::Picture, Icon::Folder, Icon::Link];

// The numbers of the parts. The lines come first, from 1.
const HEADS: u32 = 50;
const COPY: u32 = 60;
const HINT: u32 = 61;

const PAD: i32 = 16;
const HEAD: i32 = 40;
const ROW: i32 = 34;
const GAP: i32 = 12;
const FOOT: i32 = 56;

const C: u32 = b'C' as u32;

pub struct This;

impl Program for This {
    const APP: App = App::Info;
    const NAME: Words = words!("System Information");
    const WORDS: Words = words!("specifications hardware version details processor memory driver");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Information;
    const SIZE: [i32; 2] = [680, 560];
    const SMALLEST: [i32; 2] = [560, 260];
    const SINGLE: bool = true;

    fn parts(state: &State, slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, slot, body, ui);
    }

    fn draw(state: &State, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
        paint_parts::<Self>(state, slot, body, p);
    }

    fn press(state: &mut State, _slot: u32, id: u32) {
        if id == COPY {
            copy(state);
        }
    }

    fn event(state: &mut State, slot: u32, input: &Input) {
        let step = match input.code {
            _ if !matches!(input.act, Act::Key) => return,
            C if state.held & CTRL != 0 => return copy(state),
            key::UP => -ROW,
            key::DOWN => ROW,
            key::PAGE_UP => -8 * ROW,
            key::PAGE_DOWN => 8 * ROW,
            key::HOME => -10_000,
            key::END => 10_000,
            _ => return,
        };
        let step = state.px(step.abs()) * step.signum();
        state.window_mut(slot).scroll = max(state.window(slot).scroll + step, 0);
        state.settle_scroll(slot);
    }

    fn view(state: &State, _slot: u32, body: Rect) -> Rect {
        view(state.scale(), body)
    }

    fn height(state: &State, _slot: u32) -> i32 {
        let last = group(state.scale(), Rect::new(0, 0, 0, 0), GROUPS - 1);
        last.bottom() + state.px(PAD)
    }

    fn menu(_state: &State, _slot: u32) -> &'static [Action] {
        &[Action::Copy]
    }

    fn can(_state: &State, _slot: u32, action: Action) -> bool {
        matches!(action, Action::Copy)
    }

    fn perform(state: &mut State, _slot: u32, action: Action) {
        if matches!(action, Action::Copy) {
            copy(state);
        }
    }
}

// ---- Where things are ----

fn view(scale: Scale, body: Rect) -> Rect {
    Rect { h: max(body.h - scale.px(FOOT), 1), ..body }
}

fn copy_place(scale: Scale, body: Rect) -> Rect {
    let (w, h, pad) = (scale.px(112), scale.px(32), scale.px(PAD));
    Rect::new(body.right() - pad - w, body.bottom() - (scale.px(FOOT) + h) / 2, w, h)
}

/// The box of a group. `page` is the view, moved up by as much as it is scrolled.
fn group(scale: Scale, page: Rect, number: usize) -> Rect {
    let pad = scale.px(PAD);
    let above = STARTS[number] as i32 * scale.px(ROW);
    let y = page.y + pad + above + number as i32 * scale.px(HEAD + GAP);
    let lines = (STARTS[number + 1] - STARTS[number]) as i32;
    Rect::new(page.x + pad, y, page.w - 2 * pad, scale.px(HEAD) + lines * scale.px(ROW))
}

/// One line inside the box of its group.
fn line(scale: Scale, group: Rect, number: i32) -> Rect {
    let h = scale.px(ROW);
    Rect { y: group.y + scale.px(HEAD) + number * h, h, ..group }
}

fn page(state: &State, slot: u32, body: Rect) -> Rect {
    view(state.scale(), body).moved(0, -state.window(slot).scroll)
}

fn parts(state: &State, slot: u32, body: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let page = page(state, slot, body);
    let old = ui.narrow(view(scale, body), true);
    let mut g = 0;
    while g < GROUPS {
        let place = group(scale, page, g);
        let head = Rect { h: scale.px(HEAD), ..place };
        ui.add(Part::new(Widget::Note, HEADS + g as u32, head).with(OWN), GROUP_NAMES[g]);
        let mut i = STARTS[g];
        while i < STARTS[g + 1] {
            let mut value = Value::new();
            let name = if ui.reads() { fact(state, i, &mut value) } else { words!("") };
            let place = line(scale, place, (i - STARTS[g]) as i32);
            let part = Part::new(Widget::Note, i + 1, place).with(OWN);
            ui.add_with(part, name.bytes(), value.bytes());
            i += 1;
        }
        g += 1;
    }
    ui.widen(old, true);
    if ui.reads() {
        let mut text = Value::new();
        hint(state, &mut text);
        let foot = Rect { y: body.bottom() - scale.px(FOOT), h: scale.px(FOOT), ..body };
        ui.add(Part::new(Widget::Note, HINT, foot).with(OWN), text.bytes());
    }
    ui.add(Part::new(Widget::Button, COPY, copy_place(scale, body)), words!("Copy all"));
}

// ---- What is known ----

fn or_unknown(text: &[u8], out: &mut Value) {
    out.add(if text.is_empty() { b"Not known" } else { text });
}

fn kib(state: &State, which: u32, out: &mut Value) {
    match machine::number(state, which) {
        Some(kib) => amount(kib * 1024, out),
        None => out.add(b"Not known"),
    }
}

/// Writes thousandths as a whole number of percent.
fn percent(thousandths: u64, out: &mut Value) {
    out.number((thousandths + 5) / 10);
    out.push(b'%');
}

/// What a line says. Returns its name.
fn fact(state: &State, number: u32, out: &mut Value) -> Words {
    match number {
        0..5 => about_chos(state, number, out),
        5..11 => about_card(state, number - 5, out),
        11..16 => about_processor(state, number - 11, out),
        16..19 => about_picture(state, number - 16, out),
        19..22 => about_files(state, number - 19, out),
        22 => {
            out.add(b"No network card is connected yet");
            words!("Network")
        }
        23 => {
            out.add(b"None is connected yet");
            words!("Drives")
        }
        _ => {
            out.add(b"There is none yet");
            words!("Sound")
        }
    }
}

fn about_chos(state: &State, number: u32, out: &mut Value) -> Words {
    match number {
        0 => {
            out.add(b"0.1, still being built");
            words!("Version")
        }
        1 => {
            out.add(b"The graphics card, which decides and draws it all");
            words!("Runs on")
        }
        2 => {
            out.add(b"A test program, not from power-on yet");
            words!("Started from")
        }
        3 => {
            let minutes = state.ms as u64 / 60_000;
            if minutes >= 60 {
                out.number(minutes / 60);
                out.add(b" h ");
            }
            out.number(minutes % 60);
            out.add(b" min");
            words!("Running for")
        }
        _ => {
            let (mut ready, mut i) = (0, 0);
            while i < COUNT {
                ready += App::ALL[i as usize].is_built() as u64;
                i += 1;
            }
            out.number(ready);
            out.add(b" ready to use, ");
            out.number(state.count as u64);
            out.add(if state.count == 1 { b" window open".as_slice() } else { b" windows open" });
            words!("Programs")
        }
    }
}

fn about_card(state: &State, number: u32, out: &mut Value) -> Words {
    let facts = &state.facts;
    match number {
        0 => {
            or_unknown(&facts.card_name[..facts.card_name_len as usize], out);
            words!("Name")
        }
        1 => {
            if facts.card_mib == 0 {
                or_unknown(b"", out);
            } else {
                amount((facts.card_mib as u64) << 20, out);
            }
            words!("Memory")
        }
        2 => {
            if facts.used_mib == 0 {
                or_unknown(b"", out);
            } else {
                amount((facts.used_mib as u64) << 20, out);
                if facts.ours_kib != 0 {
                    out.add(b", of which chos has ");
                    amount((facts.ours_kib as u64) << 10, out);
                }
            }
            words!("In use")
        }
        3 => {
            match machine::number(state, machine::UNITS) {
                Some(units) => out.number(units),
                None => or_unknown(b"", out),
            }
            words!("Groups of cores")
        }
        4 => {
            or_unknown(machine::text(state, machine::DRIVER), out);
            words!("Driver")
        }
        _ => {
            let mut any = false;
            if let Some(busy) = machine::number(state, machine::CARD_BUSY) {
                percent(busy, out);
                out.add(b" busy");
                any = true;
            }
            if let Some(heat) = machine::number(state, machine::CARD_HEAT) {
                out.add(if any { b", " } else { b"" });
                out.number(heat);
                out.add(words!(" °C").bytes());
                any = true;
            }
            if let Some(power) = machine::number(state, machine::CARD_POWER) {
                out.add(if any { b", " } else { b"" });
                out.number((power + 500) / 1000);
                out.add(b" W");
                any = true;
            }
            if !any {
                or_unknown(b"", out);
            }
            words!("Now")
        }
    }
}

fn about_processor(state: &State, number: u32, out: &mut Value) -> Words {
    match number {
        0 => {
            or_unknown(machine::text(state, machine::PROCESSOR_NAME), out);
            words!("Processor")
        }
        1 => {
            match machine::number(state, machine::THREADS) {
                Some(threads) => {
                    out.number(threads);
                    out.add(b" things at the same time");
                }
                None => or_unknown(b"", out),
            }
            words!("It can do")
        }
        2 => {
            match machine::number(state, machine::PROCESSOR_BUSY) {
                Some(busy) => {
                    percent(busy, out);
                    out.add(b" busy. For chos it only passes on input");
                }
                None => out.add(b"For chos it only passes on input"),
            }
            words!("Now")
        }
        3 => {
            kib(state, machine::MEMORY, out);
            if machine::number(state, machine::MEMORY).is_some() {
                out.add(b", of which ");
                kib(state, machine::MEMORY_USED, out);
                out.add(b" in use");
            }
            words!("Memory")
        }
        _ => {
            or_unknown(machine::text(state, machine::SYSTEM_NAME), out);
            words!("Measured by")
        }
    }
}

fn about_picture(state: &State, number: u32, out: &mut Value) -> Words {
    match number {
        0 => {
            out.number(state.screen_w as u64);
            out.add(words!(" × ").bytes());
            out.number(state.screen_h as u64);
            out.add(b" points");
            words!("Size")
        }
        1 => {
            out.number(state.scale().percent() as u64);
            out.push(b'%');
            words!("Shown at")
        }
        _ => {
            let dark = state.look.dark != 0;
            out.add(if dark { b"Dark".as_slice() } else { b"Light" });
            words!("Theme")
        }
    }
}

fn about_files(state: &State, number: u32, out: &mut Value) -> Words {
    let usage = state.apps.files.usage();
    match number {
        0 => {
            out.add(b"The memory of the card. Shutting down erases them");
            words!("Kept in")
        }
        1 => {
            amount(usage.blocks as u64 * BLOCK as u64, out);
            out.add(b" of ");
            amount((BLOCKS * BLOCK) as u64, out);
            words!("Room used")
        }
        _ => {
            out.number(usage.entries as u64);
            out.add(b" of ");
            out.number(ENTRIES as u64);
            words!("Files and folders")
        }
    }
}

/// Says where the figures about the PC come from.
fn hint(state: &State, out: &mut Value) {
    if machine::text(state, machine::SYSTEM_NAME).is_empty() {
        out.add(b"Nobody has measured the PC yet.");
    } else {
        out.add(b"Linux measures the PC for chos, and may only see a part of it.");
    }
}

/// Puts the whole page on the clipboard, as text.
fn copy(state: &mut State) {
    // Longer than the page can be, so nothing is cut off.
    let mut all = Text::<3072>::new();
    let mut g = 0;
    while g < GROUPS {
        if g > 0 {
            all.push(b'\n');
        }
        all.add(GROUP_NAMES[g].bytes());
        all.push(b'\n');
        let mut i = STARTS[g];
        while i < STARTS[g + 1] {
            let mut value = Value::new();
            let name = fact(state, i, &mut value);
            all.add(b"  ");
            all.add(name.bytes());
            all.add(b": ");
            all.add(value.bytes());
            all.push(b'\n');
            i += 1;
        }
        g += 1;
    }
    state.apps.clipboard.set(all.bytes());
    state.notice(b"Everything on this page was copied");
}

// ---- Drawing ----

fn draw(state: &State, slot: u32, body: Rect, p: &mut Painter) {
    let view = view(p.scale, body);
    let page = page(state, slot, body);
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let pad = p.px(PAD);
    let old = p.narrow(view);
    let mut g = 0;
    while g < GROUPS {
        let place = group(p.scale, page, g);
        tile::back(p, place);
        let size = p.px(20);
        let head = Rect { x: place.x + pad, h: p.px(HEAD), ..place };
        let mark = Rect::new(head.x, head.y + (head.h - size) / 2, size, size);
        p.icon(GROUP_ICONS[g], mark, WEIGHT, p.look.accent());
        let name = Rect { x: mark.right() + p.px(10), ..head };
        p.text(Face::Strong, name, Align::Left, GROUP_NAMES[g], text);
        let mut i = STARTS[g];
        while i < STARTS[g + 1] {
            let line = line(p.scale, place, (i - STARTS[g]) as i32);
            let mut value = Value::new();
            let name = fact(state, i, &mut value);
            i += 1;
            p.fill(Rect { h: 1, ..line }, 0, p.colour(Role::Outline));
            let inside = Rect { x: line.x + pad, w: line.w - 2 * pad, ..line };
            let split = p.px(144);
            let left = Rect { w: split - p.px(8), ..inside };
            p.text(Face::Body, left, Align::Left, name, quiet);
            let right = Rect { x: inside.x + split, w: inside.w - split, ..inside };
            p.text(Face::Body, right, Align::Left, value.bytes(), text);
        }
        g += 1;
    }
    p.widen(old);
    let foot = Rect { y: view.bottom(), h: body.bottom() - view.bottom(), ..body };
    p.fill(Rect { h: 1, ..foot }, 0, p.colour(Role::Outline));
    let mut note = Value::new();
    hint(state, &mut note);
    let room = copy_place(p.scale, body).x - p.px(12) - body.x - pad;
    let first = Rect::new(body.x + pad, foot.y + p.px(11), room, p.px(17));
    tile::wrapped(p, Face::Caption, first, 2, note.bytes(), quiet);
}
