//! Photos: looks at the pictures in a folder, one at a time.
//!
//! Turning a picture only changes what is shown until it is saved. While a picture is being
//! read bit by bit, what has come so far can be seen already.

use chos_shell::files::{Id, NAME_MAX};
use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, ME, Program, Title, paint};
use crate::ask::Ask;
use crate::control::{OWN, Part, Ui, Widget};
use crate::draw::{AWAY, Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max};
use crate::icon::Icon;
use crate::listing::Listing;
use crate::picker::{Outcome, Picker};
use crate::pictures;
use crate::place::Action;
use crate::state::{CTRL, NONE, SHIFT, State as Desktop, WINDOWS};
use crate::theme::Role;
use crate::toolbar::{self, Tool};
use crate::words;
use crate::words::Words;

// The numbers of its parts.
const OPEN: u32 = 1;
const BACK: u32 = 2;
const NEXT: u32 = 3;
const OUT: u32 = 4;
const IN: u32 = 5;
const FIT: u32 = 6;
const TURN: u32 = 7;
const SAVE: u32 = 8;
const EDIT: u32 = 9;
const HANG: u32 = 10;
const BIN: u32 = 11;
const VIEW: u32 = 20;
const FOOT: u32 = 21;

/// The steps of the zoom, in percent.
const ZOOMS: [i32; 13] = [5, 10, 25, 33, 50, 75, 100, 150, 200, 300, 400, 600, 800];

/// What it is waiting for before it can show a picture.
const FIRST_PICTURE: u32 = 1;
const ITS_TURN: u32 = 2;

/// What goes on once it is known what happens to a turned picture.
const THEN_CLOSE: u32 = 1;
const THEN_BACK: u32 = 2;
const THEN_NEXT: u32 = 3;
const THEN_OPEN: u32 = 4;
const THEN_EDIT: u32 = 5;

#[repr(C)]
pub struct State {
    /// [`chos_shell::files::Info::version`] of the file when it was last read or written.
    version: u64,
    file: Id,
    name: Text<NAME_MAX>,
    /// Its picture in video memory, or [`NONE`].
    picture: u32,
    waiting: u32,
    /// How many quarters it was turned since it was read or saved.
    turned: u32,
    /// 1 if the next change of the file is our own.
    wrote: u32,
    /// In percent. Zero for as large as fits.
    zoom: i32,
    /// How far the middle of the picture is from the middle of the view, in pixels.
    at: [i32; 2],
    /// Where the mouse was last, while it moves the picture.
    held: [i32; 2],
    ask: Ask,
    then: u32,
    /// 1 while choosing a file. Everything else waits.
    picking: u32,
    picker: Picker,
    /// The folder that the picture is in.
    folder: Listing,
    message: Text<120>,
}

pub type Memory = [State; WINDOWS];

pub struct This;

impl Program for This {
    const APP: App = App::Photos;
    const NAME: Words = words!("Photos");
    const WORDS: Words = words!("pictures images viewer png bmp look");
    const GROUP: Group = Group::Pictures;
    const ICON: Icon = Icon::Photos;
    const SIZE: [i32; 2] = [860, 620];
    const SMALLEST: [i32; 2] = [430, 300];
    const MEMORY: usize = size_of::<State>();
    const ON_START: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = VIEW;
    const OPENS: Words = words!("png bmp");

    fn start(state: &mut Desktop, slot: u32) {
        let me = &mut state.apps.photos[slot as usize];
        me.file = Id::NONE;
        me.name.clear();
        me.picture = NONE;
        me.waiting = FIRST_PICTURE;
        me.turned = 0;
        me.wrote = 0;
        me.zoom = 0;
        me.at = [0; 2];
        me.ask.close();
        me.picking = 0;
        me.message.clear();
        me.folder.bin = 0;
        me.folder.count = 0;
        me.folder.folder = Id::NONE;
    }

    fn title(state: &Desktop, slot: u32, out: &mut Title) {
        let me = &state.apps.photos[slot as usize];
        if me.turned != 0 {
            out.add(b"*");
        }
        if !me.name.is_empty() {
            out.add(me.name.bytes());
            out.add(b" - ");
        }
        out.add(App::Photos.name().bytes());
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

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn wheel(state: &mut Desktop, slot: u32, input: &Input, turn: i32) -> bool {
        if This::is_asking(state, slot) || input.part != VIEW || turn == 0 {
            return false;
        }
        let view = plan(state.scale(), Rect { x: 0, y: 0, ..state.body(slot) }).view;
        let from = [input.x - view.x - view.w / 2, input.top - view.y - view.h / 2];
        zoom_by(state, slot, turn < 0, from);
        true
    }

    fn view(state: &Desktop, slot: u32, body: Rect) -> Rect {
        let me = &state.apps.photos[slot as usize];
        if me.picking != 0 { me.picker.view(state.scale(), body) } else { body }
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        let me = &state.apps.photos[slot as usize];
        if me.picking != 0 { me.picker.height(state.scale()) } else { 0 }
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let me = &state.apps.photos[slot as usize];
        me.picking != 0 && me.picker.field(state.scale(), state.body(slot)).contains(x, y)
    }

    fn sized(state: &mut Desktop, slot: u32) {
        settle(state, slot);
    }

    fn is_busy(state: &Desktop, slot: u32) -> bool {
        state.apps.photos[slot as usize].waiting != 0
    }

    fn work(state: &mut Desktop, slot: u32) {
        if state.is_reading() || state.is_saving() {
            return;
        }
        state.changed = 1;
        let file = state.apps.photos[slot as usize].file;
        if state.apps.photos[slot as usize].waiting == ITS_TURN {
            return show(state, slot, file);
        }
        // Nothing was asked for, so start with the folder that pictures are saved in.
        let apps = &mut state.apps;
        let me = &mut apps.photos[slot as usize];
        me.waiting = 0;
        me.folder.folder = apps.files.find(ME, apps.home, b"Pictures").unwrap_or(apps.home);
        let _ = me.folder.refresh(&apps.files);
        let first = beside(state, slot, false);
        if first.exists() {
            show(state, slot, first);
        }
    }

    fn menu(state: &Desktop, slot: u32) -> &'static [Action] {
        if This::is_asking(state, slot) { &[] } else { &MENU }
    }

    fn can(state: &Desktop, slot: u32, action: Action) -> bool {
        match action {
            Action::Open => true,
            Action::Copy | Action::HangPicture => is_whole(state, slot),
            Action::Save => state.apps.photos[slot as usize].turned != 0,
            Action::Delete => state.apps.photos[slot as usize].file.exists(),
            _ => false,
        }
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        match action {
            Action::Open => go_on(state, slot, THEN_OPEN),
            Action::Save => {
                save(state, slot);
            }
            Action::Delete => throw_away(state, slot),
            Action::Copy => {
                let number = state.apps.photos[slot as usize].picture;
                let whole = state.picture(number);
                let done = state.copy_to_clipboard(number, whole);
                let text = if done { words!("Copied. Paint can paste it.") } else { NO_ROOM };
                state.apps.photos[slot as usize].message.set(text.bytes());
            }
            Action::HangPicture => {
                let done = state.hang_copy(state.apps.photos[slot as usize].picture);
                let text = if done { words!("This is the wallpaper now.") } else { NO_ROOM };
                state.apps.photos[slot as usize].message.set(text.bytes());
            }
            _ => {}
        }
    }

    fn may_close(state: &mut Desktop, slot: u32) -> bool {
        if state.apps.photos[slot as usize].turned == 0 {
            return true;
        }
        stop_picking(state, slot);
        state.focus(slot);
        state.apps.photos[slot as usize].then = THEN_CLOSE;
        state.apps.photos[slot as usize].ask.open(1);
        false
    }

    fn is_unsaved(state: &Desktop, slot: u32) -> bool {
        state.apps.photos[slot as usize].turned != 0
    }

    fn is_asking(state: &Desktop, slot: u32) -> bool {
        let me = &state.apps.photos[slot as usize];
        me.ask.is_open() || me.picking != 0
    }

    fn dims(state: &Desktop, slot: u32) -> bool {
        state.apps.photos[slot as usize].ask.is_open()
    }

    fn refresh(state: &mut Desktop, slot: u32) {
        refresh(state, slot);
    }

    fn open_file(state: &mut Desktop, id: Id) {
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            let window = state.window(slot);
            let here = window.open != 0 && matches!(window.app, App::Photos);
            if here && state.apps.photos[slot as usize].file == id {
                return state.focus(slot);
            }
            slot += 1;
        }
        let slot = state.open_window(App::Photos);
        if slot != NONE {
            show(state, slot, id);
        }
    }

    fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.photos[slot as usize];
        if me.picture != NONE && state.picture(me.picture).w == 0 {
            return Err("Photos shows a picture that is gone");
        }
        if me.turned > 3 || me.turned != 0 && me.picture == NONE {
            return Err("Photos turned nothing");
        }
        if me.picking != 0 { me.picker.check() } else { Ok(()) }
    }
}

const NO_ROOM: Words = words!("There is no room for another picture. Close one first.");

static MENU: [Action; 5] =
    [Action::Open, Action::Save, Action::Copy, Action::HangPicture, Action::Delete];

// ---- Where things are ----

struct Plan {
    tools: Rect,
    view: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let (bar, foot, pad) = (scale.px(42), scale.px(26), scale.px(6));
    Plan {
        tools: Rect::new(body.x + pad, body.y + scale.px(4), body.w - 2 * pad, scale.px(32)),
        view: Rect::new(body.x, body.y + bar, body.w, max(body.h - bar - foot, 0)),
        foot: Rect::new(body.x, body.bottom() - foot, body.w, foot),
    }
}

fn tools(state: &Desktop, slot: u32) -> [Tool; 13] {
    let me = &state.apps.photos[slot as usize];
    let (seen, whole) = (me.picture != NONE, is_whole(state, slot));
    let more = has_others(state, slot);
    let file = me.file.exists();
    let edit = whole && file && App::Paint.is_built();
    [
        Tool::new(OPEN, Icon::Folder, words!("Open"), true).named(),
        Tool::GAP,
        Tool::new(BACK, Icon::Left, words!("Previous picture"), more),
        Tool::new(NEXT, Icon::Right, words!("Next picture"), more),
        Tool::GAP,
        Tool::new(OUT, Icon::ZoomOut, words!("Zoom out"), seen),
        Tool::new(IN, Icon::ZoomIn, words!("Zoom in"), seen),
        Tool::new(FIT, Icon::Fit, words!("Show all of it"), seen && me.zoom != 0),
        Tool::new(TURN, Icon::Turn, words!("Rotate"), whole && file).named(),
        Tool::new(SAVE, Icon::Save, words!("Save"), me.turned != 0).named(),
        Tool::new(EDIT, Icon::Brush, words!("Edit in Paint"), edit).named(),
        Tool::new(HANG, Icon::Picture, words!("Use as wallpaper"), whole).named(),
        Tool::new(BIN, Icon::Bin, words!("Delete"), file),
    ]
}

/// True if all of the picture is there, and nothing in it is damaged.
fn is_whole(state: &Desktop, slot: u32) -> bool {
    let number = state.apps.photos[slot as usize].picture;
    number != NONE && state.reading(number).is_none() && !state.is_damaged(number)
}

/// How large the picture is shown.
fn shown(me: &State, whole: &Rect, view: &Rect) -> [i32; 2] {
    if me.zoom != 0 {
        return [max(whole.w * me.zoom / 100, 1), max(whole.h * me.zoom / 100, 1)];
    }
    if whole.w <= view.w && whole.h <= view.h {
        [whole.w, whole.h]
    } else if whole.w * view.h > whole.h * view.w {
        [view.w, max(whole.h * view.w / whole.w, 1)]
    } else {
        [max(whole.w * view.h / whole.h, 1), view.h]
    }
}

/// The same in percent, rounded.
fn percent(me: &State, whole: &Rect, view: &Rect) -> i32 {
    if me.zoom != 0 {
        return me.zoom;
    }
    let [w, h] = shown(me, whole, view);
    let (now, all) = if whole.w > whole.h { (w, whole.w) } else { (h, whole.h) };
    max((now * 100 + all / 2) / max(all, 1), 1)
}

// ---- Looking around ----

/// Keeps the picture in the view: in the middle if all of it fits.
fn settle(state: &mut Desktop, slot: u32) {
    let view = plan(state.scale(), state.body(slot)).view;
    let whole = state.picture(state.apps.photos[slot as usize].picture);
    let me = &mut state.apps.photos[slot as usize];
    let size = shown(me, &whole, &view);
    let room = [max(size[0] - view.w, 0) / 2, max(size[1] - view.h, 0) / 2];
    me.at = [limit(me.at[0], -room[0], room[0]), limit(me.at[1], -room[1], room[1])];
}

fn move_by(state: &mut Desktop, slot: u32, dx: i32, dy: i32) {
    let me = &mut state.apps.photos[slot as usize];
    me.at = [me.at[0] + dx, me.at[1] + dy];
    settle(state, slot);
}

/// Goes one step in or out. What is at `from`, counted from the middle, stays there.
fn zoom_by(state: &mut Desktop, slot: u32, closer: bool, from: [i32; 2]) {
    let view = plan(state.scale(), state.body(slot)).view;
    let whole = state.picture(state.apps.photos[slot as usize].picture);
    let now = percent(&state.apps.photos[slot as usize], &whole, &view);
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
    let view = plan(state.scale(), state.body(slot)).view;
    let whole = state.picture(state.apps.photos[slot as usize].picture);
    if whole.w == 0 {
        return;
    }
    let me = &mut state.apps.photos[slot as usize];
    let old = shown(me, &whole, &view);
    me.zoom = to;
    let new = shown(me, &whole, &view);
    let mut i = 0;
    while i < 2 {
        let away = (from[i] - me.at[i]) as i64 * new[i] as i64 / max(old[i], 1) as i64;
        me.at[i] = from[i] - away as i32;
        i += 1;
    }
    settle(state, slot);
}

// ---- Files ----

/// Shows a file in this window, in place of what it shows now.
fn show(state: &mut Desktop, slot: u32, file: Id) {
    let old = state.apps.photos[slot as usize].picture;
    state.close_picture(old);
    let wait = state.is_reading() || state.is_saving();
    let apps = &mut state.apps;
    let me = &mut apps.photos[slot as usize];
    if me.file != file {
        me.zoom = 0;
        me.at = [0; 2];
    }
    me.message.clear();
    me.file = file;
    me.picture = NONE;
    me.turned = 0;
    me.wrote = 0;
    me.waiting = 0;
    if !apps.files.is_there(file) {
        me.file = Id::NONE;
        me.message.set(b"The file is gone.");
        return;
    }
    me.name.set(apps.files.name(file));
    me.version = match apps.files.info(file) {
        Ok(info) => info.version,
        Err(_) => 0,
    };
    me.folder.folder = apps.files.parent(file).unwrap_or(Id::NONE);
    let _ = me.folder.refresh(&apps.files);
    if wait {
        me.waiting = ITS_TURN;
        return;
    }
    match state.load_picture(slot, file) {
        Ok(number) => state.apps.photos[slot as usize].picture = number,
        Err(error) => state.apps.photos[slot as usize].message.set(error),
    }
    settle(state, slot);
}

/// The next picture in the folder, or the one before. After the last one comes the first.
/// [`Id::NONE`] if there is no other.
fn beside(state: &Desktop, slot: u32, back: bool) -> Id {
    let me = &state.apps.photos[slot as usize];
    let count = me.folder.count;
    let mut row = me.folder.find(me.file);
    let mut tries = 0;
    while tries < count {
        row = if back {
            if row == 0 || row == NONE { count - 1 } else { row - 1 }
        } else if row == NONE || row + 1 >= count {
            0
        } else {
            row + 1
        };
        let id = me.folder.row(row);
        if id != me.file && state.is_picture(id) && !state.apps.files.is_folder(id) {
            return id;
        }
        tries += 1;
    }
    Id::NONE
}

/// True if there is another picture to go to.
fn has_others(state: &Desktop, slot: u32) -> bool {
    beside(state, slot, false).exists()
}

/// The number of the picture in its folder, and how many there are.
fn count(state: &Desktop, slot: u32) -> [u32; 2] {
    let me = &state.apps.photos[slot as usize];
    let (mut here, mut all, mut i) = (0, 0, 0);
    while i < me.folder.count {
        let id = me.folder.row(i);
        if state.is_picture(id) && !state.apps.files.is_folder(id) {
            all += 1;
            if id == me.file {
                here = all;
            }
        }
        i += 1;
    }
    [here, all]
}

/// Writes the turned picture over its file. Returns false if that did not work.
fn save(state: &mut Desktop, slot: u32) -> bool {
    let me = &state.apps.photos[slot as usize];
    let (picture, file) = (me.picture, me.file);
    let result = state.save_picture(picture, file);
    let apps = &mut state.apps;
    let me = &mut apps.photos[slot as usize];
    if let Err(error) = result {
        me.message.set(error);
        return false;
    }
    if let Ok(info) = apps.files.info(file) {
        me.version = info.version;
    }
    me.turned = 0;
    me.wrote = 1;
    me.message.set(b"Saved in memory. Shutting down erases all files.");
    true
}

fn throw_away(state: &mut Desktop, slot: u32) {
    let next = beside(state, slot, false);
    let apps = &mut state.apps;
    let me = &mut apps.photos[slot as usize];
    if let Err(error) = apps.files.recycle(ME, me.file) {
        me.message.set(error.text());
        return;
    }
    if next.exists() {
        show(state, slot, next);
    } else {
        blank(state, slot);
    }
    state.apps.photos[slot as usize].message.set(b"Moved to the Recycle Bin.");
}

/// Shows nothing at all.
fn blank(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.photos[slot as usize];
    let old = me.picture;
    me.picture = NONE;
    me.file = Id::NONE;
    me.turned = 0;
    me.waiting = 0;
    me.name.clear();
    state.close_picture(old);
}

/// Some files changed, perhaps this one too.
fn refresh(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.photos[slot as usize];
    if me.picking != 0 {
        me.picker.refresh(&apps.files);
    }
    let _ = me.folder.refresh(&apps.files);
    let file = me.file;
    if !file.exists() {
        return;
    }
    if !apps.files.is_there(file) {
        me.file = Id::NONE;
        // There is nothing left to save it in.
        me.turned = 0;
        me.waiting = 0;
        me.message.set(b"The file was deleted.");
        return;
    }
    me.name.set(apps.files.name(file));
    let Ok(info) = apps.files.info(file) else { return };
    if info.version == me.version {
        return;
    }
    me.version = info.version;
    if me.wrote != 0 {
        me.wrote = 0;
    } else if me.turned != 0 {
        me.message.set(b"Something else changed this file too.");
    } else {
        show(state, slot, file);
    }
}

// ---- Going on to something else ----

/// Goes on at once, or asks about the turned picture first.
fn go_on(state: &mut Desktop, slot: u32, then: u32) {
    if (then == THEN_BACK || then == THEN_NEXT) && !has_others(state, slot) {
        let me = &mut state.apps.photos[slot as usize];
        me.message.set(b"There is no other picture in this folder.");
        return;
    }
    let me = &mut state.apps.photos[slot as usize];
    if me.turned != 0 {
        me.then = then;
        me.ask.open(1);
    } else {
        do_then(state, slot, then);
    }
}

fn do_then(state: &mut Desktop, slot: u32, then: u32) {
    match then {
        THEN_CLOSE => {
            state.close(slot);
            if state.leaving != 0 {
                state.leave();
            }
        }
        THEN_BACK | THEN_NEXT => {
            let id = beside(state, slot, then == THEN_BACK);
            if id.exists() {
                show(state, slot, id);
            }
        }
        THEN_EDIT => {
            let file = state.apps.photos[slot as usize].file;
            paint::open_picture(state, file);
        }
        _ => {
            let apps = &mut state.apps;
            let me = &mut apps.photos[slot as usize];
            me.message.clear();
            me.picker.open(&apps.files, me.folder.folder, apps.home, false, b"");
            me.picking = 1;
        }
    }
}

fn answered(state: &mut Desktop, slot: u32, answer: u32) {
    let me = &mut state.apps.photos[slot as usize];
    let then = me.then;
    me.ask.close();
    match answer {
        0 => {
            if save(state, slot) {
                do_then(state, slot, then);
            } else {
                state.leaving = 0;
            }
        }
        1 => {
            let file = me.file;
            me.turned = 0;
            if then == THEN_OPEN || then == THEN_EDIT {
                // It stays, so it must not look turned any more.
                show(state, slot, file);
            }
            do_then(state, slot, then);
        }
        _ => state.leaving = 0,
    }
}

// ---- Choosing a file ----

fn stop_picking(state: &mut Desktop, slot: u32) {
    if state.apps.photos[slot as usize].picking != 0 {
        state.apps.photos[slot as usize].picking = 0;
        state.window_mut(slot).scroll = 0;
    }
}

fn pick_event(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, held) = (state.scale(), state.held);
    let body = Rect { x: 0, y: 0, ..state.body(slot) };
    let apps = &mut state.apps;
    let me = &mut apps.photos[slot as usize];
    let outcome =
        me.picker.event(scale, &state.metrics, body, &apps.files, &mut apps.clipboard, held, input);
    let by_key = matches!(input.act, Act::Key) && matches!(outcome, Outcome::Nothing);
    come_out(state, slot, outcome);
    let me = &state.apps.photos[slot as usize];
    if by_key && me.picker.has_cursor() {
        let row = me.picker.cursor(scale);
        state.scroll_to(slot, row);
    }
}

fn come_out(state: &mut Desktop, slot: u32, outcome: Outcome) {
    match outcome {
        Outcome::Nothing => {}
        Outcome::Cancelled => stop_picking(state, slot),
        Outcome::Chosen => {
            let apps = &mut state.apps;
            let me = &mut apps.photos[slot as usize];
            let id = match apps.files.find(ME, me.picker.folder(), me.picker.name()) {
                Ok(id) => id,
                Err(error) => return me.picker.complain(error.text()),
            };
            if apps.files.is_folder(id) {
                return me.picker.enter(&apps.files, id);
            }
            if !state.is_picture(id) {
                let text = words!("Photos opens files that end with .png or .bmp only.");
                return state.apps.photos[slot as usize].picker.complain(text.bytes());
            }
            stop_picking(state, slot);
            show(state, slot, id);
        }
    }
}

// ---- Events ----

fn press(state: &mut Desktop, slot: u32, id: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.photos[slot as usize];
    if me.ask.is_open() {
        let answer = me.ask.answer(id, 3);
        if answer != NONE {
            answered(state, slot, answer);
        }
        return;
    }
    if me.picking != 0 {
        let outcome = me.picker.press(&apps.files, id);
        return come_out(state, slot, outcome);
    }
    match id {
        OPEN => go_on(state, slot, THEN_OPEN),
        BACK => go_on(state, slot, THEN_BACK),
        NEXT => go_on(state, slot, THEN_NEXT),
        OUT => zoom_by(state, slot, false, [0; 2]),
        IN => zoom_by(state, slot, true, [0; 2]),
        FIT => zoom_to(state, slot, 0, [0; 2]),
        TURN => turn(state, slot),
        SAVE => {
            save(state, slot);
        }
        EDIT => go_on(state, slot, THEN_EDIT),
        HANG => This::perform(state, slot, Action::HangPicture),
        BIN => throw_away(state, slot),
        _ => {}
    }
}

fn turn(state: &mut Desktop, slot: u32) {
    if !is_whole(state, slot) || !state.apps.photos[slot as usize].file.exists() {
        return;
    }
    let new = state.turn_picture(state.apps.photos[slot as usize].picture);
    let me = &mut state.apps.photos[slot as usize];
    if new == NONE {
        me.message.set(NO_ROOM.bytes());
        return;
    }
    me.picture = new;
    me.turned = (me.turned + 1) % 4;
    me.at = [0; 2];
    me.message.clear();
    settle(state, slot);
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let me = &mut state.apps.photos[slot as usize];
    if me.ask.is_open() {
        if matches!(input.act, Act::Key) {
            let answer = me.ask.key(input.code, 3);
            if answer != NONE {
                answered(state, slot, answer);
            }
        }
        return;
    }
    if me.picking != 0 {
        return pick_event(state, slot, input);
    }
    const PLUS: u32 = b'+' as u32;
    const EQUALS: u32 = b'=' as u32;
    const MINUS: u32 = b'-' as u32;
    const ZERO: u32 = b'0' as u32;
    const ONE: u32 = b'1' as u32;
    match input.act {
        Act::Press if input.part == VIEW => {
            me.held = [input.x, input.top];
            if input.code == 1 {
                // A double click goes to the real size and back.
                let to = if me.zoom == 0 { 100 } else { 0 };
                zoom_to(state, slot, to, [0; 2]);
            }
        }
        Act::Drag if input.part == VIEW => {
            let [x, y] = me.held;
            me.held = [input.x, input.top];
            move_by(state, slot, input.x - x, input.top - y);
        }
        Act::Char => match input.code {
            PLUS | EQUALS => zoom_by(state, slot, true, [0; 2]),
            MINUS => zoom_by(state, slot, false, [0; 2]),
            ZERO => zoom_to(state, slot, 0, [0; 2]),
            ONE => zoom_to(state, slot, 100, [0; 2]),
            _ => {}
        },
        Act::Key => key_down(state, slot, input.code),
        _ => {}
    }
}

fn key_down(state: &mut Desktop, slot: u32, code: u32) {
    const C: u32 = b'C' as u32;
    const O: u32 = b'O' as u32;
    const R: u32 = b'R' as u32;
    const S: u32 = b'S' as u32;
    let (ctrl, shift) = (state.held & CTRL != 0, state.held & SHIFT != 0);
    let step = state.px(60);
    let action = match code {
        C if ctrl => Action::Copy,
        O if ctrl => Action::Open,
        S if ctrl => Action::Save,
        key::DELETE => Action::Delete,
        _ => Action::None,
    };
    if !matches!(action, Action::None) {
        if This::can(state, slot, action) {
            This::perform(state, slot, action);
        }
        return;
    }
    match code {
        // The picture goes the other way, like with a scroll bar.
        key::LEFT if shift => move_by(state, slot, step, 0),
        key::RIGHT if shift => move_by(state, slot, -step, 0),
        key::UP => move_by(state, slot, 0, step),
        key::DOWN => move_by(state, slot, 0, -step),
        key::LEFT | key::PAGE_UP => go_on(state, slot, THEN_BACK),
        key::RIGHT | key::PAGE_DOWN => go_on(state, slot, THEN_NEXT),
        R => turn(state, slot),
        _ => {}
    }
}

// ---- What there is to see ----

/// What is said at the bottom on the left.
fn say(state: &Desktop, slot: u32, out: &mut Text<120>) {
    let me = &state.apps.photos[slot as usize];
    if let Some(percent) = state.reading(me.picture) {
        out.add(b"Reading, ");
        out.number(percent as u64);
        out.add(b"%");
    } else if me.waiting == ITS_TURN {
        out.add(b"Waiting for another picture.");
    } else if !me.message.is_empty() {
        out.add(me.message.bytes());
    } else if me.turned != 0 {
        out.add(b"Turned, but not saved yet.");
    } else if state.is_damaged(me.picture) {
        out.add(b"Some of this picture is damaged.");
    }
}

/// How large the picture is, how large it is shown, and which one it is.
fn say_size(state: &Desktop, slot: u32, view: &Rect, out: &mut Text<120>) {
    let me = &state.apps.photos[slot as usize];
    let whole = state.picture(me.picture);
    if whole.w > 0 {
        pictures::say_size(whole.w, whole.h, out);
        out.add(b"   ");
        out.number(percent(me, &whole, view) as u64);
        out.add(b"%   ");
    }
    let [here, all] = count(state, slot);
    if here > 0 {
        out.number(here as u64);
        out.add(b" of ");
        out.number(all as u64);
    }
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let me = &state.apps.photos[slot as usize];
    let scale = state.scale();
    if me.ask.is_open() {
        let title = question(me);
        return me.ask.parts(scale, body, title.bytes(), LOST.bytes(), &buttons(), ui);
    }
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        return me.picker.parts(scale, body, &state.apps.files, scroll, ui);
    }
    let plan = plan(scale, body);
    toolbar::parts(state, plan.tools, &tools(state, slot), ui);
    let (mut left, mut right) = (Text::<120>::new(), Text::<120>::new());
    if ui.reads() {
        say(state, slot, &mut left);
        say_size(state, slot, &plan.view, &mut right);
    }
    let name: &[u8] = if me.name.is_empty() { b"No picture" } else { me.name.bytes() };
    ui.add(Part::new(Widget::Picture, VIEW, plan.view).with(OWN), name);
    let name: &[u8] = if left.is_empty() { b"Size and place" } else { left.bytes() };
    ui.add_with(Part::new(Widget::Note, FOOT, plan.foot).with(OWN), name, right.bytes());
}

const LOST: Words = words!("If you don't, the file stays as it was.");

fn buttons() -> [Words; 3] {
    [words!("Save"), words!("Don't save"), words!("Cancel")]
}

fn question(me: &State) -> Text<120> {
    let mut title = Text::<120>::new();
    title.add(b"Save the turned picture ");
    title.add(me.name.bytes());
    title.add(b"?");
    title
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.photos[slot as usize];
    let pressed = state.pressed_in(slot);
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        let mark = state.active == slot && state.caret_on();
        let files = &state.apps.files;
        return me.picker.draw(p, &state.metrics, files, body, scroll, mark, pressed);
    }
    let (mouse, asking) = (p.mouse, me.ask.is_open());
    if asking {
        p.mouse = AWAY;
    }
    let plan = plan(p.scale, body);
    let tools = tools(state, slot);
    toolbar::parts(state, plan.tools, &tools, &mut Ui::paint(p, pressed));
    draw_picture(state, slot, &plan, p);
    let (mut left, mut right) = (Text::<120>::new(), Text::<120>::new());
    let under = toolbar::under(state, plan.tools, &tools, p);
    say(state, slot, &mut left);
    if !under.bytes().is_empty() {
        left.set(under.bytes());
    }
    say_size(state, slot, &plan.view, &mut right);
    toolbar::foot(p, plan.foot, left.bytes(), right.bytes());
    if asking {
        p.mouse = mouse;
        me.ask.draw(p, body, question(me).bytes(), LOST.bytes(), &buttons(), pressed);
    }
}

fn draw_picture(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.photos[slot as usize];
    let view = plan.view;
    p.fill(view, 0, p.colour(Role::Card));
    p.fill(Rect { h: 1, ..view }, 0, p.colour(Role::Outline));
    let whole = state.picture(me.picture);
    if whole.w > 0 {
        let old = p.narrow(view);
        let [w, h] = shown(me, &whole, &view);
        p.picture(view.middle(w, h).moved(me.at[0], me.at[1]), 0, me.picture);
        p.widen(old);
        return;
    }
    if me.waiting != 0 {
        return;
    }
    let size = p.px(48);
    let mark = view.middle(size, size).moved(0, -p.px(44));
    p.icon(Icon::Photos, mark, 1.0, 0xffffffff);
    let pad = p.px(12);
    let line = Rect { x: view.x + pad, y: mark.bottom() + pad, w: view.w - 2 * pad, h: p.px(26) };
    let (title, text) = if me.file.exists() {
        (words!("This picture cannot be shown"), words!("The line at the bottom says why."))
    } else {
        (words!("No picture is open"), words!("Open one, or save a picture of the screen first."))
    };
    p.text(Face::Strong, line, Align::Middle, title, p.colour(Role::Text));
    let below = line.moved(0, p.px(24));
    p.text(Face::Body, below, Align::Middle, text, p.colour(Role::Quiet));
}
