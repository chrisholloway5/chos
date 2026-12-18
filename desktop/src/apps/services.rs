//! Services: what chos does in the background. Every button here runs the same command that
//! someone could type in the Terminal, through [`orders::act`].

use chos_services::define::Start;
use chos_services::engine::Engine;
use chos_services::graph::{NEEDS, SERVICES, Set, bit, take};
use chos_services::service::State as Doing;
use chos_services::text as plain;
use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, Program, log};
use crate::ask::Ask;
use crate::control::{Label, MAIN, OFF, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, Scale, max};
use crate::icon::Icon;
use crate::orders;
use crate::place::Action;
use crate::state::{NONE, State as Desktop};
use crate::table::{self, Cell, Column, Table};
use crate::theme::{AMBER, CLOSE, GREEN, Role};
use crate::words;
use crate::words::Words;

#[repr(C)]
pub struct State {
    /// The chosen service, by the number that no other one ever gets. 0 for the first one.
    chosen: u64,
    ask: Ask,
}

pub type Memory = State;

pub struct This;

// The parts of the window.
const START: u32 = 1;
const STOP: u32 = 2;
const RESTART: u32 = 3;
const START_TYPE: u32 = 4;
const LOG: u32 = 5;
const FACTS: u32 = 10;

/// The only question: whether to stop what needs a service too.
const STOP_ALL: u32 = 1;
const ANSWERS: [Words; 2] = [words!("Stop"), words!("Cancel")];

impl Program for This {
    const APP: App = App::Services;
    const NAME: Words = words!("Services");
    const WORDS: Words = words!("systemctl daemon background running");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Services;
    const SIZE: [i32; 2] = [880, 560];
    const SMALLEST: [i32; 2] = [520, 300];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const FIRST: u32 = table::LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        state.apps.services.ask.close();
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, slot, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, _slot: u32, id: u32) {
        let ask = &mut state.apps.services.ask;
        let answer = ask.answer(id, 2);
        if ask.is_open() && answer != NONE {
            return answered(state, answer);
        }
        match id {
            START => act(state, words!("systemctl start")),
            STOP => stop(state),
            RESTART => act(state, words!("systemctl restart")),
            LOG => {
                if let Some(i) = chosen(state) {
                    let name = state.apps.jobs.engine().services[i].about.name;
                    log::open_about(state, name);
                }
            }
            _ => {}
        }
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        if id != START_TYPE {
            return 0;
        }
        // The last one can only come from a file, so it is only there if this one has it.
        START_TYPES + matches!(start_type(state), Some(Start::Used)) as u32
    }

    fn option(_state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        out.add(type_name(number).bytes());
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if id == START_TYPE {
            set_type(state, value as u32);
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        if state.apps.services.ask.is_open() {
            if matches!(input.act, Act::Key) {
                let answer = state.apps.services.ask.key(input.code, 2);
                answered(state, answer);
            }
            return;
        }
        table::event::<List>(state, slot, input);
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        let scale = state.scale();
        table::list(scale, plan(scale, body).table)
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        table::height::<List>(state)
    }

    fn menu(state: &Desktop, _slot: u32) -> &'static [Action] {
        if chosen(state).is_some() {
            &[Action::StartService, Action::StopService, Action::RestartService, Action::ShowLog]
        } else {
            &[]
        }
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        match action {
            Action::StartService => can(state, START),
            Action::StopService => can(state, STOP),
            Action::RestartService => can(state, RESTART),
            Action::ShowLog => chosen(state).is_some(),
            _ => false,
        }
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        let id = match action {
            Action::StartService => START,
            Action::StopService => STOP,
            Action::RestartService => RESTART,
            Action::ShowLog => LOG,
            _ => return,
        };
        Self::press(state, slot, id);
    }

    fn is_asking(state: &Desktop, _slot: u32) -> bool {
        state.apps.services.ask.is_open()
    }

    /// Nothing would be lost, so shutting down need not wait for the answer.
    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        if state.apps.services.ask.about > STOP_ALL {
            return Err("Services asks something unknown");
        }
        Ok(())
    }
}

/// Called once a second. A service that waits shows for how long.
pub fn second(state: &mut Desktop) {
    let engine = state.apps.jobs.engine();
    let mut look = engine.installed();
    let mut waits = false;
    while look != 0 {
        waits |= matches!(engine.state(take(&mut look)), Doing::Waiting);
    }
    let slot = state.find_window(App::Services, true);
    if waits && slot != NONE && state.shows(slot) {
        state.changed = 1;
    }
}

// ---- The list ----

struct List;

impl Table for List {
    const NAME: Words = words!("Services");
    const COLUMNS: u32 = 5;
    const MARKS: bool = true;

    fn column(number: u32) -> Column {
        match number {
            0 => Column::new(words!("Name"), 160),
            1 => Column::new(words!("What it does"), 0),
            2 => Column::new(words!("State"), 90),
            3 => Column::new(words!("Starts"), 150),
            _ => Column::new(words!("Account"), 80).from(700),
        }
    }

    fn count(state: &Desktop) -> u32 {
        state.apps.jobs.engine().installed().count_ones()
    }

    fn chosen(state: &Desktop) -> u32 {
        let Some(i) = chosen(state) else { return NONE };
        // As many rows as there are services before this one.
        (state.apps.jobs.engine().installed() & (bit(i) - 1)).count_ones()
    }

    fn choose(state: &mut Desktop, row: u32) {
        if let Some(i) = service_at(state, row) {
            state.apps.services.chosen = state.apps.jobs.engine().services[i].id;
        }
    }

    fn cell(state: &Desktop, row: u32, column: u32, out: &mut Cell) {
        let Some(i) = service_at(state, row) else { return };
        let engine = state.apps.jobs.engine();
        let service = &engine.services[i];
        match column {
            0 => out.add(service.about.name.bytes()),
            1 => out.add(service.about.description.bytes()),
            2 => out.add(state_name(engine.state(i)).bytes()),
            3 => out.add(type_name(number_of(service.start)).bytes()),
            _ => out.add(service.about.account.bytes()),
        }
    }

    fn mark(state: &Desktop, row: u32) -> u32 {
        let Some(i) = service_at(state, row) else { return 0 };
        match state.apps.jobs.engine().state(i) {
            Doing::Running => GREEN,
            Doing::Failed => CLOSE,
            Doing::Stopped => state.look.colour(Role::Quiet),
            _ => AMBER,
        }
    }

    fn empty(_state: &Desktop) -> Words {
        words!("The services have not started yet.")
    }
}

fn service_at(state: &Desktop, row: u32) -> Option<usize> {
    let mut look = state.apps.jobs.engine().installed();
    let mut i = 0;
    while look != 0 {
        let service = take(&mut look);
        if i == row {
            return Some(service);
        }
        i += 1;
    }
    None
}

/// The chosen service. If it is gone, the first one is.
fn chosen(state: &Desktop) -> Option<usize> {
    let engine = state.apps.jobs.engine();
    let mut look = engine.installed();
    while look != 0 {
        let i = take(&mut look);
        if engine.services[i].id == state.apps.services.chosen {
            return Some(i);
        }
    }
    service_at(state, 0)
}

const fn state_name(doing: Doing) -> Words {
    match doing {
        Doing::Stopped => words!("Stopped"),
        Doing::Waiting => words!("Waiting"),
        Doing::Starting => words!("Starting"),
        Doing::Running => words!("Running"),
        Doing::Stopping => words!("Stopping"),
        Doing::Failed => words!("Failed"),
    }
}

// ---- When a service starts ----

/// Those that can be chosen here.
const START_TYPES: u32 = 4;

const fn number_of(start: Start) -> u32 {
    match start {
        Start::Startup => 0,
        Start::Delayed => 1,
        Start::Demand => 2,
        Start::Disabled => 3,
        Start::Used => 4,
    }
}

const fn type_name(number: u32) -> Words {
    match number {
        0 => words!("With chos"),
        1 => words!("Soon after chos"),
        2 => words!("When asked"),
        3 => words!("Never"),
        _ => words!("When it is used"),
    }
}

fn start_type(state: &Desktop) -> Option<Start> {
    chosen(state).map(|i| state.apps.jobs.engine().services[i].start)
}

fn set_type(state: &mut Desktop, number: u32) {
    let word = match number {
        0 => words!("auto"),
        1 => words!("delayed-auto"),
        2 => words!("demand"),
        3 => words!("disabled"),
        _ => return,
    };
    let Some(mut line) = line(state, words!("sc config")) else { return };
    line.add(b" start= ");
    line.add(word.bytes());
    orders::act(state, line.bytes());
}

// ---- What the buttons do ----

/// A command with the name of the chosen service after it.
fn line(state: &Desktop, command: Words) -> Option<Text<100>> {
    let i = chosen(state)?;
    let mut line = Text::new();
    line.add(command.bytes());
    line.push(b' ');
    line.add(state.apps.jobs.engine().services[i].about.name.bytes());
    Some(line)
}

fn act(state: &mut Desktop, command: Words) {
    if let Some(line) = line(state, command) {
        orders::act(state, line.bytes());
    }
}

fn can(state: &Desktop, id: u32) -> bool {
    let Some(i) = chosen(state) else { return false };
    let engine = state.apps.jobs.engine();
    let off = matches!(engine.services[i].start, Start::Disabled);
    match (engine.state(i), id) {
        (Doing::Stopped | Doing::Failed, START) => !off,
        (Doing::Stopped | Doing::Failed, _) => false,
        (Doing::Running, RESTART) => !off,
        (_, STOP) => true,
        _ => false,
    }
}

/// What would stop together with the chosen service: all that needs it, also in between.
fn needers(state: &Desktop) -> Set {
    let Some(i) = chosen(state) else { return 0 };
    let engine = state.apps.jobs.engine();
    let mut found = 0;
    let mut look = engine.graph.needed_by[i];
    while look != 0 {
        let k = take(&mut look);
        if found & bit(k) == 0 {
            found |= bit(k);
            look |= engine.graph.needed_by[k] & !found;
        }
    }
    found & engine.alive() & !bit(i)
}

fn stop(state: &mut Desktop) {
    if needers(state) != 0 {
        state.apps.services.ask.open(STOP_ALL);
    } else {
        act(state, words!("systemctl stop"));
    }
}

fn answered(state: &mut Desktop, answer: u32) {
    if answer == NONE {
        return;
    }
    state.apps.services.ask.close();
    if answer == 0 {
        act(state, words!("systemctl stop"));
    }
}

fn question(state: &Desktop, title: &mut Text<96>, text: &mut Text<200>) {
    let Some(i) = chosen(state) else { return };
    let engine = state.apps.jobs.engine();
    title.add(b"Stop ");
    title.add(engine.services[i].about.name.bytes());
    title.add(b" and what needs it?");
    text.add(b"This stops too: ");
    names(engine, needers(state), text);
}

/// Writes names with commas between them.
fn names<const N: usize>(engine: &Engine, set: Set, out: &mut Text<N>) {
    let mut look = set;
    while look != 0 {
        let i = take(&mut look);
        out.add(engine.services[i].about.name.bytes());
        if look != 0 {
            out.add(b", ");
        }
    }
}

// ---- Where things are ----

struct Plan {
    table: Rect,
    /// Empty in a low window, where the list matters more.
    facts: Rect,
    foot: Rect,
}

const FACT: i32 = 22;
const FACT_COUNT: u32 = 6;

fn plan(scale: Scale, body: Rect) -> Plan {
    let foot = scale.px(56);
    let facts = scale.px(FACT * FACT_COUNT as i32 + 24);
    let facts = if body.h >= facts + scale.px(240) { facts } else { 0 };
    let below = body.bottom() - foot;
    Plan {
        table: Rect { h: max(body.h - foot - facts, 0), ..body },
        facts: Rect { y: below - facts, h: facts, ..body },
        foot: Rect { y: below, h: foot, ..body },
    }
}

fn button(scale: Scale, foot: Rect, number: i32) -> Rect {
    let (w, h) = (scale.px(74), scale.px(32));
    let x = foot.x + scale.px(16) + number * (w + scale.px(6));
    Rect::new(x, foot.y + (foot.h - h) / 2, w, h)
}

fn start_box(scale: Scale, foot: Rect) -> Rect {
    let (w, h) = (scale.px(160), scale.px(32));
    Rect::new(foot.right() - scale.px(16) - w, foot.y + (foot.h - h) / 2, w, h)
}

fn fact_row(scale: Scale, facts: Rect, number: u32) -> Rect {
    let (pad, h) = (scale.px(16), scale.px(FACT));
    let y = facts.y + scale.px(12) + number as i32 * h;
    Rect::new(facts.x + pad, y, max(facts.w - 2 * pad, 0), h)
}

/// One line about the chosen service. The first has no name.
fn fact(state: &Desktop, number: u32, out: &mut Text<300>) -> Words {
    let Some(i) = chosen(state) else { return words!("") };
    let engine = state.apps.jobs.engine();
    let service = &engine.services[i];
    let name = match number {
        0 => {
            out.add(service.about.description.bytes());
            if out.is_empty() {
                out.add(b"No description.");
            }
            words!("What it does")
        }
        1 => {
            let mut why = plain::Text::<240>::new();
            engine.explain(i, &mut why);
            out.add(why.bytes());
            words!("Now")
        }
        2 => {
            names(engine, engine.graph.links[i][NEEDS], out);
            words!("Needs")
        }
        3 => {
            names(engine, engine.graph.needed_by[i], out);
            words!("Needed by")
        }
        4 => {
            let ours = !plain::same(service.about.program.bytes(), crate::jobs::RUN.bytes());
            if ours {
                out.add(b"A part of the desktop, ");
                out.add(service.about.program.bytes());
                out.push(b' ');
            }
            out.add(service.about.options.bytes());
            words!("Runs")
        }
        _ => {
            out.number(service.starts as u64);
            out.add(if service.starts == 1 {
                b" time in all".as_slice()
            } else {
                b" times in all"
            });
            words!("Started")
        }
    };
    if out.is_empty() {
        out.add(b"Nothing");
    }
    name
}

// ---- Drawing ----

fn controls(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let scale = state.scale();
    let mut i = 0;
    while i < 4 {
        let (id, name) = match i {
            0 => (START, words!("Start")),
            1 => (STOP, words!("Stop")),
            2 => (RESTART, words!("Restart")),
            _ => (LOG, words!("Log")),
        };
        let part = Part::new(Widget::Button, id, button(scale, plan.foot, i));
        let able = id == LOG || can(state, id);
        ui.add(part.when(!able, OFF).when(able && id == START, MAIN), name);
        i += 1;
    }
    if let Some(start) = start_type(state) {
        let number = number_of(start);
        let part = Part::new(Widget::Choice, START_TYPE, start_box(scale, plan.foot));
        let part = part.value(number as i32, 0, START_TYPES as i32, 1);
        ui.add_with(part, b"When it starts", type_name(number).bytes());
    }
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let ask = &state.apps.services.ask;
    if ask.is_open() {
        let (mut title, mut text) = (Text::new(), Text::new());
        question(state, &mut title, &mut text);
        return ask.parts(scale, body, title.bytes(), text.bytes(), &ANSWERS, ui);
    }
    let plan = plan(scale, body);
    table::parts::<List>(state, slot, plan.table, ui);
    let mut i = 0;
    while plan.facts.h > 0 && i < FACT_COUNT && chosen(state).is_some() {
        let mut text = Text::new();
        let name = fact(state, i, &mut text);
        let part = Part::new(Widget::Note, FACTS + i, fact_row(scale, plan.facts, i));
        ui.add_with(part.with(OWN), name.bytes(), text.bytes());
        i += 1;
    }
    controls(state, &plan, ui);
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let plan = plan(p.scale, body);
    table::draw::<List>(state, slot, plan.table, p);
    let line = p.colour(Role::Outline);
    if plan.facts.h > 0 {
        p.fill(Rect { h: 1, ..plan.facts }, 0, line);
        draw_facts(state, &plan, p);
    }
    p.fill(Rect { h: 1, ..plan.foot }, 0, line);
    let label = Rect { x: plan.foot.x, w: start_box(p.scale, plan.foot).x, ..plan.foot };
    let left = button(p.scale, plan.foot, 4).x;
    let label = Rect { x: left, w: start_box(p.scale, plan.foot).x - p.px(10) - left, ..label };
    if label.w > p.px(90) {
        p.text(Face::Body, label, Align::Right, words!("When it starts"), p.colour(Role::Quiet));
    }
    let pressed = state.pressed_in(slot);
    controls(state, &plan, &mut Ui::paint(p, pressed));

    let ask = &state.apps.services.ask;
    if ask.is_open() {
        let (mut title, mut text) = (Text::new(), Text::new());
        question(state, &mut title, &mut text);
        ask.draw(p, body, title.bytes(), text.bytes(), &ANSWERS, pressed);
    }
}

fn draw_facts(state: &Desktop, plan: &Plan, p: &mut Painter) {
    let mut i = 0;
    while i < FACT_COUNT && chosen(state).is_some() {
        let mut text = Text::new();
        let name = fact(state, i, &mut text);
        let row = fact_row(p.scale, plan.facts, i);
        let left = p.px(110);
        p.text(Face::Body, Rect { w: left, ..row }, Align::Left, name, p.colour(Role::Quiet));
        let rest = Rect { x: row.x + left, w: max(row.w - left, 0), ..row };
        p.text(Face::Body, rest, Align::Left, text.bytes(), p.colour(Role::Text));
        i += 1;
    }
}

const _: () = assert!(SERVICES <= 64);
