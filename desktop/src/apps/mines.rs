//! Mine Finder: finds the mines from the numbers around them.
//!
//! The mines are laid when the first square is opened, so that it and the squares around it
//! are always safe. The same seed, size and first square always give the same field.

use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, Program};
use crate::chance::Chance;
use crate::control::{Label, MAIN, OWN, PASS, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max, min};
use crate::icon::{Icon, WEIGHT};
use crate::state::State as Desktop;
use crate::theme::{Role, fade};
use crate::words;
use crate::words::Words;

/// Columns, rows and mines of each size.
const SIZES: [[u32; 3]; 3] = [[9, 9, 10], [16, 16, 40], [30, 16, 99]];
/// The most squares.
const SQUARES: usize = 480;

// What is known about a square. The number of mines next to it is in the lowest four bits.
const NEAR: u8 = 15;
const MINE: u8 = 16;
const OPEN: u8 = 32;
const FLAG: u8 = 64;

/// No square is open yet, and no mine is laid.
const FRESH: u32 = 0;
const PLAYING: u32 = 1;
const WON: u32 = 2;
const LOST: u32 = 3;

/// There is only one window of it, so there is one of these. A game goes on when the window is
/// closed and opened again.
#[repr(C)]
pub struct State {
    seed: u64,
    squares: [u8; SQUARES],
    /// Squares to look at next, while laying mines or opening.
    list: [u16; SQUARES],
    /// A position in [`SIZES`].
    size: u32,
    phase: u32,
    opened: u32,
    flags: u32,
    /// The square that the keyboard is on.
    cursor: u32,
    /// Milliseconds played before `since`, which is when the clock last started to run.
    spent: u32,
    since: u32,
    running: u32,
    /// The best time for each size in milliseconds, or zero.
    best: [u32; SIZES.len()],
    /// 1 if the last game was the best so far.
    record: u32,
    /// 1 if both buttons were just used together, so the right one sets no flag as it comes up.
    both: u32,
}

pub type Memory = State;

const BOARD: u32 = 1;
const SIZE: u32 = 2;
const NEW: u32 = 3;
const LEFT: u32 = 4;
const TIME: u32 = 5;
const MESSAGE: u32 = 6;
/// The first square.
const FIRST: u32 = 0x100;

pub struct This;

impl Program for This {
    const APP: App = App::Mines;
    const NAME: Words = words!("Mine Finder");
    const WORDS: Words = words!("game minefield bombs flags play");
    const GROUP: Group = Group::Games;
    const ICON: Icon = Icon::Mines;
    const SIZE: [i32; 2] = [560, 560];
    const SMALLEST: [i32; 2] = [504, 372];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const FIRST: u32 = BOARD;

    fn start(state: &mut Desktop, slot: u32) {
        let ms = state.ms;
        let me = &mut state.apps.mines;
        if me.phase == PLAYING {
            me.since = ms;
            me.running = 1;
            state.wake_in(slot, 1000);
        } else {
            new_game(state);
        }
        let size = state.apps.mines.size;
        state.grow_to(slot, room_for(size));
    }

    fn closed(state: &mut Desktop, _slot: u32) {
        let ms = state.ms;
        state.apps.mines.stop_clock(ms);
    }

    fn parts(state: &Desktop, _slot: u32, body: Rect, ui: &mut Ui) {
        let plan = plan(state.scale(), body, state.apps.mines.size);
        controls(state, &plan, ui);
        squares(state, &plan, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        if id == NEW {
            new_game(state);
        } else if id >= FIRST {
            use_square(state, slot, id - FIRST);
        }
    }

    fn set(state: &mut Desktop, slot: u32, id: u32, value: i32) {
        if id == SIZE && (value as usize) < SIZES.len() {
            state.apps.mines.size = value as u32;
            new_game(state);
            state.grow_to(slot, room_for(value as u32));
        }
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        if id == SIZE { SIZES.len() as u32 } else { 0 }
    }

    fn option(_state: &Desktop, _slot: u32, _id: u32, number: u32, out: &mut Label) {
        say_size(number, out);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn wake(state: &mut Desktop, slot: u32) {
        if state.apps.mines.running != 0 {
            // The clock shows whole seconds.
            state.changed = 1;
            let past = state.apps.mines.time(state.ms) % 1000;
            state.wake_in(slot, 1000 - past);
        }
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        state.apps.mines.check()
    }
}

const fn size_name(size: u32) -> Words {
    match size {
        0 => words!("Small"),
        1 => words!("Medium"),
        _ => words!("Large"),
    }
}

/// Such as `Small, 10 mines`.
fn say_size(size: u32, out: &mut Label) {
    out.add(size_name(size).bytes());
    out.add(b", ");
    out.number(SIZES[size as usize % SIZES.len()][2] as u64);
    out.add(b" mines");
}

/// Milliseconds as minutes and whole seconds, such as `1:05`.
fn say_time<const N: usize>(ms: u32, out: &mut Text<N>) {
    out.number(ms as u64 / 60_000);
    out.push(b':');
    out.number_right(ms as u64 / 1000 % 60, 2, b'0');
}

// ---- The rules ----

impl State {
    fn columns(&self) -> u32 {
        SIZES[self.size as usize][0]
    }

    fn rows(&self) -> u32 {
        SIZES[self.size as usize][1]
    }

    fn mines(&self) -> u32 {
        SIZES[self.size as usize][2]
    }

    fn count(&self) -> u32 {
        self.columns() * self.rows()
    }

    fn is(&self, at: u32, bits: u8) -> bool {
        self.squares[at as usize] & bits != 0
    }

    /// One of the nine squares at and around `at`, if it is in the field.
    fn around(&self, at: u32, number: u32) -> Option<u32> {
        let (columns, rows) = (self.columns() as i32, self.rows() as i32);
        let x = (at as i32 % columns) + number as i32 % 3 - 1;
        let y = (at as i32 / columns) + number as i32 / 3 - 1;
        if x < 0 || y < 0 || x >= columns || y >= rows {
            return None;
        }
        Some((y * columns + x) as u32)
    }

    fn clear(&mut self, seed: u64) {
        self.seed = seed;
        self.squares = [0; SQUARES];
        self.phase = FRESH;
        self.opened = 0;
        self.flags = 0;
        self.cursor = self.count() / 2;
        self.spent = 0;
        self.running = 0;
        self.record = 0;
    }

    /// Milliseconds played.
    fn time(&self, ms: u32) -> u32 {
        self.spent + if self.running != 0 { ms.wrapping_sub(self.since) } else { 0 }
    }

    fn stop_clock(&mut self, ms: u32) {
        self.spent = self.time(ms);
        self.running = 0;
    }

    /// Lays the mines anywhere but around the first square.
    fn lay(&mut self, first: u32) {
        let (mut free, mut at) = (0, 0);
        while at < self.count() {
            let (x, y) = (at % self.columns(), at / self.columns());
            let near_x = x.abs_diff(first % self.columns()) < 2;
            let near_y = y.abs_diff(first / self.columns()) < 2;
            if !(near_x && near_y) {
                self.list[free as usize] = at as u16;
                free += 1;
            }
            at += 1;
        }
        let mut chance = Chance::new(self.seed);
        let mut laid = 0;
        while laid < self.mines() {
            let pick = laid + chance.below(free - laid);
            let mine = self.list[pick as usize] as u32;
            self.list[pick as usize] = self.list[laid as usize];
            self.squares[mine as usize] |= MINE;
            let mut i = 0;
            while i < 9 {
                if let Some(next) = self.around(mine, i)
                    && next != mine
                {
                    self.squares[next as usize] += 1;
                }
                i += 1;
            }
            laid += 1;
        }
    }

    /// Opens a square, and everything around it as far as no mine is near.
    fn open(&mut self, at: u32) {
        if self.phase > PLAYING || self.is(at, OPEN | FLAG) {
            return;
        }
        if self.phase == FRESH {
            self.lay(at);
            self.phase = PLAYING;
        }
        self.squares[at as usize] |= OPEN;
        if self.is(at, MINE) {
            self.phase = LOST;
            return;
        }
        // Each square gets on the list only once, when it is opened.
        self.list[0] = at as u16;
        let mut waiting = 1;
        while waiting > 0 {
            waiting -= 1;
            let now = self.list[waiting] as u32;
            self.opened += 1;
            if self.squares[now as usize] & NEAR != 0 {
                continue;
            }
            let mut i = 0;
            while i < 9 {
                if let Some(next) = self.around(now, i)
                    && !self.is(next, OPEN | FLAG)
                {
                    self.squares[next as usize] |= OPEN;
                    self.list[waiting] = next as u16;
                    waiting += 1;
                }
                i += 1;
            }
        }
        if self.opened == self.count() - self.mines() {
            self.phase = WON;
            let mut at = 0;
            while at < self.count() {
                if self.is(at, MINE) {
                    self.squares[at as usize] |= FLAG;
                }
                at += 1;
            }
            self.flags = self.mines();
        }
    }

    /// Opens what is left around a number that has all its flags.
    fn open_around(&mut self, at: u32) {
        let near = self.squares[at as usize] & NEAR;
        if self.phase != PLAYING || !self.is(at, OPEN) || near == 0 {
            return;
        }
        let (mut flags, mut i) = (0, 0);
        while i < 9 {
            if let Some(next) = self.around(at, i) {
                flags += self.is(next, FLAG) as u8;
            }
            i += 1;
        }
        if flags != near {
            return;
        }
        let mut i = 0;
        while i < 9 {
            if let Some(next) = self.around(at, i) {
                self.open(next);
            }
            i += 1;
        }
    }

    fn turn_flag(&mut self, at: u32) {
        if self.phase > PLAYING || self.is(at, OPEN) {
            return;
        }
        self.squares[at as usize] ^= FLAG;
        if self.is(at, FLAG) {
            self.flags += 1;
        } else {
            self.flags -= 1;
        }
    }

    fn check(&self) -> Result<(), &'static str> {
        if self.size as usize >= SIZES.len() || self.phase > LOST {
            return Err("the minefield has an impossible size");
        }
        let (mut opened, mut flags, mut mines, mut i) = (0, 0, 0, 0);
        while i < SQUARES as u32 {
            opened += (self.is(i, OPEN) && !self.is(i, MINE)) as u32;
            flags += self.is(i, FLAG) as u32;
            mines += self.is(i, MINE) as u32;
            i += 1;
        }
        let laid = if self.phase == FRESH { 0 } else { self.mines() };
        if opened != self.opened || flags != self.flags || mines != laid {
            return Err("the minefield is counted wrongly");
        }
        if self.cursor < self.count() { Ok(()) } else { Err("the minefield lost its cursor") }
    }
}

// ---- Playing ----

fn new_game(state: &mut Desktop) {
    // The time makes it different every time even if nobody sent a random number.
    let mixed = state.ms as u64 | state.apps.system.now << 32;
    state.chance.stir(mixed);
    let seed = state.chance.number();
    state.apps.mines.clear(seed);
}

/// Opens a square, or what is left around an open number. Keeps the time.
fn use_square(state: &mut Desktop, slot: u32, at: u32) {
    let (ms, both) = (state.ms, state.buttons & 2 != 0);
    let me = &mut state.apps.mines;
    if at >= me.count() {
        return;
    }
    let before = me.phase;
    me.cursor = at;
    if me.is(at, OPEN) {
        me.open_around(at);
    } else if !both {
        me.open(at);
    }
    me.both = both as u32;
    if before == FRESH && me.phase != FRESH {
        me.since = ms;
        me.running = 1;
        state.wake_in(slot, 1000);
    }
    let me = &mut state.apps.mines;
    if me.phase > PLAYING && me.running != 0 {
        me.stop_clock(ms);
        // Zero means that there is none.
        let took = max(me.spent as i32, 1) as u32;
        let best = &mut me.best[me.size as usize];
        if me.phase == WON && (*best == 0 || took < *best) {
            *best = took;
            me.record = 1;
        }
    }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    const SPACE: u32 = b' ' as u32;
    const F: u32 = b'f' as u32;
    const N: u32 = b'n' as u32;
    let at = input.part.wrapping_sub(FIRST);
    let there = at < state.apps.mines.count();
    let cursor = state.apps.mines.cursor;
    match input.act {
        Act::Press if there => {
            state.apps.mines.both = 0;
            state.apps.mines.cursor = at;
            if input.code == 1 && state.apps.mines.is(at, OPEN) {
                use_square(state, slot, at);
            }
        }
        // Squares that are still covered are buttons, and their release comes to `press`.
        Act::Release if there && state.buttons & 2 != 0 => use_square(state, slot, at),
        Act::Menu if there => {
            state.apps.mines.cursor = at;
            if state.buttons & 1 != 0 {
                // The left button is still down. It does nothing more when it comes up.
                use_square(state, slot, at);
            } else if state.apps.mines.both == 0 {
                state.apps.mines.turn_flag(at);
            }
            state.apps.mines.both = 0;
        }
        // Letters and the space come as what was typed, large or small.
        Act::Char => match input.code | 0x20 {
            SPACE => use_square(state, slot, cursor),
            F => state.apps.mines.turn_flag(cursor),
            N => new_game(state),
            _ => {}
        },
        Act::Key => key_down(state, slot, input.code),
        _ => {}
    }
}

fn key_down(state: &mut Desktop, slot: u32, code: u32) {
    let me = &mut state.apps.mines;
    let (columns, rows) = (me.columns() as i32, me.rows() as i32);
    let (mut x, mut y) = (me.cursor as i32 % columns, me.cursor as i32 / columns);
    match code {
        key::LEFT => x -= 1,
        key::RIGHT => x += 1,
        key::UP => y -= 1,
        key::DOWN => y += 1,
        key::HOME => x = 0,
        key::END => x = columns - 1,
        key::PAGE_UP => y = 0,
        key::PAGE_DOWN => y = rows - 1,
        key::ENTER => return use_square(state, slot, (y * columns + x) as u32),
        key::F2 => return new_game(state),
        _ => return,
    }
    me.cursor = (limit(y, 0, rows - 1) * columns + limit(x, 0, columns - 1)) as u32;
}

// ---- Where things are ----

const PAD: i32 = 12;
const HEAD: i32 = 56;
const FOOT: i32 = 36;

struct Plan {
    head: Rect,
    board: Rect,
    foot: Rect,
    /// The side of a square.
    side: i32,
    columns: i32,
}

fn plan(scale: Scale, body: Rect, size: u32) -> Plan {
    let [columns, rows, _] = SIZES[size as usize].map(|n| n as i32);
    let (head, foot, pad) = (scale.px(HEAD), scale.px(FOOT), scale.px(PAD));
    let room = Rect::new(body.x + pad, body.y + head, body.w - 2 * pad, body.h - head - foot);
    let side = limit(min(room.w / columns, room.h / rows), 8, scale.px(44));
    Plan {
        head: Rect { x: body.x + pad, w: body.w - 2 * pad, h: head, ..body },
        board: room.middle(columns * side, rows * side),
        foot: Rect { x: body.x + pad, y: body.bottom() - foot, w: body.w - 2 * pad, h: foot },
        side,
        columns,
    }
}

/// The size of a window in which the squares of this size are easy to hit, at 100%.
const fn room_for(size: u32) -> [i32; 2] {
    let [columns, rows, _] = SIZES[size as usize];
    [columns as i32 * 28 + 2 * PAD, rows as i32 * 28 + HEAD + FOOT + 32]
}

impl Plan {
    fn square(&self, at: u32) -> Rect {
        let (x, y) = (at as i32 % self.columns, at as i32 / self.columns);
        let side = self.side;
        Rect::new(self.board.x + x * side, self.board.y + y * side, side, side)
    }

    /// The four things at the top, from left to right.
    fn at_top(&self, scale: Scale, number: i32) -> Rect {
        let h = scale.px(32);
        let y = self.head.y + (self.head.h - h) / 2;
        let (end, gap) = (scale.px(84), scale.px(8));
        // The box and the button stay together in the middle.
        let (choice, button) = (scale.px(170), scale.px(104));
        let left = self.head.x + (self.head.w - choice - gap - button) / 2;
        match number {
            0 => Rect::new(self.head.x, y, end, h),
            1 => Rect::new(left, y, choice, h),
            2 => Rect::new(left + choice + gap, y, button, h),
            _ => Rect::new(self.head.right() - end, y, end, h),
        }
    }
}

// ---- What there is ----

/// Mines without a flag. Below zero if there are more flags than mines.
fn say_left(me: &State, out: &mut Text<16>) {
    if me.flags > me.mines() {
        out.push(b'-');
    }
    out.number(me.mines().abs_diff(me.flags) as u64);
}

/// What is under the field: how the game goes, and the best time.
fn say_message(me: &State, out: &mut Text<96>) {
    match me.phase {
        WON => {
            out.add(b"You found every mine in ");
            say_time(me.spent, out);
            out.add(if me.record != 0 { b". That is your best time." } else { b"." });
        }
        LOST => out.add(b"That was a mine."),
        _ => out.add(b"Right-click or F sets a flag."),
    }
    let best = me.best[me.size as usize];
    if best != 0 && me.record == 0 {
        out.add(b" Best time: ");
        say_time(best, out);
        out.push(b'.');
    }
}

fn controls(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let (me, scale) = (&state.apps.mines, state.scale());
    let mut size = Label::new();
    let (mut left, mut time, mut message) = (Text::<16>::new(), Text::<16>::new(), Text::new());
    if ui.reads() {
        say_size(me.size, &mut size);
        say_left(me, &mut left);
        say_time(me.time(state.ms), &mut time);
        say_message(me, &mut message);
    }
    let mines = Part::new(Widget::Note, LEFT, plan.at_top(scale, 0));
    ui.add_with(mines.with(OWN), b"Mines left", left.bytes());
    let choice = Part::new(Widget::Choice, SIZE, plan.at_top(scale, 1));
    ui.add_with(choice.value(me.size as i32, 0, 2, 1), b"Size", size.bytes());
    let again = Part::new(Widget::Button, NEW, plan.at_top(scale, 2));
    ui.add(again.when(me.phase > PLAYING, MAIN), words!("New game"));
    let clock = Part::new(Widget::Note, TIME, plan.at_top(scale, 3));
    ui.add_with(clock.with(OWN), b"Time", time.bytes());
    ui.add(Part::new(Widget::Note, MESSAGE, plan.foot).with(OWN), message.bytes());
}

fn squares(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let me = &state.apps.mines;
    let mut name = Label::new();
    if ui.reads() {
        name.add(b"Minefield, the keyboard is on ");
        say_place(me, me.cursor, &mut name);
    }
    let board = Part::new(Widget::Picture, BOARD, plan.board).with(OWN);
    if !ui.open(board, name.bytes()) {
        return;
    }
    if ui.finds() {
        // Only the square under the mouse matters.
        let [x, y] = ui.at();
        let (x, y) = ((x - plan.board.x) / plan.side, (y - plan.board.y) / plan.side);
        square(me, plan, (y * plan.columns + x) as u32, ui);
    } else {
        let mut at = 0;
        while at < me.count() && !ui.is_done() {
            square(me, plan, at, ui);
            at += 1;
        }
    }
    ui.close();
}

fn say_place(me: &State, at: u32, out: &mut Label) {
    out.add(b"row ");
    out.number((at / me.columns()) as u64 + 1);
    out.add(b", column ");
    out.number((at % me.columns()) as u64 + 1);
}

fn square(me: &State, plan: &Plan, at: u32, ui: &mut Ui) {
    let covered = me.phase <= PLAYING && !me.is(at, OPEN);
    let kind = if covered { Widget::Button } else { Widget::Note };
    let part = Part::new(kind, FIRST + at, plan.square(at)).with(PASS | OWN);
    let (mut name, mut about) = (Label::new(), Label::new());
    if ui.reads() {
        name.add(b"Square in ");
        say_place(me, at, &mut name);
        let near = me.squares[at as usize] & NEAR;
        // Nothing may give away a mine before its time.
        if me.phase == LOST && me.is(at, MINE) {
            about.add(if me.is(at, FLAG) { b"a mine, with a flag" } else { b"a mine" });
        } else if me.is(at, FLAG) {
            about.add(b"a flag");
        } else if !me.is(at, OPEN) {
            about.add(b"covered");
        } else if near == 0 {
            about.add(b"open, no mine near");
        } else {
            about.add(b"open, mines near: ");
            about.number(near as u64);
        }
    }
    ui.add_with(part, name.bytes(), about.bytes());
}

// ---- Drawing ----

/// The colour of each number: a position in [`crate::theme::ACCENTS`], which can all be read
/// on both themes.
const INKS: [u32; 8] = [0, 2, 4, 6, 3, 1, 5, 7];

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.mines;
    let plan = plan(p.scale, body, me.size);
    controls(state, &plan, &mut Ui::paint(p, state.pressed_in(slot)));

    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let (mut left, mut time) = (Text::<16>::new(), Text::<16>::new());
    say_left(me, &mut left);
    say_time(me.time(state.ms), &mut time);
    beside(p, plan.at_top(p.scale, 0), Icon::Flag, left.bytes());
    beside(p, plan.at_top(p.scale, 3), Icon::ClockFace, time.bytes());
    let mut message = Text::new();
    say_message(me, &mut message);
    let colour = if me.phase > PLAYING { ink } else { quiet };
    p.text(Face::Body, plan.foot, Align::Middle, message.bytes(), colour);

    let held = state.pressed_in(slot);
    let mut at = 0;
    while at < me.count() {
        let pressed = held == FIRST + at || me.phase == PLAYING && is_tried(state, &plan, at);
        draw_square(me, plan.square(at), at, pressed, p);
        at += 1;
    }
    let mine = state.active == slot && state.window(slot).focus == 0;
    if mine && state.by_keyboard != 0 {
        let around = plan.square(me.cursor);
        p.outline(around, p.px(5), p.px(2) as f32, ink);
    }
}

/// A picture and a number next to it.
fn beside(p: &mut Painter, area: Rect, icon: Icon, text: &[u8]) {
    let size = p.px(22);
    let ink = p.colour(Role::Text);
    let picture = Rect::new(area.x, area.y + (area.h - size) / 2, size, size);
    p.icon(icon, picture, WEIGHT, ink);
    let x = picture.right() + p.px(6);
    p.text(Face::Subtitle, Rect { x, w: area.right() - x, ..area }, Align::Left, text, ink);
}

/// True while both buttons are down next to this square, to show what would open.
fn is_tried(state: &Desktop, plan: &Plan, at: u32) -> bool {
    let place = plan.square(at);
    let near = place.inset(-plan.side);
    state.buttons == 3
        && plan.board.contains(state.pointer_x, state.pointer_y)
        && near.contains(state.pointer_x, state.pointer_y)
}

fn draw_square(me: &State, area: Rect, at: u32, pressed: bool, p: &mut Painter) {
    let (inner, round) = (area.inset(max(p.px(1), 1)), p.px(3));
    let show_mine = me.phase == LOST && me.is(at, MINE);
    let mark = inner.middle(inner.w * 4 / 5, inner.w * 4 / 5);
    if me.is(at, OPEN) {
        let hit = me.is(at, MINE);
        p.fill(inner, round, if hit { 0xffd8404f } else { p.colour(Role::Chosen) });
        let near = me.squares[at as usize] & NEAR;
        if hit {
            p.icon(Icon::Mine, mark, WEIGHT, 0xff1a1c20);
        } else if near > 0 {
            let colour = p.look.accent_number(INKS[near as usize - 1]);
            let face = if inner.h >= p.px(22) { Face::Subtitle } else { Face::Strong };
            p.text(face, area, Align::Middle, [b'0' + near], colour);
        }
        return;
    }
    let accent = p.look.accent();
    let strength = if pressed { 20 } else { 48 };
    p.gradient(inner, round, fade(accent, strength), fade(accent, strength + 16));
    if me.phase <= PLAYING && !pressed && p.over(&area) {
        p.fill(inner, round, fade(p.colour(Role::Control), 45));
    }
    let ink = p.colour(Role::Text);
    if me.is(at, FLAG) {
        p.icon(Icon::Flag, mark, WEIGHT, ink);
        if me.phase == LOST && !me.is(at, MINE) {
            p.icon(Icon::Cross, inner, 2.6, ink);
        }
    } else if show_mine {
        p.icon(Icon::Mine, mark, WEIGHT, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(size: u32, seed: u64) -> State {
        // SAFETY: zero bytes are a valid start.
        let mut me: State = unsafe { core::mem::zeroed() };
        me.size = size;
        me.clear(seed);
        me
    }

    #[test]
    fn the_first_square_is_safe_and_every_number_is_right() {
        for size in 0..3 {
            for seed in 0..300 {
                let mut me = field(size, seed);
                let first = Chance::new(seed).below(me.count());
                me.open(first);
                me.check().unwrap();
                assert_eq!(me.squares[first as usize] & (MINE | NEAR), 0);
                assert!(me.phase == PLAYING || me.phase == WON);
                for at in 0..me.count() {
                    let near = (0..9).filter_map(|i| me.around(at, i));
                    let near = near.filter(|&n| n != at && me.is(n, MINE)).count();
                    assert_eq!((me.squares[at as usize] & NEAR) as usize, near);
                    // Where nothing is near, everything around is open too.
                    if me.is(at, OPEN) && near == 0 {
                        assert!((0..9).filter_map(|i| me.around(at, i)).all(|n| me.is(n, OPEN)));
                    }
                }
            }
        }
    }

    #[test]
    fn the_same_seed_gives_the_same_field() {
        let mines = |seed| {
            let mut me = field(1, seed);
            me.open(20);
            me.squares
        };
        assert_eq!(mines(4), mines(4));
        assert_ne!(mines(4), mines(5));
    }

    #[test]
    fn opening_all_safe_squares_wins_and_opening_a_mine_loses() {
        for size in 0..3 {
            let mut me = field(size, 11);
            me.open(0);
            for at in 0..me.count() {
                if !me.is(at, MINE) {
                    me.open(at);
                }
            }
            assert_eq!((me.phase, me.flags), (WON, me.mines()));
            me.check().unwrap();

            let mut me = field(size, 11);
            me.open(0);
            let mine = (0..me.count()).find(|&at| me.is(at, MINE)).unwrap();
            me.turn_flag(mine);
            me.open(mine);
            assert_eq!(me.phase, PLAYING, "a flag protects");
            me.turn_flag(mine);
            me.open(mine);
            assert_eq!(me.phase, LOST);
            me.check().unwrap();
        }
    }

    #[test]
    fn a_number_opens_its_surroundings_once_it_has_its_flags() {
        let mut me = field(0, 3);
        me.open(40);
        let wanted = |me: &State, at| {
            let near = || (0..9).filter_map(|i| me.around(at, i)).filter(|&n| !me.is(n, OPEN));
            near().any(|n| me.is(n, MINE)) && near().any(|n| !me.is(n, MINE))
        };
        let at = (0..81).find(|&at| me.is(at, OPEN) && wanted(&me, at)).unwrap();
        let before = me.opened;
        me.open_around(at);
        assert_eq!(me.opened, before, "without flags nothing happens");
        for i in 0..9 {
            if let Some(next) = me.around(at, i).filter(|&n| me.is(n, MINE)) {
                me.turn_flag(next);
            }
        }
        me.open_around(at);
        assert!(me.opened > before && me.phase != LOST);
        me.check().unwrap();
    }
}
