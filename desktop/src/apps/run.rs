//! Run: opens a program, folder, file or command by its name.
//!
//! Win+R opens it, and so does Alt+F2, which also works where another system keeps the
//! Windows key for itself.

use chos_shell::files::{Id, PATH_TEXT, Style};
use chos_shell::help;
use chos_shell::text::{Text, is_space, name_start, same, same_word};

use crate::apps::{self, Act, App, Group, Input, ME, Program, terminal};
use crate::control::{Label, MAIN, OFF, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::geom::{Rect, Scale};
use crate::icon::{self, Icon, WEIGHT};
use crate::place::starts_word;
use crate::state::{NONE, SHIFT, Spot, State as Desktop, Target};
use crate::theme::Role;
use crate::words;
use crate::words::Words;

/// How many lines it remembers.
const KEPT: usize = 8;

/// There is only one window of it, so there is one of these.
#[repr(C)]
pub struct State {
    field: Field,
    /// What was opened before, with the newest first.
    before: [Text<PATH_TEXT>; KEPT],
    count: u32,
    /// Which of them is in the field, plus one. Zero for none.
    at: u32,
    /// 1 if the last line could not be opened.
    unknown: u32,
}

pub type Memory = State;

const FIELD: u32 = 1;
const RECENT: u32 = 2;
const RUN: u32 = 3;
const CANCEL: u32 = 4;
const ABOUT: u32 = 5;

pub struct This;

impl Program for This {
    const APP: App = App::Run;
    const NAME: Words = words!("Run");
    const WORDS: Words = words!("open command execute start");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::RunBox;
    const SIZE: [i32; 2] = [460, 200];
    const SMALLEST: [i32; 2] = [340, 200];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = FIELD;

    fn start(state: &mut Desktop, _slot: u32) {
        let me = &mut state.apps.run;
        me.at = 0;
        me.unknown = 0;
        // The last line is there to use again, and typing replaces it.
        if me.count > 0 {
            me.field.set(me.before[0].bytes());
            me.field.select(0, me.field.bytes().len());
        } else {
            me.field.set(&[]);
        }
    }

    fn parts(state: &Desktop, _slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        match id {
            RUN => run(state, slot),
            CANCEL => state.close(slot),
            RECENT => {
                let from = Target { spot: Spot::Part, index: slot, edges: RECENT };
                let area = plan(state.scale(), state.body(slot)).field;
                state.open_list(from, area, -1);
            }
            _ => {}
        }
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        if id == RECENT {
            state.apps.run.recall(value as u32 + 1);
        }
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        if id == RECENT { state.apps.run.count } else { 0 }
    }

    fn option(state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        if number < state.apps.run.count {
            out.add(state.apps.run.before[number as usize].bytes());
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let body = state.body(slot);
        typing_place(state.scale(), &plan(state.scale(), body)).contains(x, y)
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.run;
        if me.count as usize > KEPT || me.at > me.count {
            return Err("the Run box remembers too much");
        }
        me.field.check()
    }
}

impl State {
    /// Puts an earlier line in the field. Zero empties it.
    fn recall(&mut self, at: u32) {
        if at > self.count {
            return;
        }
        self.at = at;
        self.unknown = 0;
        if at == 0 {
            self.field.set(&[]);
        } else {
            self.field.set(self.before[at as usize - 1].bytes());
        }
    }

    /// Keeps what is in the field as the newest line, once.
    fn remember(&mut self) {
        let mut at = 0;
        while at < self.count as usize && !same(self.before[at].bytes(), self.field.bytes()) {
            at += 1;
        }
        if at == self.count as usize {
            if at == KEPT {
                at -= 1;
            } else {
                self.count += 1;
            }
        }
        while at > 0 {
            let (newer, older) = self.before.split_at_mut(at);
            older[0].set(newer[at - 1].bytes());
            at -= 1;
        }
        self.before[0].set(self.field.bytes());
    }
}

// ---- What a line means ----

/// What a line opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    Program(App),
    Thing(Id),
    Command,
}

/// The line without spaces at either end.
fn trimmed(line: &[u8]) -> &[u8] {
    let (mut from, mut to) = (0, line.len());
    while from < to && is_space(line[from]) {
        from += 1;
    }
    while to > from && is_space(line[to - 1]) {
        to -= 1;
    }
    &line[from..to]
}

/// A program by its whole name. If `part` is true, the start of its name or of one of the words
/// that the start menu knows it by is enough.
fn program(line: &[u8], part: bool) -> Found {
    let mut i = 0;
    while i < apps::COUNT as usize {
        let app = App::SORTED[i];
        let fits = if part {
            starts_word(app.name().bytes(), line) || starts_word(app.words().bytes(), line)
        } else {
            same_word(app.name().bytes(), line)
        };
        if app.is_built() && fits {
            return Found::Program(app);
        }
        i += 1;
    }
    Found::Nothing
}

/// What is surest comes first: a whole name, then a path, then a command, then the start of a
/// name.
fn find(state: &Desktop, line: &[u8]) -> Found {
    let line = trimmed(line);
    if line.is_empty() {
        return Found::Nothing;
    }
    let named = program(line, false);
    if !matches!(named, Found::Nothing) {
        return named;
    }
    let apps = &state.apps;
    // `~` is the home folder, as in the Terminal.
    let home = line[0] == b'~' && (line.len() == 1 || line[1] == b'/' || line[1] == b'\\');
    let path = if home { &line[if line.len() > 2 { 2 } else { line.len() }..] } else { line };
    if home && path.is_empty() {
        return Found::Thing(apps.home);
    }
    if let Ok(id) = apps.files.find(ME, apps.home, path) {
        return Found::Thing(id);
    }
    let mut end = 0;
    while end < line.len() && !is_space(line[end]) {
        end += 1;
    }
    if help::find(&line[..end]).command != help::UNKNOWN {
        return Found::Command;
    }
    program(line, true)
}

fn run(state: &mut Desktop, slot: u32) {
    let found = find(state, state.apps.run.field.bytes());
    if matches!(found, Found::Nothing) {
        state.apps.run.unknown = 1;
        return;
    }
    state.apps.run.remember();
    state.close(slot);
    match found {
        Found::Program(app) => state.open(app),
        Found::Thing(id) => apps::open_thing(state, id),
        _ => {
            let slot = state.open_window(App::Terminal);
            if slot != NONE {
                let mut line = Text::<PATH_TEXT>::new();
                line.set(trimmed(state.apps.run.field.bytes()));
                terminal::run(state, slot, line.bytes());
            }
        }
    }
}

// ---- Events ----

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let scale = state.scale();
    let area = typing_place(scale, &plan(scale, state.body(slot)));
    // The field wants places on the screen.
    let x = state.body(slot).x + input.x;
    let (held, apps) = (state.held, &mut state.apps);
    let me = &mut apps.run;
    match input.act {
        Act::Press if input.part == FIELD && input.code == 1 => {
            me.field.select(0, me.field.bytes().len());
        }
        Act::Press if input.part == FIELD => {
            me.field.press(&state.metrics, scale, area, x, held & SHIFT != 0);
        }
        Act::Drag if input.part == FIELD => {
            me.field.press(&state.metrics, scale, area, x, true);
        }
        Act::Char => {
            me.unknown = 0;
            me.field.typed(input.code);
        }
        Act::Key => match input.code {
            key::ENTER => run(state, slot),
            key::ESCAPE => state.close(slot),
            key::UP => me.recall(me.at + 1),
            key::DOWN if me.at > 0 => me.recall(me.at - 1),
            key::DOWN => {}
            code => {
                me.unknown = 0;
                me.field.key(code, held, &mut apps.clipboard);
            }
        },
        _ => {}
    }
}

// ---- What there is ----

struct Plan {
    hint: Rect,
    field: Rect,
    recent: Rect,
    about: Rect,
    run: Rect,
    cancel: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let pad = scale.px(20);
    let inside = Rect { x: body.x + pad, w: body.w - 2 * pad, ..body };
    let h = scale.px(32);
    let field = Rect { y: body.y + scale.px(42), h, ..inside };
    let side = h - scale.px(6);
    let w = scale.px(96);
    let cancel = Rect::new(inside.right() - w, body.bottom() - scale.px(16) - h, w, h);
    Plan {
        hint: Rect { y: body.y + scale.px(12), h: scale.px(24), ..inside },
        field,
        recent: Rect::new(field.right() - side - scale.px(3), field.y + scale.px(3), side, side),
        about: Rect { y: field.bottom() + scale.px(4), h: scale.px(28), ..inside },
        run: cancel.moved(-w - scale.px(8), 0),
        cancel,
    }
}

/// The part of the field that text can be in.
fn typing_place(scale: Scale, plan: &Plan) -> Rect {
    Rect { w: plan.recent.x - plan.field.x - scale.px(2), ..plan.field }
}

/// What the line would open now, in words.
fn say(state: &Desktop, found: Found, out: &mut Text<96>) {
    let me = &state.apps.run;
    match found {
        Found::Program(app) => {
            out.add(b"Opens ");
            out.add(app.name().bytes());
        }
        Found::Thing(id) => {
            let folder = state.apps.files.is_folder(id);
            out.add(if folder { b"Opens the folder " } else { b"Opens the file " });
            // Its path has the names that people know, such as `Users`.
            let mut path = Text::<PATH_TEXT>::new();
            if state.apps.files.path(id, Style::Windows, &mut path).is_ok() {
                let start = if id == Id::TOP { 0 } else { name_start(path.bytes()) };
                out.add(&path.bytes()[start..]);
            }
        }
        Found::Command => out.add(b"Runs in the Terminal"),
        Found::Nothing if me.unknown != 0 => out.add(b"Nothing here has that name."),
        Found::Nothing => {}
    }
}

const HINT: Words = words!("Name of a program, folder, file or command");

fn parts(state: &Desktop, body: Rect, ui: &mut Ui) {
    let me = &state.apps.run;
    let plan = plan(state.scale(), body);
    let recent = Part::new(Widget::Button, RECENT, plan.recent).icon(Icon::Down);
    ui.add(recent.when(me.count == 0, OFF), words!("Earlier lines"));
    ui.add_with(
        Part::new(Widget::Field, FIELD, plan.field).with(OWN),
        HINT.bytes(),
        me.field.bytes(),
    );
    ui.add(Part::new(Widget::Button, RUN, plan.run).with(MAIN), words!("Run"));
    ui.add(Part::new(Widget::Button, CANCEL, plan.cancel), words!("Cancel"));
    let mut about = Text::new();
    if ui.reads() {
        say(state, find(state, me.field.bytes()), &mut about);
    }
    let about_part = Part::new(Widget::Note, ABOUT, plan.about).with(OWN);
    ui.add_with(about_part, b"What it opens", about.bytes());
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.run;
    let plan = plan(p.scale, body);
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    p.text(Face::Body, plan.hint, Align::Left, HINT, quiet);
    // The box goes under the arrow as well, but its text does not.
    p.fill(plan.field, p.px(5), p.colour(Role::Control));
    let mark = state.active == slot && state.window(slot).focus == 0 && state.caret_on();
    let place = typing_place(p.scale, &plan);
    me.field.draw(p, &state.metrics, place, mark);
    parts(state, body, &mut Ui::paint(p, state.pressed_in(slot)));

    let found = find(state, me.field.bytes());
    let mut about = Text::new();
    say(state, found, &mut about);
    let size = p.px(18);
    let y = plan.about.y + (plan.about.h - size) / 2;
    let picture = Rect::new(plan.about.x + p.px(2), y, size, size);
    match found {
        Found::Program(app) => apps::icon(p, app, picture),
        Found::Thing(id) if state.apps.files.is_folder(id) => {
            icon::picture(p, Icon::YellowFolder, picture);
        }
        Found::Thing(_) => icon::picture(p, Icon::Paper, picture),
        Found::Command => apps::icon(p, App::Terminal, picture),
        Found::Nothing if me.unknown != 0 => p.icon(Icon::About, picture, WEIGHT, ink),
        Found::Nothing => {}
    }
    let x = picture.right() + p.px(8);
    let words = Rect { x, w: plan.about.right() - x, ..plan.about };
    p.text(Face::Body, words, Align::Left, about.bytes(), ink);
}
