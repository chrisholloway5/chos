//! System log: what chos and its services did, the newest first.
//!
//! The log can have a thousand entries, which is too much to go through in one go on the
//! GPU. So the rows that match are collected a few at a time, while the old ones stay on the
//! screen.

use chos_services::clock::write_second;
use chos_services::graph::take;
use chos_services::log::{ENTRIES, Entry, Level, Log};
use chos_services::task::TASKS;
use chos_services::text::{self as plain, Name};
use chos_shell::text::{Text, lower};

use crate::apps::{Act, App, Apps, Group, Input, Program};
use crate::clipboard::Clipboard;
use crate::control::{Label, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::form::{self, Boxes};
use crate::geom::{Rect, Scale, max, min};
use crate::icon::Icon;
use crate::place::Action;
use crate::state::{CTRL, NONE, State as Desktop};
use crate::table::{self, Cell, Column, Table};
use crate::theme::{AMBER, CLOSE, Role};
use crate::tile;
use crate::words;
use crate::words::Words;

/// An entry in the log. If the place has another number by now, the entry is gone.
#[derive(Clone, Copy)]
#[repr(C)]
struct Found {
    place: u32,
    number: u32,
}

#[repr(C)]
pub struct State {
    /// The number of the chosen entry, or 0.
    chosen: u64,
    /// Up to which entry the rows are complete.
    seen: u64,
    /// The same for the rows that are being collected.
    started: u64,
    /// Show only what one service or task did. Empty for all.
    source: Name,
    /// Nothing less important than this. See [`LEVELS`].
    level: u32,
    find: Field,
    /// 1 if something else is asked for than what the rows show.
    stale: u32,
    /// 1 while rows are collected.
    collecting: u32,
    /// Where to go on.
    next: Found,
    found: u32,
    count: u32,
    /// Which of the two lists of rows is on the screen. The other one is being collected.
    shown: u32,
    unused: u32,
    rows: [[Found; ENTRIES]; 2],
}

pub type Memory = State;

pub struct This;

// The parts of the window.
const LEVEL: u32 = 1;
const SOURCE: u32 = 2;
const FIND: u32 = 3;
const COPY: u32 = 4;
const DETAILS: u32 = 5;

impl Program for This {
    const APP: App = App::Log;
    const NAME: Words = words!("System Log");
    const WORDS: Words = words!("events viewer errors history journalctl");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Journal;
    const SIZE: [i32; 2] = [880, 560];
    const SMALLEST: [i32; 2] = [480, 300];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = table::LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        let me = &mut state.apps.log;
        me.chosen = 0;
        me.level = 0;
        me.source.clear();
        me.find.set(b"");
        ask_again(me);
        me.count = 0;
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let scale = state.scale();
        let plan = plan(state, body);
        controls(state, &plan, ui);
        let find = Part::new(Widget::Field, FIND, plan.find).with(OWN);
        ui.add_with(find, b"Search in the log", state.apps.log.find.bytes());
        table::parts::<List>(state, slot, plan.table, ui);
        if plan.details.h > 0 {
            let mut text = Text::<400>::new();
            details(state, &mut text);
            let note = Part::new(Widget::Note, DETAILS, text_place(scale, &plan)).with(OWN);
            ui.add(note, text.bytes());
            if chosen(state).is_some() {
                ui.add(Part::new(Widget::Button, COPY, copy_place(scale, &plan)), words!("Copy"));
            }
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, _slot: u32, id: u32) {
        if id == COPY {
            copy(state);
        }
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        match id {
            LEVEL => LEVELS,
            SOURCE => sources(state),
            _ => 0,
        }
    }

    fn option(state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        if id == LEVEL {
            out.add(level_name(number).bytes());
        } else if number == 0 {
            out.add(b"From everything");
        } else {
            out.add(source(state, number).bytes());
        }
    }

    fn set(state: &mut Desktop, slot: u32, id: u32, value: i32) {
        match id {
            LEVEL => state.apps.log.level = value as u32,
            SOURCE => state.apps.log.source = source(state, value as u32),
            _ => return,
        }
        ask_again(&mut state.apps.log);
        state.window_mut(slot).scroll = 0;
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        let copies = input.code == u32::from(b'C') && state.held & CTRL != 0;
        if form::event::<This>(state, slot, input) {
            if matches!(input.act, Act::Key | Act::Char) {
                ask_again(&mut state.apps.log);
            }
        } else if matches!(input.act, Act::Key) && input.code == key::ESCAPE {
            state.apps.log.find.set(b"");
            ask_again(&mut state.apps.log);
        } else if matches!(input.act, Act::Key) && copies {
            copy(state);
        } else {
            table::event::<List>(state, slot, input);
        }
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        let scale = state.scale();
        table::list(scale, plan(state, body).table)
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        table::height::<List>(state)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        plan(state, state.body(slot)).find.contains(x, y)
    }

    fn is_busy(state: &Desktop, _slot: u32) -> bool {
        let me = &state.apps.log;
        me.stale != 0 || me.seen != state.apps.jobs.engine().log.last_number()
    }

    fn work(state: &mut Desktop, slot: u32) {
        let apps = &mut state.apps;
        if collect(&mut apps.log, &apps.jobs.engine().log) {
            state.changed = 1;
            state.settle_scroll(slot);
        }
    }

    fn menu(state: &Desktop, _slot: u32) -> &'static [Action] {
        if chosen(state).is_some() { &[Action::Copy] } else { &[] }
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        matches!(action, Action::Copy) && chosen(state).is_some()
    }

    fn perform(state: &mut Desktop, _slot: u32, _action: Action) {
        copy(state);
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.log;
        if me.count as usize > ENTRIES || me.found as usize > ENTRIES || me.shown > 1 {
            return Err("System Log has too many rows");
        }
        if me.level >= LEVELS {
            return Err("System Log looks for an unknown level");
        }
        me.find.check()
    }
}

impl Boxes for This {
    fn get(apps: &mut Apps, id: u32) -> Option<(&mut Field, &mut Clipboard)> {
        if id == FIND { Some((&mut apps.log.find, &mut apps.clipboard)) } else { None }
    }
}

impl State {
    pub fn rows_shown(&self) -> u32 {
        self.count
    }
}

/// Opens the log with only what one service or task did.
pub fn open_about(state: &mut Desktop, name: Name) {
    state.open(App::Log);
    let slot = state.active;
    if slot != NONE && matches!(state.window(slot).app, App::Log) {
        let me = &mut state.apps.log;
        me.source = name;
        me.level = 0;
        me.find.set(b"");
        ask_again(me);
        state.window_mut(slot).scroll = 0;
    }
}

// ---- What to look for ----

const LEVELS: u32 = 3;

const fn level_name(number: u32) -> Words {
    match number {
        0 => words!("Everything"),
        1 => words!("Warnings and errors"),
        _ => words!("Errors"),
    }
}

/// The least important level that shows.
const fn least(number: u32) -> u32 {
    match number {
        0 => Level::Debug as u32,
        1 => Level::Warning as u32,
        _ => Level::Error as u32,
    }
}

/// How many choices there are: everything, chos itself, every service and every task.
fn sources(state: &Desktop) -> u32 {
    let engine = state.apps.jobs.engine();
    let mut count = 2 + engine.installed().count_ones();
    let mut t = 0;
    while t < TASKS {
        count += engine.has_task(t) as u32;
        t += 1;
    }
    count
}

/// The name of one of them. Empty for everything.
fn source(state: &Desktop, number: u32) -> Name {
    let engine = state.apps.jobs.engine();
    let mut name = Name::new();
    if number == 0 {
        return name;
    }
    if number == 1 {
        name.set(b"system");
        return name;
    }
    let mut left = number - 2;
    let mut look = engine.installed();
    while look != 0 {
        let i = take(&mut look);
        if left == 0 {
            return engine.services[i].about.name;
        }
        left -= 1;
    }
    let mut t = 0;
    while t < TASKS {
        if engine.has_task(t) {
            if left == 0 {
                return engine.tasks[t].about.name;
            }
            left -= 1;
        }
        t += 1;
    }
    name
}

/// Which choice the present one is. It may be gone, and is everything then.
fn source_number(state: &Desktop) -> u32 {
    let count = sources(state);
    let wanted = state.apps.log.source;
    let mut i = 1;
    while i < count && !wanted.is_empty() {
        if plain::same(source(state, i).bytes(), wanted.bytes()) {
            return i;
        }
        i += 1;
    }
    0
}

fn ask_again(me: &mut State) {
    me.stale = 1;
    me.collecting = 0;
}

/// Looks at some more entries. True once the rows are complete.
fn collect(me: &mut State, log: &Log) -> bool {
    const AT_ONCE: u32 = 32;
    let new = 1 - me.shown as usize;
    if me.collecting == 0 {
        me.collecting = 1;
        me.stale = 0;
        me.found = 0;
        me.started = log.last_number();
        me.next = found_at(log, log.newest());
    }
    let mut looks = 0;
    while me.next.place != 0 {
        if looks == AT_ONCE {
            return false;
        }
        looks += 1;
        let entry = log.get(me.next.place);
        if entry.number as u32 != me.next.number {
            // It had to make room for a new one, so there is no way to go on from here.
            me.collecting = 0;
            me.stale = 1;
            return false;
        }
        if (me.found as usize) < ENTRIES && is_wanted(me, entry) {
            me.rows[new][me.found as usize] = me.next;
            me.found += 1;
        }
        me.next = found_at(log, log.before(me.next.place));
    }
    me.shown = new as u32;
    me.count = me.found;
    me.seen = me.started;
    me.collecting = 0;
    true
}

fn found_at(log: &Log, place: u32) -> Found {
    let number = if place == 0 { 0 } else { log.get(place).number as u32 };
    Found { place, number }
}

fn is_wanted(me: &State, entry: &Entry) -> bool {
    entry.level as u32 >= least(me.level)
        && (me.source.is_empty() || plain::same(entry.name.bytes(), me.source.bytes()))
        && (has(entry.text.bytes(), me.find.bytes()) || has(entry.name.bytes(), me.find.bytes()))
}

/// True if the words are somewhere in the text, in capitals or not.
fn has(text: &[u8], words: &[u8]) -> bool {
    let mut from = 0;
    while from + words.len() <= text.len() {
        let mut i = 0;
        while i < words.len() && lower(text[from + i]) == lower(words[i]) {
            i += 1;
        }
        if i == words.len() {
            return true;
        }
        from += 1;
    }
    false
}

// ---- The list ----

struct List;

impl Table for List {
    const NAME: Words = words!("Log entries");
    const COLUMNS: u32 = 4;
    const MARKS: bool = true;

    fn column(number: u32) -> Column {
        match number {
            0 => Column::new(words!("Time"), 180),
            1 => Column::new(words!("From"), 130),
            2 => Column::new(words!("Kind"), 100).from(560),
            _ => Column::new(words!("What happened"), 0),
        }
    }

    fn count(state: &Desktop) -> u32 {
        state.apps.log.count
    }

    fn chosen(state: &Desktop) -> u32 {
        let me = &state.apps.log;
        if me.chosen == 0 {
            return NONE;
        }
        // The numbers go down from row to row.
        let rows = &me.rows[me.shown as usize];
        let (mut from, mut to) = (0, me.count);
        while from < to {
            let middle = (from + to) / 2;
            if rows[middle as usize].number > me.chosen as u32 {
                from = middle + 1;
            } else {
                to = middle;
            }
        }
        let here = from < me.count && rows[from as usize].number == me.chosen as u32;
        if here { from } else { NONE }
    }

    fn choose(state: &mut Desktop, row: u32) {
        state.apps.log.chosen = match entry(state, row) {
            Some(entry) => entry.number,
            None => 0,
        };
    }

    fn cell(state: &Desktop, row: u32, column: u32, out: &mut Cell) {
        let Some(entry) = entry(state, row) else {
            if column == 3 {
                out.add(b"No longer kept");
            }
            return;
        };
        match column {
            0 => write_time(state, entry, out),
            1 => out.add(entry.name.bytes()),
            2 => out.add(kind(entry.level).bytes()),
            _ => out.add(entry.text.bytes()),
        }
    }

    fn mark(state: &Desktop, row: u32) -> u32 {
        match entry(state, row) {
            Some(entry) if entry.level as u32 >= Level::Error as u32 => CLOSE,
            Some(entry) if matches!(entry.level, Level::Warning) => AMBER,
            _ => 0,
        }
    }

    fn empty(state: &Desktop) -> Words {
        if This::is_busy(state, 0) {
            words!("Looking through the log…")
        } else {
            words!("Nothing like this is in the log.")
        }
    }
}

fn entry(state: &Desktop, row: u32) -> Option<&Entry> {
    let me = &state.apps.log;
    if row >= me.count {
        return None;
    }
    let found = me.rows[me.shown as usize][row as usize];
    let entry = state.apps.jobs.engine().log.get(found.place);
    if entry.number as u32 == found.number { Some(entry) } else { None }
}

fn chosen(state: &Desktop) -> Option<&Entry> {
    entry(state, List::chosen(state))
}

const fn kind(level: Level) -> Words {
    match level {
        Level::Debug => words!("Detail"),
        Level::Info => words!("Information"),
        Level::Warning => words!("Warning"),
        Level::Error => words!("Error"),
        Level::Critical => words!("Critical"),
    }
}

fn write_time<const N: usize>(state: &Desktop, entry: &Entry, out: &mut Text<N>) {
    if entry.utc == 0 {
        return out.add(b"Before the clock was set");
    }
    let mut time = plain::Text::<32>::new();
    write_second(entry.utc as i64 + state.apps.system.zone as i64 * 60, &mut time);
    out.add(time.bytes());
}

/// Everything about the chosen entry in one line.
fn details(state: &Desktop, out: &mut Text<400>) {
    let Some(entry) = chosen(state) else {
        return out.add(b"Choose an entry to read all of it.");
    };
    write_time(state, entry, out);
    out.add(b", ");
    out.add(entry.name.bytes());
    out.add(b", ");
    out.add(kind(entry.level).bytes());
    out.add(b": ");
    out.add(entry.text.bytes());
}

fn copy(state: &mut Desktop) {
    if chosen(state).is_some() {
        let mut text = Text::new();
        details(state, &mut text);
        state.apps.clipboard.set(text.bytes());
        state.notice(b"Copied.");
    }
}

// ---- Where things are ----

struct Plan {
    level: Rect,
    source: Rect,
    find: Rect,
    table: Rect,
    /// Empty in a low window without a chosen entry.
    details: Rect,
}

/// In a low window there is only room to read an entry once one is chosen.
fn plan(state: &Desktop, body: Rect) -> Plan {
    let scale = state.scale();
    let (pad, gap) = (scale.px(16), scale.px(8));
    let top = scale.px(56);
    let row = Rect::new(body.x + pad, body.y + scale.px(12), body.w - 2 * pad, scale.px(32));
    let w = min(scale.px(190), (row.w - 2 * gap) / 3);
    let roomy = body.h >= scale.px(330) || chosen(state).is_some();
    let details = if roomy { scale.px(96) } else { 0 };
    let find = row.x + 2 * (w + gap);
    Plan {
        level: Rect { w, ..row },
        source: Rect { x: row.x + w + gap, w, ..row },
        find: Rect { x: find, w: row.right() - find, ..row },
        table: Rect { y: body.y + top, h: max(body.h - top - details, 0), ..body },
        details: Rect { y: body.bottom() - details, h: details, ..body },
    }
}

fn copy_place(scale: Scale, plan: &Plan) -> Rect {
    let (w, h, pad) = (scale.px(80), scale.px(32), scale.px(16));
    Rect::new(plan.details.right() - pad - w, plan.details.y + scale.px(14), w, h)
}

fn text_place(scale: Scale, plan: &Plan) -> Rect {
    let x = plan.details.x + scale.px(16);
    let right = copy_place(scale, plan).x - scale.px(16);
    Rect::new(x, plan.details.y + scale.px(12), max(right - x, 0), scale.px(80))
}

// ---- Drawing ----

fn controls(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let me = &state.apps.log;
    let level = Part::new(Widget::Choice, LEVEL, plan.level);
    let level = level.value(me.level as i32, 0, LEVELS as i32 - 1, 1);
    ui.add_with(level, b"What to show", level_name(me.level).bytes());
    let number = source_number(state);
    let source = Part::new(Widget::Choice, SOURCE, plan.source);
    let mut name = Label::new();
    if ui.reads() {
        This::option(state, 0, SOURCE, number, &mut name);
    }
    let source = source.value(number as i32, 0, sources(state) as i32 - 1, 1);
    ui.add_with(source, b"From", name.bytes());
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.log;
    let plan = plan(state, body);
    let pressed = state.pressed_in(slot);
    controls(state, &plan, &mut Ui::paint(p, pressed));
    form::draw(state, slot, FIND, &me.find, plan.find, words!("Search in the log"), p);
    table::draw::<List>(state, slot, plan.table, p);
    if plan.details.h == 0 {
        return;
    }
    p.fill(Rect { h: 1, ..plan.details }, 0, p.colour(Role::Outline));
    let place = text_place(p.scale, &plan);
    let Some(entry) = chosen(state) else {
        let mut text = Text::new();
        details(state, &mut text);
        let line = Rect { h: p.px(22), ..place };
        return p.text(Face::Body, line, Align::Left, text.bytes(), p.colour(Role::Quiet));
    };
    let mut head = Text::<100>::new();
    write_time(state, entry, &mut head);
    head.add(b"   ");
    head.add(entry.name.bytes());
    head.add(b"   ");
    head.add(kind(entry.level).bytes());
    let line = Rect { h: p.px(20), ..place };
    p.text(Face::Caption, line, Align::Left, head.bytes(), p.colour(Role::Quiet));
    let rest = Rect { y: line.bottom(), h: place.h - line.h, ..place };
    tile::paragraph(p, rest, entry.text.bytes(), p.colour(Role::Text));
    let copy = Part::new(Widget::Button, COPY, copy_place(p.scale, &plan));
    Ui::paint(p, pressed).add(copy, words!("Copy"));
}
