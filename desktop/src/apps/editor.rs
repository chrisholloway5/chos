//! Text Editor: opens, changes and saves one text file in each window.

use chos_shell::bulk;
use chos_shell::files::{self, Error, FILE, Id, NAME_MAX, PATH_TEXT, READ};
use chos_shell::text::{Text, encode, is_separator, same};

use crate::apps::{self, Act, App, Group, Input, ME, Program, Title};
use crate::ask::Ask;
use crate::buffer::{Buffer, Point};
use crate::control::{OWN, Part, Ui, Widget};
use crate::draw::{AWAY, Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max};
use crate::icon::Icon;
use crate::picker::{Outcome, Picker, with_ending};
use crate::place::{self, Action};
use crate::state::{CTRL, NONE, SHIFT, State as Desktop, WINDOWS};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::Words;

/// The questions it can ask.
const CLOSE: u32 = 1;
const CHANGED: u32 = 2;
const EXISTS: u32 = 3;

/// The numbers of the parts besides the buttons, which come first.
const TEXT: u32 = 20;
const FOOT: u32 = 21;

/// How far the next tab stop can be, in letters.
const TAB: i32 = 4;

#[repr(C)]
pub struct State {
    /// [`files::Info::version`] of the file when it was last read or written.
    version: u64,
    /// The open file, or [`Id::NONE`] if the text was never saved.
    file: Id,
    name: Text<NAME_MAX>,
    /// Where typing goes, and the other end of the selection.
    at: u32,
    anchor: u32,
    /// The start of the line with the typing mark, and of the first line in view.
    here: Point,
    top: Point,
    /// The column of the typing mark. Counting it again for every picture would take too
    /// long in a very long line.
    mark: i32,
    /// The column that Up and Down aim for, or a negative number.
    goal: i32,
    /// How many columns the view is moved to the right.
    left: i32,
    ask: Ask,
    /// 1 while choosing a file. Everything else waits.
    picking: u32,
    /// 1 if the window should close once the text is saved.
    closing: u32,
    /// Where the text was scrolled to before choosing a file.
    kept_scroll: i32,
    picker: Picker,
    message: Text<120>,
    buffer: Buffer,
}

pub type Memory = [State; WINDOWS];

pub struct This;

impl Program for This {
    const APP: App = App::Editor;
    const NAME: Words = words!("Text Editor");
    const WORDS: Words = words!("notepad write notes txt");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::Editor;
    const SIZE: [i32; 2] = [760, 540];
    const SMALLEST: [i32; 2] = [400, 260];
    const MEMORY: usize = size_of::<State>();
    const ON_DESKTOP: bool = true;
    const ON_BAR: bool = true;
    const ON_START: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = TEXT;
    /// It also opens everything that no other program does.
    const OPENS: Words = words!("txt md csv log ini toml json rs c h py sh bat html css js xml");

    fn start(state: &mut Desktop, slot: u32) {
        start(state, slot);
    }

    fn title(state: &Desktop, slot: u32, out: &mut Title) {
        title(state, slot, out);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, slot, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        pressed(state, slot, id);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    /// Tab goes into the text.
    fn takes_tab(_state: &Desktop, _slot: u32) -> bool {
        true
    }

    fn view(state: &Desktop, slot: u32, body: Rect) -> Rect {
        view(state, slot, body)
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        height(state, slot)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        is_text(state, slot, x, y)
    }

    fn scrolled(state: &mut Desktop, slot: u32) {
        scrolled(state, slot);
    }

    fn menu(state: &Desktop, slot: u32) -> &'static [Action] {
        menu(state, slot)
    }

    fn can(state: &Desktop, slot: u32, action: Action) -> bool {
        can(state, slot, action)
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        perform(state, slot, action);
    }

    fn may_close(state: &mut Desktop, slot: u32) -> bool {
        may_close(state, slot)
    }

    fn is_unsaved(state: &Desktop, slot: u32) -> bool {
        is_unsaved(state, slot)
    }

    fn is_asking(state: &Desktop, slot: u32) -> bool {
        is_asking(state, slot)
    }

    /// The list of files takes the whole window and does not darken it.
    fn dims(state: &Desktop, slot: u32) -> bool {
        state.apps.editors[slot as usize].ask.is_open()
    }

    fn refresh(state: &mut Desktop, slot: u32) {
        refresh(state, slot);
    }

    fn open_file(state: &mut Desktop, id: Id) {
        open_file(state, id);
    }

    fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
        check(state, slot)
    }
}

static TOOLS: [Action; 6] =
    [Action::New, Action::Open, Action::Save, Action::SaveAs, Action::Undo, Action::Redo];
static MENU: [Action; 7] = [
    Action::Undo,
    Action::Redo,
    Action::Cut,
    Action::Copy,
    Action::Paste,
    Action::SelectAll,
    Action::Delete,
];

// ---- Where things are ----

struct Plan {
    tools: Rect,
    page: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let (bar, foot, pad) = (scale.px(42), scale.px(26), scale.px(6));
    Plan {
        tools: Rect::new(body.x + pad, body.y + scale.px(4), body.w - 2 * pad, scale.px(32)),
        page: Rect::new(body.x, body.y + bar, body.w, max(body.h - bar - foot, 0)),
        foot: Rect::new(body.x, body.bottom() - foot, body.w, foot),
    }
}

/// Space left of the text and above it.
fn pads(scale: Scale) -> [i32; 2] {
    [scale.px(12), scale.px(6)]
}

pub fn view(state: &Desktop, slot: u32, body: Rect) -> Rect {
    let me = &state.apps.editors[slot as usize];
    if me.picking != 0 {
        me.picker.view(state.scale(), body)
    } else {
        plan(state.scale(), body).page
    }
}

pub fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
    let me = &state.apps.editors[slot as usize];
    let (scale, body) = (state.scale(), state.body(slot));
    let place = if me.picking != 0 { me.picker.field(scale, body) } else { plan(scale, body).page };
    !me.ask.is_open() && place.contains(x, y)
}

pub fn height(state: &Desktop, slot: u32) -> i32 {
    let me = &state.apps.editors[slot as usize];
    if me.picking != 0 {
        return me.picker.height(state.scale());
    }
    let [_, h] = state.metrics.cell(state.scale());
    (me.buffer.last_line() as i32 + 1) * h + 2 * pads(state.scale())[1]
}

/// Remembers where the first visible line starts, so that drawing need not look for it.
pub fn scrolled(state: &mut Desktop, slot: u32) {
    let [_, h] = state.metrics.cell(state.scale());
    let above = max(state.window(slot).scroll - pads(state.scale())[1], 0);
    let me = &mut state.apps.editors[slot as usize];
    if me.picking == 0 {
        me.top = me.buffer.point_of_line(me.top, (above / h) as u32);
    }
}

/// Which of eight bytes are of this sort, see [`State::sort`].
fn of_sort(eight: u64, sort: u32) -> u64 {
    match sort {
        0 => bulk::blank(eight),
        1 => bulk::in_words(eight),
        _ => !(bulk::blank(eight) | bulk::in_words(eight)),
    }
}

// ---- Columns ----

impl State {
    /// How wide a letter is if it starts in `column`.
    fn wide(code: u32, column: i32) -> i32 {
        if code == '\t' as u32 { TAB - column % TAB } else { 1 }
    }

    /// True at the end of a line, where Windows may have put a second code.
    fn is_end(&self, at: usize) -> bool {
        at >= self.buffer.len()
            || self.buffer.byte(at) == b'\n'
            || self.buffer.byte(at) == b'\r'
                && at + 1 < self.buffer.len()
                && self.buffer.byte(at + 1) == b'\n'
    }

    /// Goes on from a letter and its column until `at`, the `wanted` column or the end of the
    /// line. A line can be as long as the file, so this takes the usual letters quickly.
    fn walk(&self, start: usize, first: i32, at: usize, wanted: i32) -> (usize, i32) {
        let (mut i, mut column) = (start, first);
        while i < at && column < wanted {
            let room = (wanted - column) as usize;
            let end = if at - i < room { at } else { i + room };
            let count = bulk::run(self.buffer.piece(i, end), bulk::plain);
            i += count;
            column += count as i32;
            if count > 0 {
                continue;
            }
            if self.buffer.byte(i) == b'\n' {
                break;
            }
            let letter = self.buffer.letter(i);
            column += State::wide(letter.code, column);
            i += letter.len as usize;
        }
        (i, column)
    }

    /// The gap between two letters that is nearest to a column.
    fn place(&self, start: usize, wanted: i32) -> usize {
        let (mut i, mut column) = self.walk(start, 0, self.buffer.len(), wanted - TAB);
        // The walk may have gone into the two codes at the end of a line.
        if i > start && self.is_end(i - 1) {
            return i - 1;
        }
        while !self.is_end(i) {
            let letter = self.buffer.letter(i);
            let w = State::wide(letter.code, column);
            if column + (w + 1) / 2 > wanted {
                break;
            }
            column += w;
            i += letter.len as usize;
        }
        i
    }

    fn line_end(&self, at: usize) -> usize {
        let end = self.buffer.end_of_line(at);
        if end > at && self.is_end(end - 1) { end - 1 } else { end }
    }

    fn selection(&self) -> (usize, usize) {
        let (a, b) = (self.at as usize, self.anchor as usize);
        if a < b { (a, b) } else { (b, a) }
    }

    /// 0 for space, 1 for letters and digits, 2 for everything else.
    fn sort(&self, at: usize) -> u32 {
        match self.buffer.byte(at) {
            b' ' | b'\t' | b'\n' | b'\r' => 0,
            c if c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80 => 1,
            _ => 2,
        }
    }

    fn word_left(&self, from: usize) -> usize {
        let i = self.buffer.run_back(from, bulk::blank);
        if i == 0 {
            return 0;
        }
        let kind = self.sort(i - 1);
        self.buffer.run_back(i, |eight| of_sort(eight, kind))
    }

    fn word_right(&self, from: usize) -> usize {
        let mut i = from;
        let kind = if i < self.buffer.len() { self.sort(i) } else { 0 };
        if kind != 0 {
            i = self.buffer.run(i, |eight| of_sort(eight, kind));
        }
        self.buffer.run(i, bulk::blank)
    }

    /// Puts the typing mark somewhere, and finds its line and column.
    fn put_mark(&mut self, at: usize) {
        let old = self.at as usize;
        let start = self.here.at as usize;
        self.at = at as u32;
        // Moving on within a line is by far the most usual, so do not start over then. A
        // letter that began before the old place can have grown, but only a damaged one.
        let whole = old == start || self.buffer.byte(old - 1) < 0x80;
        if at >= old && whole {
            let (i, column) = self.walk(old, self.mark, at, i32::MAX);
            if i == at {
                self.mark = column;
                return;
            }
        }
        if at < start || at >= old {
            self.here = self.buffer.point_at(self.here, at);
        }
        self.mark = self.walk(self.here.at as usize, 0, at, i32::MAX).1;
    }

    fn move_to(&mut self, at: usize, select: bool) {
        self.put_mark(at);
        if !select {
            self.anchor = self.at;
        }
        self.buffer.pause();
    }

    fn edit(&mut self, from: usize, to: usize, text: &[u8]) {
        // The marks must stay at real line starts. Nothing before `from` changes.
        let old = self.at as usize;
        self.put_mark(from);
        if self.top.at as usize > from {
            self.top = self.here;
        }
        self.message.clear();
        if self.buffer.replace(from, to, text) {
            self.put_mark(from + text.len());
            self.anchor = self.at;
        } else {
            self.put_mark(old);
            self.message.set(b"There is no room. A file can hold 256 KB at most.");
        }
        self.goal = -1;
    }

    fn step(&mut self, undo: bool) {
        let from = self.buffer.next_change(undo);
        self.put_mark(from);
        if self.top.at as usize > from {
            self.top = self.here;
        }
        let (start, end) = self.buffer.step(undo);
        self.anchor = start as u32;
        self.put_mark(end);
        self.goal = -1;
        self.message.clear();
    }

    /// Where the typing mark is, and how long the text is.
    fn place_in_words(&self, out: &mut Text<80>) {
        out.add(b"Line ");
        out.number(self.here.line as u64 + 1);
        out.add(b", column ");
        out.number(self.mark as u64 + 1);
        out.add(b"   ");
        out.grouped(self.buffer.len() as u64, 0);
        out.add(if self.buffer.len() == 1 { b" byte" } else { b" bytes" });
    }

    fn is_unsaved(&self) -> bool {
        !self.buffer.is_saved()
    }
}

// ---- Files ----

pub fn start(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.editors[slot as usize];
    me.buffer.clear();
    me.file = Id::NONE;
    me.version = 0;
    me.name.set(b"Untitled");
    me.message.clear();
    me.ask.close();
    me.picking = 0;
    me.closing = 0;
    me.go_to_start();
}

impl State {
    fn go_to_start(&mut self) {
        self.at = 0;
        self.anchor = 0;
        self.here = Point::TOP;
        self.mark = 0;
        self.top = Point::TOP;
        self.goal = -1;
        self.left = 0;
    }

    fn took(&mut self, files: &files::Files, id: Id) {
        self.file = id;
        self.name.set(files.name(id));
        self.version = match files.info(id) {
            Ok(info) => info.version,
            Err(_) => 0,
        };
    }
}

/// Shows a file. Comes back to its window if it is open already.
pub fn open_file(state: &mut Desktop, id: Id) {
    if let Err(error) = state.apps.files.allowed(ME, id, READ) {
        state.notice(error.text());
        return;
    }
    let slot = is_open(state, id);
    if slot != NONE {
        state.focus(slot);
        return;
    }
    let slot = state.open_window(App::Editor);
    if slot != NONE {
        load(state, slot, id);
    }
}

fn load(state: &mut Desktop, slot: u32, id: Id) {
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    me.go_to_start();
    match me.buffer.load(&apps.files, ME, id) {
        Ok(()) => me.took(&apps.files, id),
        Err(error) => me.message.set(error.text()),
    }
    if me.picking == 0 {
        state.window_mut(slot).scroll = 0;
    }
    state.settle_scroll(slot);
}

/// The files changed, perhaps this one too.
pub fn refresh(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    if me.picking != 0 {
        me.picker.refresh(&apps.files);
    }
    if !me.file.exists() {
        return;
    }
    if !apps.files.is_there(me.file) {
        me.file = Id::NONE;
        me.buffer.note_lost();
        me.message.set(b"The file was deleted. Save to keep this text.");
        return;
    }
    let name = apps.files.name(me.file);
    if !same(name, me.name.bytes()) {
        me.name.set(name);
    }
    let Ok(info) = apps.files.info(me.file) else { return };
    if info.version == me.version {
        return;
    }
    if me.is_unsaved() {
        me.message.set(b"Something else changed this file too.");
        return;
    }
    // Nothing of ours can get lost, so show what is in the file now.
    let (file, at) = (me.file, me.at);
    if let Err(error) = me.buffer.load(&apps.files, ME, file) {
        me.message.set(error.text());
        return;
    }
    me.version = info.version;
    let len = me.buffer.len() as u32;
    me.at = 0;
    me.here = Point::TOP;
    me.mark = 0;
    me.top = Point::TOP;
    let mut at = if at < len { at } else { len } as usize;
    // Not in the middle of a letter.
    while at > 0 && at < len as usize && chos_shell::text::is_middle(me.buffer.byte(at)) {
        at -= 1;
    }
    me.move_to(at, false);
}

fn pick(state: &mut Desktop, slot: u32, saving: bool) {
    let scroll = state.window(slot).scroll;
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    let mut folder = Id::NONE;
    if me.file.exists() {
        folder = apps.files.parent(me.file).unwrap_or(Id::NONE);
    }
    if !folder.exists() {
        folder = apps.files.find(ME, apps.home, b"Documents").unwrap_or(apps.home);
    }
    let name: &[u8] = if !saving {
        b""
    } else if me.file.exists() {
        me.name.bytes()
    } else {
        b"Untitled.txt"
    };
    me.message.clear();
    me.picker.open(&apps.files, folder, apps.home, saving, name);
    me.picking = 1 + saving as u32;
    me.kept_scroll = scroll;
    state.window_mut(slot).scroll = 0;
}

fn stop_picking(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.editors[slot as usize];
    me.picking = 0;
    let scroll = me.kept_scroll;
    state.window_mut(slot).scroll = scroll;
}

/// Nothing closes after all.
fn stay(state: &mut Desktop, slot: u32) {
    state.apps.editors[slot as usize].closing = 0;
    state.leaving = 0;
}

fn save(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    if !me.file.exists() {
        pick(state, slot, true);
        return;
    }
    let version = match apps.files.info(me.file) {
        Ok(info) => info.version,
        Err(_) => 0,
    };
    if version != me.version {
        me.ask.open(CHANGED);
        return;
    }
    write(state, slot);
}

/// Puts the text in the file, and closes the window if that was the plan.
fn write(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    let result = put_in_file(&mut apps.files, me);
    match result {
        Ok(()) => {
            let id = me.file;
            me.took(&apps.files, id);
            me.buffer.note_saved();
            me.message.set(b"Saved in memory. Shutting down erases all files.");
        }
        Err(error) => {
            me.message.set(error.text());
            stay(state, slot);
            return;
        }
    }
    if state.apps.editors[slot as usize].closing != 0 {
        state.close(slot);
        if state.leaving != 0 {
            state.leave();
        }
    }
}

/// Checks that the text may go in a file and fits. The old text in there only goes away if
/// that is sure.
fn can_put(files: &files::Files, me: &State, file: Id) -> Result<(), Error> {
    files.allowed(ME, file, files::WRITE)?;
    let old = files.info(file)?.size as usize;
    if files.fits(me.buffer.len(), old) { Ok(()) } else { Err(Error::DiskFull) }
}

fn put_in_file(files: &mut files::Files, me: &State) -> Result<(), Error> {
    can_put(files, me, me.file)?;
    let (first, second) = me.buffer.parts();
    files.cut_to(ME, me.file, 0)?;
    files.write(ME, me.file, 0, first)?;
    files.write(ME, me.file, first.len(), second)
}

/// A file was chosen in the picker. `replace` means that replacing it was agreed to.
fn picked(state: &mut Desktop, slot: u32, replace: bool) {
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    let saving = me.picking == 2;
    let folder = me.picker.folder();
    let mut path = Text::<PATH_TEXT>::new();
    if saving {
        with_ending(me.picker.name(), &mut path);
    } else {
        path.set(me.picker.name());
    }
    let place = match apps.files.locate(ME, folder, path.bytes()) {
        Ok(place) => place,
        Err(error) => return me.picker.complain(error.text()),
    };
    let other = is_open(state, place.found);
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    if place.found.exists() && apps.files.is_folder(place.found) {
        me.picker.enter(&apps.files, place.found);
        return;
    }
    if !saving {
        if !place.found.exists() {
            me.picker.complain(b"There is no file with that name here.");
            return;
        }
        let id = place.found;
        // A window that was never used takes the file itself.
        let unused = !me.file.exists() && me.buffer.is_empty() && !me.is_unsaved();
        stop_picking(state, slot);
        if unused && other == NONE {
            match state.apps.files.allowed(ME, id, READ) {
                Ok(()) => load(state, slot, id),
                Err(error) => state.apps.editors[slot as usize].message.set(error.text()),
            }
        } else {
            open_file(state, id);
        }
        return;
    }
    let mut file = place.found;
    if file.exists() {
        // Find out what is in the way before letting go of the file this text came from.
        if other != NONE && other != slot {
            return me.picker.complain(b"That file is open in another window. Close that first.");
        }
        if let Err(error) = can_put(&apps.files, me, file) {
            return me.picker.complain(error.text());
        }
        let newer = !matches!(apps.files.info(file), Ok(info) if info.version == me.version);
        if (file != me.file || newer) && !replace {
            me.ask.open(EXISTS);
            return;
        }
    }
    if !file.exists() {
        if !apps.files.fits(me.buffer.len(), 0) {
            return me.picker.complain(Error::DiskFull.text());
        }
        match apps.files.create(ME, place.folder, place.name(path.bytes()), FILE) {
            Ok(id) => file = id,
            Err(error) => return me.picker.complain(error.text()),
        }
    }
    me.file = file;
    stop_picking(state, slot);
    write(state, slot);
}

/// The window that shows a file, or [`NONE`].
fn is_open(state: &Desktop, id: Id) -> u32 {
    let mut slot = 0;
    while slot < WINDOWS {
        let window = &state.windows[slot];
        if window.open != 0
            && matches!(window.app, App::Editor)
            && id.exists()
            && state.apps.editors[slot].file == id
        {
            return slot as u32;
        }
        slot += 1;
    }
    NONE
}

// ---- Closing ----

pub fn is_unsaved(state: &Desktop, slot: u32) -> bool {
    state.apps.editors[slot as usize].is_unsaved()
}

/// True while a question or the choice of a file is in the way.
pub fn is_asking(state: &Desktop, slot: u32) -> bool {
    let me = &state.apps.editors[slot as usize];
    me.ask.is_open() || me.picking != 0
}

pub fn may_close(state: &mut Desktop, slot: u32) -> bool {
    if !is_unsaved(state, slot) {
        return true;
    }
    if state.apps.editors[slot as usize].picking != 0 {
        stop_picking(state, slot);
    }
    state.focus(slot);
    state.apps.editors[slot as usize].ask.open(CLOSE);
    false
}

fn answered(state: &mut Desktop, slot: u32, about: u32, answer: u32) {
    state.apps.editors[slot as usize].ask.close();
    match about {
        CLOSE if answer == 0 => {
            state.apps.editors[slot as usize].closing = 1;
            save(state, slot);
        }
        CLOSE if answer == 1 => {
            state.close(slot);
            if state.leaving != 0 {
                state.leave();
            }
        }
        CHANGED if answer == 0 => write(state, slot),
        EXISTS if answer == 0 => picked(state, slot, true),
        // Still choosing a name, so the plan to close stands.
        EXISTS => {}
        _ => stay(state, slot),
    }
}

// ---- What can be done ----

pub fn menu(state: &Desktop, slot: u32) -> &'static [Action] {
    let me = &state.apps.editors[slot as usize];
    if me.picking != 0 || me.ask.is_open() { &[] } else { &MENU }
}

pub fn can(state: &Desktop, slot: u32, action: Action) -> bool {
    let me = &state.apps.editors[slot as usize];
    match action {
        Action::New | Action::Open | Action::SaveAs => true,
        Action::Save => me.is_unsaved() || !me.file.exists(),
        Action::Undo => me.buffer.can_undo(),
        Action::Redo => me.buffer.can_redo(),
        Action::Cut | Action::Copy | Action::Delete => me.at != me.anchor,
        Action::Paste => !state.apps.clipboard.text().is_empty(),
        Action::SelectAll => !me.buffer.is_empty(),
        _ => false,
    }
}

pub fn perform(state: &mut Desktop, slot: u32, action: Action) {
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    let (from, to) = me.selection();
    match action {
        Action::New => {
            state.open_window(App::Editor);
            return;
        }
        Action::Open => return pick(state, slot, false),
        Action::Save => return save(state, slot),
        Action::SaveAs => return pick(state, slot, true),
        Action::Undo => me.step(true),
        Action::Redo => me.step(false),
        Action::Cut | Action::Copy => {
            me.buffer.copy(from, to, apps.clipboard.buffer());
            apps.clipboard.keep(to - from);
            if matches!(action, Action::Cut) {
                me.edit(from, to, &[]);
            }
        }
        Action::Paste => me.edit(from, to, apps.clipboard.text()),
        Action::Delete => me.edit(from, to, &[]),
        Action::SelectAll => {
            me.anchor = 0;
            me.put_mark(me.buffer.len());
            // The view stays where it is.
            return;
        }
        _ => return,
    }
    show_mark(state, slot);
}

/// Scrolls until the typing mark can be seen.
fn show_mark(state: &mut Desktop, slot: u32) {
    let scale = state.scale();
    let [w, h] = state.metrics.cell(scale);
    let [left, top] = pads(scale);
    let room = max((apps::view(state, slot).w - 2 * left - scale.px(12)) / w, 4);
    let me = &mut state.apps.editors[slot as usize];
    let column = me.mark;
    if column < me.left {
        me.left = max(column - 4, 0);
    } else if column > me.left + room {
        me.left = column - room + 4;
    }
    let y = top + me.here.line as i32 * h;
    state.scroll_to(slot, Rect::new(0, y - top, 1, h + 2 * top));
}

// ---- Events ----

/// How many answers a question has.
const fn answers(about: u32) -> u32 {
    if about == CLOSE { 3 } else { 2 }
}

/// A button was pressed: in a question, in the list of files, or at the top.
fn pressed(state: &mut Desktop, slot: u32, id: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    if me.ask.is_open() {
        let about = me.ask.about;
        let answer = me.ask.answer(id, answers(about));
        if answer != NONE {
            answered(state, slot, about, answer);
        }
    } else if me.picking != 0 {
        let outcome = me.picker.press(&apps.files, id);
        come_out(state, slot, outcome);
    } else if id > 0 && id <= TOOLS.len() as u32 {
        apps_perform(state, slot, TOOLS[id as usize - 1]);
    }
}

pub fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let scale = state.scale();
    let area = state.body(slot);
    let body = Rect { x: 0, y: 0, ..area };
    let me = &mut state.apps.editors[slot as usize];
    if me.ask.is_open() {
        if matches!(input.act, Act::Key) {
            let about = me.ask.about;
            let answer = me.ask.key(input.code, answers(about));
            if answer != NONE {
                answered(state, slot, about, answer);
            }
        }
        return;
    }
    if me.picking != 0 {
        pick_event(state, slot, body, input);
        return;
    }
    let plan = plan(scale, body);
    match input.act {
        Act::Press => {
            if input.part == TEXT {
                press(state, slot, &plan, input);
            }
        }
        Act::Drag => {
            if input.part == TEXT {
                let at = place_at(state, slot, &plan, input);
                state.apps.editors[slot as usize].move_to(at, true);
                show_mark(state, slot);
            }
        }
        Act::Release => {}
        Act::Menu => {
            // A click outside the selection moves the typing mark there.
            let at = place_at(state, slot, &plan, input);
            let me = &mut state.apps.editors[slot as usize];
            let (from, to) = me.selection();
            if input.part == TEXT && (at < from || at > to) {
                me.move_to(at, false);
            }
        }
        Act::Char => {
            let mut bytes = [0u8; 4];
            let len = encode(input.code, &mut bytes);
            insert(state, slot, &bytes[..len]);
        }
        Act::Key => key_down(state, slot, input.code),
    }
}

fn apps_perform(state: &mut Desktop, slot: u32, action: Action) {
    if can(state, slot, action) {
        perform(state, slot, action);
    }
}

fn pick_event(state: &mut Desktop, slot: u32, body: Rect, input: &Input) {
    let scale = state.scale();
    let held = state.held;
    let apps = &mut state.apps;
    let me = &mut apps.editors[slot as usize];
    let outcome =
        me.picker.event(scale, &state.metrics, body, &apps.files, &mut apps.clipboard, held, input);
    let by_key = matches!(input.act, Act::Key) && matches!(outcome, Outcome::Nothing);
    come_out(state, slot, outcome);
    let me = &state.apps.editors[slot as usize];
    if by_key && me.picker.has_cursor() {
        let row = me.picker.cursor(scale);
        state.scroll_to(slot, row);
    }
}

/// Goes on with what came out of the list of files.
fn come_out(state: &mut Desktop, slot: u32, outcome: Outcome) {
    match outcome {
        Outcome::Cancelled => {
            stop_picking(state, slot);
            stay(state, slot);
        }
        Outcome::Chosen => picked(state, slot, false),
        Outcome::Nothing => {}
    }
}

/// The place in the text that is nearest to the mouse.
fn place_at(state: &Desktop, slot: u32, plan: &Plan, input: &Input) -> usize {
    let [w, h] = state.metrics.cell(state.scale());
    let [left, top] = pads(state.scale());
    let me = &state.apps.editors[slot as usize];
    let line = (input.y - plan.page.y - top).div_euclid(h);
    let line = limit(line, 0, me.buffer.last_line() as i32) as u32;
    let start = me.buffer.point_of_line(me.top, line).at as usize;
    let column = (input.x - left + w / 2).div_euclid(w) + me.left;
    me.place(start, column)
}

fn press(state: &mut Desktop, slot: u32, plan: &Plan, input: &Input) {
    let at = place_at(state, slot, plan, input);
    let select = state.held & SHIFT != 0;
    let me = &mut state.apps.editors[slot as usize];
    me.goal = -1;
    me.move_to(at, select);
    if input.code == 1 && at < me.buffer.len() && me.sort(at) == 1 {
        // A double click selects the whole word.
        let mut from = at;
        while from > 0 && me.sort(from - 1) == 1 {
            from -= 1;
        }
        let mut to = at;
        while to < me.buffer.len() && me.sort(to) == 1 {
            to += 1;
        }
        me.anchor = from as u32;
        me.move_to(to, true);
    }
}

fn insert(state: &mut Desktop, slot: u32, text: &[u8]) {
    let me = &mut state.apps.editors[slot as usize];
    let (from, to) = me.selection();
    me.edit(from, to, text);
    show_mark(state, slot);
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
    let (ctrl, shift) = (state.held & CTRL != 0, state.held & SHIFT != 0);
    let action = match code {
        A if ctrl => Action::SelectAll,
        C if ctrl => Action::Copy,
        N if ctrl => Action::New,
        O if ctrl => Action::Open,
        S if ctrl && shift => Action::SaveAs,
        S if ctrl => Action::Save,
        V if ctrl => Action::Paste,
        X if ctrl => Action::Cut,
        Y if ctrl => Action::Redo,
        Z if ctrl && shift => Action::Redo,
        Z if ctrl => Action::Undo,
        _ => Action::None,
    };
    if !matches!(action, Action::None) {
        apps_perform(state, slot, action);
        return;
    }
    match code {
        key::ENTER => return insert(state, slot, b"\n"),
        key::TAB => return insert(state, slot, b"\t"),
        _ => {}
    }

    let [_, h] = state.metrics.cell(state.scale());
    let page = max(apps::view(state, slot).h / h - 1, 1);
    let me = &mut state.apps.editors[slot as usize];
    let at = me.at as usize;
    let (from, to) = me.selection();
    if code == key::BACKSPACE || code == key::DELETE {
        let back = code == key::BACKSPACE;
        let (from, to) = match (from != to, back, ctrl) {
            (true, ..) => (from, to),
            (_, true, true) => (me.word_left(at), at),
            (_, true, false) => (back_one(me, at), at),
            (_, false, true) => (at, me.word_right(at)),
            (_, false, false) => (at, on_one(me, at)),
        };
        me.edit(from, to, &[]);
        show_mark(state, slot);
        return;
    }
    let rows = match code {
        key::UP => -1,
        key::DOWN => 1,
        key::PAGE_UP => -page,
        key::PAGE_DOWN => page,
        _ => 0,
    };
    if rows != 0 {
        let here = me.here;
        if me.goal < 0 {
            me.goal = me.mark;
        }
        let goal = me.goal;
        let line = limit(here.line as i32 + rows, 0, me.buffer.last_line() as i32) as u32;
        let target = if line == here.line {
            // No more lines that way, so go to the very end or start.
            if rows < 0 { 0 } else { me.buffer.len() }
        } else {
            let start = me.buffer.point_of_line(here, line).at as usize;
            me.place(start, goal)
        };
        me.move_to(target, shift);
        show_mark(state, slot);
        return;
    }
    let target = match code {
        key::LEFT if from != to && !shift && !ctrl => from,
        key::RIGHT if from != to && !shift && !ctrl => to,
        key::LEFT if ctrl => me.word_left(at),
        key::RIGHT if ctrl => me.word_right(at),
        key::LEFT => back_one(me, at),
        key::RIGHT => on_one(me, at),
        key::HOME if ctrl => 0,
        key::END if ctrl => me.buffer.len(),
        key::HOME => me.here.at as usize,
        key::END => me.line_end(at),
        _ => return,
    };
    me.goal = -1;
    me.move_to(target, shift);
    show_mark(state, slot);
}

/// One letter back or on. The two codes at the end of a Windows line count as one.
fn back_one(me: &State, at: usize) -> usize {
    let to = me.buffer.before(at);
    if to > 0 && me.buffer.byte(to) == b'\n' && me.buffer.byte(to - 1) == b'\r' {
        to - 1
    } else {
        to
    }
}

fn on_one(me: &State, at: usize) -> usize {
    if at < me.buffer.len() && me.buffer.byte(at) == b'\r' && me.is_end(at) {
        at + 2
    } else {
        me.buffer.after(at)
    }
}

// ---- Drawing ----

pub fn title(state: &Desktop, slot: u32, out: &mut Title) {
    let me = &state.apps.editors[slot as usize];
    if me.is_unsaved() {
        out.add(b"*");
    }
    out.add(me.name.bytes());
    out.add(b" - ");
    out.add(App::Editor.name().bytes());
}

pub fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.editors[slot as usize];
    let active = state.active == slot;
    let asking = me.ask.is_open();
    let mouse = p.mouse;
    if asking {
        p.mouse = AWAY;
    }
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        let mark = active && !asking && state.caret_on();
        let pressed = state.pressed_in(slot);
        me.picker.draw(p, &state.metrics, &state.apps.files, body, scroll, mark, pressed);
    } else {
        draw_text(state, slot, me, body, p);
    }
    if asking {
        p.mouse = mouse;
        let asked = question(me);
        let (title, text) = (asked.title.bytes(), asked.text.bytes());
        let buttons = &asked.buttons[..asked.count];
        me.ask.draw(p, body, title, text, buttons, state.pressed_in(slot));
    }
}

/// Everything that can be used now. A question or the list of files hides the rest.
fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let me = &state.apps.editors[slot as usize];
    let scale = state.scale();
    if me.ask.is_open() {
        let asked = question(me);
        let (title, text) = (asked.title.bytes(), asked.text.bytes());
        let buttons = &asked.buttons[..asked.count];
        return me.ask.parts(scale, body, title, text, buttons, ui);
    }
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        return me.picker.parts(scale, body, &state.apps.files, scroll, ui);
    }
    let plan = plan(scale, body);
    place::tools(state, slot, plan.tools, &TOOLS, 1, ui);
    let mut line = Text::<120>::new();
    if ui.reads() {
        // The line with the typing mark, as far as it fits.
        let mut at = me.here.at as usize;
        while !me.is_end(at) && line.room() > 0 {
            line.push(me.buffer.byte(at));
            at += 1;
        }
    }
    let page = Part::new(Widget::Document, TEXT, plan.page).with(OWN);
    ui.add_with(page, b"Text", line.bytes());
    let mut about = Text::<80>::new();
    if ui.reads() {
        me.place_in_words(&mut about);
    }
    let name: &[u8] = if me.message.is_empty() { b"Place" } else { me.message.bytes() };
    ui.add_with(Part::new(Widget::Note, FOOT, plan.foot).with(OWN), name, about.bytes());
}

struct Question {
    title: Text<120>,
    text: Words,
    buttons: [Words; 3],
    count: usize,
}

fn question(me: &State) -> Question {
    let mut title = Text::<120>::new();
    let (yes, text) = match me.ask.about {
        CLOSE => {
            title.add(b"Save changes to ");
            title.add(me.name.bytes());
            title.add(b"?");
            let text = words!("If you don't, your changes are lost.");
            let buttons = [words!("Save"), words!("Don't save"), words!("Cancel")];
            return Question { title, text, buttons, count: 3 };
        }
        CHANGED => {
            title.add(b"Replace the newer text?");
            (words!("Replace"), words!("Something else changed this file after it was opened."))
        }
        _ => {
            let mut name = Text::<PATH_TEXT>::new();
            with_ending(me.picker.name(), &mut name);
            title.add(b"Replace ");
            let mut from = name.len();
            while from > 0 && !is_separator(name.bytes()[from - 1]) {
                from -= 1;
            }
            title.add(&name.bytes()[from..]);
            title.add(b"?");
            (words!("Replace"), words!("There is already a file with that name."))
        }
    };
    Question { title, text, buttons: [yes, words!("Cancel"), words!("")], count: 2 }
}

fn draw_text(state: &Desktop, slot: u32, me: &State, body: Rect, p: &mut Painter) {
    let plan = plan(p.scale, body);
    let active = state.active == slot;
    let pressed = state.pressed_in(slot);
    place::tools(state, slot, plan.tools, &TOOLS, 1, &mut Ui::paint(p, pressed));
    let under = if me.ask.is_open() { Action::None } else { tool_under(state, &plan, p) };
    let (ink, line) = (p.colour(Role::Text), p.colour(Role::Outline));
    p.fill(plan.page, 0, p.colour(Role::Card));
    p.fill(Rect { h: 1, ..plan.page }, 0, line);

    let old = p.narrow(plan.page);
    let [w, h] = state.metrics.cell(p.scale);
    let [left, top] = pads(p.scale);
    let scroll = state.window(slot).scroll;
    let (from, to) = me.selection();
    let mut start = me.top.at as usize;
    let mut number = me.top.line;
    let mark_here = active && !me.ask.is_open();
    loop {
        let y = plan.page.y + top + number as i32 * h - scroll;
        if y >= plan.page.bottom() {
            break;
        }
        let row = Rect::new(plan.page.x + left, y, plan.page.w - left, h);
        let seen_to = draw_line(me, start, row, w, (from, to), ink, p);
        if mark_here && number == me.here.line {
            let x = row.x + (me.mark - me.left) * w;
            if x >= plan.page.x {
                let mark = Rect::new(x, y + p.px(1), p.px(2), h - p.px(2));
                p.mark_at(mark);
                if state.caret_on() {
                    p.fill(mark, 0, ink);
                }
            }
        }
        if number == me.buffer.last_line() || y + h >= plan.page.bottom() {
            break;
        }
        start = me.buffer.end_of_line(seen_to) + 1;
        number += 1;
    }
    p.widen(old);
    draw_foot(state, me, &plan, under, p);
}

/// The button that the mouse is on. Its name is shown below, because there may only be room
/// for its icon.
fn tool_under(state: &Desktop, plan: &Plan, p: &Painter) -> Action {
    let mut i = 0;
    while i < TOOLS.len() as u32 {
        if p.over(&place::tool(state, plan.tools, &TOOLS, i)) {
            return TOOLS[i as usize];
        }
        i += 1;
    }
    Action::None
}

/// Draws one line and returns how far it got: the end of the line, or of what is in view.
fn draw_line(
    me: &State,
    start: usize,
    row: Rect,
    w: i32,
    selected: (usize, usize),
    ink: u32,
    p: &mut Painter,
) -> usize {
    // Leave out what is behind other windows or outside the view.
    let seen = p.seen(&row);
    let nothing = seen.w <= 0 || seen.h <= 0;
    let first = me.left + max(seen.x - row.x, 0) / w;
    let end = if nothing { first } else { me.left + (seen.right() - row.x) / w + 1 };
    let (mut i, mut column) = me.walk(start, 0, me.buffer.len(), first - TAB);
    let mut cells = p.cells();
    let mut marked = [i32::MAX, i32::MIN];
    let len = me.buffer.len();
    while i < len && column < end {
        let letter = me.buffer.letter(i);
        let (from, to) = selected;
        let inside = i >= from && i < to;
        if letter.code == '\n' as u32 {
            // A little extra shows that the end of the line is selected too.
            if inside {
                marked = [marked[0].min(column), column + 1];
            }
            break;
        }
        let wide = State::wide(letter.code, column);
        if inside {
            marked = [marked[0].min(column), column + wide];
        }
        let mut k = 0;
        while k < wide {
            if column >= first && column < end {
                let blank = matches!(letter.code, 0x09 | 0x0d);
                p.put_cell(&mut cells, if blank { ' ' as u32 } else { letter.code });
            }
            column += 1;
            k += 1;
        }
        i += letter.len as usize;
    }
    if marked[0] < marked[1] && !nothing {
        let (from, to) = (max(marked[0], me.left) - me.left, marked[1] - me.left);
        let area = Rect { x: row.x + from * w, w: max(to - from, 0) * w, ..row };
        p.fill(area, 0, fade(p.look.accent(), 35));
    }
    p.draw_cells(&cells, row.x + (first - me.left) * w, row.y, ink);
    i
}

fn draw_foot(state: &Desktop, me: &State, plan: &Plan, under: Action, p: &mut Painter) {
    let foot = plan.foot;
    p.fill(foot, 0, p.colour(Role::Page));
    p.fill(Rect { h: 1, ..foot }, 0, p.colour(Role::Outline));
    let quiet = p.colour(Role::Quiet);
    let pad = p.px(12);
    let inside = Rect { x: foot.x + pad, w: foot.w - 2 * pad, ..foot };
    let mut right = Text::<80>::new();
    me.place_in_words(&mut right);
    p.text(Face::Caption, inside, Align::Right, right.bytes(), quiet);
    let left = if me.message.is_empty() { under.name(state).bytes() } else { me.message.bytes() };
    let room = Rect { w: inside.w - p.width(Face::Caption, right.bytes()) - pad, ..inside };
    p.text(Face::Caption, room, Align::Left, left, quiet);
}

pub fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
    let me = &state.apps.editors[slot as usize];
    me.buffer.check()?;
    let len = me.buffer.len() as u32;
    if me.at > len || me.anchor > len {
        return Err("the typing mark is outside the text");
    }
    if me.buffer.point_at(Point::TOP, me.at as usize) != me.here {
        return Err("an editor lost count of its lines");
    }
    // Counted slowly on purpose, to check the quick ways.
    let (mut i, mut column) = (me.here.at as usize, 0);
    while i < me.at as usize {
        let letter = me.buffer.letter(i);
        column += State::wide(letter.code, column);
        i += letter.len as usize;
    }
    if column != me.mark {
        return Err("an editor lost its column");
    }
    if me.file.exists() && is_open(state, me.file) != slot {
        return Err("two editors have the same file");
    }
    if me.buffer.point_of_line(Point::TOP, me.top.line) != me.top {
        return Err("an editor lost the first line in view");
    }
    if me.picking != 0 { me.picker.check() } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storm::Storm;

    /// Columns and words, which go through eight bytes at once, against the simplest way.
    #[test]
    fn columns_and_words_are_the_same_as_letter_by_letter() {
        // SAFETY: all zero bytes is a valid `State`, as its users rely on.
        let mut me: Box<State> = unsafe { Box::new_zeroed().assume_init() };
        let mut random = Storm::new(11);
        for _ in 0..300 {
            me.buffer.clear();
            let mut text = String::new();
            for _ in 0..random.below(30) {
                let piece =
                    ["x", " ", "\t", "\n", "\r\n", "\r", "\u{e9}", "\u{20ac}", "-", "_9", "~"]
                        [random.below(11) as usize];
                text.push_str(&piece.repeat(1 + random.below(30) as usize));
            }
            me.buffer.replace(0, 0, text.as_bytes());
            // Somewhere else, so that the gap is in the middle.
            let middle = random.below(text.len() as u32 + 1) as usize;
            let middle = (middle..).find(|&i| text.is_char_boundary(i)).unwrap();
            me.buffer.replace(middle, middle, b"ab");
            me.buffer.replace(middle, middle + 2, b"");

            let (len, starts) = (text.len(), text.char_indices().map(|(i, _)| i));
            for at in starts.chain([len]) {
                let wanted = random.below(200) as i32;
                let (mut i, mut column) = (at, 0);
                while i < len && column < wanted && text.as_bytes()[i] != b'\n' {
                    let letter = text[i..].chars().next().unwrap();
                    column += State::wide(letter as u32, column);
                    i += letter.len_utf8();
                }
                assert_eq!(me.walk(at, 0, len, wanted), (i, column), "{text:?} from {at}");

                let mut left = at;
                while left > 0 && me.sort(left - 1) == 0 {
                    left -= 1;
                }
                let kind = if left > 0 { me.sort(left - 1) } else { 0 };
                while left > 0 && me.sort(left - 1) == kind {
                    left -= 1;
                }
                let mut right = at;
                let kind = if at < len { me.sort(at) } else { 0 };
                while right < len && kind != 0 && me.sort(right) == kind {
                    right += 1;
                }
                while right < len && me.sort(right) == 0 {
                    right += 1;
                }
                assert_eq!(
                    (me.word_left(at), me.word_right(at)),
                    (left, right),
                    "{text:?} at {at}"
                );
            }
        }
    }
}
