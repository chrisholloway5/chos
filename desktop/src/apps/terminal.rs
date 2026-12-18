//! Terminal: a window for the command line. The commands are in the shell crate. This
//! only passes on keys and draws the text.

use chos_shell::console::{
    self, Action as Answer, ERROR, FOLDER, Key, PROMPTED, cell_code, cell_style,
};
use chos_shell::files::Id;
use chos_shell::shell::State as Progress;
use chos_shell::terminal::Terminal;

use crate::apps::{Act, App, Group, Input, ME, MY_NAME, Program};
use crate::control::{Part, Ui, Widget};
use crate::draw::Painter;
use crate::event::key;
use crate::geom::{Rect, limit, max};
use crate::icon::Icon;
use crate::place::Action;
use crate::state::{CTRL, SHIFT, State as Desktop, WINDOWS};
use crate::words;
use crate::words::Words;

/// Space around the text, at 100%.
const PAD: i32 = 8;
/// How much work a command may do in one go. Small, so that everything else in the
/// desktop keeps moving while a long command runs.
const WORK: u32 = 64;

/// It is dark in both themes, like most terminals.
const BACK: u32 = 0xff14171d;
pub const TITLE: u32 = 0xff252a33;
pub const TITLE_IDLE: u32 = 0xff1d2129;
const INK: u32 = 0xffe4e7ec;
const SELECTED: u32 = 0xff34517c;

pub static MENU: [Action; 4] = [Action::Copy, Action::Paste, Action::SelectAll, Action::Clear];

pub type Memory = [Terminal; WINDOWS];

pub struct This;

const TEXT: u32 = 1;

impl Program for This {
    const APP: App = App::Terminal;
    const NAME: Words = words!("Terminal");
    const WORDS: Words = words!("command line prompt cmd powershell bash shell console");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Terminal;
    const SIZE: [i32; 2] = [820, 480];
    const SMALLEST: [i32; 2] = [320, 160];
    const MEMORY: usize = size_of::<Terminal>();
    const ON_DESKTOP: bool = true;
    const ON_BAR: bool = true;
    const ON_START: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = TEXT;

    fn start(state: &mut Desktop, slot: u32) {
        start(state, slot);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let line = state.apps.terminals[slot as usize].console.line();
        ui.add_with(Part::new(Widget::Document, TEXT, body), b"Command line", line);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    /// Tab completes names.
    fn takes_tab(_state: &Desktop, _slot: u32) -> bool {
        true
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        height(state, slot)
    }

    fn is_text(_state: &Desktop, _slot: u32, _x: i32, _y: i32) -> bool {
        true
    }

    fn sized(state: &mut Desktop, slot: u32) {
        sized(state, slot);
    }

    fn scrolled(state: &mut Desktop, slot: u32) {
        scrolled(state, slot);
    }

    fn is_busy(state: &Desktop, slot: u32) -> bool {
        state.apps.terminals[slot as usize].is_busy()
    }

    fn work(state: &mut Desktop, slot: u32) {
        work(state, slot);
    }

    fn closed(state: &mut Desktop, slot: u32) {
        let apps = &mut state.apps;
        apps.terminals[slot as usize].stop(&mut apps.files, &mut apps.system);
    }

    fn menu(_state: &Desktop, _slot: u32) -> &'static [Action] {
        &MENU
    }

    fn can(state: &Desktop, slot: u32, action: Action) -> bool {
        can(state, slot, action)
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        perform(state, slot, action);
    }

    fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
        check(state, slot)
    }
}

/// The size of the window in letters: columns and rows.
fn size(state: &Desktop, slot: u32) -> [usize; 2] {
    let body = state.body(slot);
    let [w, h] = state.metrics.cell(state.scale());
    let pad = 2 * state.px(PAD);
    // The scroll bar has the space on the right to itself.
    let columns = (body.w - pad - state.px(6)) / max(w, 1);
    let rows = (body.h - pad) / max(h, 1);
    [max(columns, 1) as usize, max(rows, 1) as usize]
}

pub fn start(state: &mut Desktop, slot: u32) {
    let [columns, rows] = size(state, slot);
    let apps = &mut state.apps;
    let me = &mut apps.terminals[slot as usize];
    me.start(&apps.files, ME, MY_NAME.bytes(), columns, rows);
}

/// Starts in a folder, for a window that was just opened.
pub fn go(state: &mut Desktop, slot: u32, folder: Id) {
    let apps = &mut state.apps;
    apps.terminals[slot as usize].start_in(&apps.files, folder);
    follow(state, slot);
}

/// Types a line and runs it, in a window that was just opened.
pub fn run(state: &mut Desktop, slot: u32, line: &[u8]) {
    state.apps.terminals[slot as usize].paste(line);
    press(state, slot, Key::Enter, false);
}

pub fn height(state: &Desktop, slot: u32) -> i32 {
    let console = &state.apps.terminals[slot as usize].console;
    let [_, h] = state.metrics.cell(state.scale());
    let above = console.lines_total().saturating_sub(console.rows());
    state.body(slot).h + above as i32 * h
}

/// Moves the window's scroll bar to where the text is.
fn follow(state: &mut Desktop, slot: u32) {
    let [_, h] = state.metrics.cell(state.scale());
    let above = state.apps.terminals[slot as usize].console.lines_above() as i32;
    state.window_mut(slot).scroll = above * h;
}

/// Moves the text to where the scroll bar is.
pub fn scrolled(state: &mut Desktop, slot: u32) {
    let [_, h] = state.metrics.cell(state.scale());
    let wanted = (state.window(slot).scroll + h / 2) / h;
    let console = &mut state.apps.terminals[slot as usize].console;
    let above = console.lines_above() as i32;
    if wanted != above {
        console.scroll_by(above - wanted);
    }
    follow(state, slot);
}

pub fn sized(state: &mut Desktop, slot: u32) {
    let [columns, rows] = size(state, slot);
    let console = &mut state.apps.terminals[slot as usize].console;
    let columns = limit(columns as i32, 20, console::COLUMNS as i32) as usize;
    let rows = limit(rows as i32, 1, console::LINES as i32 / 2) as usize;
    if columns != console.columns() || rows != console.rows() {
        console.set_size(columns, rows);
        follow(state, slot);
    }
}

/// Goes on with the running command, if there is one.
pub fn work(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.terminals[slot as usize];
    if !me.is_busy() {
        return;
    }
    let before = me.console.changes;
    let progress = me.step(&mut apps.files, &mut apps.system, WORK);
    if me.console.changes != before {
        state.changed = 1;
    }
    if matches!(progress, Progress::Closed) {
        state.changed = 1;
        state.close(slot);
    } else {
        follow(state, slot);
    }
}

// ---- Events ----

fn key_for(code: u32, held: u32) -> Option<Key> {
    const A: u32 = b'A' as u32;
    const C: u32 = b'C' as u32;
    const K: u32 = b'K' as u32;
    const L: u32 = b'L' as u32;
    const U: u32 = b'U' as u32;
    const V: u32 = b'V' as u32;
    const W: u32 = b'W' as u32;
    const X: u32 = b'X' as u32;
    let ctrl = held & CTRL != 0;
    Some(match code {
        key::LEFT if ctrl => Key::WordLeft,
        key::RIGHT if ctrl => Key::WordRight,
        key::BACKSPACE if ctrl => Key::DeleteWord,
        W if ctrl => Key::DeleteWord,
        U if ctrl => Key::DeleteToStart,
        K if ctrl => Key::DeleteToEnd,
        A if ctrl => Key::SelectAll,
        C if ctrl => Key::Interrupt,
        L if ctrl => Key::ClearScreen,
        X if ctrl => Key::Cut,
        V if ctrl => Key::Paste,
        key::ENTER => Key::Enter,
        key::TAB => Key::Tab,
        key::BACKSPACE => Key::Backspace,
        key::DELETE => Key::Delete,
        key::LEFT => Key::Left,
        key::RIGHT => Key::Right,
        key::UP => Key::Up,
        key::DOWN => Key::Down,
        key::HOME => Key::Home,
        key::END => Key::End,
        key::PAGE_UP => Key::PageUp,
        key::PAGE_DOWN => Key::PageDown,
        key::ESCAPE => Key::Escape,
        _ => return None,
    })
}

fn press(state: &mut Desktop, slot: u32, pressed: Key, shift: bool) {
    let apps = &mut state.apps;
    let me = &mut apps.terminals[slot as usize];
    match me.press(pressed, shift, &mut apps.files, &mut apps.system) {
        Answer::Copy => {
            let len = me.console.copy(apps.clipboard.buffer());
            apps.clipboard.keep(len);
        }
        Answer::Cut => {
            let len = me.console.cut(apps.clipboard.buffer());
            apps.clipboard.keep(len);
        }
        Answer::Paste => me.paste(apps.clipboard.text()),
        _ => {}
    }
    follow(state, slot);
    if matches!(pressed, Key::Enter) {
        // Most commands are done at once.
        work(state, slot);
    }
}

/// The letter under the mouse: row and column.
fn cell_at(state: &Desktop, slot: u32, input: &Input) -> [usize; 2] {
    let [w, h] = state.metrics.cell(state.scale());
    let console = &state.apps.terminals[slot as usize].console;
    let pad = state.px(PAD);
    let row = limit((input.top - pad).div_euclid(h), 0, console.rows() as i32 - 1);
    // To the nearest gap between two letters.
    let column = limit((input.x - pad + w / 2).div_euclid(w), 0, console.columns() as i32);
    [row as usize, column as usize]
}

pub fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let [row, column] = cell_at(state, slot, input);
    let console = &mut state.apps.terminals[slot as usize].console;
    match input.act {
        Act::Press => console.select_start(row, column),
        Act::Drag => console.select_to(row, column),
        Act::Release | Act::Menu => {}
        Act::Char => {
            state.apps.terminals[slot as usize].type_letter(input.code);
            follow(state, slot);
        }
        Act::Key => {
            if let Some(pressed) = key_for(input.code, state.held) {
                press(state, slot, pressed, state.held & SHIFT != 0);
            }
        }
    }
}

pub fn can(state: &Desktop, slot: u32, action: Action) -> bool {
    let console = &state.apps.terminals[slot as usize].console;
    match action {
        Action::Copy => console.has_selection(),
        Action::Paste => !state.apps.clipboard.text().is_empty(),
        Action::SelectAll => !console.line().is_empty(),
        Action::Clear => true,
        _ => false,
    }
}

pub fn perform(state: &mut Desktop, slot: u32, action: Action) {
    let pressed = match action {
        // The same key stops a command if nothing is selected, but then this is not
        // offered.
        Action::Copy => Key::Interrupt,
        Action::Paste => Key::Paste,
        Action::SelectAll => Key::SelectAll,
        _ => Key::ClearScreen,
    };
    press(state, slot, pressed, false);
}

// ---- Drawing ----

fn ink(style: u32) -> u32 {
    match style {
        ERROR => 0xffff9a8f,
        FOLDER => 0xff7db7ff,
        PROMPTED => 0xff7fd6a4,
        _ => INK,
    }
}

pub fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    p.fill(body, 0, BACK);
    let console = &state.apps.terminals[slot as usize].console;
    let [w, h] = state.metrics.cell(p.scale);
    let pad = p.px(PAD);
    let marked = console.has_selection();
    let mut row = 0;
    while row < console.rows() {
        let line = Rect::new(body.x + pad, body.y + pad + row as i32 * h, body.w - pad, h);
        draw_row(console, row, line, w, marked, p);
        row += 1;
    }
    let cursor = console.cursor();
    if state.active == slot && cursor.row != u32::MAX {
        let x = body.x + pad + cursor.column as i32 * w;
        let y = body.y + pad + cursor.row as i32 * h;
        let mark = Rect::new(x, y + p.px(1), p.px(2), h - p.px(2));
        p.mark_at(mark);
        if state.caret_on() {
            p.fill(mark, 0, INK);
        }
    }
}

fn draw_row(
    console: &console::Console,
    row: usize,
    line: Rect,
    w: i32,
    marked: bool,
    p: &mut Painter,
) {
    let cells = console.row(row);
    // Leave out the ends that are behind other windows.
    let seen = p.seen(&line);
    if seen.w <= 0 || seen.h <= 0 {
        return;
    }
    let first = max((seen.x - line.x) / w, 0) as usize;
    let end = ((seen.right() - line.x) / w + 1) as usize;
    let end = if end < cells.len() { end } else { cells.len() };
    if marked {
        let mut from = usize::MAX;
        let mut column = first;
        while column <= end {
            let on = column < end && console.is_selected(row, column);
            if on && from == usize::MAX {
                from = column;
            } else if !on && from != usize::MAX {
                let x = line.x + from as i32 * w;
                p.fill(Rect { x, w: (column - from) as i32 * w, ..line }, 0, SELECTED);
                from = usize::MAX;
            }
            column += 1;
        }
    }
    // Letters next to each other with the same colour go in one piece.
    let mut column = first;
    while column < end {
        let style = cell_style(cells[column]);
        let x = line.x + column as i32 * w;
        let mut run = p.cells();
        while column < end && cell_style(cells[column]) == style {
            p.put_cell(&mut run, cell_code(cells[column]));
            column += 1;
        }
        p.draw_cells(&run, x, line.y, ink(style));
    }
}

pub fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
    let console = &state.apps.terminals[slot as usize].console;
    let [_, h] = state.metrics.cell(state.scale());
    if state.window(slot).scroll != console.lines_above() as i32 * h {
        return Err("the scroll bar of a terminal is not where its text is");
    }
    Ok(())
}
