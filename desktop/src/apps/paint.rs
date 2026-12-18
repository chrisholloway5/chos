//! Paint: a canvas to draw on.
//!
//! This file says what happens, `paint/look.rs` where everything is and what it looks like,
//! and `canvas.rs` what the GPU does to the pixels.
//!
//! A stroke changes only the picture that can be seen. When it ends, [`commit`] keeps how the
//! place was, so that it can be undone. A selection that moves is a picture of its own until it
//! is put down.

mod look;

use chos_shell::files::{self, Error, FILE, Id, NAME_MAX, PATH_TEXT};
use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, ME, Program, Title};
use crate::ask::Ask;
use crate::canvas::{self, Canvas, Shape, Undo, join, reach};
use crate::control::{Label, Ui};
use crate::draw::Painter;
use crate::event::key;
use crate::field::Field;
use crate::geom::{Rect, limit, max, min};
use crate::icon::Icon;
use crate::picker::{Outcome, Picker, add_ending};
use crate::pictures::is_size;
use crate::place::Action;
use crate::png;
use crate::state::{CTRL, NONE, SHIFT, State as Desktop, WINDOWS};
use crate::words;
use crate::words::Words;

// ---- The numbers of its parts ----

const NEW: u32 = 1;
const OPEN: u32 = 2;
const SAVE: u32 = 3;
const SAVE_AS: u32 = 4;
const UNDO: u32 = 5;
const REDO: u32 = 6;
const OUT: u32 = 7;
const IN: u32 = 8;
const REAL: u32 = 9;
const RESIZE: u32 = 10;
const TURN: u32 = 11;
const ACROSS: u32 = 12;
const OVER: u32 = 13;

const VIEW: u32 = 20;
const FOOT: u32 = 21;
const ASIDE: u32 = 22;
const MIXER: u32 = 23;

/// The first tool. The others follow.
const TOOLS: u32 = 30;

const INK: u32 = 50;
const PAPER: u32 = 51;
const CHANGE: u32 = 52;
const MIX: u32 = 53;
/// Red, green and blue.
const RED: u32 = 55;

const WIDTH: u32 = 60;
const INSIDE: u32 = 61;
const ALIKE: u32 = 62;
const LETTER_SIZE: u32 = 63;
const ALL: u32 = 64;
const CUT: u32 = 65;
const COPY: u32 = 66;
const PASTE: u32 = 67;
const CROP: u32 = 68;
const REMOVE: u32 = 69;

// The question about a new size.
const WIDE_FIELD: u32 = 80;
const HIGH_FIELD: u32 = 81;
const STRETCH: u32 = 82;
const SIZE_OK: u32 = 83;
const SIZE_NO: u32 = 84;
const SIZE_PANEL: u32 = 85;

/// The first colour of the row at the bottom.
const COLOURS: u32 = 100;

// ---- The tools ----

const SELECT: u32 = 0;
const PENCIL: u32 = 1;
const BRUSH: u32 = 2;
const ERASER: u32 = 3;
const BUCKET: u32 = 4;
const DROPPER: u32 = 5;
const LETTERS: u32 = 6;
const LINE: u32 = 7;
const BOX: u32 = 8;
const ELLIPSE: u32 = 9;
const TOOL_COUNT: u32 = 10;

/// The steps of the zoom, in percent.
const ZOOMS: [i32; 14] = [5, 10, 25, 50, 75, 100, 150, 200, 300, 400, 600, 800, 1200, 1600];
/// The widest stroke.
const WIDEST: i32 = 100;
/// The size of a new picture.
const START: [i32; 2] = [800, 450];
const WHITE: u32 = 0xff_ffff;

// What the questions are about.
const UNSAVED: u32 = 1;
const EXISTS: u32 = 2;
const CHANGED: u32 = 3;

// What goes on after the answer to the first one.
const THEN_NOTHING: u32 = 0;
const THEN_CLOSE: u32 = 1;
const THEN_OPEN: u32 = 2;
const THEN_NEW: u32 = 3;

/// Who holds the pen down.
const UP: u32 = 0;
const BY_MOUSE: u32 = 1;
const BY_KEY: u32 = 2;

#[repr(C)]
pub struct State {
    /// [`files::Info::version`] of the file when it was last read or written.
    version: u64,
    /// Where it was opened from or saved. [`Id::NONE`] if nowhere yet.
    file: Id,
    name: Text<NAME_MAX>,
    canvas: Canvas,
    undo: Undo,
    /// [`Undo::place`] when it was saved last.
    saved: u32,
    /// The part of the canvas that the stroke or shape has changed so far.
    dirty: Rect,

    tool: u32,
    /// How wide each tool draws.
    widths: [i32; TOOL_COUNT as usize],
    /// How boxes and ellipses are filled.
    fill: u32,
    /// How different a colour may be to be filled too, in percent.
    alike: i32,
    letters: u32,
    /// What draws, and what is behind it.
    colours: [u32; 2],
    /// Which of the two changes when a colour is chosen, and whether the sliders are there.
    which: u32,
    mixing: u32,

    pen: u32,
    from: [i32; 2],
    last: [i32; 2],
    /// The pixel that the keyboard is on, and 1 while it shows.
    at: [i32; 2],
    by_keys: u32,
    /// What is selected. Empty if nothing is. It can lie partly outside if it floats.
    chosen: Rect,
    /// The selected part while it is lifted off the canvas, or [`NONE`].
    float: u32,
    /// Where it was taken hold of, or `x` is -1 while a selection is drawn.
    hold: [i32; 2],
    /// 1 while text is being typed on the canvas, at `from`.
    writing: u32,
    text: Field,
    /// 1 while a colour spreads, and the one that it started on.
    filling: u32,
    seed: u32,

    /// In percent, and how far the picture is scrolled to the left.
    zoom: i32,
    aside: i32,
    /// 1 while the question about the size is open.
    sizing: u32,
    sizes: [Field; 2],
    stretch: u32,
    complaint: Text<120>,

    ask: Ask,
    then: u32,
    /// 1 while choosing a file to open, 2 while choosing where to save.
    picking: u32,
    picker: Picker,
    /// 1 if the next change of the file is our own.
    wrote: u32,
    /// 1 if the last click with the right button was not on the canvas.
    no_menu: u32,
    message: Text<120>,
}

pub type Memory = [State; WINDOWS];

pub struct This;

impl Program for This {
    const APP: App = App::Paint;
    const NAME: Words = words!("Paint");
    const WORDS: Words = words!("draw drawing picture brush colour bitmap");
    const GROUP: Group = Group::Pictures;
    const ICON: Icon = Icon::Paint;
    const SIZE: [i32; 2] = [980, 680];
    const SMALLEST: [i32; 2] = [560, 430];
    const MEMORY: usize = size_of::<State>();
    const ON_START: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = VIEW;

    fn start(state: &mut Desktop, slot: u32) {
        let me = &mut state.apps.paint[slot as usize];
        me.canvas = Canvas::NOTHING;
        me.float = NONE;
        me.tool = BRUSH;
        me.widths = [1, 1, 6, 16, 1, 1, 1, 3, 3, 3];
        me.fill = canvas::OUTLINE;
        me.alike = 10;
        me.letters = 2;
        me.colours = [0, WHITE];
        me.which = 0;
        me.mixing = 0;
        me.sizing = 0;
        me.picking = 0;
        me.ask.close();
        new_canvas(state, slot, START);
    }

    fn title(state: &Desktop, slot: u32, out: &mut Title) {
        let me = &state.apps.paint[slot as usize];
        if is_changed(me) {
            out.add(b"*");
        }
        out.add(if me.name.is_empty() { b"Untitled" } else { me.name.bytes() });
        out.add(b" - ");
        out.add(App::Paint.name().bytes());
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        look::parts(state, slot, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        look::draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        press(state, slot, id);
    }

    fn set(state: &mut Desktop, slot: u32, id: u32, value: i32) {
        set(state, slot, id, value);
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        if id == LETTER_SIZE { look::LETTER_SETS.len() as u32 } else { 3 }
    }

    fn option(_state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        look::option(id, number, out);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn wheel(state: &mut Desktop, slot: u32, input: &Input, turn: i32) -> bool {
        if This::is_asking(state, slot) {
            return false;
        }
        if state.held & CTRL != 0 {
            let view = look::plan(state, slot, Rect { x: 0, y: 0, ..state.body(slot) }).view;
            zoom_by(state, slot, turn < 0, [input.x - view.x, input.top - view.y]);
            return true;
        }
        if state.held & SHIFT != 0 {
            state.apps.paint[slot as usize].aside += turn * state.px(96) / 120;
            return true;
        }
        input.part != VIEW && input.part != 0
    }

    fn view(state: &Desktop, slot: u32, body: Rect) -> Rect {
        let me = &state.apps.paint[slot as usize];
        if me.picking != 0 {
            me.picker.view(state.scale(), body)
        } else {
            look::plan(state, slot, body).view
        }
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        let me = &state.apps.paint[slot as usize];
        if me.picking != 0 {
            return me.picker.height(state.scale());
        }
        let whole = state.picture(me.canvas.now);
        look::shown(me, &whole)[1] + 2 * state.px(look::MARGIN)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let me = &state.apps.paint[slot as usize];
        let body = state.body(slot);
        if me.ask.is_open() {
            false
        } else if me.picking != 0 {
            me.picker.field(state.scale(), body).contains(x, y)
        } else if me.sizing != 0 {
            let size = look::size_plan(state.scale(), body);
            size.fields[0].contains(x, y) || size.fields[1].contains(x, y)
        } else {
            me.tool == LETTERS && look::plan(state, slot, body).canvas_at(x, y)
        }
    }

    fn sized(state: &mut Desktop, slot: u32) {
        settle_aside(state, slot);
    }

    fn is_busy(state: &Desktop, slot: u32) -> bool {
        let me = &state.apps.paint[slot as usize];
        me.filling != 0 || is_fresh(me)
    }

    fn work(state: &mut Desktop, slot: u32) {
        let me = &state.apps.paint[slot as usize];
        if me.filling != 0 {
            spread_on(state, slot);
        } else if !state.is_reading() && !state.is_saving() {
            prepare(state, slot);
            state.settle_scroll(slot);
            state.changed = 1;
        }
    }

    fn menu(state: &Desktop, slot: u32) -> &'static [Action] {
        let none = This::is_asking(state, slot) || state.apps.paint[slot as usize].no_menu != 0;
        if none { &[] } else { &MENU }
    }

    fn can(state: &Desktop, slot: u32, action: Action) -> bool {
        let me = &state.apps.paint[slot as usize];
        let ready = is_ready(me);
        match action {
            Action::Open => me.filling == 0,
            Action::Undo => ready && (me.undo.can_go(true) || is_midway(me)),
            Action::Redo => ready && me.undo.can_go(false) && !is_midway(me),
            Action::Cut | Action::Copy | Action::Delete => ready && me.chosen.w > 0,
            Action::Paste => ready && state.copied_picture() != NONE,
            Action::SelectAll | Action::Save | Action::SaveAs => ready,
            _ => false,
        }
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        perform(state, slot, action);
    }

    fn may_close(state: &mut Desktop, slot: u32) -> bool {
        if !is_changed(&state.apps.paint[slot as usize]) {
            return true;
        }
        stop_picking(state, slot);
        state.focus(slot);
        let me = &mut state.apps.paint[slot as usize];
        me.sizing = 0;
        me.then = THEN_CLOSE;
        me.ask.open(UNSAVED);
        false
    }

    fn is_unsaved(state: &Desktop, slot: u32) -> bool {
        is_changed(&state.apps.paint[slot as usize])
    }

    fn is_asking(state: &Desktop, slot: u32) -> bool {
        let me = &state.apps.paint[slot as usize];
        me.ask.is_open() || me.picking != 0 || me.sizing != 0
    }

    fn dims(state: &Desktop, slot: u32) -> bool {
        let me = &state.apps.paint[slot as usize];
        me.ask.is_open() || me.sizing != 0
    }

    fn refresh(state: &mut Desktop, slot: u32) {
        refresh(state, slot);
    }

    fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.paint[slot as usize];
        let is_there = |number: u32| number == NONE || state.picture(number).w > 0;
        let Canvas { now, before, old } = me.canvas;
        if !is_there(now) || !is_there(before) || !is_there(old) || !is_there(me.float) {
            return Err("Paint has lost a picture");
        }
        if before != NONE && state.picture(now) != state.picture(before) {
            return Err("the pictures of Paint have different sizes");
        }
        let whole = state.picture(now);
        if me.dirty.w > 0 && me.dirty.meet(&whole) != me.dirty {
            return Err("Paint drew outside its canvas");
        }
        if me.tool >= TOOL_COUNT || me.letters as usize >= look::LETTER_SETS.len() {
            return Err("Paint has a tool that there is not");
        }
        me.undo.check()?;
        me.text.check()?;
        if me.picking != 0 { me.picker.check() } else { Ok(()) }
    }
}

static MENU: [Action; 9] = [
    Action::Undo,
    Action::Redo,
    Action::Cut,
    Action::Copy,
    Action::Paste,
    Action::SelectAll,
    Action::Delete,
    Action::Save,
    Action::SaveAs,
];

const NO_ROOM: Words = words!("There is no room for another picture. Close one first.");

/// Opens a file in a window of its own, or goes to the window that has it.
pub fn open_picture(state: &mut Desktop, file: Id) {
    let slot = is_open(state, file);
    if slot != NONE {
        return state.focus(slot);
    }
    let slot = state.open_window(App::Paint);
    if slot != NONE {
        load(state, slot, file);
    }
}

/// Opens a window with a copy of a picture that is not in any file yet.
pub fn open_copy(state: &mut Desktop, number: u32) {
    let slot = state.open_window(App::Paint);
    if slot == NONE {
        return;
    }
    let whole = state.picture(number);
    clear(state, slot);
    let now = state.take_picture(slot + 2, whole.w, whole.h);
    if now == NONE {
        return state.apps.paint[slot as usize].message.set(NO_ROOM.bytes());
    }
    state.copy_picture(number, whole, now, whole);
    state.apps.paint[slot as usize].canvas.now = now;
    prepare(state, slot);
    // It would be lost if the window closed now.
    state.apps.paint[slot as usize].saved = NONE;
}

/// The window that has a file open, or [`NONE`].
fn is_open(state: &Desktop, file: Id) -> u32 {
    let mut slot = 0;
    while slot < WINDOWS {
        let window = &state.windows[slot];
        let here = window.open != 0 && matches!(window.app, App::Paint) && file.exists();
        if here && state.apps.paint[slot].file == file {
            return slot as u32;
        }
        slot += 1;
    }
    NONE
}

// ---- Which state it is in ----

/// True if it can be drawn on.
fn is_ready(me: &State) -> bool {
    me.canvas.before != NONE && me.filling == 0
}

/// True if there is a picture, but not yet what is needed to draw on it.
fn is_fresh(me: &State) -> bool {
    me.canvas.now != NONE && me.canvas.before == NONE
}

/// True if something has begun that is not a step yet.
fn is_midway(me: &State) -> bool {
    me.dirty.w > 0 || me.float != NONE || me.writing != 0
}

fn is_changed(me: &State) -> bool {
    me.canvas.now != NONE && (me.undo.place() != me.saved || is_midway(me) || me.filling != 0)
}

// ---- A new canvas ----

/// Lets go of everything that was there.
fn clear(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    let (Canvas { now, before, old }, float) = (me.canvas, me.float);
    me.canvas = Canvas::NOTHING;
    me.float = NONE;
    me.undo.clear();
    me.saved = 0;
    me.dirty = Rect::default();
    me.chosen = Rect::default();
    me.pen = UP;
    me.writing = 0;
    me.text.set(b"");
    me.filling = 0;
    me.at = [0; 2];
    me.by_keys = 0;
    me.aside = 0;
    me.zoom = 100;
    me.file = Id::NONE;
    me.name.clear();
    me.wrote = 0;
    me.message.clear();
    let mut i = 0;
    while i < 4 {
        state.close_picture([now, before, old, float][i]);
        i += 1;
    }
    state.window_mut(slot).scroll = 0;
}

fn new_canvas(state: &mut Desktop, slot: u32, [w, h]: [i32; 2]) {
    clear(state, slot);
    let now = state.new_picture(slot, w, h, WHITE);
    if now == NONE {
        return state.apps.paint[slot as usize].message.set(NO_ROOM.bytes());
    }
    state.apps.paint[slot as usize].canvas.now = now;
    prepare(state, slot);
}

/// Makes what else is needed to draw on a picture that has just arrived.
fn prepare(state: &mut Desktop, slot: u32) {
    let now = state.apps.paint[slot as usize].canvas.now;
    let whole = state.picture(now);
    let before = state.take_picture(slot + 2, whole.w, whole.h);
    let old = if before == NONE { NONE } else { state.new_steps(slot) };
    if old == NONE {
        state.close_picture(before);
        clear(state, slot);
        return state.apps.paint[slot as usize].message.set(NO_ROOM.bytes());
    }
    state.copy_picture(now, whole, before, whole);
    let damaged = state.is_damaged(now);
    let me = &mut state.apps.paint[slot as usize];
    me.canvas = Canvas { now, before, old };
    if damaged {
        me.message.set(b"Some of this picture is damaged.");
    }
    show_all(state, slot);
}

/// Goes far enough out to see the whole picture.
fn show_all(state: &mut Desktop, slot: u32) {
    let view = look::plan(state, slot, state.body(slot)).view;
    let room = view.inset(state.px(look::MARGIN));
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let (mut zoom, mut i) = (ZOOMS[0], 0);
    while i < ZOOMS.len() && ZOOMS[i] <= 100 {
        if whole.w * ZOOMS[i] / 100 <= room.w && whole.h * ZOOMS[i] / 100 <= room.h {
            zoom = ZOOMS[i];
        }
        i += 1;
    }
    state.apps.paint[slot as usize].zoom = zoom;
}

fn load(state: &mut Desktop, slot: u32, file: Id) {
    clear(state, slot);
    match state.load_picture(slot, file) {
        Ok(number) => {
            state.apps.paint[slot as usize].canvas.now = number;
            take_file(state, slot, file);
        }
        Err(error) => {
            new_canvas(state, slot, START);
            state.apps.paint[slot as usize].message.set(error);
        }
    }
}

/// Remembers which file the picture is in, and that this is what it holds now.
fn take_file(state: &mut Desktop, slot: u32, file: Id) {
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    me.file = file;
    me.name.set(apps.files.name(file));
    me.version = match apps.files.info(file) {
        Ok(info) => info.version,
        Err(_) => 0,
    };
    me.saved = me.undo.place();
}

// ---- Steps ----

/// What was drawn becomes a step that can be undone.
fn commit(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    let (canvas, area) = (me.canvas, me.dirty);
    me.dirty = Rect::default();
    if area.w > 0 && area.h > 0 {
        let at = me.undo.add(area, [0; 2]);
        state.keep_step(&canvas, area, at);
    }
}

/// Puts back how it was before what has only just begun.
fn cancel(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    let (canvas, area, float) = (me.canvas, me.dirty, me.float);
    me.dirty = Rect::default();
    me.pen = UP;
    me.writing = 0;
    if me.float != NONE {
        me.float = NONE;
        me.chosen = Rect::default();
    }
    state.close_picture(float);
    if area.w > 0 {
        state.copy_picture(canvas.before, area, canvas.now, area);
    }
}

/// Ends whatever has begun, so that the canvas is as it looks.
fn finish(state: &mut Desktop, slot: u32) {
    state.apps.paint[slot as usize].pen = UP;
    state.apps.paint[slot as usize].writing = 0;
    put_down(state, slot);
    commit(state, slot);
}

/// One step back, or forward again.
fn go(state: &mut Desktop, slot: u32, back: bool) {
    let me = &mut state.apps.paint[slot as usize];
    if is_midway(me) || me.pen != UP {
        // That was not a step yet.
        return if back { cancel(state, slot) } else { finish(state, slot) };
    }
    if !is_ready(me) || !me.undo.can_go(back) {
        return;
    }
    let canvas = me.canvas;
    let step = me.undo.go(back);
    me.chosen = Rect::default();
    me.message.clear();
    let [w, h] = step.size;
    if w > 0 {
        let now = state.picture(canvas.now);
        state.apps.paint[slot as usize].undo.set_size(back, [now.w, now.h]);
        state.reshape_picture(canvas.now, w, h);
        state.reshape_picture(canvas.before, w, h);
        stay_inside(state, slot);
    }
    state.swap_step(&canvas, &step);
}

/// The canvas may be smaller now.
fn stay_inside(state: &mut Desktop, slot: u32) {
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let me = &mut state.apps.paint[slot as usize];
    me.at = [limit(me.at[0], 0, whole.w - 1), limit(me.at[1], 0, whole.h - 1)];
}

/// What can happen to the whole picture at once.
#[derive(Clone, Copy)]
enum Remake {
    /// Cut off or made larger, starting from this corner.
    Frame([i32; 2]),
    Stretch,
    /// As in [`crate::pictures::Kind::Turn`].
    Turn(u32),
}

/// Gives the canvas another size, as one step. Returns false if it cannot have that.
fn remake(state: &mut Desktop, slot: u32, how: Remake, [w, h]: [i32; 2]) -> bool {
    if !is_size(w, h) || !is_ready(&state.apps.paint[slot as usize]) {
        return false;
    }
    finish(state, slot);
    let me = &mut state.apps.paint[slot as usize];
    let (canvas, paper) = (me.canvas, me.colours[1]);
    me.chosen = Rect::default();
    let old = state.picture(canvas.now);
    // The pixels are kept as one long row, because the rows change.
    let all = Rect::new(0, 0, max(old.w * old.h, w * h), 1);
    let at = state.apps.paint[slot as usize].undo.add(all, [old.w, old.h]);
    state.keep_step(&canvas, all, at);
    state.reshape_picture(canvas.now, w, h);
    let new = state.picture(canvas.now);
    match how {
        Remake::Frame([x, y]) => {
            state.fill_picture(canvas.now, new, paper);
            state.copy_picture(canvas.before, old, canvas.now, old.moved(-x, -y));
        }
        Remake::Stretch => {
            state.copy_picture(canvas.before, old, canvas.now, new);
        }
        Remake::Turn(how) => {
            state.copy_turned(canvas.before, canvas.now, how);
        }
    }
    state.reshape_picture(canvas.before, w, h);
    state.copy_picture(canvas.now, new, canvas.before, new);
    stay_inside(state, slot);
    true
}

// ---- Drawing ----

/// Where a place in the window is on the canvas. It can be outside.
fn on_canvas(state: &Desktop, slot: u32, input: &Input) -> [i32; 2] {
    let plan = look::plan(state, slot, Rect { x: 0, y: 0, ..state.body(slot) });
    let zoom = max(state.apps.paint[slot as usize].zoom, 1);
    let find = |v: i32, from: i32| ((v - from) * 100).div_euclid(zoom);
    [find(input.x, plan.canvas.x), find(input.top, plan.canvas.y)]
}

/// The pen goes down on a pixel.
fn pen_down(state: &mut Desktop, slot: u32, at: [i32; 2], pen: u32) {
    let me = &mut state.apps.paint[slot as usize];
    if !is_ready(me) || me.pen != UP {
        return;
    }
    me.message.clear();
    if me.writing != 0 {
        finish(state, slot);
    }
    let me = &mut state.apps.paint[slot as usize];
    me.pen = pen;
    match me.tool {
        SELECT => {
            if me.chosen.contains(at[0], at[1]) {
                me.hold = [at[0] - me.chosen.x, at[1] - me.chosen.y];
                return;
            }
            put_down(state, slot);
            commit(state, slot);
            let me = &mut state.apps.paint[slot as usize];
            me.chosen = Rect::default();
            me.hold = [-1, 0];
            me.from = at;
        }
        BUCKET => {
            me.pen = UP;
            start_filling(state, slot, at);
        }
        DROPPER => pick_colour(state, slot, at),
        LETTERS => {
            me.pen = UP;
            me.writing = 1;
            me.text.set(b"");
            me.from = at;
        }
        _ => {
            me.from = at;
            me.last = at;
            pen_to(state, slot, at);
        }
    }
}

/// The pen moves while it is down.
fn pen_to(state: &mut Desktop, slot: u32, at: [i32; 2]) {
    let shift = state.held & SHIFT != 0;
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let me = &mut state.apps.paint[slot as usize];
    if me.pen == UP {
        return;
    }
    let (canvas, last, width) = (me.canvas, me.last, me.widths[me.tool as usize]);
    match me.tool {
        SELECT if me.hold[0] >= 0 => {
            let to = [at[0] - me.hold[0], at[1] - me.hold[1]];
            move_chosen(state, slot, to);
        }
        SELECT => {
            let area = reach(me.from, at, 0).inset(1);
            me.chosen = area.meet(&whole);
            // A click without a drag selects nothing.
            if at == me.from || me.chosen.w == 0 || me.chosen.h == 0 {
                me.chosen = Rect::default();
            }
        }
        DROPPER => pick_colour(state, slot, at),
        PENCIL => {
            me.last = at;
            let colour = me.colours[0];
            me.dirty = join(&me.dirty, &reach(last, at, width).meet(&whole));
            state.draw_line(canvas.now, last, at, width, colour);
        }
        BRUSH | ERASER => {
            me.last = at;
            let colour = me.colours[(me.tool == ERASER) as usize];
            let area = state.brush(&canvas, last, at, width, colour);
            let me = &mut state.apps.paint[slot as usize];
            me.dirty = join(&me.dirty, &area);
        }
        LINE | BOX | ELLIPSE => {
            me.last = if shift { straighten(me.tool, me.from, at) } else { at };
            let form = me.tool - LINE + canvas::LINE;
            let (from, to, fill) = (me.from, me.last, me.fill);
            let shape = Shape { form, fill, from, to, width, colours: me.colours };
            let old = me.dirty;
            state.apps.paint[slot as usize].dirty = state.draw_shape(&canvas, &shape, old);
        }
        _ => {}
    }
}

/// With Shift, a line goes straight or at 45 degrees, and a box or ellipse is as high as it is
/// wide.
fn straighten(tool: u32, from: [i32; 2], to: [i32; 2]) -> [i32; 2] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let far = max(dx.abs(), dy.abs());
    if tool == LINE {
        if dx.abs() > 2 * dy.abs() {
            return [to[0], from[1]];
        }
        if dy.abs() > 2 * dx.abs() {
            return [from[0], to[1]];
        }
    }
    let side = |d: i32| if d < 0 { -far } else { far };
    [from[0] + side(dx), from[1] + side(dy)]
}

fn pen_up(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    if me.pen == UP {
        return;
    }
    me.pen = UP;
    if me.tool != SELECT {
        commit(state, slot);
    }
}

fn pick_colour(state: &mut Desktop, slot: u32, at: [i32; 2]) {
    let now = state.apps.paint[slot as usize].canvas.now;
    if state.picture(now).contains(at[0], at[1]) {
        let colour = state.pixel(now, at[0], at[1]);
        use_colour(state, slot, colour);
    }
}

fn use_colour(state: &mut Desktop, slot: u32, colour: u32) {
    let me = &mut state.apps.paint[slot as usize];
    me.colours[me.which as usize] = colour;
    draw_text(state, slot);
}

// ---- Filling ----

fn start_filling(state: &mut Desktop, slot: u32, at: [i32; 2]) {
    let me = &state.apps.paint[slot as usize];
    let (canvas, alike) = (me.canvas, me.alike);
    if !state.picture(canvas.now).contains(at[0], at[1]) {
        return;
    }
    let seed = state.pixel(canvas.now, at[0], at[1]);
    let me = &mut state.apps.paint[slot as usize];
    me.filling = 1;
    me.seed = seed;
    state.start_spread(&canvas, at);
    state.spread(&canvas, seed, alike * 255 / 100);
}

/// The colour spreads a little further at each tick, until there is nowhere left to go.
fn spread_on(state: &mut Desktop, slot: u32) {
    let me = &state.apps.paint[slot as usize];
    let (canvas, seed, alike, ink) = (me.canvas, me.seed, me.alike, me.colours[0]);
    if state.has_spread(&canvas) {
        return state.spread(&canvas, seed, alike * 255 / 100);
    }
    let area = state.pour(&canvas, ink);
    let me = &mut state.apps.paint[slot as usize];
    me.filling = 0;
    me.dirty = area;
    commit(state, slot);
}

/// Stops it. Nothing is filled.
fn stop_filling(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    me.filling = 0;
    let canvas = me.canvas;
    let whole = state.picture(canvas.now);
    state.copy_picture(canvas.before, whole, canvas.now, whole);
}

// ---- Letters ----

/// Draws the text that is being typed, in place of how it was a moment ago.
fn draw_text(state: &mut Desktop, slot: u32) {
    let me = &state.apps.paint[slot as usize];
    if me.writing == 0 {
        return;
    }
    let (canvas, at, old, colour) = (me.canvas, me.from, me.dirty, me.colours[0]);
    let set = look::letter_set(me.letters);
    let whole = state.picture(canvas.now);
    let wide = state.metrics.width_in(set, me.text.bytes());
    // Letters can lean out a little.
    let room = Rect::new(at[0] - 4, at[1], wide + 8, state.metrics.line(set));
    let new = if wide > 0 { room.meet(&whole) } else { Rect::default() };
    let mut text = Text::<PATH_TEXT>::new();
    text.set(me.text.bytes());
    state.draw_words(&canvas, join(&old, &new), at, set, text.bytes(), colour);
    state.apps.paint[slot as usize].dirty = if new.h > 0 { new } else { Rect::default() };
}

/// A key while text is being typed. Returns false if it does nothing to the text.
fn text_key(state: &mut Desktop, slot: u32, code: u32) -> bool {
    const V: u32 = b'V' as u32;
    let held = state.held & CTRL;
    match code {
        key::ESCAPE => cancel(state, slot),
        key::ENTER => {
            let me = &state.apps.paint[slot as usize];
            let next = [me.from[0], me.from[1] + state.metrics.line(look::letter_set(me.letters))];
            finish(state, slot);
            let me = &mut state.apps.paint[slot as usize];
            me.writing = 1;
            me.text.set(b"");
            me.from = next;
        }
        key::LEFT | key::RIGHT | key::HOME | key::END | key::BACKSPACE | key::DELETE => {
            let apps = &mut state.apps;
            apps.paint[slot as usize].text.key(code, held, &mut apps.clipboard);
            draw_text(state, slot);
        }
        V if held != 0 => {
            let apps = &mut state.apps;
            apps.paint[slot as usize].text.key(code, held, &mut apps.clipboard);
            draw_text(state, slot);
        }
        _ => return false,
    }
    true
}

// ---- The selection ----

/// Takes the selected part off the canvas, so that it can move.
fn lift(state: &mut Desktop, slot: u32) -> bool {
    let me = &state.apps.paint[slot as usize];
    let (now, area, paper) = (me.canvas.now, me.chosen, me.colours[1]);
    if me.float != NONE {
        return true;
    }
    let float = state.take_picture(slot + 2, area.w, area.h);
    if float == NONE {
        state.apps.paint[slot as usize].message.set(NO_ROOM.bytes());
        return false;
    }
    state.copy_picture(now, area, float, Rect { x: 0, y: 0, ..area });
    state.fill_picture(now, area, paper);
    let me = &mut state.apps.paint[slot as usize];
    me.float = float;
    me.dirty = area;
    true
}

fn move_chosen(state: &mut Desktop, slot: u32, to: [i32; 2]) {
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let old = state.apps.paint[slot as usize].chosen;
    // A bit of it always stays on the canvas.
    let x = limit(to[0], 1 - old.w, whole.w - 1);
    let y = limit(to[1], 1 - old.h, whole.h - 1);
    if (x != old.x || y != old.y) && lift(state, slot) {
        let me = &mut state.apps.paint[slot as usize];
        me.chosen = Rect { x, y, ..old };
    }
}

/// Puts what floats back on the canvas.
fn put_down(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    let (now, float, area) = (me.canvas.now, me.float, me.chosen);
    if float == NONE {
        return;
    }
    me.float = NONE;
    let whole = state.picture(now);
    let source = state.picture(float);
    state.copy_picture(float, source, now, area);
    state.close_picture(float);
    let me = &mut state.apps.paint[slot as usize];
    me.chosen = area.meet(&whole);
    me.dirty = join(&me.dirty, &me.chosen);
}

fn select_all(state: &mut Desktop, slot: u32) {
    finish(state, slot);
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let me = &mut state.apps.paint[slot as usize];
    me.tool = SELECT;
    me.chosen = whole;
}

/// Returns false if there is no room for it.
fn copy_chosen(state: &mut Desktop, slot: u32) -> bool {
    let me = &state.apps.paint[slot as usize];
    let (number, area) = if me.float != NONE {
        (me.float, state.picture(me.float))
    } else {
        (me.canvas.now, me.chosen)
    };
    let done = state.copy_to_clipboard(number, area);
    let text = if done { words!("Copied.") } else { NO_ROOM };
    state.apps.paint[slot as usize].message.set(text.bytes());
    done
}

fn remove_chosen(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    let (now, area, paper, float) = (me.canvas.now, me.chosen, me.colours[1], me.float);
    me.chosen = Rect::default();
    me.float = NONE;
    if float != NONE {
        // What it left behind is empty already.
        state.close_picture(float);
        state.apps.paint[slot as usize].message.clear();
    } else {
        state.fill_picture(now, area, paper);
        state.apps.paint[slot as usize].dirty = area;
    }
    commit(state, slot);
}

fn paste(state: &mut Desktop, slot: u32) {
    let copied = state.copied_picture();
    let size = state.picture(copied);
    if size.w == 0 {
        return;
    }
    finish(state, slot);
    let float = state.take_picture(slot + 2, size.w, size.h);
    if float == NONE {
        return state.apps.paint[slot as usize].message.set(NO_ROOM.bytes());
    }
    state.copy_picture(copied, size, float, size);
    // In the corner of what can be seen.
    let plan = look::plan(state, slot, state.body(slot));
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let me = &mut state.apps.paint[slot as usize];
    let find = |view: i32, canvas: i32| max(view - canvas, 0) * 100 / me.zoom;
    let x = min(find(plan.view.x, plan.canvas.x), whole.w - 1);
    let y = min(find(plan.view.y, plan.canvas.y), whole.h - 1);
    me.float = float;
    me.chosen = size.moved(x, y);
    me.tool = SELECT;
    me.pen = UP;
    me.message.set(b"Drag it where it should go. Click next to it when it is there.");
}

// ---- Looking around ----

fn settle_aside(state: &mut Desktop, slot: u32) {
    let end = look::plan(state, slot, state.body(slot)).aside;
    let me = &mut state.apps.paint[slot as usize];
    me.aside = limit(me.aside, 0, end);
}

/// One step closer or further away. What is at `from` in the view stays there.
fn zoom_by(state: &mut Desktop, slot: u32, closer: bool, from: [i32; 2]) {
    let now = state.apps.paint[slot as usize].zoom;
    let (mut to, mut i) = (now, 0);
    while i < ZOOMS.len() {
        let step = if closer { ZOOMS[i] } else { ZOOMS[ZOOMS.len() - 1 - i] };
        if if closer { step > now } else { step < now } {
            to = step;
            break;
        }
        i += 1;
    }
    zoom_to(state, slot, to, from);
}

fn zoom_to(state: &mut Desktop, slot: u32, to: i32, from: [i32; 2]) {
    let body = state.body(slot);
    let old = look::plan(state, slot, body);
    let was = max(state.apps.paint[slot as usize].zoom, 1);
    state.apps.paint[slot as usize].zoom = to;
    let (x, y) = (old.view.x + from[0] - old.canvas.x, old.view.y + from[1] - old.canvas.y);
    let margin = state.px(look::MARGIN);
    let find = |v: i32| (v as i64 * to as i64 / was as i64) as i32;
    state.apps.paint[slot as usize].aside = margin + find(x) - from[0];
    state.window_mut(slot).scroll = margin + find(y) - from[1];
    state.settle_scroll(slot);
}

/// The middle of the view, for zooming with the keyboard and the buttons.
fn middle(state: &Desktop, slot: u32) -> [i32; 2] {
    let view = look::plan(state, slot, state.body(slot)).view;
    [view.w / 2, view.h / 2]
}

/// Scrolls until the pixel that the keyboard is on can be seen.
fn follow(state: &mut Desktop, slot: u32) {
    let plan = look::plan(state, slot, state.body(slot));
    let me = &state.apps.paint[slot as usize];
    let (spot, margin) = (look::place(&plan.canvas, me.zoom, me.at), state.px(look::MARGIN));
    let left = spot.x - plan.view.x;
    let by =
        if left < margin { left - margin } else { max(left + spot.w + margin - plan.view.w, 0) };
    state.apps.paint[slot as usize].aside += by;
    let y = spot.y - plan.view.y + state.window(slot).scroll;
    state.scroll_to(slot, Rect::new(0, y - margin, 1, spot.h + 2 * margin));
}

// ---- Files ----

/// Goes on at once, or asks about what is not saved first.
fn go_on(state: &mut Desktop, slot: u32, then: u32) {
    let me = &mut state.apps.paint[slot as usize];
    me.then = then;
    if is_changed(me) { me.ask.open(UNSAVED) } else { do_then(state, slot) }
}

fn do_then(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    let then = me.then;
    me.then = THEN_NOTHING;
    match then {
        THEN_CLOSE => {
            state.close(slot);
            if state.leaving != 0 {
                state.leave();
            }
        }
        THEN_OPEN => pick(state, slot, false),
        THEN_NEW => new_canvas(state, slot, START),
        _ => {}
    }
}

/// Something went wrong, or somebody changed their mind.
fn stay(state: &mut Desktop, slot: u32) {
    state.apps.paint[slot as usize].then = THEN_NOTHING;
    state.leaving = 0;
}

fn save(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    if !me.file.exists() {
        return pick(state, slot, true);
    }
    if !matches!(apps.files.info(me.file), Ok(info) if info.version == me.version) {
        return me.ask.open(CHANGED);
    }
    write(state, slot);
}

/// Puts the picture in its file, and goes on with what was planned.
fn write(state: &mut Desktop, slot: u32) {
    finish(state, slot);
    let me = &state.apps.paint[slot as usize];
    let (number, file) = (me.canvas.now, me.file);
    if let Err(error) = state.save_picture(number, file) {
        state.apps.paint[slot as usize].message.set(error);
        return stay(state, slot);
    }
    take_file(state, slot, file);
    let me = &mut state.apps.paint[slot as usize];
    me.wrote = 1;
    me.message.set(b"Saved in memory. Shutting down erases all files.");
    do_then(state, slot);
}

fn pick(state: &mut Desktop, slot: u32, saving: bool) {
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    let folder = match apps.files.parent(me.file) {
        Ok(folder) if me.file.exists() => folder,
        _ => apps.files.find(ME, apps.home, b"Pictures").unwrap_or(apps.home),
    };
    let mut name = Text::<PATH_TEXT>::new();
    if saving {
        name.set(if me.name.is_empty() { b"Picture.png" } else { me.name.bytes() });
    }
    me.picker.open(&apps.files, folder, apps.home, saving, name.bytes());
    me.picking = 1 + saving as u32;
    me.pen = UP;
    state.window_mut(slot).scroll = 0;
}

fn stop_picking(state: &mut Desktop, slot: u32) {
    if state.apps.paint[slot as usize].picking != 0 {
        state.apps.paint[slot as usize].picking = 0;
        state.window_mut(slot).scroll = 0;
    }
}

fn pick_event(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, held) = (state.scale(), state.held);
    let body = Rect { x: 0, y: 0, ..state.body(slot) };
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    let outcome =
        me.picker.event(scale, &state.metrics, body, &apps.files, &mut apps.clipboard, held, input);
    let by_key = matches!(input.act, Act::Key) && matches!(outcome, Outcome::Nothing);
    come_out(state, slot, outcome);
    let me = &state.apps.paint[slot as usize];
    if by_key && me.picking != 0 && me.picker.has_cursor() {
        let row = me.picker.cursor(scale);
        state.scroll_to(slot, row);
    }
}

fn come_out(state: &mut Desktop, slot: u32, outcome: Outcome) {
    match outcome {
        Outcome::Nothing => {}
        Outcome::Cancelled => {
            stop_picking(state, slot);
            stay(state, slot);
        }
        Outcome::Chosen if state.apps.paint[slot as usize].picking == 2 => {
            save_as(state, slot, false);
        }
        Outcome::Chosen => open_chosen(state, slot),
    }
}

fn open_chosen(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    let id = match apps.files.find(ME, me.picker.folder(), me.picker.name()) {
        Ok(id) => id,
        Err(error) => return me.picker.complain(error.text()),
    };
    if apps.files.is_folder(id) {
        return me.picker.enter(&apps.files, id);
    }
    if !state.is_picture(id) {
        let text = words!("Paint opens files that end with .png or .bmp only.");
        return state.apps.paint[slot as usize].picker.complain(text.bytes());
    }
    let other = is_open(state, id);
    stop_picking(state, slot);
    if other != NONE && other != slot {
        return state.focus(other);
    }
    load(state, slot, id);
}

/// A name to save under was chosen. `replace` means that replacing the file was agreed to.
fn save_as(state: &mut Desktop, slot: u32, replace: bool) {
    let size = state.picture(state.apps.paint[slot as usize].canvas.now);
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    let mut path = Text::<PATH_TEXT>::new();
    add_ending(me.picker.name(), b".png", &mut path);
    let place = match apps.files.locate(ME, me.picker.folder(), path.bytes()) {
        Ok(place) => place,
        Err(error) => return me.picker.complain(error.text()),
    };
    let mut file = place.found;
    if file.exists() && apps.files.is_folder(file) {
        return me.picker.enter(&apps.files, file);
    }
    let other = is_open(state, file);
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    let need = png::most(size.w, size.h);
    if file.exists() {
        if other != NONE && other != slot {
            return me.picker.complain(b"That file is open in another window. Close that first.");
        }
        if let Err(error) = apps.files.allowed(ME, file, files::WRITE) {
            return me.picker.complain(error.text());
        }
        let (old, same) = match apps.files.info(file) {
            Ok(info) => (info.size as usize, info.version == me.version),
            Err(_) => (0, false),
        };
        if !apps.files.fits(need, old) {
            return me.picker.complain(Error::DiskFull.text());
        }
        if (file != me.file || !same) && !replace {
            return me.ask.open(EXISTS);
        }
    } else {
        if !apps.files.fits(need, 0) {
            return me.picker.complain(Error::DiskFull.text());
        }
        match apps.files.create(ME, place.folder, place.name(path.bytes()), FILE) {
            Ok(id) => file = id,
            Err(error) => return me.picker.complain(error.text()),
        }
    }
    me.file = file;
    me.name.set(apps.files.name(file));
    stop_picking(state, slot);
    write(state, slot);
}

fn answered(state: &mut Desktop, slot: u32, answer: u32) {
    let me = &mut state.apps.paint[slot as usize];
    let about = me.ask.about;
    me.ask.close();
    match about {
        UNSAVED if answer == 0 => save(state, slot),
        UNSAVED if answer == 1 => do_then(state, slot),
        EXISTS if answer == 0 => save_as(state, slot, true),
        // Still choosing a name, so the plan stands.
        EXISTS => {}
        CHANGED if answer == 0 => write(state, slot),
        _ => stay(state, slot),
    }
}

/// Some files changed, perhaps this one too.
fn refresh(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    if me.picking != 0 {
        me.picker.refresh(&apps.files);
    }
    let file = me.file;
    if !file.exists() {
        return;
    }
    if !apps.files.is_there(file) {
        me.file = Id::NONE;
        // It is in no file any more.
        me.saved = NONE;
        me.message.set(b"The file was deleted. Save the picture to keep it.");
        return;
    }
    me.name.set(apps.files.name(file));
    let Ok(info) = apps.files.info(file) else { return };
    if info.version == me.version {
        return;
    }
    if me.wrote != 0 {
        me.wrote = 0;
        me.version = info.version;
    } else {
        me.message.set(b"Something else changed this file too.");
    }
}

// ---- The question about the size ----

fn ask_size(state: &mut Desktop, slot: u32) {
    finish(state, slot);
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let me = &mut state.apps.paint[slot as usize];
    let mut i = 0;
    while i < 2 {
        let mut text = Text::<12>::new();
        text.number([whole.w, whole.h][i] as u64);
        me.sizes[i].set(text.bytes());
        me.sizes[i].select(0, text.len());
        i += 1;
    }
    me.sizing = 1;
    me.stretch = 0;
    me.complaint.clear();
    state.window_mut(slot).focus = WIDE_FIELD;
}

fn close_size(state: &mut Desktop, slot: u32) {
    state.apps.paint[slot as usize].sizing = 0;
    state.window_mut(slot).focus = 0;
}

/// The number in a text box, or zero if there is none.
fn number(field: &Field) -> i32 {
    let text = field.bytes();
    let (mut value, mut i) = (0, 0);
    while i < text.len() {
        if !text[i].is_ascii_digit() || value > 99_999 {
            return 0;
        }
        value = value * 10 + (text[i] - b'0') as i32;
        i += 1;
    }
    value
}

fn accept_size(state: &mut Desktop, slot: u32) {
    let me = &state.apps.paint[slot as usize];
    let (size, stretch) = ([number(&me.sizes[0]), number(&me.sizes[1])], me.stretch != 0);
    if !is_size(size[0], size[1]) {
        let text = words!("Each side can be 1 to 3840, and both together 3840 by 2160.");
        return state.apps.paint[slot as usize].complaint.set(text.bytes());
    }
    let whole = state.picture(me.canvas.now);
    close_size(state, slot);
    if size != [whole.w, whole.h] {
        remake(state, slot, if stretch { Remake::Stretch } else { Remake::Frame([0; 2]) }, size);
    }
}

fn size_event(state: &mut Desktop, slot: u32, input: &Input) {
    let focus = state.window(slot).focus;
    let field = focus.wrapping_sub(WIDE_FIELD);
    let (scale, held) = (state.scale(), state.held);
    let plan = look::size_plan(scale, Rect { x: 0, y: 0, ..state.body(slot) });
    match input.act {
        Act::Press | Act::Drag => {
            let on = input.part.wrapping_sub(WIDE_FIELD);
            if on < 2 {
                state.window_mut(slot).focus = input.part;
                let select = matches!(input.act, Act::Drag) || held & SHIFT != 0;
                let me = &mut state.apps.paint[slot as usize];
                let area = plan.fields[on as usize];
                me.sizes[on as usize].press(&state.metrics, scale, area, input.x, select);
            }
        }
        Act::Char if field < 2 => {
            let me = &mut state.apps.paint[slot as usize];
            me.complaint.clear();
            me.sizes[field as usize].typed(input.code);
        }
        Act::Char if input.code == b' ' as u32 => press_size(state, slot, focus),
        Act::Key => match input.code {
            key::ESCAPE => close_size(state, slot),
            key::ENTER if focus == SIZE_NO || focus == STRETCH => press_size(state, slot, focus),
            key::ENTER => accept_size(state, slot),
            key::TAB => {
                let count = SIZE_NO - WIDE_FIELD + 1;
                let by = if held & SHIFT != 0 { count - 1 } else { 1 };
                let next = (field.min(count - 1) + by) % count;
                state.window_mut(slot).focus = WIDE_FIELD + next;
                if next < 2 {
                    let field = &mut state.apps.paint[slot as usize].sizes[next as usize];
                    field.select(0, field.bytes().len());
                }
            }
            code if field < 2 => {
                let apps = &mut state.apps;
                let me = &mut apps.paint[slot as usize];
                me.complaint.clear();
                me.sizes[field as usize].key(code, held, &mut apps.clipboard);
            }
            _ => {}
        },
        _ => {}
    }
}

fn press_size(state: &mut Desktop, slot: u32, id: u32) {
    match id {
        STRETCH => state.apps.paint[slot as usize].stretch ^= 1,
        SIZE_OK => accept_size(state, slot),
        SIZE_NO => close_size(state, slot),
        _ => {}
    }
}

// ---- Events ----

fn choose_tool(state: &mut Desktop, slot: u32, tool: u32) {
    if is_ready(&state.apps.paint[slot as usize]) {
        finish(state, slot);
        let me = &mut state.apps.paint[slot as usize];
        me.chosen = Rect::default();
        me.tool = tool;
        me.message.clear();
    }
}

fn set(state: &mut Desktop, slot: u32, id: u32, value: i32) {
    let me = &mut state.apps.paint[slot as usize];
    match id {
        STRETCH => me.stretch = value as u32,
        WIDTH => me.widths[me.tool as usize] = limit(value, 1, WIDEST),
        ALIKE => me.alike = limit(value, 0, 100),
        INSIDE => me.fill = limit(value, 0, 2) as u32,
        LETTER_SIZE => {
            me.letters = limit(value, 0, look::LETTER_SETS.len() as i32 - 1) as u32;
            draw_text(state, slot);
        }
        ASIDE => me.aside = value,
        _ if id.wrapping_sub(RED) < 3 => {
            let shift = 16 - 8 * (id - RED);
            let old = me.colours[me.which as usize];
            let new = old & !(0xff << shift) | (limit(value, 0, 255) as u32) << shift;
            use_colour(state, slot, new);
        }
        _ => {}
    }
}

fn press(state: &mut Desktop, slot: u32, id: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.paint[slot as usize];
    if me.ask.is_open() {
        let answer = me.ask.answer(id, look::buttons(me.ask.about).1);
        if answer != NONE {
            answered(state, slot, answer);
        }
        return;
    }
    if me.picking != 0 {
        let outcome = me.picker.press(&apps.files, id);
        return come_out(state, slot, outcome);
    }
    if me.sizing != 0 {
        return press_size(state, slot, id);
    }
    let now = me.canvas.now;
    let whole = state.picture(now);
    let me = &mut state.apps.paint[slot as usize];
    let turn = |how: u32| if how == 0 { [whole.h, whole.w] } else { [whole.w, whole.h] };
    match id {
        NEW => go_on(state, slot, THEN_NEW),
        OPEN => perform(state, slot, Action::Open),
        SAVE => perform(state, slot, Action::Save),
        SAVE_AS => perform(state, slot, Action::SaveAs),
        UNDO => go(state, slot, true),
        REDO => go(state, slot, false),
        OUT | IN => zoom_by(state, slot, id == IN, middle(state, slot)),
        REAL => zoom_to(state, slot, 100, middle(state, slot)),
        RESIZE => ask_size(state, slot),
        TURN | ACROSS | OVER => {
            remake(state, slot, Remake::Turn(id - TURN), turn(id - TURN));
        }
        INK | PAPER => state.apps.paint[slot as usize].which = id - INK,
        CHANGE => {
            let [ink, paper] = me.colours;
            me.colours = [paper, ink];
            draw_text(state, slot);
        }
        MIX => me.mixing ^= 1,
        ALL => perform(state, slot, Action::SelectAll),
        CUT => perform(state, slot, Action::Cut),
        COPY => perform(state, slot, Action::Copy),
        PASTE => perform(state, slot, Action::Paste),
        REMOVE => perform(state, slot, Action::Delete),
        CROP => crop(state, slot),
        _ if id.wrapping_sub(TOOLS) < TOOL_COUNT => choose_tool(state, slot, id - TOOLS),
        _ if id.wrapping_sub(COLOURS) < look::COLOUR_COUNT => {
            use_colour(state, slot, look::colour(id - COLOURS).0);
        }
        _ => {}
    }
}

/// Only the selected part stays.
fn crop(state: &mut Desktop, slot: u32) {
    put_down(state, slot);
    let area = state.apps.paint[slot as usize].chosen;
    if area.w > 0 {
        remake(state, slot, Remake::Frame([area.x, area.y]), [area.w, area.h]);
    }
}

fn perform(state: &mut Desktop, slot: u32, action: Action) {
    if !This::can(state, slot, action) {
        return;
    }
    match action {
        Action::Open => go_on(state, slot, THEN_OPEN),
        Action::Save => save(state, slot),
        Action::SaveAs => pick(state, slot, true),
        Action::Undo | Action::Redo => go(state, slot, matches!(action, Action::Undo)),
        Action::SelectAll => select_all(state, slot),
        Action::Copy => {
            copy_chosen(state, slot);
        }
        Action::Cut => {
            if copy_chosen(state, slot) {
                remove_chosen(state, slot);
            }
        }
        Action::Paste => paste(state, slot),
        Action::Delete => remove_chosen(state, slot),
        _ => {}
    }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let me = &mut state.apps.paint[slot as usize];
    if me.ask.is_open() {
        if matches!(input.act, Act::Key) {
            let count = look::buttons(me.ask.about).1;
            let answer = me.ask.key(input.code, count);
            if answer != NONE {
                answered(state, slot, answer);
            }
        }
        return;
    }
    if me.picking != 0 {
        return pick_event(state, slot, input);
    }
    if me.sizing != 0 {
        return size_event(state, slot, input);
    }
    let on_view = input.part == VIEW;
    match input.act {
        Act::Press if on_view => {
            me.by_keys = 0;
            state.window_mut(slot).focus = 0;
            let at = on_canvas(state, slot, input);
            // The keyboard held the pen, and the mouse takes over.
            pen_up(state, slot);
            pen_down(state, slot, at, BY_MOUSE);
        }
        Act::Drag if on_view && me.pen == BY_MOUSE => {
            let at = on_canvas(state, slot, input);
            pen_to(state, slot, at);
        }
        Act::Release if me.pen == BY_MOUSE => pen_up(state, slot),
        Act::Menu => {
            me.no_menu = (input.part != VIEW) as u32;
            let colour = input.part.wrapping_sub(COLOURS);
            if colour < look::COLOUR_COUNT {
                // The right button gives a colour to the other one.
                me.colours[1 - me.which as usize] = look::colour(colour).0;
                draw_text(state, slot);
            }
        }
        Act::Char if me.writing != 0 => {
            me.text.typed(input.code);
            draw_text(state, slot);
        }
        Act::Char => letter(state, slot, input.code),
        Act::Key => key_down(state, slot, input.code),
        _ => {}
    }
}

/// Each tool has a letter.
fn letter(state: &mut Desktop, slot: u32, code: u32) {
    const LOWER: u32 = 0x20;
    const PLUS: u32 = b'+' as u32;
    const MINUS: u32 = b'-' as u32;
    const LESS: u32 = b'[' as u32;
    const MORE: u32 = b']' as u32;
    const CHANGE: u32 = b'x' as u32;
    if code == PLUS || code == MINUS {
        return zoom_by(state, slot, code == PLUS, middle(state, slot));
    }
    let me = &mut state.apps.paint[slot as usize];
    let width = me.widths[me.tool as usize];
    match if code == LESS || code == MORE { code } else { code | LOWER } {
        LESS if look::has_width(me.tool) => set(state, slot, WIDTH, width - 1),
        MORE if look::has_width(me.tool) => set(state, slot, WIDTH, width + 1),
        CHANGE => press(state, slot, self::CHANGE),
        code => {
            let mut tool = 0;
            while tool < TOOL_COUNT {
                if look::tool(tool).key as u32 == code {
                    return choose_tool(state, slot, tool);
                }
                tool += 1;
            }
        }
    }
}

fn key_down(state: &mut Desktop, slot: u32, code: u32) {
    const A: u32 = b'A' as u32;
    const C: u32 = b'C' as u32;
    const N: u32 = b'N' as u32;
    const O: u32 = b'O' as u32;
    const S: u32 = b'S' as u32;
    const V: u32 = b'V' as u32;
    const X: u32 = b'X' as u32;
    const Y: u32 = b'Y' as u32;
    const Z: u32 = b'Z' as u32;
    const SPACE: u32 = b' ' as u32;
    let (ctrl, shift) = (state.held & CTRL != 0, state.held & SHIFT != 0);
    let me = &state.apps.paint[slot as usize];
    if me.filling != 0 {
        if code == key::ESCAPE {
            stop_filling(state, slot);
        }
        return;
    }
    if me.writing != 0 && text_key(state, slot, code) {
        return;
    }
    let me = &state.apps.paint[slot as usize];
    let action = match code {
        A if ctrl => Action::SelectAll,
        C if ctrl => Action::Copy,
        O if ctrl => Action::Open,
        S if ctrl && shift => Action::SaveAs,
        S if ctrl => Action::Save,
        V if ctrl => Action::Paste,
        X if ctrl => Action::Cut,
        Y if ctrl => Action::Redo,
        Z if ctrl && shift => Action::Redo,
        Z if ctrl => Action::Undo,
        key::DELETE => Action::Delete,
        _ => Action::None,
    };
    if !matches!(action, Action::None) {
        return perform(state, slot, action);
    }
    let step = if shift { 10 } else { 1 };
    match code {
        N if ctrl => go_on(state, slot, THEN_NEW),
        key::LEFT => move_by(state, slot, -step, 0),
        key::RIGHT => move_by(state, slot, step, 0),
        key::UP => move_by(state, slot, 0, -step),
        key::DOWN => move_by(state, slot, 0, step),
        SPACE | key::ENTER if me.writing == 0 => toggle_pen(state, slot),
        key::ESCAPE if me.pen != UP || is_midway(me) => cancel(state, slot),
        key::ESCAPE if me.chosen.w > 0 => {
            state.apps.paint[slot as usize].chosen = Rect::default();
        }
        key::ESCAPE => state.apps.paint[slot as usize].mixing = 0,
        _ => {}
    }
}

/// Moves what is selected, or the pen.
fn move_by(state: &mut Desktop, slot: u32, dx: i32, dy: i32) {
    let whole = state.picture(state.apps.paint[slot as usize].canvas.now);
    let me = &mut state.apps.paint[slot as usize];
    if !is_ready(me) {
        return;
    }
    if me.tool == SELECT && me.pen == UP && me.chosen.w > 0 {
        let to = [me.chosen.x + dx, me.chosen.y + dy];
        return move_chosen(state, slot, to);
    }
    if me.by_keys == 0 {
        // The first press only shows where the pen is.
        me.by_keys = 1;
    } else {
        me.at = [limit(me.at[0] + dx, 0, whole.w - 1), limit(me.at[1] + dy, 0, whole.h - 1)];
    }
    let at = me.at;
    pen_to(state, slot, at);
    follow(state, slot);
}

/// The space bar puts the pen down where the keyboard is, and lifts it again.
fn toggle_pen(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.paint[slot as usize];
    if me.pen != UP {
        return pen_up(state, slot);
    }
    if me.by_keys == 0 {
        me.by_keys = 1;
        return follow(state, slot);
    }
    let at = me.at;
    pen_down(state, slot, at, BY_KEY);
}
