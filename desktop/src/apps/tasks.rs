//! Task Manager: the open windows, and what the desktop uses. Every number here was
//! measured or counted. What is not known is left out.

use chos_shell::files::{BLOCK, BLOCKS};
use chos_shell::system::ASK_NOTHING;
use chos_shell::text::Text;

use crate::apps::{self, Act, App, Input, Title};
use crate::draw::{Align, Painter};
use crate::event::{Event, key};
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max, min};
use crate::icon::Icon;
use crate::place::Action;
use crate::state::{NONE, State as Desktop, WINDOWS};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::Words;

/// How many seconds the graph shows.
const SECONDS: usize = 60;

#[repr(C)]
pub struct State {
    /// The number of the selected window, or zero.
    chosen: u32,
    /// The window that was already asked to close.
    asked: u32,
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

const SWITCH: u32 = 1;
const END: u32 = 2;

pub fn start(state: &mut Desktop) {
    state.apps.tasks.chosen = 0;
    state.apps.tasks.asked = 0;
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

/// Memory that a window of an app has to itself, in KiB.
const fn memory(app: App) -> u64 {
    let bytes = match app {
        App::Files => size_of::<apps::folders::State>(),
        App::Terminal => size_of::<chos_shell::terminal::Terminal>(),
        App::Editor => size_of::<apps::editor::State>(),
        App::Calculator => size_of::<apps::calculator::State>(),
        App::Tasks => size_of::<State>(),
        App::Settings => size_of::<apps::settings::State>(),
        App::About => 0,
    };
    (bytes as u64).div_ceil(1024)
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
        let kib = memory(window.app);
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

pub fn view(state: &Desktop, body: Rect) -> Rect {
    plan(state.scale(), body).list
}

pub fn height(state: &Desktop) -> i32 {
    state.apps.system.count() as i32 * state.px(ROW)
}

// ---- What can be done ----

pub fn menu(state: &Desktop) -> &'static [Action] {
    if state.apps.tasks.chosen > 1 { &[Action::SwitchTo, Action::EndTask] } else { &[] }
}

/// The selected window, or [`NONE`].
fn chosen(state: &Desktop) -> u32 {
    state.window_with(state.apps.tasks.chosen)
}

pub fn can(state: &Desktop, action: Action) -> bool {
    matches!(action, Action::SwitchTo | Action::EndTask) && chosen(state) != NONE
}

pub fn perform(state: &mut Desktop, action: Action) {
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

pub fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let scale = state.scale();
    let area = state.body(slot);
    let plan = plan(scale, Rect { x: 0, y: 0, ..area });
    let (x, y) = (input.x, input.top);
    let under = if button(scale, &plan, 0).contains(x, y) {
        END
    } else if button(scale, &plan, 1).contains(x, y) {
        SWITCH
    } else {
        0
    };
    match input.act {
        Act::Press | Act::Menu => {
            state.apps.pressed = under;
            if plan.list.contains(x, y) {
                let row = (input.y - plan.list.y) / scale.px(ROW);
                let system = &state.apps.system;
                let id =
                    if (row as usize) < system.count() { system.tasks[row as usize].id } else { 0 };
                select(state, id);
                if input.code == 1 && matches!(input.act, Act::Press) {
                    perform(state, Action::SwitchTo);
                }
            }
        }
        Act::Release => {
            if under != 0 && under == state.apps.pressed {
                let action = if under == END { Action::EndTask } else { Action::SwitchTo };
                perform(state, action);
            }
        }
        Act::Key => match input.code {
            key::DELETE => perform(state, Action::EndTask),
            key::ENTER => perform(state, Action::SwitchTo),
            key::UP | key::DOWN => {
                let system = &state.apps.system;
                let last = system.count() - 1;
                let mut row = 0;
                while row < last && system.tasks[row].id != state.apps.tasks.chosen {
                    row += 1;
                }
                if state.apps.tasks.chosen == 0 {
                    row = 0;
                } else if input.code == key::UP {
                    row = row.saturating_sub(1);
                } else if row < last {
                    row += 1;
                }
                let id = system.tasks[row].id;
                select(state, id);
                let h = scale.px(ROW);
                state.scroll_to(slot, Rect::new(0, row as i32 * h, 1, h));
            }
            _ => {}
        },
        Act::Drag | Act::Char => {}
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

pub fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let plan = plan(p.scale, body);
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let line = p.colour(Role::Outline);
    if plan.graph.h > 0 {
        draw_graph(state, plan.graph, p);
        draw_facts(state, plan.facts, p);
    }
    p.fill(Rect { h: 1, ..plan.head }, 0, line);
    let heads: [Words; 4] = [words!("Window"), words!("State"), words!("Memory"), words!("Number")];
    let places = columns(p.scale, plan.head);
    let mut i = 0;
    while i < 4 {
        let align = if i > 1 { Align::Right } else { Align::Left };
        p.text(Face::Caption, places[i], align, heads[i], quiet);
        i += 1;
    }

    let old = p.narrow(plan.list);
    let h = p.px(ROW);
    let scroll = state.window(slot).scroll;
    let system = &state.apps.system;
    let mut row = (scroll / h) as usize;
    while row < system.count() {
        let task = &system.tasks[row];
        let place = Rect { y: plan.list.y - scroll + row as i32 * h, h, ..plan.list };
        row += 1;
        if place.y >= plan.list.bottom() {
            break;
        }
        let other = state.window_with(task.id);
        let back = Rect { x: place.x + p.px(6), w: place.w - p.px(20), ..place }.inset(1);
        p.row(back, state.apps.tasks.chosen == task.id, state.active == slot);
        let [name, status, memory, number] = columns(p.scale, place);
        let mut title = Title::new();
        let size = p.px(16);
        let picture = Rect::new(name.x, name.y + (h - size) / 2, size, size);
        let words = if other == NONE {
            p.icon(Icon::Mark, picture, 3.4, p.look.accent());
            title.add(task.name.bytes());
            words!("Always on")
        } else {
            apps::icon(p, state.window(other).app, picture);
            apps::title(state, other, &mut title);
            status_of(state, other)
        };
        let left = name.x + p.px(24);
        let name = Rect { x: left, w: name.right() - left, ..name };
        p.text(Face::Body, name, Align::Left, title.bytes(), text);
        p.text(Face::Body, status, Align::Left, words, quiet);
        let mut value = Text::<64>::new();
        value.grouped(task.memory_kib, 0);
        value.add(b" KB");
        p.text(Face::Body, memory, Align::Right, value.bytes(), quiet);
        value.clear();
        value.number(task.id as u64);
        p.text(Face::Body, number, Align::Right, value.bytes(), quiet);
    }
    p.widen(old);

    p.fill(Rect { h: 1, ..plan.foot }, 0, line);
    draw_buttons(state, slot, &plan, p);
}

fn status_of(state: &Desktop, slot: u32) -> Words {
    if apps::is_unsaved(state, slot) {
        words!("Not saved")
    } else if matches!(state.window(slot).app, App::Terminal)
        && state.apps.terminals[slot as usize].is_busy()
    {
        words!("Working")
    } else if !state.shows(slot) {
        words!("Minimised")
    } else {
        words!("Open")
    }
}

fn draw_buttons(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let pressed = if state.active == slot { state.apps.pressed } else { 0 };
    let inside = Rect { x: plan.foot.x + p.px(16), w: plan.foot.w - p.px(32), ..plan.foot };
    let quiet = p.colour(Role::Quiet);
    if chosen(state) == NONE {
        let text = if state.apps.tasks.chosen == 1 {
            words!("This part cannot be ended.")
        } else {
            words!("Select a window to end it.")
        };
        p.text(Face::Body, inside, Align::Left, text, quiet);
        return;
    }
    let end = button(p.scale, plan, 0);
    let switch = button(p.scale, plan, 1);
    p.button(end, words!("End task"), false, pressed == END);
    p.button(switch, words!("Switch to"), true, pressed == SWITCH);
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
    p.text(Face::Caption, top, Align::Left, words!("Time for one picture"), p.colour(Role::Quiet));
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

fn draw_facts(state: &Desktop, area: Rect, p: &mut Painter) {
    let me = &state.apps.tasks;
    let facts = &state.facts;
    let row = area.h / 6;
    let mut i = 0;
    while i < 6 {
        let mut value = Text::<64>::new();
        let name = match i {
            0 => {
                if facts.ours_kib > 0 {
                    value.grouped(facts.ours_kib as u64 / 1024, 0);
                    value.add(b" MB");
                }
                words!("Graphics memory of chos")
            }
            1 => {
                if facts.used_mib > 0 && facts.card_mib > 0 {
                    gigabytes(facts.used_mib, &mut value);
                    value.add(b" of ");
                    gigabytes(facts.card_mib, &mut value);
                    value.add(b" GB");
                }
                words!("Whole graphics card")
            }
            2 => {
                value.number(state.apps.files.usage().blocks as u64 * BLOCK as u64 / 1024);
                value.add(b" of ");
                value.number((BLOCKS * BLOCK) as u64 / 1024);
                value.add(b" KB");
                words!("Space used by files")
            }
            3 => {
                value.number(me.shown_frames as u64);
                words!("Pictures last second")
            }
            4 => {
                if me.shown_whole > 0 {
                    time(me.shown_step, &mut value);
                }
                words!("Deciding and layout")
            }
            _ => {
                if me.shown_whole > 0 {
                    time(me.shown_colour, &mut value);
                }
                words!("Colouring the picture")
            }
        };
        if value.is_empty() {
            value.add(b"Not known");
        }
        let line = Rect { y: area.y + i * row, h: row, ..area };
        p.text(Face::Body, line, Align::Left, name, p.colour(Role::Quiet));
        p.text(Face::Body, line, Align::Right, value.bytes(), p.colour(Role::Text));
        i += 1;
    }
}

pub fn check(state: &Desktop) -> Result<(), &'static str> {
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
