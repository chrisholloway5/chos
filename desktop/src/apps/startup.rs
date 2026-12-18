//! Start-up Programs: what opens by itself when chos starts. The service `start-up` opens
//! them. The buttons run the same commands as someone could type in the Terminal.

use chos_services::define::Start;
use chos_shell::text::Text;

use crate::apps::{Act, App, COUNT, Group, Input, Program};
use crate::ask::Ask;
use crate::control::{MAIN, OFF, OWN, Part, Ui, Widget};
use crate::draw::Painter;
use crate::form;
use crate::geom::{Rect, Scale, max};
use crate::icon::Icon;
use crate::orders::{self, add_word};
use crate::place::Action;
use crate::state::{NONE, State as Desktop};
use crate::table::{self, Cell, Column, Did, Table};
use crate::theme::{GREEN, Role};
use crate::words;
use crate::words::Words;

#[repr(C)]
pub struct State {
    /// The chosen row. Programs do not come and go, so it always means the same one.
    chosen: u32,
    ask: Ask,
    unused: u32,
}

pub type Memory = State;

pub struct This;

const TURN: u32 = 1;
const OPEN: u32 = 2;
const RESTART: u32 = 3;
const ABOUT: u32 = 4;

/// The only question: whether to start chos again now.
const SURE: u32 = 1;
const ANSWERS: [Words; 2] = [words!("Restart"), words!("Cancel")];
const TITLE: Words = words!("Restart chos now?");
const TEXT: Words = words!("All windows close. Your files, tasks and settings stay.");

impl Program for This {
    const APP: App = App::Startup;
    const NAME: Words = words!("Start-up Programs");
    const WORDS: Words = words!("autostart boot login begin restart reboot");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Startup;
    const SIZE: [i32; 2] = [640, 560];
    const SMALLEST: [i32; 2] = [460, 320];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const FIRST: u32 = table::LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        state.apps.startup.ask.close();
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let scale = state.scale();
        let ask = &state.apps.startup.ask;
        if ask.is_open() {
            return ask.parts(scale, body, TITLE.bytes(), TEXT.bytes(), &ANSWERS, ui);
        }
        let plan = plan(scale, body);
        ui.add(Part::new(Widget::Note, ABOUT, plan.about).with(OWN), about(state));
        table::parts::<List>(state, slot, plan.table, ui);
        buttons(state, &plan, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        let plan = plan(p.scale, body);
        form::paragraph(p, plan.about, about(state).bytes(), p.colour(Role::Text));
        table::draw::<List>(state, slot, plan.table, p);
        p.fill(Rect { h: 1, ..plan.foot }, 0, p.colour(Role::Outline));
        let pressed = state.pressed_in(slot);
        buttons(state, &plan, &mut Ui::paint(p, pressed));
        let ask = &state.apps.startup.ask;
        if ask.is_open() {
            ask.draw(p, body, TITLE.bytes(), TEXT.bytes(), &ANSWERS, pressed);
        }
    }

    fn press(state: &mut Desktop, _slot: u32, id: u32) {
        let ask = &mut state.apps.startup.ask;
        let answer = ask.answer(id, 2);
        if ask.is_open() && answer != NONE {
            return answered(state, answer);
        }
        match id {
            TURN => turn(state),
            OPEN => state.open(chosen(state)),
            RESTART => state.apps.startup.ask.open(SURE),
            _ => {}
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        if state.apps.startup.ask.is_open() {
            if matches!(input.act, Act::Key) {
                let answer = state.apps.startup.ask.key(input.code, 2);
                answered(state, answer);
            }
            return;
        }
        if table::event::<List>(state, slot, input) == Did::Opened {
            turn(state);
        }
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        let scale = state.scale();
        table::list(scale, plan(scale, body).table)
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        table::height::<List>(state)
    }

    fn menu(_state: &Desktop, _slot: u32) -> &'static [Action] {
        &[Action::TurnOn, Action::TurnOff]
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        let on = state.apps.jobs.startup.has(chosen(state));
        match action {
            Action::TurnOn => !on,
            Action::TurnOff => on,
            _ => false,
        }
    }

    fn perform(state: &mut Desktop, _slot: u32, _action: Action) {
        turn(state);
    }

    fn is_asking(state: &Desktop, _slot: u32) -> bool {
        state.apps.startup.ask.is_open()
    }

    /// Nothing would be lost, so shutting down need not wait for the answer.
    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.startup;
        if me.chosen >= List::count(state) || me.ask.about > SURE {
            return Err("Start-up Programs has an unknown choice");
        }
        state.apps.jobs.startup.check()
    }
}

// ---- The list ----

struct List;

impl Table for List {
    const NAME: Words = words!("Programs");
    const COLUMNS: u32 = 2;
    const MARKS: bool = true;

    fn column(number: u32) -> Column {
        match number {
            0 => Column::new(words!("Program"), 0),
            _ => Column::new(words!("When chos starts"), 200),
        }
    }

    fn count(_state: &Desktop) -> u32 {
        let (mut count, mut i) = (0, 0);
        while i < COUNT as usize {
            count += App::ALL[i].is_built() as u32;
            i += 1;
        }
        count
    }

    fn chosen(state: &Desktop) -> u32 {
        state.apps.startup.chosen
    }

    fn choose(state: &mut Desktop, row: u32) {
        state.apps.startup.chosen = row;
    }

    fn cell(state: &Desktop, row: u32, column: u32, out: &mut Cell) {
        let app = app_at(row);
        if column == 0 {
            return out.add(app.name().bytes());
        }
        let shelf = &state.apps.jobs.startup;
        let mut place = 0;
        while let Some(other) = shelf.app(place) {
            place += 1;
            if other.same(app) {
                out.add(b"Opens as number ");
                return out.number(place as u64);
            }
        }
        out.add(b"Does not open");
    }

    fn mark(state: &Desktop, row: u32) -> u32 {
        if state.apps.jobs.startup.has(app_at(row)) { GREEN } else { 0 }
    }

    fn empty(_state: &Desktop) -> Words {
        words!("There are no programs.")
    }
}

/// The program in a row.
fn app_at(row: u32) -> App {
    let (mut left, mut i) = (row, 0);
    while i < COUNT as usize {
        let app = App::ALL[i];
        if app.is_built() {
            if left == 0 {
                return app;
            }
            left -= 1;
        }
        i += 1;
    }
    App::ALL[0]
}

fn chosen(state: &Desktop) -> App {
    app_at(state.apps.startup.chosen)
}

/// What stands above the list.
fn about(state: &Desktop) -> Words {
    let engine = state.apps.jobs.engine();
    let mut works = false;
    if let Some(i) = engine.find_service(b"start-up") {
        works = matches!(engine.services[i].start, Start::Startup | Start::Delayed);
    }
    if works {
        words!(
            "Choose what opens by itself when chos starts. Restarting keeps this list, but \
             shutting down erases it, like everything else."
        )
    } else {
        words!(
            "Nothing will open by itself, because the service start-up does not start with \
             chos. You can change that in Services."
        )
    }
}

// ---- What the buttons do ----

fn turn(state: &mut Desktop) {
    let app = chosen(state);
    let mut line = Text::<100>::new();
    line.add(b"startup ");
    line.add(if state.apps.jobs.startup.has(app) { b"remove" } else { b"add" });
    add_word(app.name().bytes(), &mut line);
    orders::act(state, line.bytes());
}

fn answered(state: &mut Desktop, answer: u32) {
    if answer == NONE {
        return;
    }
    state.apps.startup.ask.close();
    if answer == 0 {
        orders::act(state, b"shutdown /r");
    }
}

// ---- Where things are ----

struct Plan {
    about: Rect,
    table: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let (pad, foot, top) = (scale.px(16), scale.px(56), scale.px(60));
    let about = Rect::new(body.x + pad, body.y + scale.px(10), body.w - 2 * pad, scale.px(44));
    Plan {
        about,
        table: Rect { y: body.y + top, h: max(body.h - top - foot, 0), ..body },
        foot: Rect { y: body.bottom() - foot, h: foot, ..body },
    }
}

/// From the left: turn on or off, open now, and on the right restart.
fn button(scale: Scale, foot: Rect, number: i32) -> Rect {
    let (w, h, pad) = (scale.px(112), scale.px(32), scale.px(16));
    let x = match number {
        2 => foot.right() - pad - scale.px(128),
        _ => foot.x + pad + number * (w + scale.px(8)),
    };
    let w = if number == 2 { scale.px(128) } else { w };
    Rect::new(x, foot.y + (foot.h - h) / 2, w, h)
}

fn buttons(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let scale = state.scale();
    let app = chosen(state);
    let on = state.apps.jobs.startup.has(app);
    let name = if on { words!("Turn off") } else { words!("Turn on") };
    let turn = Part::new(Widget::Button, TURN, button(scale, plan.foot, 0));
    ui.add(turn.with(MAIN), name);
    let here = app.same(App::Startup);
    let open = Part::new(Widget::Button, OPEN, button(scale, plan.foot, 1));
    ui.add(open.when(here, OFF), words!("Open now"));
    let restart = Part::new(Widget::Button, RESTART, button(scale, plan.foot, 2));
    ui.add(restart, words!("Restart chos"));
}
