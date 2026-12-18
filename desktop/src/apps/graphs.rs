//! Performance: how busy the PC was in the last minutes. Every point was measured, see
//! `machine.rs`. Where nobody measured, the graph has a gap and the figures say so.

use chos_shell::text::Text;

use crate::apps::{App, Group, Program, paint_parts, tasks};
use crate::control::{CHOSEN, Label, OWN, PASS, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, Scale, max, min};
use crate::icon::Icon;
use crate::machine;
use crate::state::{State as Desktop, WINDOWS};
use crate::theme::{Role, fade};
use crate::tile;
use crate::words;
use crate::words::{Words, amount};

/// Ten minutes, one sample for each second.
const SAMPLES: usize = 600;
/// How many bars a graph has.
const BARS: usize = 60;

#[repr(C)]
pub struct State {
    /// The last samples of everything, going round. A sample is the value plus one, or zero
    /// where it was not measured. `at` is the next place.
    samples: [[u32; SAMPLES]; KINDS],
    at: u32,
    shown: u32,
    /// 0 for the last minute, 1 for the last ten.
    long: u32,
}

pub type Memory = State;

// What is measured.
const CARD: usize = 0;
const CARD_MEMORY: usize = 1;
const PROCESSOR: usize = 2;
const MEMORY: usize = 3;
const PICTURE: usize = 4;
const POWER: usize = 5;
const HEAT: usize = 6;
const KINDS: usize = 7;

const NAMES: [Words; KINDS] = [
    words!("Graphics card"),
    words!("Graphics memory"),
    words!("Processor"),
    words!("Memory"),
    words!("Time for a picture"),
    words!("Power"),
    words!("Temperature"),
];
const ABOUT: [Words; KINDS] = [
    words!("How much of the time the card worked, for all programs together"),
    words!("Used on the whole card, by all programs together"),
    words!("How much of the time it worked, for everything on this PC that Linux sees"),
    words!("Used by everything on this PC that Linux sees"),
    words!("From the input to the finished picture of chos"),
    words!("What the graphics card takes"),
    words!("Of the graphics card"),
];

// The numbers of the parts. The kinds come first, from 1.
const TIME: u32 = 20;
const GRAPH: u32 = 21;
const FIGURES: u32 = 30;

pub struct This;

impl Program for This {
    const APP: App = App::Graphs;
    const NAME: Words = words!("Performance");
    const WORDS: Words = words!("graphs monitor speed memory resource temperature power busy");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Curve;
    const SIZE: [i32; 2] = [760, 480];
    const SMALLEST: [i32; 2] = [560, 320];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;

    fn parts(state: &Desktop, _slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, body, p);
        paint_parts::<Self>(state, slot, body, p);
    }

    fn press(state: &mut Desktop, _slot: u32, id: u32) {
        if id >= 1 && id <= KINDS as u32 {
            state.apps.graphs.shown = id - 1;
        }
    }

    fn set(state: &mut Desktop, _slot: u32, _id: u32, value: i32) {
        state.apps.graphs.long = (value != 0) as u32;
    }

    fn options(_state: &Desktop, _slot: u32, _id: u32) -> u32 {
        2
    }

    fn option(_state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        out.add(time_name(number).bytes());
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.graphs;
        if me.shown >= KINDS as u32 || me.at >= SAMPLES as u32 || me.long > 1 {
            return Err("the graphs show nothing that exists");
        }
        Ok(())
    }
}

const fn time_name(number: u32) -> Words {
    if number == 0 { words!("The last minute") } else { words!("The last 10 minutes") }
}

// ---- Measuring ----

/// Takes one sample of everything each second, also while the window is closed.
pub fn tick(state: &mut Desktop, old: u32, now: u32) {
    let seconds = (now / 1000).saturating_sub(old / 1000);
    if seconds == 0 {
        return;
    }
    let mut i = 0;
    // If chos did nothing for a while, nothing was measured in that time.
    while i + 1 < min(seconds as i32, SAMPLES as i32) {
        keep(&mut state.apps.graphs, &[0; KINDS]);
        i += 1;
    }
    let mut sample = [0; KINDS];
    let mut kind = 0;
    while kind < KINDS {
        sample[kind] = match measured(state, kind) {
            Some(value) if value < u32::MAX as u64 => value as u32 + 1,
            _ => 0,
        };
        kind += 1;
    }
    keep(&mut state.apps.graphs, &sample);
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.shows(slot) && matches!(state.window(slot).app, App::Graphs) {
            state.changed = 1;
        }
        slot += 1;
    }
}

fn keep(me: &mut State, sample: &[u32; KINDS]) {
    let mut kind = 0;
    while kind < KINDS {
        me.samples[kind][me.at as usize] = sample[kind];
        kind += 1;
    }
    me.at = (me.at + 1) % SAMPLES as u32;
}

/// What something is now, if that is known.
fn measured(state: &Desktop, kind: usize) -> Option<u64> {
    let some = |value: u32| if value > 0 { Some(value as u64) } else { None };
    match kind {
        CARD => machine::number(state, machine::CARD_BUSY),
        CARD_MEMORY => some(state.facts.used_mib),
        PROCESSOR => machine::number(state, machine::PROCESSOR_BUSY),
        MEMORY => machine::number(state, machine::MEMORY_USED),
        PICTURE => some(tasks::last_time(state)),
        POWER => machine::number(state, machine::CARD_POWER),
        _ => machine::number(state, machine::CARD_HEAT),
    }
}

/// What the top of a graph stands for.
fn full(state: &Desktop, kind: usize, most: u32) -> u32 {
    match kind {
        CARD | PROCESSOR => 1000,
        CARD_MEMORY => max(state.facts.card_mib as i32, 1) as u32,
        MEMORY => match machine::number(state, machine::MEMORY) {
            Some(all) if all > 0 && all < u32::MAX as u64 => all as u32,
            _ => most,
        },
        // At least the time of one picture on a 60 Hz screen.
        PICTURE => {
            if most > 16_667 {
                most
            } else {
                16_667
            }
        }
        POWER => next_step(most, 50_000),
        _ => {
            if most > 100 {
                most
            } else {
                100
            }
        }
    }
}

fn next_step(value: u32, step: u32) -> u32 {
    value.div_ceil(step).clamp(1, u32::MAX / step) * step
}

/// The samples that are shown, put together into bars. Each is a value plus one, or zero.
struct Curve {
    bars: [u32; BARS],
    known: u32,
    least: u32,
    most: u32,
    average: u32,
}

fn curve(me: &State, kind: usize) -> Curve {
    let each = if me.long != 0 { SAMPLES / BARS } else { 1 };
    let mut curve = Curve { bars: [0; BARS], known: 0, least: u32::MAX, most: 0, average: 0 };
    let mut all = 0u64;
    // From the oldest one that is shown to the newest.
    let mut i = 0;
    while i < BARS {
        let (mut sum, mut count, mut j) = (0u64, 0, 0);
        while j < each {
            let back = (BARS - i) * each - j;
            let sample = me.samples[kind][(me.at as usize + SAMPLES - back) % SAMPLES];
            if sample > 0 {
                let value = sample - 1;
                sum += value as u64;
                count += 1;
                curve.least = if value < curve.least { value } else { curve.least };
                curve.most = if value > curve.most { value } else { curve.most };
            }
            j += 1;
        }
        if let Some(average) = sum.checked_div(count) {
            curve.bars[i] = average as u32 + 1;
            curve.known += count as u32;
            all += sum;
        }
        i += 1;
    }
    curve.average = all.checked_div(curve.known as u64).unwrap_or(0) as u32;
    curve
}

type Value = Text<64>;

/// Writes a value with its unit.
fn say(kind: usize, value: u32, out: &mut Value) {
    let value = value as u64;
    match kind {
        CARD | PROCESSOR => {
            out.number((value + 5) / 10);
            out.push(b'%');
        }
        CARD_MEMORY => amount(value << 20, out),
        MEMORY => amount(value << 10, out),
        PICTURE => {
            out.number(value / 1000);
            out.push(b'.');
            out.number_right(value % 1000 / 10, 2, b'0');
            out.add(b" ms");
        }
        POWER => {
            out.number((value + 500) / 1000);
            out.add(b" W");
        }
        _ => {
            out.number(value);
            out.add(words!(" °C").bytes());
        }
    }
}

fn say_now(state: &Desktop, kind: usize, out: &mut Value) {
    match measured(state, kind) {
        Some(value) if value < u32::MAX as u64 => say(kind, value as u32, out),
        _ => out.add(b"Not known"),
    }
}

const FIGURE_NAMES: [Words; 4] =
    [words!("Now"), words!("On average"), words!("At least"), words!("At most")];

fn figure(state: &Desktop, curve: &Curve, number: usize, out: &mut Value) {
    let kind = state.apps.graphs.shown as usize;
    match number {
        0 => say_now(state, kind, out),
        _ if curve.known == 0 => out.add(b"Not known"),
        1 => say(kind, curve.average, out),
        2 => say(kind, curve.least, out),
        _ => say(kind, curve.most, out),
    }
}

// ---- Where things are ----

const PAD: i32 = 16;
const TAB: i32 = 50;

struct Plan {
    side: Rect,
    title: Rect,
    time: Rect,
    graph: Rect,
    figures: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let pad = scale.px(PAD);
    let side = Rect { w: min(scale.px(210), body.w * 2 / 5), ..body };
    let page = Rect { x: side.right(), w: body.w - side.w, ..body }.inset(pad);
    let time = Rect::new(page.right() - scale.px(170), page.y, scale.px(170), scale.px(32));
    let title = Rect { w: max(time.x - scale.px(8) - page.x, 1), h: scale.px(32), ..page };
    let figures = Rect { y: page.bottom() - scale.px(48), h: scale.px(48), ..page };
    // The line about it, and room for the words above and below the graph.
    let top = title.bottom() + scale.px(22 + 20);
    let graph = Rect { y: top, h: max(figures.y - scale.px(30) - top, 1), ..page };
    Plan { side, title, time, graph, figures }
}

fn tab(scale: Scale, side: Rect, number: usize) -> Rect {
    let pad = scale.px(8);
    let h = min(scale.px(TAB), (side.h - 2 * pad) / KINDS as i32);
    Rect::new(side.x + pad, side.y + pad + number as i32 * h, side.w - 2 * pad, h)
}

fn figure_place(figures: Rect, number: usize) -> Rect {
    let w = figures.w / 4;
    Rect { x: figures.x + number as i32 * w, w, ..figures }
}

fn parts(state: &Desktop, body: Rect, ui: &mut Ui) {
    let plan = plan(state.scale(), body);
    let me = &state.apps.graphs;
    let mut i = 0;
    while i < KINDS {
        let mut now = Value::new();
        if ui.reads() {
            say_now(state, i, &mut now);
        }
        let part = Part::new(Widget::Tab, i as u32 + 1, tab(state.scale(), plan.side, i));
        let here = me.shown == i as u32;
        let part = part.with(OWN).when(here, CHOSEN).when(!here, PASS);
        ui.add_with(part, NAMES[i].bytes(), now.bytes());
        i += 1;
    }
    let time = Part::new(Widget::Choice, TIME, plan.time).value(me.long as i32, 0, 1, 1);
    ui.add_with(time, b"Shown", time_name(me.long).bytes());
    if !ui.reads() {
        return;
    }
    let curve = curve(me, me.shown as usize);
    let graph = Part::new(Widget::Note, GRAPH, plan.graph).with(OWN);
    let about = ABOUT[me.shown as usize];
    if curve.known == 0 {
        ui.add_with(graph, NOTHING.bytes(), about.bytes());
    } else {
        ui.add_with(graph, NAMES[me.shown as usize].bytes(), about.bytes());
    }
    let mut i = 0;
    while i < 4 {
        let mut value = Value::new();
        figure(state, &curve, i, &mut value);
        let part = Part::new(Widget::Note, FIGURES + i as u32, figure_place(plan.figures, i));
        ui.add_with(part.with(OWN), FIGURE_NAMES[i].bytes(), value.bytes());
        i += 1;
    }
}

const NOTHING: Words = words!("Nothing was measured in this time");

// ---- Drawing ----

fn draw(state: &Desktop, body: Rect, p: &mut Painter) {
    let plan = plan(p.scale, body);
    let me = &state.apps.graphs;
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let line = p.colour(Role::Outline);
    p.fill(Rect { x: plan.side.right() - 1, w: 1, ..plan.side }, 0, line);
    let mut i = 0;
    while i < KINDS {
        let place = tab(p.scale, plan.side, i).inset(1);
        p.row(place, me.shown == i as u32, true);
        if me.shown == i as u32 {
            let mark = Rect { y: place.y + p.px(12), w: p.px(3), h: place.h - p.px(24), ..place };
            p.fill(mark, p.px(1), p.look.accent());
        }
        let inside = place.inset(p.px(4));
        let inside = Rect { x: inside.x + p.px(6), w: inside.w - p.px(12), ..inside };
        let name = Rect { h: inside.h / 2, ..inside };
        p.text(Face::Body, name, Align::Left, NAMES[i], text);
        let mut now = Value::new();
        say_now(state, i, &mut now);
        let below = Rect { y: name.bottom(), ..name };
        p.text(Face::Caption, below, Align::Left, now.bytes(), quiet);
        i += 1;
    }

    let kind = me.shown as usize;
    let curve = curve(me, kind);
    // The longest name does not fit in large letters in a narrow window.
    let face = if plan.title.w < p.px(240) { Face::Strong } else { Face::Title };
    p.text(face, plan.title, Align::Left, NAMES[kind], text);
    let about =
        Rect { y: plan.title.bottom() + p.px(2), h: p.px(18), w: plan.graph.w, ..plan.title };
    p.text(Face::Caption, about, Align::Left, ABOUT[kind], quiet);
    draw_curve(state, kind, &curve, plan.graph, p);
    let mut i = 0;
    while i < 4 {
        let place = figure_place(plan.figures, i);
        let name = Rect { h: p.px(18), ..place };
        p.text(Face::Caption, name, Align::Left, FIGURE_NAMES[i], quiet);
        let mut value = Value::new();
        figure(state, &curve, i, &mut value);
        let below = Rect { y: name.bottom(), h: p.px(28), w: place.w - p.px(4), ..place };
        p.text(Face::Strong, below, Align::Left, value.bytes(), text);
        i += 1;
    }
}

fn draw_curve(state: &Desktop, kind: usize, curve: &Curve, area: Rect, p: &mut Painter) {
    let (quiet, line) = (p.colour(Role::Quiet), p.colour(Role::Outline));
    let full = full(state, kind, curve.most);
    let above = Rect { y: area.y - p.px(18), h: p.px(18), ..area };
    let below = Rect { y: area.bottom() + p.px(2), ..above };
    if curve.known > 0 {
        let mut top = Value::new();
        say(kind, full, &mut top);
        p.text(Face::Caption, above, Align::Right, top.bytes(), quiet);
    }
    let long = state.apps.graphs.long != 0;
    let start = if long { words!("10 minutes ago") } else { words!("1 minute ago") };
    p.text(Face::Caption, below, Align::Left, start, quiet);
    p.text(Face::Caption, below, Align::Right, words!("Now"), quiet);

    tile::back(p, area);
    let inside = area.inset(1);
    if curve.known == 0 {
        p.text(Face::Body, inside, Align::Middle, NOTHING, quiet);
        return;
    }
    if inside.w <= 0 || inside.h <= 0 {
        return; // A very low window has no room for the bars.
    }
    let grid = fade(line, 70);
    let mut i = 1;
    while i < 4 {
        p.fill(Rect { y: inside.y + inside.h * i / 4, h: 1, ..inside }, 0, grid);
        i += 1;
    }
    let mut i = 0;
    while i < BARS {
        let x = inside.x + inside.w * i as i32 / BARS as i32;
        let next = inside.x + inside.w * (i as i32 + 1) / BARS as i32;
        let sample = curve.bars[i];
        i += 1;
        if sample == 0 {
            continue;
        }
        let value = (sample - 1) as u64;
        let h = min((value * inside.h as u64).div_ceil(full as u64) as i32, inside.h);
        // Even nothing gets a line, because it was measured.
        let edge = max(min(p.px(2), inside.h), 1);
        let bar = Rect::new(x, inside.bottom() - h, next - x, h);
        if h > 0 {
            p.fill(bar, 0, fade(p.look.accent(), 30));
        }
        p.fill(Rect { y: inside.bottom() - max(h, edge), h: edge, ..bar }, 0, p.look.accent());
    }
}
