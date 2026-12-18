//! ZIP Files: shows what is in a ZIP or tar file, unpacks it, and packs files into a new one.
//!
//! The work itself is done in [`chos_shell::pack`], which the Terminal uses too.

use chos_shell::clock;
use chos_shell::files::{Error, FILE, FOLDER, Id, NAME_MAX, PATH_TEXT};
use chos_shell::pack::{self, Aim, Kind, Packer, What};
use chos_shell::text::{Text, same_word};

use crate::apps::folders::{ending, free_name};
use crate::apps::{self, Act, App, Group, Input, ME, Program, Title};
use crate::control::{CHOSEN, MAIN, OFF, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, max, min};
use crate::icon::{self, Icon};
use crate::picker::{Outcome, Picker};
use crate::state::{State as Desktop, WINDOWS};
use crate::theme::Role;
use crate::tile;
use crate::words;
use crate::words::{Words, amount};

/// The most that is shown. More than this does not fit on the disk either.
const ROWS: usize = 256;
/// How much work is done in one go, in pieces of 32 bytes.
const WORK: u32 = 256;

/// One file or folder in the archive.
#[repr(C)]
struct Row {
    name: Text<PATH_TEXT>,
    size: u32,
    folder: u32,
    time: u64,
}

// What it is busy with.
const IDLE: u32 = 0;
const LISTING: u32 = 1;
const UNPACKING: u32 = 2;
const PACKING: u32 = 3;

/// What it remembers. There is only one window.
#[repr(C)]
pub struct State {
    job: u32,
    /// 1 if everything must be unpacked once the list is there.
    unpack_next: u32,
    archive: Id,
    /// What the archive was like when it was listed. See [`chos_shell::files::Info::version`].
    version: u64,
    count: u32,
    /// How many there were no places for.
    more: u32,
    files: u32,
    folders: u32,
    bytes: u64,
    /// The selected row, counted from 1, or zero.
    chosen: u32,
    /// Only the selected row is being unpacked.
    only_one: u32,
    /// Where the last files were unpacked to.
    folder: Id,
    /// How far it is, out of 100.
    share: u32,
    /// How many bytes there are to pack or unpack.
    total: u64,
    message: Text<200>,
    /// The first thing that went wrong.
    trouble: Text<160>,
    /// What to pack.
    sources: [Id; ROWS],
    source_count: u32,
    source_at: u32,
    picking: u32,
    picker: Picker,
    rows: [Row; ROWS],
    packer: Packer,
}

pub type Memory = State;

// The numbers of the parts.
const OPEN: u32 = 1;
const ALL: u32 = 2;
const ONE: u32 = 3;
const STOP: u32 = 4;
const PROGRESS: u32 = 5;
const LIST: u32 = 6;
const FOOT: u32 = 7;
const SHOW: u32 = 8;
const HINT: u32 = 9;
/// The rows come after this.
const FILES: u32 = 0x1_0000;

pub struct This;

impl Program for This {
    const APP: App = App::Archive;
    const NAME: Words = words!("ZIP Files");
    const WORDS: Words = words!("compress extract unpack pack unzip archive tar");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Zip;
    const SIZE: [i32; 2] = [640, 480];
    const SMALLEST: [i32; 2] = [380, 260];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = LIST;
    const OPENS: Words = words!("zip tar tgz gz");

    fn start(state: &mut Desktop, _slot: u32) {
        let me = &mut state.apps.archive;
        me.forget();
        me.picking = 0;
    }

    fn title(state: &Desktop, _slot: u32, out: &mut Title) {
        let name = state.apps.files.name(state.apps.archive.archive);
        if !name.is_empty() {
            out.add(name);
            out.add(b" - ");
        }
        out.add(Self::NAME.bytes());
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

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        let me = &state.apps.archive;
        if me.picking != 0 {
            me.picker.view(state.scale(), body)
        } else {
            plan(state.scale(), body).list
        }
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        let me = &state.apps.archive;
        if me.picking != 0 {
            me.picker.height(state.scale())
        } else {
            me.count as i32 * state.px(ROW)
        }
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let me = &state.apps.archive;
        me.picking != 0 && me.picker.field(state.scale(), state.body(slot)).contains(x, y)
    }

    fn is_busy(state: &Desktop, _slot: u32) -> bool {
        state.apps.archive.job != IDLE
    }

    fn work(state: &mut Desktop, _slot: u32) {
        work(state);
    }

    fn closed(state: &mut Desktop, _slot: u32) {
        let job = state.apps.archive.job;
        stop(state);
        if job == PACKING {
            state.notice(b"Packing was stopped, so there is no ZIP file.");
        } else if job == UNPACKING {
            state.notice(b"Unpacking was stopped. Some files are missing.");
        }
    }

    /// The list is made again if the archive is not what it was.
    fn refresh(state: &mut Desktop, _slot: u32) {
        let apps = &mut state.apps;
        let me = &mut apps.archive;
        if me.picking != 0 {
            me.picker.refresh(&apps.files);
        }
        if me.job != IDLE || !me.archive.exists() {
            return;
        }
        match apps.files.info(me.archive) {
            Ok(info) if apps.files.is_there(me.archive) => {
                if info.version != me.version {
                    let id = me.archive;
                    list(state, id, false);
                }
            }
            _ => {
                me.forget();
                me.message.set(b"The file is gone.");
            }
        }
    }

    fn open_file(state: &mut Desktop, id: Id) {
        show(state, id, false);
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.archive;
        if me.count as usize > ROWS || me.chosen > me.count || me.job > PACKING {
            return Err("ZIP Files shows too much");
        }
        if me.packer.is_busy() != (me.job != IDLE) {
            return Err("ZIP Files does not know if it is busy");
        }
        if me.picking != 0 { me.picker.check() } else { Ok(()) }
    }
}

impl State {
    /// Goes back to an empty window.
    fn forget(&mut self) {
        self.archive = Id::NONE;
        self.folder = Id::NONE;
        self.clear_list();
        self.message.clear();
    }

    fn clear_list(&mut self) {
        self.count = 0;
        self.more = 0;
        self.files = 0;
        self.folders = 0;
        self.bytes = 0;
        self.chosen = 0;
    }

    /// Adds what the packer has found to the list.
    fn add_row(&mut self) {
        let packer = &self.packer;
        if packer.is_folder != 0 {
            self.folders += 1;
        } else {
            self.files += 1;
            self.bytes += packer.length as u64;
        }
        if self.count as usize == ROWS {
            self.more += 1;
            return;
        }
        let row = &mut self.rows[self.count as usize];
        row.name.set(packer.name.bytes());
        row.size = packer.length;
        row.folder = packer.is_folder;
        row.time = packer.time;
        self.count += 1;
    }

    /// How large the selected row is, with everything that is in it.
    fn chosen_size(&self) -> u64 {
        let word = self.rows[self.chosen as usize - 1].name.bytes();
        let (mut sum, mut i) = (0, 0);
        while i < self.count as usize {
            if pack::is_called(self.rows[i].name.bytes(), word) {
                sum += self.rows[i].size as u64;
            }
            i += 1;
        }
        sum
    }

    fn note_trouble(&mut self, why: &[u8]) {
        if self.trouble.is_empty() {
            let name = self.packer.name.bytes();
            let room = 60;
            let mut end = if name.len() < room { name.len() } else { room };
            while end > 0 && end < name.len() && chos_shell::text::is_middle(name[end]) {
                end -= 1;
            }
            self.trouble.add(&name[..end]);
            self.trouble.add(if end < name.len() { b"\xe2\x80\xa6: " } else { b": " });
            self.trouble.add(why);
        }
    }

    /// Adds what was left out, if anything, to the message.
    fn add_trouble(&mut self) {
        let count = self.packer.troubles;
        if count > 0 {
            if !self.message.is_empty() {
                self.message.push(b' ');
            }
            self.message.number(count as u64);
            self.message.add(b" left out. ");
            self.message.add(self.trouble.bytes());
        }
    }
}

fn add_files(out: &mut Text<200>, count: u32) {
    out.grouped(count as u64, 0);
    out.add(if count == 1 { b" file" } else { b" files" });
}

// ---- Starting something ----

/// True if it can start with something else. If not, it says so.
fn is_free(state: &mut Desktop) -> bool {
    let free = state.apps.archive.job == IDLE;
    if !free {
        state.notice(b"ZIP Files is still busy. Wait for it, or stop it first.");
    }
    free
}

/// Opens the window. False if there is no room for it.
fn open_window(state: &mut Desktop) -> bool {
    // This goes back to the window if there is one.
    state.open(App::Archive);
    state.apps.archive.picking = 0;
    state.windows_of(App::Archive) > 0
}

/// Shows what is in an archive, and then unpacks it if that is wanted.
pub fn show(state: &mut Desktop, id: Id, unpack: bool) {
    if is_free(state) && open_window(state) {
        state.apps.archive.forget();
        list(state, id, unpack);
    }
}

fn scroll_up(state: &mut Desktop) {
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.window(slot).open != 0 && matches!(state.window(slot).app, App::Archive) {
            state.window_mut(slot).scroll = 0;
        }
        slot += 1;
    }
}

fn list(state: &mut Desktop, id: Id, unpack: bool) {
    scroll_up(state);
    let zone = state.apps.system.zone;
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    me.clear_list();
    me.message.clear();
    me.trouble.clear();
    me.unpack_next = unpack as u32;
    me.archive = id;
    me.version = apps.files.info(id).map_or(0, |info| info.version);
    match me.packer.open(&apps.files, ME, zone, id, apps.home, Aim::List, false) {
        Ok(()) => me.job = LISTING,
        Err(error) => me.message.set(error.text()),
    }
    me.share = 0;
}

/// Unpacks into a new folder next to the archive, called like it.
fn unpack(state: &mut Desktop, only_one: bool) {
    let zone = state.apps.system.zone;
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    if me.job != IDLE || me.count == 0 || only_one && me.chosen == 0 {
        return;
    }
    me.message.clear();
    me.trouble.clear();
    let name = apps.files.name(me.archive);
    let mut end = ending(name, false);
    // `work.tar.gz` has two endings.
    if end > 4 && same_word(&name[end - 4..end], b".tar") {
        end -= 4;
    }
    let mut folder_name = Text::<NAME_MAX>::new();
    let result = match apps.files.parent(me.archive) {
        Ok(parent) => {
            match free_name(&apps.files, parent, &name[..end], true, false, &mut folder_name) {
                Ok(()) => apps.files.create(ME, parent, folder_name.bytes(), FOLDER),
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    };
    let folder = match result {
        Ok(folder) => folder,
        Err(error) => return me.message.set(error.text()),
    };
    let aim = if only_one { Aim::Some } else { Aim::All };
    match me.packer.open(&apps.files, ME, zone, me.archive, folder, aim, false) {
        Ok(()) => {
            me.folder = folder;
            me.only_one = only_one as u32;
            me.total = if only_one { me.chosen_size() } else { me.bytes };
            me.job = UNPACKING;
            me.share = 0;
        }
        Err(error) => {
            let _ = apps.files.remove(ME, folder);
            me.message.set(error.text());
        }
    }
}

/// Gets ready to pack. Then come calls of [`add_source`] and one of [`make`]. False if it is
/// busy or cannot open.
pub fn start_packing(state: &mut Desktop) -> bool {
    if !is_free(state) || !open_window(state) {
        return false;
    }
    let me = &mut state.apps.archive;
    me.forget();
    me.trouble.clear();
    me.source_count = 0;
    me.source_at = 0;
    me.total = 0;
    true
}

pub fn add_source(state: &mut Desktop, id: Id) {
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    if me.source_count as usize == ROWS {
        return;
    }
    me.sources[me.source_count as usize] = id;
    me.source_count += 1;
    // How much there is to do.
    let mut at = id;
    while at.exists() {
        me.total += apps.files.info(at).map_or(0, |info| info.size as u64);
        let next = match apps.files.walk(ME, id, at, true) {
            Err(Error::NotAllowed) => apps.files.walk(ME, id, at, false),
            next => next,
        };
        at = next.unwrap_or(Id::NONE);
    }
}

/// Packs what was added into a new ZIP file in this folder.
pub fn make(state: &mut Desktop, folder: Id) {
    let zone = state.apps.system.zone;
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    // One thing gives the ZIP file its name, and several do that with the folder they are in.
    let from = if me.source_count == 1 { me.sources[0] } else { folder };
    let name = apps.files.windows_name(from);
    let end = ending(name, apps.files.is_folder(from));
    let mut wanted = Text::<NAME_MAX>::new();
    let room = NAME_MAX - 4;
    let mut end = if end < room { end } else { room };
    while end > 0 && end < name.len() && chos_shell::text::is_middle(name[end]) {
        end -= 1;
    }
    wanted.add(if end == 0 { b"Files" } else { &name[..end] });
    wanted.add(b".zip");
    let mut free = Text::<NAME_MAX>::new();
    let made = match free_name(&apps.files, folder, wanted.bytes(), false, false, &mut free) {
        Ok(()) => apps.files.create(ME, folder, free.bytes(), FILE),
        Err(error) => Err(error),
    };
    match made {
        Ok(id) => {
            me.archive = id;
            me.packer.make(ME, zone, id, Kind::Zip);
            me.job = PACKING;
            me.share = 0;
        }
        Err(error) => me.message.set(error.text()),
    }
}

// ---- Working ----

fn work(state: &mut Desktop) {
    let before = state.apps.archive.share;
    let mut spent = 0;
    while spent < WORK && state.apps.archive.job != IDLE {
        step(state);
        spent += state.apps.archive.packer.cost;
    }
    let me = &mut state.apps.archive;
    me.share = me.how_far();
    if me.share != before || me.job != UNPACKING && me.job != PACKING {
        state.changed = 1;
    }
}

impl State {
    fn how_far(&self) -> u32 {
        // Nothing to move means that it is as good as done.
        (self.packer.moved() * 100).checked_div(self.total).map_or(100, |share| share.min(100))
            as u32
    }
}

fn step(state: &mut Desktop) {
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    let step = me.packer.step(&mut apps.files);
    match step.what {
        What::Busy | What::Made => {}
        What::Wants => {
            if me.source_at == me.source_count {
                me.packer.end();
                return;
            }
            let id = me.sources[me.source_at as usize];
            me.source_at += 1;
            let mut name = Text::<NAME_MAX>::new();
            name.set(apps.files.name(id));
            me.packer.add(id, name.bytes());
        }
        What::Found => {
            if me.job == LISTING {
                me.add_row();
                me.packer.skip();
            } else if me.only_one != 0 && !me.is_wanted() {
                me.packer.skip();
            } else {
                me.packer.accept();
            }
        }
        What::Trouble => me.note_trouble(step.why),
        What::Failed => {
            let job = me.job;
            me.job = IDLE;
            me.message.set(step.why);
            if job == PACKING {
                me.archive = Id::NONE;
            } else if job == UNPACKING {
                drop_empty(state);
            }
            state.changed = 1;
        }
        What::Done => done(state),
    }
}

impl State {
    /// True if what was found is the selected row, or is in it.
    fn is_wanted(&self) -> bool {
        self.chosen != 0 && self.packer.is_called(self.rows[self.chosen as usize - 1].name.bytes())
    }
}

/// A folder that nothing was unpacked to is of no use.
fn drop_empty(state: &mut Desktop) {
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    // This only works for an empty one.
    if apps.files.remove(ME, me.folder).is_ok() {
        me.folder = Id::NONE;
    }
}

fn done(state: &mut Desktop) {
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    let job = me.job;
    me.job = IDLE;
    state.changed = 1;
    match job {
        LISTING => {
            me.add_trouble();
            if me.unpack_next != 0 {
                me.unpack_next = 0;
                unpack(state, false);
            }
        }
        UNPACKING => {
            // Nothing is in there if all of it had to be left out.
            let empty = apps.files.remove(ME, me.folder).is_ok();
            if empty {
                me.folder = Id::NONE;
                me.message.add(b"Nothing was unpacked.");
            } else {
                me.message.add(b"Unpacked ");
                add_files(&mut me.message, me.packer.files);
                me.message.add(b" to the folder ");
                me.message.add(apps.files.name(me.folder));
                me.message.push(b'.');
            }
            me.add_trouble();
            tell(state, if empty { b"Could not unpack".as_slice() } else { b"Unpacked" });
        }
        _ => {
            let size = apps.files.info(me.archive).map_or(0, |info| info.size);
            let mut message = Text::<200>::new();
            message.add(b"Packed ");
            add_files(&mut message, me.packer.files);
            message.add(b" into ");
            amount(size as u64, &mut message);
            // Very small files do not become smaller.
            if size as u64 + 1024 < me.packer.bytes {
                message.add(b" instead of ");
                amount(me.packer.bytes, &mut message);
            }
            message.push(b'.');
            me.message.set(message.bytes());
            me.add_trouble();
            tell(state, b"Packed");
            message.set(state.apps.archive.message.bytes());
            // Show what is in it now.
            let id = state.apps.archive.archive;
            list(state, id, false);
            state.apps.archive.message.set(message.bytes());
        }
    }
}

/// Tells the owner, who may be doing something else by now.
fn tell(state: &mut Desktop, what: &[u8]) {
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        let here = state.active == slot && state.window(slot).open != 0;
        if here && matches!(state.window(slot).app, App::Archive) {
            return; // It says so in the window, which is in use.
        }
        slot += 1;
    }
    let mut title = Text::<64>::new();
    title.add(what);
    title.push(b' ');
    title.add(state.apps.files.name(state.apps.archive.archive));
    let mut text = Text::<200>::new();
    text.set(state.apps.archive.message.bytes());
    state.notify(App::Archive, title.bytes(), text.bytes());
}

/// Stops, and leaves nothing that is only half there.
fn stop(state: &mut Desktop) {
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    let job = me.job;
    if job == IDLE {
        return;
    }
    me.packer.stop(&mut apps.files);
    me.job = IDLE;
    me.unpack_next = 0;
    if job == PACKING {
        me.archive = Id::NONE;
        me.message.set(b"Stopped. There is no ZIP file.");
    } else if job == UNPACKING {
        me.message.set(b"Stopped after ");
        add_files(&mut me.message, me.packer.files);
        me.message.push(b'.');
        drop_empty(state);
    } else {
        me.message.set(b"Stopped. This is not all of it.");
    }
}

// ---- Where things are ----

const ROW: i32 = 30;

struct Plan {
    top: Rect,
    head: Rect,
    list: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let top = Rect { h: scale.px(56), ..body };
    let head = Rect { y: top.bottom(), h: scale.px(28), ..body };
    // Up to three lines.
    let foot = scale.px(60);
    Plan {
        top,
        head,
        list: Rect::new(body.x, head.bottom(), body.w, max(body.h - top.h - head.h - foot, 0)),
        foot: Rect::new(body.x, body.bottom() - foot, body.w, foot),
    }
}

/// A place in the row of buttons, counted from the left side in pixels at 100%.
fn button(scale: Scale, top: Rect, x: i32, w: i32) -> Rect {
    let h = scale.px(32);
    Rect::new(top.x + scale.px(12 + x), top.y + (top.h - h) / 2, scale.px(w), h)
}

/// The columns: name, size and time.
fn columns(scale: Scale, row: Rect) -> [Rect; 3] {
    let left = row.x + scale.px(16);
    let right = row.right() - scale.px(20);
    // A narrow window has no room for the time.
    let time = if row.w >= scale.px(500) { scale.px(136) } else { 0 };
    let size = scale.px(84);
    let name = max(right - left - size - time, 0);
    [
        Rect { x: left, w: max(name - scale.px(8), 0), ..row },
        Rect { x: left + name, w: size - scale.px(16), ..row },
        Rect { x: left + name + size, w: time, ..row },
    ]
}

fn row_place(state: &Desktop, slot: u32, plan: &Plan, row: u32) -> Rect {
    let h = state.px(ROW);
    Rect { y: plan.list.y - state.window(slot).scroll + row as i32 * h, h, ..plan.list }
}

// ---- What there is ----

const EMPTY: Words = words!("Open a ZIP or tar file. To make one, right-click files in Files.");

/// The buttons at the top, or how far it is while it is busy.
fn controls(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.archive);
    if me.job != IDLE {
        let stop = button(scale, Rect { x: plan.top.right() - scale.px(104), ..plan.top }, 0, 80);
        let left = plan.top.x + scale.px(16);
        let area = Rect { x: left, w: stop.x - scale.px(16) - left, ..plan.top };
        let mut text = Text::<64>::new();
        say_progress(me, &mut text);
        ui.add(Part::new(Widget::Note, PROGRESS, area).with(OWN), text.bytes());
        ui.add(Part::new(Widget::Button, STOP, stop), words!("Stop"));
        return;
    }
    let open = Part::new(Widget::Button, OPEN, button(scale, plan.top, 0, 76));
    ui.add(open, words!("Open"));
    let none = me.count == 0;
    let all = Part::new(Widget::Button, ALL, button(scale, plan.top, 84, 108));
    ui.add(all.with(MAIN).when(none, OFF), words!("Unpack all"));
    let one = Part::new(Widget::Button, ONE, button(scale, plan.top, 200, 148));
    ui.add(one.when(me.chosen == 0, OFF), words!("Unpack this one"));
}

fn say_progress(me: &State, out: &mut Text<64>) {
    out.add(match me.job {
        LISTING => b"Looking at it".as_slice(),
        UNPACKING => b"Unpacking".as_slice(),
        _ => b"Packing".as_slice(),
    });
    if me.job != LISTING {
        out.add(b", ");
        out.number(me.share as u64);
        out.push(b'%');
    }
}

/// The line at the bottom: what happened last, or what there is.
fn say_foot(me: &State, out: &mut Text<200>) {
    if !me.message.is_empty() {
        out.add(me.message.bytes());
        return;
    }
    if !me.archive.exists() {
        return;
    }
    add_files(out, me.files);
    out.add(b" and ");
    out.number(me.folders as u64);
    out.add(if me.folders == 1 { b" folder, " } else { b" folders, " });
    amount(me.bytes, out);
    out.add(b" in all.");
    if me.more > 0 {
        out.add(b" The last ");
        out.number(me.more as u64);
        out.add(b" are not shown.");
    }
}

fn shows_folder(state: &Desktop) -> bool {
    let me = &state.apps.archive;
    me.job == IDLE && state.apps.files.is_there(me.folder)
}

fn foot_parts(state: &Desktop, plan: &Plan, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.archive;
    if me.archive.exists() || !me.message.is_empty() {
        let mut text = Text::<200>::new();
        if ui.reads() {
            say_foot(me, &mut text);
        }
        ui.add(Part::new(Widget::Note, FOOT, foot_place(state, plan)).with(OWN), text.bytes());
    }
    if shows_folder(state) {
        ui.add(Part::new(Widget::Button, SHOW, show_place(scale, plan)), words!("Show folder"));
    }
}

/// Where the line at the bottom is, next to the button if there is one.
fn foot_place(state: &Desktop, plan: &Plan) -> Rect {
    let scale = state.scale();
    let left = plan.foot.x + scale.px(16);
    let right = if shows_folder(state) { show_place(scale, plan).x } else { plan.foot.right() };
    Rect { x: left, w: right - scale.px(12) - left, ..plan.foot }
}

fn show_place(scale: Scale, plan: &Plan) -> Rect {
    let w = scale.px(112);
    let h = scale.px(32);
    Rect::new(plan.foot.right() - scale.px(12) - w, plan.foot.y + (plan.foot.h - h) / 2, w, h)
}

fn say_row(state: &Desktop, row: &Row, out: &mut Text<64>) {
    if row.folder != 0 {
        out.add(b"Folder");
    } else {
        amount(row.size as u64, out);
    }
    if row.time > 0 {
        out.add(b", ");
        clock::format(b"%d/%m/%Y %H:%M", row.time, state.apps.system.zone, out);
    }
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.archive);
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        return me.picker.parts(scale, body, &state.apps.files, scroll, ui);
    }
    let plan = plan(scale, body);
    controls(state, &plan, ui);
    if ui.open(Part::new(Widget::List, LIST, plan.list), words!("What is in it")) {
        let old = ui.narrow(plan.list, true);
        if me.count == 0 && me.job == IDLE && !me.archive.exists() {
            ui.add(Part::new(Widget::Note, HINT, hint_place(scale, &plan)).with(OWN), EMPTY);
        }
        let mut row = 0;
        while row < me.count && !ui.is_done() {
            let entry = &me.rows[row as usize];
            let mut about = Text::<64>::new();
            if ui.reads() {
                say_row(state, entry, &mut about);
            }
            let place = row_place(state, slot, &plan, row);
            let part = Part::new(Widget::Row, FILES + row, place);
            ui.add_with(part.when(me.chosen == row + 1, CHOSEN), entry.name.bytes(), about.bytes());
            row += 1;
        }
        ui.widen(old, true);
        ui.close();
    }
    foot_parts(state, &plan, ui);
}

fn hint_place(scale: Scale, plan: &Plan) -> Rect {
    let h = scale.px(60);
    let inside = Rect { x: plan.list.x + scale.px(16), w: plan.list.w - scale.px(32), ..plan.list };
    Rect { y: inside.y + max(min(scale.px(40), inside.h - h), 0), h, ..inside }
}

// ---- What can be done ----

fn pressed(state: &mut Desktop, slot: u32, id: u32) {
    let apps = &mut state.apps;
    if apps.archive.picking != 0 {
        let outcome = apps.archive.picker.press(&apps.files, id);
        return come_out(state, slot, outcome);
    }
    match id {
        OPEN => pick(state, slot),
        ALL => unpack(state, false),
        ONE => unpack(state, true),
        STOP => stop(state),
        SHOW => {
            let folder = apps.archive.folder;
            apps::open_thing(state, folder);
        }
        _ => {}
    }
}

fn pick(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let folder = apps.files.find(ME, apps.home, b"Downloads").unwrap_or(apps.home);
    apps.archive.picker.open(&apps.files, folder, apps.home, false, b"");
    apps.archive.picking = 1;
    let window = state.window_mut(slot);
    window.scroll = 0;
    window.focus = 0;
}

fn come_out(state: &mut Desktop, slot: u32, outcome: Outcome) {
    if matches!(outcome, Outcome::Nothing) {
        return;
    }
    let apps = &mut state.apps;
    let me = &mut apps.archive;
    if matches!(outcome, Outcome::Chosen) {
        match apps.files.find(ME, me.picker.folder(), me.picker.name()) {
            Ok(id) if apps.files.is_folder(id) => return me.picker.enter(&apps.files, id),
            Ok(id) => {
                me.picking = 0;
                me.forget();
                list(state, id, false);
            }
            Err(error) => return me.picker.complain(error.text()),
        }
    }
    state.apps.archive.picking = 0;
    let window = state.window_mut(slot);
    window.scroll = 0;
    window.focus = 0;
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    if state.apps.archive.picking != 0 {
        return pick_event(state, slot, input);
    }
    match input.act {
        Act::Press | Act::Menu => {
            let row = input.part.wrapping_sub(FILES);
            let me = &mut state.apps.archive;
            if row < me.count {
                me.chosen = row + 1;
                if input.code == 1 && matches!(input.act, Act::Press) {
                    unpack(state, true);
                }
            } else if input.part == LIST {
                me.chosen = 0;
            }
        }
        Act::Key => key_down(state, slot, input.code),
        _ => {}
    }
}

fn pick_event(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, held) = (state.scale(), state.held);
    let body = Rect { x: 0, y: 0, ..state.body(slot) };
    let apps = &mut state.apps;
    let picker = &mut apps.archive.picker;
    let outcome =
        picker.event(scale, &state.metrics, body, &apps.files, &mut apps.clipboard, held, input);
    let by_key = matches!(input.act, Act::Key) && matches!(outcome, Outcome::Nothing);
    if by_key && picker.has_cursor() {
        let row = picker.cursor(scale);
        state.scroll_to(slot, row);
    }
    come_out(state, slot, outcome);
}

fn key_down(state: &mut Desktop, slot: u32, code: u32) {
    let h = state.px(ROW);
    let page = max(plan(state.scale(), state.body(slot)).list.h / h - 1, 1) as u32;
    let me = &mut state.apps.archive;
    let (at, last) = (me.chosen, me.count);
    let next = match code {
        key::ENTER => return unpack(state, at != 0),
        key::ESCAPE if me.job != IDLE => return stop(state),
        key::UP => at.saturating_sub(1),
        key::DOWN => at + 1,
        key::PAGE_UP => at.saturating_sub(page),
        key::PAGE_DOWN => at + page,
        key::HOME => 1,
        key::END => last,
        _ => return,
    };
    if last == 0 {
        return;
    }
    me.chosen = next.clamp(1, last);
    let row = me.chosen as i32 - 1;
    state.scroll_to(slot, Rect::new(0, row * h, 1, h));
}

// ---- Drawing ----

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.archive;
    let pressed = state.pressed_in(slot);
    if me.picking != 0 {
        let mark = state.active == slot && state.caret_on();
        let scroll = state.window(slot).scroll;
        me.picker.draw(p, &state.metrics, &state.apps.files, body, scroll, mark, pressed);
        return;
    }
    let plan = plan(p.scale, body);
    let (quiet, line) = (p.colour(Role::Quiet), p.colour(Role::Outline));
    controls(state, &plan, &mut Ui::paint(p, pressed));
    if me.job != IDLE {
        draw_progress(state, &plan, p);
    }
    p.fill(Rect { h: 1, ..plan.head }, 0, line);
    let [name, size, time] = columns(p.scale, plan.head);
    p.text(Face::Caption, name, Align::Left, words!("Name"), quiet);
    p.text(Face::Caption, size, Align::Right, words!("Size"), quiet);
    if time.w > 0 {
        p.text(Face::Caption, time, Align::Left, words!("Changed"), quiet);
    }
    let old = p.narrow(plan.list);
    draw_rows(state, slot, &plan, p);
    p.widen(old);
    draw_foot(state, slot, &plan, p);
}

fn draw_progress(state: &Desktop, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.archive;
    let left = plan.top.x + p.px(16);
    let area = Rect { x: left, w: plan.top.right() - p.px(120) - left, ..plan.top };
    let mut text = Text::<64>::new();
    say_progress(me, &mut text);
    let words = Rect { y: area.y + p.px(8), h: p.px(20), ..area };
    p.text(Face::Body, words, Align::Left, text.bytes(), p.colour(Role::Text));
    let bar = Rect { y: words.bottom() + p.px(8), h: p.px(6), ..area };
    p.fill(bar, p.px(3), p.colour(Role::Control));
    let done = (bar.w as i64 * me.share as i64 / 100) as i32;
    if done > 0 {
        p.fill(Rect { w: max(done, bar.h), ..bar }, p.px(3), p.look.accent());
    }
}

fn draw_rows(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.archive;
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    if me.count == 0 && me.job == IDLE && !me.archive.exists() {
        let place = hint_place(p.scale, plan);
        let half = Rect { h: place.h / 2, ..place };
        // Two lines, so that it fits in a narrow window.
        let text = EMPTY.bytes();
        p.text(Face::Body, half, Align::Middle, &text[..HALF], quiet);
        let rest = Rect { y: half.bottom(), ..half };
        p.text(Face::Body, rest, Align::Middle, &text[HALF + 1..], quiet);
    }
    let h = p.px(ROW);
    let mut row = (state.window(slot).scroll / h) as u32;
    while row < me.count {
        let place = row_place(state, slot, plan, row);
        if place.y >= plan.list.bottom() {
            break;
        }
        let entry = &me.rows[row as usize];
        row += 1;
        if p.hidden(&place) {
            continue;
        }
        let back = Rect { x: place.x + p.px(6), w: place.w - p.px(20), ..place }.inset(1);
        p.row(back, me.chosen == row, state.active == slot);
        let [name, size, time] = columns(p.scale, place);
        let picture = Rect::new(name.x, name.y + (h - p.px(16)) / 2, p.px(16), p.px(16));
        let kind = apps::thing_icon(entry.name.bytes(), entry.folder != 0);
        icon::picture(p, kind, picture);
        let left = name.x + p.px(24);
        let name = Rect { x: left, w: name.right() - left, ..name };
        p.text(Face::Body, name, Align::Left, entry.name.bytes(), ink);
        let mut text = Text::<64>::new();
        if entry.folder == 0 {
            amount(entry.size as u64, &mut text);
            p.text(Face::Body, size, Align::Right, text.bytes(), quiet);
        }
        if time.w > 0 && entry.time > 0 {
            text.clear();
            clock::format(b"%d/%m/%Y %H:%M", entry.time, state.apps.system.zone, &mut text);
            p.text(Face::Body, time, Align::Left, text.bytes(), quiet);
        }
    }
}

/// Where the first sentence of [`EMPTY`] ends.
const HALF: usize = 23;

fn draw_foot(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    p.fill(Rect { h: 1, ..plan.foot }, 0, p.colour(Role::Outline));
    foot_parts(state, plan, &mut Ui::paint(p, state.pressed_in(slot)));
    let area = foot_place(state, plan);
    let mut text = Text::<200>::new();
    say_foot(&state.apps.archive, &mut text);
    // In the middle, however many lines it needs.
    let h = p.px(17);
    let lines = tile::lines(p, Face::Caption, area.w, 3, text.bytes());
    let first = Rect { y: area.y + (area.h - lines * h) / 2, h, ..area };
    tile::wrapped(p, Face::Caption, first, 3, text.bytes(), p.colour(Role::Quiet));
}
