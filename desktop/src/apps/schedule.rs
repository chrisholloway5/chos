//! Scheduled Tasks: commands and services that run at set times, and reminders, which are
//! tasks that show a notification. What the buttons do goes through the same commands as in
//! the Terminal, see [`orders::act`]. The form for making one is in `schedule/making.rs`.

use chos_services::clock::{Kind, NEVER, When, write_minute};
use chos_services::graph::take;
use chos_services::service::{Reason, Why};
use chos_services::task::{TASKS, write_result};
use chos_services::text as plain;
use chos_shell::text::Text;

use crate::apps::{Act, App, Apps, Group, Input, Program, log};
use crate::ask::Ask;
use crate::clipboard::Clipboard;
use crate::control::{Label, MAIN, OFF, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::form::{self, Boxes};
use crate::geom::{Rect, Scale, max};
use crate::icon::Icon;
use crate::jobs::RUN;
use crate::orders;
use crate::place::Action;
use crate::state::{CTRL, NONE, State as Desktop};
use crate::table::{self, Cell, Column, Did, Table};
use crate::theme::{AMBER, CLOSE, GREEN, Role};
use crate::words;
use crate::words::Words;

mod making;

#[repr(C)]
pub struct State {
    /// The chosen task, by the number that no other one ever gets. 0 for the first one.
    chosen: u64,
    ask: Ask,
    /// 1 while the form is open instead of the list.
    open: u32,
    /// 1 if the form is about a task that exists already.
    old: u32,
    /// What the task does, as in `making.rs`.
    does: u32,
    /// When it runs, as a number from there too.
    kind: u32,
    every: i32,
    hour: i32,
    minute: i32,
    day: i32,
    month: i32,
    year: i32,
    /// The days of the week, where bit 0 is Sunday.
    days: u32,
    unused: u32,
    name: Field,
    /// The command, or the words of the reminder.
    what: Field,
    service: plain::Name,
}

pub type Memory = State;

pub struct This;

// The buttons under the list.
const NEW: u32 = 1;
const EDIT: u32 = 2;
const RUN_NOW: u32 = 3;
const TURN: u32 = 4;
const LOG: u32 = 5;
const DELETE: u32 = 6;
const BUTTONS: i32 = 6;
const FACTS: u32 = 10;

/// The only question: whether to delete the chosen task.
const SURE: u32 = 1;
const ANSWERS: [Words; 2] = [words!("Delete"), words!("Cancel")];

impl Program for This {
    const APP: App = App::Schedule;
    const NAME: Words = words!("Scheduled Tasks");
    const WORDS: Words = words!("cron timer repeat later automatic reminder");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Planned;
    const SIZE: [i32; 2] = [880, 540];
    const SMALLEST: [i32; 2] = [590, 380];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = table::LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        let me = &mut state.apps.schedule;
        me.ask.close();
        me.open = 0;
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, slot, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        press(state, slot, id);
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        making::set(state, id, value);
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        making::options(state, id)
    }

    fn option(state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        making::option(state, id, number, out);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        let scale = state.scale();
        table::list(scale, plan(scale, body).table)
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        if state.apps.schedule.open != 0 { 0 } else { table::height::<List>(state) }
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let me = &state.apps.schedule;
        me.open != 0
            && !me.ask.is_open()
            && matches!(crate::apps::part_at(state, slot, x, y).widget, Widget::Field)
    }

    fn menu(state: &Desktop, _slot: u32) -> &'static [Action] {
        if state.apps.schedule.open != 0 || chosen(state).is_none() {
            return &[];
        }
        &[
            Action::RunNow,
            Action::Edit,
            Action::TurnOn,
            Action::TurnOff,
            Action::ShowLog,
            Action::Delete,
        ]
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        let Some(t) = chosen(state) else { return false };
        let on = state.apps.jobs.engine().tasks[t].enabled != 0;
        match action {
            Action::RunNow => !is_running(state, t),
            Action::Edit => making::can_edit(state, t),
            Action::TurnOn => !on,
            Action::TurnOff => on,
            Action::ShowLog | Action::Delete => true,
            _ => false,
        }
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        if state.apps.schedule.open != 0 {
            return;
        }
        let id = match action {
            Action::RunNow => RUN_NOW,
            Action::Edit => EDIT,
            Action::TurnOn | Action::TurnOff => TURN,
            Action::ShowLog => LOG,
            Action::Delete => DELETE,
            _ => return,
        };
        press(state, slot, id);
    }

    fn is_asking(state: &Desktop, _slot: u32) -> bool {
        state.apps.schedule.ask.is_open()
    }

    /// Nothing would be lost, so shutting down need not wait for the answer.
    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.schedule;
        if me.open > 1 || me.ask.about > SURE {
            return Err("Scheduled Tasks has an unknown choice");
        }
        making::check(me)
    }
}

impl Boxes for This {
    fn get(apps: &mut Apps, id: u32) -> Option<(&mut Field, &mut Clipboard)> {
        match id {
            making::NAME => Some((&mut apps.schedule.name, &mut apps.clipboard)),
            making::WHAT => Some((&mut apps.schedule.what, &mut apps.clipboard)),
            _ => None,
        }
    }
}

// ---- The list ----

struct List;

impl Table for List {
    const NAME: Words = words!("Tasks");
    const COLUMNS: u32 = 4;
    const MARKS: bool = true;

    fn column(number: u32) -> Column {
        match number {
            0 => Column::new(words!("Name"), 170),
            1 => Column::new(words!("When"), 0),
            2 => Column::new(words!("Next time"), 150),
            _ => Column::new(words!("Last time"), 230).from(700),
        }
    }

    fn count(state: &Desktop) -> u32 {
        let engine = state.apps.jobs.engine();
        let (mut count, mut t) = (0, 0);
        while t < TASKS {
            count += engine.has_task(t) as u32;
            t += 1;
        }
        count
    }

    fn chosen(state: &Desktop) -> u32 {
        let Some(chosen) = chosen(state) else { return NONE };
        let (mut row, mut t) = (0, 0);
        while t < chosen {
            row += state.apps.jobs.engine().has_task(t) as u32;
            t += 1;
        }
        row
    }

    fn choose(state: &mut Desktop, row: u32) {
        if let Some(t) = task_at(state, row) {
            state.apps.schedule.chosen = state.apps.jobs.engine().tasks[t].id;
        }
    }

    fn cell(state: &Desktop, row: u32, column: u32, out: &mut Cell) {
        let Some(t) = task_at(state, row) else { return };
        let task = &state.apps.jobs.engine().tasks[t];
        match column {
            0 => out.add(task.about.name.bytes()),
            1 => write_when(&task.plan.when, task.plan.event.bytes(), out),
            2 => write_next(state, t, out),
            _ => {
                let mut text = plain::Text::<80>::new();
                write_result(&task.last, &mut text);
                out.add(text.bytes());
            }
        }
    }

    fn mark(state: &Desktop, row: u32) -> u32 {
        let Some(t) = task_at(state, row) else { return 0 };
        let task = &state.apps.jobs.engine().tasks[t];
        if is_running(state, t) {
            AMBER
        } else if task.enabled == 0 {
            state.look.colour(Role::Quiet)
        } else if failed(&task.last) {
            CLOSE
        } else {
            GREEN
        }
    }

    fn empty(_state: &Desktop) -> Words {
        words!("There are no tasks. Press New to make one.")
    }
}

fn task_at(state: &Desktop, row: u32) -> Option<usize> {
    let engine = state.apps.jobs.engine();
    let (mut left, mut t) = (row, 0);
    while t < TASKS {
        if engine.has_task(t) {
            if left == 0 {
                return Some(t);
            }
            left -= 1;
        }
        t += 1;
    }
    None
}

/// The chosen task. If it is gone, the first one is.
fn chosen(state: &Desktop) -> Option<usize> {
    let engine = state.apps.jobs.engine();
    let mut t = 0;
    while t < TASKS {
        if engine.has_task(t) && engine.tasks[t].id == state.apps.schedule.chosen {
            return Some(t);
        }
        t += 1;
    }
    task_at(state, 0)
}

fn failed(last: &Reason) -> bool {
    !matches!(last.why, Why::NotYet | Why::Finished | Why::Asked | Why::Shutdown)
}

fn is_running(state: &Desktop, t: usize) -> bool {
    state.apps.jobs.engine().tasks[t].copies_running() > 0
}

/// The service with this number, in the order of the list in Services.
fn service_at(state: &Desktop, number: u32) -> Option<usize> {
    let mut look = state.apps.jobs.engine().installed();
    let mut left = number;
    while look != 0 {
        let i = take(&mut look);
        if left == 0 {
            return Some(i);
        }
        left -= 1;
    }
    None
}

// ---- Times in words ----

/// The days from Monday to Sunday, as their numbers with 0 for Sunday.
const fn weekday(place: u32) -> u32 {
    (place + 1) % 7
}

const fn day_name(weekday: u32) -> Words {
    match weekday {
        0 => words!("Sun"),
        1 => words!("Mon"),
        2 => words!("Tue"),
        3 => words!("Wed"),
        4 => words!("Thu"),
        5 => words!("Fri"),
        _ => words!("Sat"),
    }
}

fn add_time<const N: usize>(second: u32, out: &mut Text<N>) {
    out.number_right(second as u64 / 3600, 2, b'0');
    out.push(b':');
    out.number_right(second as u64 / 60 % 60, 2, b'0');
}

/// Writes the names of the days in `days`, with `between` after each but the last.
fn add_days<const N: usize>(days: u32, between: Words, out: &mut Text<N>) {
    let (mut place, mut first) = (0, true);
    while place < 7 {
        let day = weekday(place);
        if days >> day & 1 != 0 {
            if !first {
                out.add(between.bytes());
            }
            out.add(day_name(day).bytes());
            first = false;
        }
        place += 1;
    }
}

fn write_when<const N: usize>(when: &When, event: &[u8], out: &mut Text<N>) {
    let mut time = plain::Text::<32>::new();
    match when.kind {
        Kind::Once => {
            write_minute(when.at, &mut time);
            out.add(b"Once, at ");
            out.add(time.bytes());
        }
        Kind::Every => {
            out.add(b"Every ");
            time.exact_time(when.every_ms);
            let minutes = when.every_ms / 60_000;
            if !when.every_ms.is_multiple_of(60_000) {
                return out.add(time.bytes());
            }
            let hours = minutes.is_multiple_of(60);
            let count = if hours { minutes / 60 } else { minutes };
            if count > 1 {
                out.number(count);
                out.push(b' ');
            }
            out.add(if hours { b"hour" } else { b"minute" });
            if count > 1 {
                out.push(b's');
            }
        }
        Kind::Daily => out.add(b"Every day at "),
        Kind::Weekly => {
            add_days(when.days, words!(", "), out);
            out.add(b" at ");
        }
        Kind::Monthly => {
            out.add(b"On day ");
            out.number(when.days as u64);
            out.add(b" of the month at ");
        }
        Kind::Startup => out.add(b"When chos starts"),
        Kind::Event => {
            out.add(b"When this happens: ");
            out.add(event);
        }
    }
    if matches!(when.kind, Kind::Daily | Kind::Weekly | Kind::Monthly) {
        add_time(when.second, out);
    }
}

fn write_next<const N: usize>(state: &Desktop, t: usize, out: &mut Text<N>) {
    let engine = state.apps.jobs.engine();
    let task = &engine.tasks[t];
    if is_running(state, t) {
        return out.add(b"Running now");
    }
    let at = match task.plan.when.kind {
        _ if task.enabled == 0 => return out.add(b"Turned off"),
        Kind::Startup => return out.add(b"At the next start"),
        Kind::Event => return out.add(b"Not known"),
        _ if engine.clock.utc == 0 => return out.add(b"The clock is not set"),
        Kind::Every if task.next_ms == 0 => return out.add(b"Soon"),
        Kind::Every => {
            let left = task.next_ms.saturating_sub(engine.clock.up_ms) / 1000;
            engine.clock.local() + left as i64
        }
        _ if task.next == NEVER => return out.add(b"Not again"),
        _ if task.next == 0 => return out.add(b"Soon"),
        _ => task.next,
    };
    let mut time = plain::Text::<32>::new();
    write_minute(at, &mut time);
    out.add(time.bytes());
}

// ---- What the buttons do ----

fn press(state: &mut Desktop, slot: u32, id: u32) {
    let answer = state.apps.schedule.ask.answer(id, 2);
    if state.apps.schedule.ask.is_open() && answer != NONE {
        return answered(state, answer);
    }
    match id {
        NEW => making::open_new(state, slot),
        making::SAVE => making::save(state, slot),
        making::CANCEL => making::close(state, slot),
        _ => {}
    }
    let Some(t) = chosen(state) else { return };
    match id {
        EDIT if making::can_edit(state, t) => making::open_old(state, slot, t),
        RUN_NOW if is_running(state, t) => act(state, words!("schtasks /end /tn")),
        RUN_NOW => act(state, words!("schtasks /run /tn")),
        TURN if state.apps.jobs.engine().tasks[t].enabled != 0 => {
            act(state, words!("schtasks /change /disable /tn"));
        }
        TURN => act(state, words!("schtasks /change /enable /tn")),
        LOG => {
            let name = state.apps.jobs.engine().tasks[t].about.name;
            log::open_about(state, name);
        }
        DELETE => state.apps.schedule.ask.open(SURE),
        _ => {}
    }
}

/// Runs a command about the chosen task.
fn act(state: &mut Desktop, command: Words) {
    let Some(t) = chosen(state) else { return };
    let mut line = Text::<100>::new();
    line.add(command.bytes());
    line.push(b' ');
    line.add(state.apps.jobs.engine().tasks[t].about.name.bytes());
    orders::act(state, line.bytes());
}

fn answered(state: &mut Desktop, answer: u32) {
    if answer == NONE {
        return;
    }
    state.apps.schedule.ask.close();
    if answer == 0 {
        act(state, words!("schtasks /delete /f /tn"));
    }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let is_key = matches!(input.act, Act::Key);
    if state.apps.schedule.ask.is_open() {
        if is_key {
            let answer = state.apps.schedule.ask.key(input.code, 2);
            answered(state, answer);
        }
        return;
    }
    if state.apps.schedule.open != 0 {
        if !form::event::<This>(state, slot, input) && is_key {
            match input.code {
                key::ENTER => making::save(state, slot),
                key::ESCAPE => making::close(state, slot),
                _ => {}
            }
        }
        return;
    }
    if is_key && input.code == key::DELETE && chosen(state).is_some() {
        return state.apps.schedule.ask.open(SURE);
    }
    if is_key && input.code == u32::from(b'N') && state.held & CTRL != 0 {
        return making::open_new(state, slot);
    }
    if table::event::<List>(state, slot, input) == Did::Opened {
        press(state, slot, EDIT);
    }
}

// ---- Where things are ----

struct Plan {
    table: Rect,
    /// Empty in a low window.
    facts: Rect,
    foot: Rect,
}

const FACT: i32 = 22;
const FACT_COUNT: u32 = 4;

fn plan(scale: Scale, body: Rect) -> Plan {
    let foot = scale.px(56);
    let facts = scale.px(FACT * FACT_COUNT as i32 + 24);
    let facts = if body.h >= facts + scale.px(220) { facts } else { 0 };
    let below = body.bottom() - foot;
    Plan {
        table: Rect { h: max(body.h - foot - facts, 0), ..body },
        facts: Rect { y: below - facts, h: facts, ..body },
        foot: Rect { y: below, h: foot, ..body },
    }
}

fn button(scale: Scale, foot: Rect, number: i32) -> Rect {
    let (w, h) = (scale.px(86), scale.px(32));
    let x = foot.x + scale.px(16) + number * (w + scale.px(6));
    Rect::new(x, foot.y + (foot.h - h) / 2, w, h)
}

fn fact_row(scale: Scale, facts: Rect, number: u32) -> Rect {
    let (pad, h) = (scale.px(16), scale.px(FACT));
    let y = facts.y + scale.px(12) + number as i32 * h;
    Rect::new(facts.x + pad, y, max(facts.w - 2 * pad, 0), h)
}

// ---- Drawing ----

fn question(state: &Desktop, title: &mut Text<96>) -> Words {
    if let Some(t) = chosen(state) {
        title.add(b"Delete ");
        title.add(state.apps.jobs.engine().tasks[t].about.name.bytes());
        title.push(b'?');
    }
    words!("It will not run any more. This cannot be undone.")
}

fn list_buttons(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let scale = state.scale();
    let here = chosen(state);
    let (mut on, mut runs, mut edits) = (false, false, false);
    if let Some(t) = here {
        on = state.apps.jobs.engine().tasks[t].enabled != 0;
        runs = is_running(state, t);
        edits = making::can_edit(state, t);
    }
    let mut i = 0;
    while i < BUTTONS {
        let id = i as u32 + 1;
        let name = match id {
            NEW => words!("New"),
            EDIT => words!("Edit"),
            RUN_NOW if runs => words!("Stop it"),
            RUN_NOW => words!("Run now"),
            TURN if on => words!("Turn off"),
            TURN => words!("Turn on"),
            LOG => words!("Log"),
            _ => words!("Delete"),
        };
        let can = id == NEW || here.is_some() && (id != EDIT || edits);
        let part = Part::new(Widget::Button, id, button(scale, plan.foot, i));
        ui.add(part.when(!can, OFF).when(id == NEW, MAIN), name);
        i += 1;
    }
}

/// One line about the chosen task.
fn fact(state: &Desktop, t: usize, number: u32, out: &mut Text<300>) -> Words {
    let task = &state.apps.jobs.engine().tasks[t];
    match number {
        0 => {
            out.add(task.about.description.bytes());
            if out.is_empty() {
                out.add(b"No description.");
            }
            words!("What it is for")
        }
        1 => {
            if !task.plan.service.is_empty() {
                out.add(b"Starts the service ");
                out.add(task.plan.service.bytes());
            } else if plain::same(task.about.program.bytes(), RUN.bytes()) {
                out.add(task.about.options.bytes());
                out.add(b"  (as ");
                out.add(task.about.account.bytes());
                out.push(b')');
            } else {
                out.add(b"A part of the desktop, ");
                out.add(task.about.program.bytes());
            }
            words!("What it runs")
        }
        2 => {
            let mut text = plain::Text::<80>::new();
            if task.last_utc != 0 {
                let zone = state.apps.system.zone as i64 * 60;
                write_minute(task.last_utc as i64 + zone, &mut text);
                text.add(b", ");
            }
            write_result(&task.last, &mut text);
            out.add(text.bytes());
            words!("Last time")
        }
        _ => {
            out.number(task.runs as u64);
            out.add(b" time");
            if task.runs != 1 {
                out.push(b's');
            }
            words!("Has run")
        }
    }
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.schedule;
    if me.ask.is_open() {
        let mut title = Text::new();
        let text = question(state, &mut title);
        return me.ask.parts(scale, body, title.bytes(), text.bytes(), &ANSWERS, ui);
    }
    let plan = plan(scale, body);
    if me.open != 0 {
        return making::parts(state, body, plan.foot, ui);
    }
    table::parts::<List>(state, slot, plan.table, ui);
    if let Some(t) = chosen(state)
        && plan.facts.h > 0
    {
        let mut i = 0;
        while i < FACT_COUNT {
            let mut text = Text::new();
            let name = fact(state, t, i, &mut text);
            let part = Part::new(Widget::Note, FACTS + i, fact_row(scale, plan.facts, i));
            ui.add_with(part.with(OWN), name.bytes(), text.bytes());
            i += 1;
        }
    }
    list_buttons(state, &plan, ui);
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.schedule;
    let plan = plan(p.scale, body);
    let pressed = state.pressed_in(slot);
    let outline = p.colour(Role::Outline);
    p.fill(Rect { h: 1, ..plan.foot }, 0, outline);
    if me.open != 0 {
        making::draw(state, slot, body, plan.foot, p);
    } else {
        table::draw::<List>(state, slot, plan.table, p);
        if plan.facts.h > 0 {
            p.fill(Rect { h: 1, ..plan.facts }, 0, outline);
            draw_facts(state, &plan, p);
        }
        list_buttons(state, &plan, &mut Ui::paint(p, pressed));
    }
    if me.ask.is_open() {
        let mut title = Text::new();
        let text = question(state, &mut title);
        me.ask.draw(p, body, title.bytes(), text.bytes(), &ANSWERS, pressed);
    }
}

fn draw_facts(state: &Desktop, plan: &Plan, p: &mut Painter) {
    let Some(t) = chosen(state) else { return };
    let mut i = 0;
    while i < FACT_COUNT {
        let mut text = Text::new();
        let name = fact(state, t, i, &mut text);
        let row = fact_row(p.scale, plan.facts, i);
        let left = p.px(110);
        p.text(Face::Body, Rect { w: left, ..row }, Align::Left, name, p.colour(Role::Quiet));
        let rest = Rect { x: row.x + left, w: max(row.w - left, 0), ..row };
        p.text(Face::Body, rest, Align::Left, text.bytes(), p.colour(Role::Text));
        i += 1;
    }
}
