//! Task Manager: the open windows, and what the desktop uses. Every number here was
//! measured or counted. What is not known is left out.

use chos_shell::files::{BLOCK, BLOCKS};
use chos_shell::system::ASK_NOTHING;
use chos_shell::text::{Text, order};

use crate::apps::{self, Act, App, Group, Input, Program, Title};
use crate::control::{CHOSEN, DOWN, MAIN, OWN, Part, RIGHT, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::{Event, key};
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max, min};
use crate::icon::Icon;
use crate::place::Action;
use crate::state::{NONE, State as Desktop, WINDOWS};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::{Words, amount};

/// How many seconds the graph shows.
const SECONDS: usize = 60;

#[repr(C)]
pub struct State {
    /// The number of the selected window, or zero.
    chosen: u32,
    /// The window that was already asked to close.
    asked: u32,
    /// The column it is sorted by, counted from the last one, and 1 for the largest first.
    sort: u32,
    down: u32,
    /// What this second has added up to so far, in millionths of a second.
    frames: u32,
    whole: u32,
    step: u32,
    colour: u32,
    /// The averages of the last second with a picture in it.
    shown_whole: u32,
    shown_step: u32,
    shown_colour: u32,
    /// How many pictures were drawn in the last second.
    shown_frames: u32,
    /// The average time of each second, going round. `at` is the next place.
    graph: [u32; SECONDS],
    at: u32,
}

// The numbers of the parts.
const SWITCH: u32 = 1;
const END: u32 = 2;
const LIST: u32 = 3;
const GRAPH: u32 = 4;
const HINT: u32 = 5;
const FACTS: u32 = 10;
const HEADS: u32 = 20;
/// The rows of the list come after this.
const TASKS: u32 = 0x1_0000;

/// The most rows: one for each window, and the desktop.
const ROWS: usize = WINDOWS + 1;

// What it is sorted by. The order in which things were opened comes first.
const BY_NUMBER: u32 = 0;
const BY_NAME: u32 = 1;
const BY_STATE: u32 = 2;
const BY_MEMORY: u32 = 3;
const COLUMNS: [u32; 4] = [BY_NAME, BY_STATE, BY_MEMORY, BY_NUMBER];

pub type Memory = State;

pub struct This;

impl Program for This {
    const APP: App = App::Tasks;
    const NAME: Words = words!("Task Manager");
    const WORDS: Words = words!("processes performance end stop programs speed");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Tasks;
    const SIZE: [i32; 2] = [640, 540];
    const SMALLEST: [i32; 2] = [420, 260];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const ON_BAR: bool = true;
    const ON_START: bool = true;
    const FIRST: u32 = LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        state.apps.tasks.chosen = 0;
        state.apps.tasks.asked = 0;
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, slot, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        match id {
            END => perform(state, Action::EndTask),
            SWITCH => perform(state, Action::SwitchTo),
            HEADS..=23 => {
                let column = COLUMNS[(id - HEADS) as usize];
                let me = &mut state.apps.tasks;
                // The same column again turns the order round.
                me.down = if me.sort == column { 1 - me.down } else { 0 };
                me.sort = column;
                state.window_mut(slot).focus = id;
            }
            _ => {}
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        plan(state.scale(), body).list
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        state.apps.system.count() as i32 * state.px(ROW)
    }

    fn menu(state: &Desktop, _slot: u32) -> &'static [Action] {
        if state.apps.tasks.chosen > 1 { &[Action::SwitchTo, Action::EndTask] } else { &[] }
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        matches!(action, Action::SwitchTo | Action::EndTask) && chosen(state) != NONE
    }

    fn perform(state: &mut Desktop, _slot: u32, action: Action) {
        perform(state, action);
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.tasks;
        if me.sort > 3 || me.down > 1 { Err("the tasks have an unknown order") } else { Ok(()) }
    }
}

// ---- Measuring ----

/// The processor timed one picture.
pub fn measured(state: &mut Desktop, e: &Event) {
    /// A second. Anything longer is not a sensible time.
    const MOST: i32 = 1_000_000;
    let me = &mut state.apps.tasks;
    if me.frames < 1000 {
        me.frames += 1;
        me.whole += min(e.code as i32 & i32::MAX, MOST) as u32;
        me.step += limit(e.x, 0, MOST) as u32;
        me.colour += limit(e.y, 0, MOST) as u32;
    }
}

/// Sums up once a second.
pub fn tick(state: &mut Desktop, old: u32, now: u32) {
    if old / 1000 == now / 1000 {
        return;
    }
    let me = &mut state.apps.tasks;
    let frames = me.frames;
    let average = |sum: u32, last: u32| sum.checked_div(frames).unwrap_or(last);
    me.shown_whole = average(me.whole, me.shown_whole);
    me.shown_step = average(me.step, me.shown_step);
    me.shown_colour = average(me.colour, me.shown_colour);
    me.shown_frames = frames;
    me.graph[me.at as usize] = if frames > 0 { me.shown_whole } else { 0 };
    me.at = (me.at + 1) % SECONDS as u32;
    me.frames = 0;
    me.whole = 0;
    me.step = 0;
    me.colour = 0;
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.shows(slot) && matches!(state.window(slot).app, App::Tasks) {
            state.changed = 1;
        }
        slot += 1;
    }
}

/// How long a picture took in the last second, or zero if there was none.
pub fn last_time(state: &Desktop) -> u32 {
    let me = &state.apps.tasks;
    me.graph[(me.at as usize + SECONDS - 1) % SECONDS]
}

/// Writes the list of running programs that `ps` and `kill` use too.
pub fn list(state: &mut Desktop) {
    let mut count = 1;
    let mut used = 0;
    let mut slot = 0;
    while slot < WINDOWS {
        let window = state.windows[slot];
        slot += 1;
        if window.open == 0 {
            continue;
        }
        let kib = (window.app.memory() as u64).div_ceil(1024);
        used += kib;
        let task = &mut state.apps.system.tasks[count];
        if task.id != window.id {
            task.id = window.id;
            task.user = apps::ME.user;
            task.name.set(window.app.name().bytes());
            task.memory_kib = kib;
            task.protected = 0;
            task.ask = ASK_NOTHING;
        }
        count += 1;
    }
    let ours = state.facts.ours_kib as u64;
    let system = &mut state.apps.system;
    let changed = system.task_count != count as u32;
    system.task_count = count as u32;
    let desktop = &mut system.tasks[0];
    if desktop.id == 0 {
        desktop.id = 1;
        desktop.name.set(b"chos desktop");
        desktop.protected = 1;
    }
    // Everything that does not belong to one window.
    desktop.memory_kib = ours.saturating_sub(used);
    if changed {
        // The list is longer or shorter now.
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            if state.window(slot).open != 0 && matches!(state.window(slot).app, App::Tasks) {
                state.settle_scroll(slot);
            }
            slot += 1;
        }
    }
}

// ---- Where things are ----

const ROW: i32 = 30;

struct Plan {
    graph: Rect,
    facts: Rect,
    head: Rect,
    list: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let pad = scale.px(16);
    let foot = scale.px(56);
    // A low window has no room for the figures, and the list matters more.
    let top = if body.h >= scale.px(340) { scale.px(176) } else { 0 };
    let space = Rect::new(body.x + pad, body.y + pad, body.w - 2 * pad, max(top - 2 * pad, 0));
    let half = (space.w - pad) / 2;
    let head = Rect::new(body.x, body.y + top, body.w, scale.px(28));
    Plan {
        graph: Rect { w: half, ..space },
        facts: Rect { x: space.x + half + pad, w: half, ..space },
        head,
        list: Rect::new(body.x, head.bottom(), body.w, max(body.h - top - head.h - foot, 0)),
        foot: Rect::new(body.x, body.bottom() - foot, body.w, foot),
    }
}

/// The columns: name, state, memory and number.
fn columns(scale: Scale, row: Rect) -> [Rect; 4] {
    let left = row.x + scale.px(16);
    let right = row.right() - scale.px(20);
    let (number, memory, status) = (scale.px(64), scale.px(90), scale.px(100));
    let name = max(right - left - number - memory - status, 0);
    let at = |x: i32, w: i32| Rect { x, w: max(w - scale.px(8), 0), ..row };
    [
        at(left, name),
        at(left + name, status),
        at(left + name + status, memory),
        at(left + name + status + memory, number),
    ]
}

/// The two buttons: end task is 0 and on the right, switch to is 1.
fn button(scale: Scale, plan: &Plan, number: i32) -> Rect {
    let (w, h, pad) = (scale.px(112), scale.px(32), scale.px(16));
    let x = plan.foot.right() - pad - w - number * (w + scale.px(8));
    Rect::new(x, plan.foot.y + (plan.foot.h - h) / 2, w, h)
}

/// The rows in the order in which they are shown, as places in the list of tasks.
fn sorted(state: &Desktop) -> [u32; ROWS] {
    let system = &state.apps.system;
    let me = &state.apps.tasks;
    let mut rows = [0; ROWS];
    let mut i = 0;
    while i < ROWS {
        rows[i] = i as u32;
        i += 1;
    }
    let mut names = [Title::new(); ROWS];
    let mut i = 0;
    while i < system.count() {
        if me.sort == BY_NAME || me.sort == BY_STATE {
            let other = state.window_with(system.tasks[i].id);
            if me.sort == BY_NAME {
                name_of(state, i, &mut names[i]);
            } else {
                names[i].add(status_of(state, other).bytes());
            }
        }
        i += 1;
    }
    // Each row moves up until the one above it belongs there.
    let mut i = 1;
    while i < system.count() {
        let row = rows[i];
        let mut at = i;
        while at > 0 && comes_before(state, &names, row, rows[at - 1]) {
            rows[at] = rows[at - 1];
            at -= 1;
        }
        rows[at] = row;
        i += 1;
    }
    rows
}

fn comes_before(state: &Desktop, names: &[Title; ROWS], a: u32, b: u32) -> bool {
    let me = &state.apps.tasks;
    let (one, two) = (&state.apps.system.tasks[a as usize], &state.apps.system.tasks[b as usize]);
    let by_number = one.id as i64 - two.id as i64;
    let mut way = match me.sort {
        BY_NAME | BY_STATE => order(names[a as usize].bytes(), names[b as usize].bytes()) as i64,
        BY_MEMORY => one.memory_kib as i64 - two.memory_kib as i64,
        _ => by_number,
    };
    if me.down != 0 {
        way = -way;
    }
    way < 0 || way == 0 && by_number < 0
}

/// What a row is called: the title of its window, or the name of a part of the OS.
fn name_of(state: &Desktop, task: usize, out: &mut Title) {
    let task = &state.apps.system.tasks[task];
    let other = state.window_with(task.id);
    if other == NONE {
        out.add(task.name.bytes());
    } else {
        apps::title(state, other, out);
    }
}

// ---- What can be done ----

/// The selected window, or [`NONE`].
fn chosen(state: &Desktop) -> u32 {
    state.window_with(state.apps.tasks.chosen)
}

fn perform(state: &mut Desktop, action: Action) {
    let slot = chosen(state);
    if slot == NONE {
        return;
    }
    if matches!(action, Action::SwitchTo) {
        state.focus(slot);
        return;
    }
    let id = state.apps.tasks.chosen;
    if state.apps.tasks.asked == id {
        // Asked before, and it is still here.
        state.close(slot);
    } else {
        state.apps.tasks.asked = id;
        let me = state.active;
        state.ask_close(slot);
        if state.window(slot).open != 0 && me != NONE && state.window(me).open != 0 {
            // Stay in front, so that the second press is not on something else.
            state.focus(me);
        }
    }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    match input.act {
        Act::Press | Act::Menu => {
            if input.part == LIST || input.part >= TASKS {
                let row = input.part.wrapping_sub(TASKS) as usize;
                let system = &state.apps.system;
                let id = if row < system.count() {
                    system.tasks[sorted(state)[row] as usize].id
                } else {
                    0
                };
                select(state, id);
                if input.code == 1 && matches!(input.act, Act::Press) {
                    perform(state, Action::SwitchTo);
                }
            }
        }
        Act::Key => match input.code {
            key::DELETE => perform(state, Action::EndTask),
            key::ENTER => perform(state, Action::SwitchTo),
            key::UP | key::DOWN => {
                let system = &state.apps.system;
                let rows = sorted(state);
                let last = system.count() - 1;
                let mut row = 0;
                while row < last && system.tasks[rows[row] as usize].id != state.apps.tasks.chosen {
                    row += 1;
                }
                if state.apps.tasks.chosen == 0 {
                    row = 0;
                } else if input.code == key::UP {
                    row = row.saturating_sub(1);
                } else if row < last {
                    row += 1;
                }
                let id = system.tasks[rows[row] as usize].id;
                select(state, id);
                let h = state.px(ROW);
                state.scroll_to(slot, Rect::new(0, row as i32 * h, 1, h));
            }
            _ => {}
        },
        Act::Drag | Act::Release | Act::Char => {}
    }
}

fn select(state: &mut Desktop, id: u32) {
    if state.apps.tasks.chosen != id {
        state.apps.tasks.chosen = id;
        state.apps.tasks.asked = 0;
    }
}

// ---- Drawing ----

/// Writes millionths of a second as `1.23 ms`.
fn time(us: u32, out: &mut Text<64>) {
    out.number(us as u64 / 1000);
    out.add(b".");
    out.number_right(us as u64 % 1000 / 10, 2, b'0');
    out.add(b" ms");
}

/// Writes MiB as `1.5 GB`.
fn gigabytes(mib: u32, out: &mut Text<64>) {
    let tenths = (mib as u64 * 10 + 512) / 1024;
    out.number(tenths / 10);
    out.add(b".");
    out.number(tenths % 10);
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let plan = plan(state.scale(), body);
    if plan.graph.h > 0 {
        let mut value = Text::<64>::new();
        if state.apps.tasks.shown_whole > 0 {
            time(state.apps.tasks.shown_whole, &mut value);
        }
        let graph = Part::new(Widget::Note, GRAPH, plan.graph);
        ui.add_with(graph, GRAPH_NAME.bytes(), value.bytes());
        let mut i = 0;
        while i < 6 {
            let mut value = Text::<64>::new();
            let name = fact(state, i, &mut value);
            let part = Part::new(Widget::Note, FACTS + i as u32, fact_row(plan.facts, i));
            ui.add_with(part, name.bytes(), value.bytes());
            i += 1;
        }
    }
    head_parts(state, &plan, ui);
    if ui.open(Part::new(Widget::List, LIST, plan.list), words!("Programs")) {
        let old = ui.narrow(plan.list, true);
        let system = &state.apps.system;
        let rows = sorted(state);
        let mut row = 0;
        while row < system.count() && !ui.is_done() {
            let task = &system.tasks[rows[row] as usize];
            let mut name = Title::new();
            let mut about = Text::<64>::new();
            if ui.reads() {
                name_of(state, rows[row] as usize, &mut name);
                about.add(status_of(state, state.window_with(task.id)).bytes());
                about.add(b", ");
                amount(task.memory_kib * 1024, &mut about);
                about.add(b", number ");
                about.number(task.id as u64);
            }
            let place = row_place(state, slot, &plan, row);
            let part = Part::new(Widget::Row, TASKS + row as u32, place);
            let part = part.when(state.apps.tasks.chosen == task.id, CHOSEN);
            ui.add_with(part, name.bytes(), about.bytes());
            row += 1;
        }
        ui.widen(old, true);
        ui.close();
    }
    foot_parts(state, &plan, ui);
}

const GRAPH_NAME: Words = words!("Time for one picture");

fn row_place(state: &Desktop, slot: u32, plan: &Plan, row: usize) -> Rect {
    let h = state.px(ROW);
    Rect { y: plan.list.y - state.window(slot).scroll + row as i32 * h, h, ..plan.list }
}

/// The heads of the columns, which sort the list.
fn head_parts(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let me = &state.apps.tasks;
    let heads: [Words; 4] = [words!("Window"), words!("State"), words!("Memory"), words!("Number")];
    let places = columns(state.scale(), plan.head);
    let mut i = 0;
    while i < 4 {
        let part = Part::new(Widget::Heading, HEADS + i as u32, places[i]);
        let here = me.sort == COLUMNS[i];
        let part = part.when(here, CHOSEN).when(here && me.down != 0, DOWN);
        ui.add(part.when(i > 1, RIGHT), heads[i]);
        i += 1;
    }
}

/// The two buttons, or why there are none.
fn foot_parts(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let scale = state.scale();
    if chosen(state) == NONE {
        let hint = Part::new(Widget::Note, HINT, plan.foot).with(OWN);
        return ui.add(hint, nothing_chosen(state));
    }
    let switch = Part::new(Widget::Button, SWITCH, button(scale, plan, 1));
    ui.add(switch.with(MAIN), words!("Switch to"));
    ui.add(Part::new(Widget::Button, END, button(scale, plan, 0)), words!("End task"));
}

fn nothing_chosen(state: &Desktop) -> Words {
    if state.apps.tasks.chosen == 1 {
        words!("This part cannot be ended.")
    } else {
        words!("Select a window to end it.")
    }
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let plan = plan(p.scale, body);
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let line = p.colour(Role::Outline);
    if plan.graph.h > 0 {
        draw_graph(state, plan.graph, p);
        draw_facts(state, plan.facts, p);
    }
    p.fill(Rect { h: 1, ..plan.head }, 0, line);
    head_parts(state, &plan, &mut Ui::paint(p, state.pressed_in(slot)));

    let old = p.narrow(plan.list);
    let h = p.px(ROW);
    let system = &state.apps.system;
    let rows = sorted(state);
    let mut row = (state.window(slot).scroll / h) as usize;
    while row < system.count() {
        let number = rows[row] as usize;
        let task = &system.tasks[number];
        let place = row_place(state, slot, &plan, row);
        row += 1;
        if place.y >= plan.list.bottom() {
            break;
        }
        let other = state.window_with(task.id);
        let back = Rect { x: place.x + p.px(6), w: place.w - p.px(20), ..place }.inset(1);
        p.row(back, state.apps.tasks.chosen == task.id, state.active == slot);
        let [name, status, memory, program] = columns(p.scale, place);
        let mut title = Title::new();
        let size = p.px(16);
        let picture = Rect::new(name.x, name.y + (h - size) / 2, size, size);
        name_of(state, number, &mut title);
        if other == NONE {
            p.icon(Icon::Mark, picture, 3.4, p.look.accent());
        } else {
            apps::icon(p, state.window(other).app, picture);
        }
        let left = name.x + p.px(24);
        let name = Rect { x: left, w: name.right() - left, ..name };
        p.text(Face::Body, name, Align::Left, title.bytes(), text);
        p.text(Face::Body, status, Align::Left, status_of(state, other), quiet);
        let mut value = Text::<64>::new();
        value.grouped(task.memory_kib, 0);
        value.add(b" KB");
        p.text(Face::Body, memory, Align::Right, value.bytes(), quiet);
        value.clear();
        value.number(task.id as u64);
        p.text(Face::Body, program, Align::Right, value.bytes(), quiet);
    }
    p.widen(old);

    p.fill(Rect { h: 1, ..plan.foot }, 0, line);
    draw_buttons(state, slot, &plan, p);
}

fn status_of(state: &Desktop, slot: u32) -> Words {
    if slot == NONE {
        words!("Always on")
    } else if apps::is_unsaved(state, slot) {
        words!("Not saved")
    } else if apps::is_working(state, slot) {
        words!("Working")
    } else if !state.shows(slot) {
        words!("Minimised")
    } else {
        words!("Open")
    }
}

fn draw_buttons(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let inside = Rect { x: plan.foot.x + p.px(16), w: plan.foot.w - p.px(32), ..plan.foot };
    let quiet = p.colour(Role::Quiet);
    if chosen(state) == NONE {
        p.text(Face::Body, inside, Align::Left, nothing_chosen(state), quiet);
        return;
    }
    let switch = button(p.scale, plan, 1);
    foot_parts(state, plan, &mut Ui::paint(p, state.pressed_in(slot)));
    if state.apps.tasks.asked == state.apps.tasks.chosen && apps::is_unsaved(state, chosen(state)) {
        let room = Rect { w: switch.x - inside.x - p.px(8), ..inside };
        p.text(Face::Body, room, Align::Left, words!("Not saved. Again drops it."), quiet);
    }
}

/// One bar for each second, with the newest on the right.
fn draw_graph(state: &Desktop, area: Rect, p: &mut Painter) {
    let me = &state.apps.tasks;
    p.fill(area, p.px(8), p.colour(Role::Card));
    p.outline(area, p.px(8), 1.0, p.colour(Role::Outline));
    let inside = area.inset(p.px(12));
    let top = Rect { h: p.px(20), ..inside };
    p.text(Face::Caption, top, Align::Left, GRAPH_NAME, p.colour(Role::Quiet));
    let mut value = Text::<64>::new();
    if me.shown_whole > 0 {
        time(me.shown_whole, &mut value);
    }
    p.text(Face::Strong, top, Align::Right, value.bytes(), p.colour(Role::Text));

    let bars = Rect { y: top.bottom() + p.px(8), h: inside.h - top.h - p.px(8), ..inside };
    // The full height is at least the time of one picture on a 60 Hz screen.
    let (mut most, mut i) = (16_667, 0);
    while i < SECONDS {
        most = max(most, me.graph[i] as i32);
        i += 1;
    }
    // Lines at a quarter, half, three quarters and the full height.
    let grid = fade(p.colour(Role::Outline), 70);
    let mut i = 0;
    while i < 4 {
        p.fill(Rect { y: bars.y + bars.h * i / 4, h: 1, ..bars }, 0, grid);
        i += 1;
    }
    let mut i = 0;
    while i < SECONDS {
        let us = me.graph[(me.at as usize + i) % SECONDS] as i64;
        let x = bars.x + bars.w * i as i32 / SECONDS as i32;
        let next = bars.x + bars.w * (i as i32 + 1) / SECONDS as i32;
        let h = ((bars.h as i64 * us + most as i64 - 1) / most as i64) as i32;
        if us > 0 {
            // A solid top with a paler body, so that the bars read as one line.
            let bar = Rect::new(x, bars.bottom() - h, next - x, h);
            p.fill(bar, 0, fade(p.look.accent(), 30));
            p.fill(Rect { h: min(p.px(2), h), ..bar }, 0, p.look.accent());
        }
        i += 1;
    }
    p.fill(Rect { y: bars.bottom(), h: 1, ..bars }, 0, p.colour(Role::Outline));
}

fn fact_row(area: Rect, number: i32) -> Rect {
    let h = area.h / 6;
    Rect { y: area.y + number * h, h, ..area }
}

/// One of the figures next to the graph.
fn fact(state: &Desktop, number: i32, value: &mut Text<64>) -> Words {
    let me = &state.apps.tasks;
    let facts = &state.facts;
    let name = match number {
        0 => {
            if facts.ours_kib > 0 {
                value.grouped(facts.ours_kib as u64 / 1024, 0);
                value.add(b" MB");
            }
            words!("Graphics memory of chos")
        }
        1 => {
            if facts.used_mib > 0 && facts.card_mib > 0 {
                gigabytes(facts.used_mib, value);
                value.add(b" of ");
                gigabytes(facts.card_mib, value);
                value.add(b" GB");
            }
            words!("Whole graphics card")
        }
        2 => {
            amount(state.apps.files.usage().blocks as u64 * BLOCK as u64, value);
            value.add(b" of ");
            amount((BLOCKS * BLOCK) as u64, value);
            words!("Space used by files")
        }
        3 => {
            value.number(me.shown_frames as u64);
            words!("Pictures last second")
        }
        4 => {
            if me.shown_whole > 0 {
                time(me.shown_step, value);
            }
            words!("Deciding and layout")
        }
        _ => {
            if me.shown_whole > 0 {
                time(me.shown_colour, value);
            }
            words!("Colouring the picture")
        }
    };
    if value.is_empty() {
        value.add(b"Not known");
    }
    name
}

fn draw_facts(state: &Desktop, area: Rect, p: &mut Painter) {
    let mut i = 0;
    while i < 6 {
        let mut value = Text::<64>::new();
        let name = fact(state, i, &mut value);
        let line = fact_row(area, i);
        p.text(Face::Body, line, Align::Left, name, p.colour(Role::Quiet));
        p.text(Face::Body, line, Align::Right, value.bytes(), p.colour(Role::Text));
        i += 1;
    }
}

/// The list must match the windows at all times, also when this program is not open.
pub fn check_list(state: &Desktop) -> Result<(), &'static str> {
    let system = &state.apps.system;
    if system.count() != state.count as usize + 1 || system.tasks[0].protected == 0 {
        return Err("the list of tasks does not match the windows");
    }
    let mut i = 1;
    while i < system.count() {
        if state.window_with(system.tasks[i].id) == NONE {
            return Err("the list of tasks has something that is not open");
        }
        i += 1;
    }
    Ok(())
}
