//! Files: looks into folders, and copies, moves, renames and deletes what is there.

use chos_shell::clock;
use chos_shell::files::{
    BLOCK, BLOCKS, ENTRIES, Error, FILE, FOLDER, Files, Id, NAME_MAX, PATH_TEXT, Style,
};
use chos_shell::text::{Text, is_middle, is_separator, lower, same, same_word};

use crate::apps::{self, Act, App, Group, Input, ME, Program, Title, archive, terminal};
use crate::ask::Ask;
use crate::clipboard::{COPIED_FILES, CUT_FILES};
use crate::control::{CHOSEN, OFF, OWN, PASS, Part, Ui, Widget};
use crate::draw::{AWAY, Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::geom::{Rect, Scale, max, min};
use crate::icon::{self, Icon};
use crate::listing::Listing;
use crate::place::{self, Action};
use crate::state::{ALT, CTRL, NONE, SHIFT, State as Desktop, WINDOWS};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::{Words, amount};

/// How many places Back can return to.
const STEPS: usize = 16;

/// What the text box is for.
const PATH: u32 = 1;
const NAME: u32 = 2;

/// The questions it can ask.
const DELETE: u32 = 1;
const EMPTY: u32 = 2;

// The numbers of the parts. Buttons come first, from 1.
const ARROWS: u32 = 20;
const PLACES: u32 = 30;
const PATH_BAR: u32 = 50;
const FIELD: u32 = 51;
const LIST: u32 = 52;
const FOOT: u32 = 53;
/// The rows of the list come after this.
const FILES: u32 = 0x1_0000;

pub type Memory = [State; WINDOWS];

pub struct This;

impl Program for This {
    const APP: App = App::Files;
    const NAME: Words = words!("Files");
    const WORDS: Words = words!("explorer folders documents recycle bin");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::Files;
    const SIZE: [i32; 2] = [880, 540];
    const SMALLEST: [i32; 2] = [420, 260];
    const MEMORY: usize = size_of::<State>();
    const ON_DESKTOP: bool = true;
    const ON_BAR: bool = true;
    const ON_START: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = LIST;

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

    /// Tab takes over a name that is being typed.
    fn takes_tab(state: &Desktop, slot: u32) -> bool {
        state.apps.folders[slot as usize].editing != 0
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        plan(state.scale(), body).list
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        height(state, slot)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        is_text(state, slot, x, y)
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

    fn is_asking(state: &Desktop, slot: u32) -> bool {
        state.apps.folders[slot as usize].ask.is_open()
    }

    /// Shutting down never waits for what is asked here.
    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn refresh(state: &mut Desktop, slot: u32) {
        refresh(state, slot);
    }

    fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
        check(state, slot)
    }
}

#[repr(C)]
pub struct State {
    pub list: Listing,
    /// The selected entries, each in the place with its own number. An entry only
    /// counts if it is also in the list.
    selected: [Id; ENTRIES],
    /// Where the arrow keys move from.
    cursor: Id,
    /// Where a selection with Shift starts.
    anchor: Id,
    /// The folders shown before and after this one. [`Id::NONE`] is the bin.
    history: [Id; STEPS],
    history_len: u32,
    history_at: u32,
    /// [`PATH`], [`NAME`], or zero if nothing is being typed.
    editing: u32,
    renaming: Id,
    field: Field,
    ask: Ask,
    /// The result of the last thing that was done, if it is worth telling.
    message: Text<120>,
}

static TOOLS: [Action; 7] = [
    Action::NewFolder,
    Action::NewFile,
    Action::Cut,
    Action::Copy,
    Action::Paste,
    Action::Rename,
    Action::Delete,
];
static BIN_TOOLS: [Action; 3] = [Action::PutBack, Action::DeleteForGood, Action::EmptyBin];
const BACK_AND_UP: [Action; 3] = [Action::Back, Action::Forward, Action::Up];

/// The places on the left side: a name to show, a path and an icon.
struct Side {
    name: Words,
    path: Words,
    icon: Icon,
}

const HERE: usize = 9;
/// The first of them that is not one of the owner's own folders.
const DRIVE: u32 = 7;
const SIDES: [Side; HERE] = [
    Side { name: words!("Home"), path: words!("."), icon: Icon::Home },
    Side { name: words!("Desktop"), path: words!("Desktop"), icon: Icon::Computer },
    Side { name: words!("Documents"), path: words!("Documents"), icon: Icon::Page },
    Side { name: words!("Downloads"), path: words!("Downloads"), icon: Icon::Download },
    Side { name: words!("Music"), path: words!("Music"), icon: Icon::Note },
    Side { name: words!("Pictures"), path: words!("Pictures"), icon: Icon::Picture },
    Side { name: words!("Videos"), path: words!("Videos"), icon: Icon::Film },
    Side { name: words!("This PC (C:)"), path: words!("/"), icon: Icon::Drive },
    // Not a path, because the bin is not in the tree.
    Side { name: words!("Recycle Bin"), path: words!(""), icon: Icon::Bin },
];

// ---- Where things are ----

pub const ROW: i32 = 30;

/// The parts of the window.
struct Plan {
    arrows: Rect,
    path: Rect,
    tools: Rect,
    side: Rect,
    head: Rect,
    list: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let pad = scale.px(8);
    let (nav, tools, head, foot) = (scale.px(44), scale.px(40), scale.px(28), scale.px(26));
    let side = if body.w >= scale.px(600) { scale.px(176) } else { 0 };
    let arrows = Rect::new(body.x + pad, body.y + scale.px(6), 3 * scale.px(36), scale.px(32));
    let path_x = arrows.right() + pad;
    let top = body.y + nav + tools;
    let rest = max(body.h - nav - tools - foot, 0);
    let (x, w) = (body.x + side, body.w - side);
    let head = min(head, rest);
    Plan {
        arrows,
        path: Rect { x: path_x, w: body.right() - pad - path_x, ..arrows },
        tools: Rect::new(body.x + pad, body.y + nav, body.w - 2 * pad, tools - scale.px(6)),
        side: Rect::new(body.x, top, side, rest),
        head: Rect::new(x, top, w, head),
        list: Rect::new(x, top + head, w, rest - head),
        foot: Rect::new(body.x, body.bottom() - foot, body.w, foot),
    }
}

fn arrow(scale: Scale, plan: &Plan, number: u32) -> Rect {
    let w = scale.px(36);
    Rect { x: plan.arrows.x + number as i32 * w, w: w - scale.px(4), ..plan.arrows }
}

fn side_row(scale: Scale, plan: &Plan, number: u32) -> Rect {
    let (pad, h) = (scale.px(8), scale.px(32));
    let gap = if number >= DRIVE { scale.px(12) } else { 0 };
    let y = plan.side.y + scale.px(4) + gap + number as i32 * h;
    Rect::new(plan.side.x + pad, y, plan.side.w - 2 * pad, h - scale.px(2))
}

/// The columns of the list: name, date, kind and size. A narrow list leaves some out.
fn columns(scale: Scale, row: Rect) -> [Rect; 4] {
    let w = row.w;
    let size = if w >= scale.px(330) { scale.px(84) } else { 0 };
    let date = if w >= scale.px(470) { scale.px(146) } else { 0 };
    let kind = if w >= scale.px(600) { scale.px(104) } else { 0 };
    let left = row.x + scale.px(12);
    let name = max(row.right() - left - size - date - kind - scale.px(16), 0);
    let at = |x: i32, w: i32| Rect { x, w: max(w - scale.px(10), 0), ..row };
    let after = left + name;
    [
        Rect { x: left, w: max(name - scale.px(8), 0), ..row },
        at(after, date),
        at(after + date, kind),
        at(after + date + kind, size),
    ]
}

/// The place of a name while it is being changed.
fn name_box(scale: Scale, list: Rect, scroll: i32, row: u32) -> Rect {
    let h = scale.px(ROW);
    let line = Rect { y: list.y - scroll + row as i32 * h, h, ..list };
    let [name, ..] = columns(scale, line);
    let left = name.x + scale.px(22);
    Rect { x: left, w: max(name.right() - left, scale.px(60)), ..line }.inset(scale.px(2))
}

pub fn height(state: &Desktop, slot: u32) -> i32 {
    let rows = state.apps.folders[slot as usize].list.count as i32;
    // A little room at the end, to click on nothing.
    rows * state.px(ROW) + if rows > 0 { state.px(20) } else { 0 }
}

// ---- Looking at a folder ----

pub fn start(state: &mut Desktop, slot: u32) {
    let home = state.apps.home;
    let me = &mut state.apps.folders[slot as usize];
    me.history_len = 0;
    me.history_at = 0;
    show(state, slot, home);
}

/// Shows a folder, or the Recycle Bin for [`Id::NONE`], and remembers it for Back.
pub fn show(state: &mut Desktop, slot: u32, folder: Id) {
    let me = &mut state.apps.folders[slot as usize];
    let at = me.history_at as usize;
    if me.history_len == 0 {
        me.history[0] = folder;
        me.history_len = 1;
        me.history_at = 0;
    } else if me.history[at] != folder {
        let mut next = at + 1;
        if next == STEPS {
            // Forget the oldest one.
            let mut i = 1;
            while i < STEPS {
                me.history[i - 1] = me.history[i];
                i += 1;
            }
            next -= 1;
        }
        me.history[next] = folder;
        me.history_at = next as u32;
        me.history_len = next as u32 + 1;
    }
    look(state, slot, folder);
}

fn look(state: &mut Desktop, slot: u32, folder: Id) {
    let me = &mut state.apps.folders[slot as usize];
    me.list.folder = folder;
    me.list.bin = !folder.exists() as u32;
    me.cursor = Id::NONE;
    me.anchor = Id::NONE;
    me.editing = 0;
    me.renaming = Id::NONE;
    me.ask.close();
    me.message.clear();
    me.select_none();
    state.window_mut(slot).scroll = 0;
    refresh(state, slot);
}

/// Looks at the folder again, because the files changed.
pub fn refresh(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    if let Err(error) = me.list.refresh(&apps.files) {
        // It is gone, or closed to us. Show home, unless that is the one.
        let home = me.list.folder != apps.home && apps.files.is_there(apps.home);
        me.list.folder = if home { apps.home } else { Id::TOP };
        let _ = me.list.refresh(&apps.files);
        me.message.set(error.text());
        me.editing = 0;
    }
    // A question about things that are no longer here has no answer.
    let nothing = if me.ask.about == EMPTY { me.list.count == 0 } else { me.chosen().0 == 0 };
    if nothing {
        me.ask.close();
    }
    if me.list.find(me.renaming) == NONE {
        me.renaming = Id::NONE;
        if me.editing == NAME {
            me.editing = 0;
        }
    }
    if me.list.find(me.cursor) == NONE {
        me.cursor = Id::NONE;
    }
}

pub fn title(state: &Desktop, slot: u32, out: &mut Title) {
    let me = &state.apps.folders[slot as usize];
    let folder = me.list.folder;
    if me.list.bin != 0 {
        out.add(b"Recycle Bin");
    } else if folder == Id::TOP {
        out.add(b"This PC (C:)");
    } else if folder == state.apps.home {
        out.add(b"Home");
    } else {
        out.add(state.apps.files.windows_name(folder));
    }
}

impl State {
    fn is_selected(&self, id: Id) -> bool {
        id.exists() && self.selected[id.number() as usize] == id
    }

    fn select(&mut self, id: Id, on: bool) {
        if id.exists() {
            self.selected[id.number() as usize] = if on { id } else { Id::NONE };
        }
    }

    fn select_none(&mut self) {
        let mut i = 0;
        while i < ENTRIES {
            self.selected[i] = Id::NONE;
            i += 1;
        }
    }

    fn select_all(&mut self) {
        let mut i = 0;
        while i < self.list.count {
            self.select(self.list.row(i), true);
            i += 1;
        }
    }

    fn select_only(&mut self, id: Id) {
        self.select_none();
        self.select(id, true);
        self.cursor = id;
        self.anchor = id;
    }

    /// The number of selected rows, and the last of them.
    fn chosen(&self) -> (u32, Id) {
        let (mut count, mut last, mut i) = (0, Id::NONE, 0);
        while i < self.list.count {
            let id = self.list.row(i);
            if self.is_selected(id) {
                count += 1;
                last = id;
            }
            i += 1;
        }
        (count, last)
    }

    /// The result of the last thing that was done, or what there is to see.
    fn in_words(&self, out: &mut Text<120>) {
        let chosen = self.chosen().0;
        if !self.message.is_empty() {
            out.add(self.message.bytes());
        } else if chosen > 0 {
            out.number(chosen as u64);
            out.add(b" selected");
        } else {
            out.number(self.list.count as u64);
            out.add(if self.list.count == 1 { b" item" } else { b" items" });
        }
    }

    /// Selects a row, the way a click or an arrow key does with these keys held.
    fn go_to(&mut self, row: u32, held: u32) {
        let id = self.list.row(row);
        let from = self.list.find(self.anchor);
        if held & SHIFT == 0 || from == NONE {
            self.select_only(id);
            return;
        }
        self.select_none();
        let (mut i, last) = if from < row { (from, row) } else { (row, from) };
        while i <= last {
            self.select(self.list.row(i), true);
            i += 1;
        }
        self.cursor = id;
    }
}

// ---- What can be done ----

pub fn menu(state: &Desktop, slot: u32) -> &'static [Action] {
    let me = &state.apps.folders[slot as usize];
    if me.ask.is_open() || me.editing != 0 {
        &[]
    } else if me.list.bin != 0 {
        &[Action::SelectAll, Action::PutBack, Action::DeleteForGood, Action::EmptyBin]
    } else if me.chosen().0 > 0 {
        &[
            Action::Open,
            Action::Cut,
            Action::Copy,
            Action::Paste,
            Action::Rename,
            Action::Delete,
            Action::DeleteForGood,
            Action::CopyPath,
            Action::HangPicture,
            Action::Pack,
            Action::Unpack,
        ]
    } else {
        &[
            Action::NewFolder,
            Action::NewFile,
            Action::Paste,
            Action::SelectAll,
            Action::CopyPath,
            Action::TerminalHere,
        ]
    }
}

pub fn can(state: &Desktop, slot: u32, action: Action) -> bool {
    let me = &state.apps.folders[slot as usize];
    let bin = me.list.bin != 0;
    match action {
        Action::Open | Action::Rename => !bin && me.chosen().0 == 1,
        Action::Cut | Action::Copy | Action::Delete => !bin && me.chosen().0 > 0,
        Action::CopyPath => !bin && me.chosen().0 <= 1,
        Action::HangPicture => {
            let (count, one) = me.chosen();
            !bin && count == 1 && state.is_picture(one)
        }
        Action::Pack => !bin && me.chosen().0 > 0,
        Action::Unpack => {
            let (count, one) = me.chosen();
            !bin && count == 1 && is_archive(state, one)
        }
        Action::Paste => !bin && state.apps.clipboard.file_count() > 0,
        Action::NewFolder | Action::NewFile | Action::TerminalHere => !bin,
        Action::SelectAll => me.list.count > 0,
        Action::PutBack => bin && me.chosen().0 > 0,
        Action::DeleteForGood => me.chosen().0 > 0,
        Action::EmptyBin => bin && me.list.count > 0,
        Action::Back => me.history_at > 0,
        Action::Forward => me.history_at + 1 < me.history_len,
        Action::Up => bin || me.list.folder != Id::TOP,
        _ => false,
    }
}

pub fn perform(state: &mut Desktop, slot: u32, action: Action) {
    if matches!(action, Action::Back | Action::Forward) {
        let me = &mut state.apps.folders[slot as usize];
        me.history_at =
            if matches!(action, Action::Back) { me.history_at - 1 } else { me.history_at + 1 };
        let folder = me.history[me.history_at as usize];
        look(state, slot, folder);
        return;
    }
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    me.message.clear();
    let (_, one) = me.chosen();
    match action {
        Action::Open => open(state, slot, one),
        Action::Up => go_up(state, slot),
        Action::Cut | Action::Copy => {
            let cut = matches!(action, Action::Cut);
            apps.clipboard.start_files(if cut { CUT_FILES } else { COPIED_FILES });
            let mut i = 0;
            while i < me.list.count {
                let id = me.list.row(i);
                if me.is_selected(id) {
                    apps.clipboard.add_file(id);
                }
                i += 1;
            }
        }
        Action::CopyPath => {
            let id = if one.exists() { one } else { me.list.folder };
            let mut path = Text::<PATH_TEXT>::new();
            match apps.files.path(id, Style::Windows, &mut path) {
                Ok(()) => apps.clipboard.set(path.bytes()),
                Err(error) => me.message.set(error.text()),
            }
        }
        Action::Paste => paste(state, slot),
        Action::NewFolder => create(state, slot, b"New folder", FOLDER),
        Action::NewFile => create(state, slot, b"New file.txt", FILE),
        Action::Rename => rename(state, slot, one),
        Action::Delete | Action::PutBack => each(state, slot, action),
        Action::HangPicture => state.hang_picture(one),
        Action::Pack => pack(state, slot),
        Action::Unpack => archive::show(state, one, true),
        Action::DeleteForGood => me.ask.open(DELETE),
        Action::EmptyBin => me.ask.open(EMPTY),
        Action::SelectAll => me.select_all(),
        Action::TerminalHere => {
            let folder = me.list.folder;
            let other = state.open_window(App::Terminal);
            if other != NONE {
                terminal::go(state, other, folder);
            }
        }
        _ => {}
    }
}

/// True if ZIP Files can open it.
fn is_archive(state: &Desktop, id: Id) -> bool {
    let files = &state.apps.files;
    !files.is_folder(id) && matches!(apps::opener(files.name(id)), App::Archive)
}

/// Puts everything that is selected into a new ZIP file here.
fn pack(state: &mut Desktop, slot: u32) {
    if !archive::start_packing(state) {
        return;
    }
    let mut i = 0;
    while i < state.apps.folders[slot as usize].list.count {
        let me = &state.apps.folders[slot as usize];
        let id = me.list.row(i);
        if me.is_selected(id) {
            archive::add_source(state, id);
        }
        i += 1;
    }
    let folder = state.apps.folders[slot as usize].list.folder;
    archive::make(state, folder);
}

fn go_up(state: &mut Desktop, slot: u32) {
    let apps = &state.apps;
    let me = &apps.folders[slot as usize];
    let folder = me.list.folder;
    let up = if me.list.bin != 0 { Ok(apps.home) } else { apps.files.parent(folder) };
    show(state, slot, up.unwrap_or(Id::TOP));
    // Keep the folder we came from in sight.
    let me = &mut state.apps.folders[slot as usize];
    if me.list.find(folder) != NONE {
        me.select_only(folder);
        show_cursor(state, slot);
    }
}

/// Does one thing to everything that is selected, and tells how it went.
fn each(state: &mut Desktop, slot: u32, action: Action) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    let (mut done, mut i) = (0, 0);
    let mut result = Ok(());
    while i < me.list.count && result.is_ok() {
        let id = me.list.row(i);
        i += 1;
        if me.is_selected(id) {
            result = match action {
                Action::Delete => apps.files.recycle(ME, id),
                Action::PutBack => apps.files.restore(ME, id),
                _ => apps.files.remove_tree(ME, id),
            };
            done += result.is_ok() as u64;
        }
    }
    me.message.clear();
    if let Err(error) = result {
        me.message.add(error.text());
        return;
    }
    let (before, after): (Words, Words) = match action {
        Action::Delete => (words!("Moved "), words!(" to the Recycle Bin")),
        Action::PutBack => (words!("Put "), words!(" back")),
        _ => (words!("Deleted "), words!(" for good")),
    };
    me.message.add(before.bytes());
    me.message.number(done);
    me.message.add(if done == 1 { b" item" } else { b" items" });
    me.message.add(after.bytes());
}

/// How many names are tried before giving up.
const TRIES: u64 = 99;

/// Where the part after the last dot of a name starts, or the end if there is none.
pub fn ending(name: &[u8], is_folder: bool) -> usize {
    let mut i = name.len();
    while i > 1 && !is_folder {
        i -= 1;
        if name[i] == b'.' {
            return i;
        }
    }
    name.len()
}

/// Finds a name that is free in a folder: `a.txt` itself, or else `a (2).txt`. A copy
/// next to the original is called `a - Copy.txt`.
pub fn free_name(
    files: &Files,
    folder: Id,
    name: &[u8],
    is_folder: bool,
    copy: bool,
    out: &mut Text<NAME_MAX>,
) -> Result<(), Error> {
    let dot = ending(name, is_folder);
    let mut number = 1;
    while number <= TRIES {
        let mut extra = Text::<24>::new();
        if copy && number > 1 {
            extra.add(b" - Copy");
        }
        let count = if copy { number - 1 } else { number };
        if count > 1 {
            extra.add(b" (");
            extra.number(count);
            extra.add(b")");
        }
        // Shorten the first part if the whole name would be too long.
        let room = NAME_MAX.saturating_sub(extra.len() + name.len() - dot);
        let mut keep = if dot < room { dot } else { room };
        while keep > 0 && keep < dot && is_middle(name[keep]) {
            keep -= 1;
        }
        out.set(&name[..keep]);
        out.add(extra.bytes());
        out.add(&name[dot..]);
        if !files.locate(ME, folder, out.bytes())?.found.exists() {
            return Ok(());
        }
        number += 1;
    }
    Err(Error::Exists)
}

fn paste(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    let folder = me.list.folder;
    let cut = apps.clipboard.holds() == CUT_FILES;
    let mut gone = 0;
    let mut result = Ok(());
    me.select_none();
    let mut i = 0;
    while i < apps.clipboard.file_count() && result.is_ok() {
        let id = apps.clipboard.file(i);
        i += 1;
        if !apps.files.is_there(id) {
            gone += 1;
            continue;
        }
        let here = apps.files.parent(id) == Ok(folder);
        if here && cut {
            me.select(id, true);
            continue;
        }
        // A copy, because the files change while the name is still needed.
        let mut old = Text::<NAME_MAX>::new();
        old.set(apps.files.name(id));
        let mut name = Text::<NAME_MAX>::new();
        let is_folder = apps.files.is_folder(id);
        result = free_name(&apps.files, folder, old.bytes(), is_folder, here, &mut name);
        if result.is_err() {
            break;
        }
        if cut {
            result = apps.files.move_to(ME, id, folder, name.bytes(), false);
            me.select(id, result.is_ok());
        } else {
            match apps.files.copy_tree(ME, id, folder, name.bytes()) {
                Ok(new) => me.select(new, true),
                Err(error) => result = Err(error),
            }
        }
    }
    if let Err(error) = result {
        me.message.set(error.text());
    } else {
        if gone > 0 {
            me.message.set(b"Some of it no longer exists.");
        }
        if cut {
            apps.clipboard.clear();
        }
    }
    refresh(state, slot);
}

/// Makes something new and lets its name be typed at once.
fn create(state: &mut Desktop, slot: u32, name: &[u8], kind: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    let folder = me.list.folder;
    let mut free = Text::<NAME_MAX>::new();
    let made = match free_name(&apps.files, folder, name, kind == FOLDER, false, &mut free) {
        Ok(()) => apps.files.create(ME, folder, free.bytes(), kind),
        Err(error) => Err(error),
    };
    match made {
        Ok(id) => {
            refresh(state, slot);
            state.apps.folders[slot as usize].select_only(id);
            rename(state, slot, id);
        }
        Err(error) => me.message.set(error.text()),
    }
}

fn rename(state: &mut Desktop, slot: u32, id: Id) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    if me.list.find(id) == NONE {
        return;
    }
    let name = apps.files.name(id);
    me.editing = NAME;
    me.renaming = id;
    me.field.set(name);
    // Select the name without the part after the dot, which people rarely change.
    me.field.select(0, ending(name, apps.files.is_folder(id)));
    state.window_mut(slot).focus = 0;
    show_cursor(state, slot);
}

/// Takes over what was typed. Stays open if that is not possible.
fn finish_typing(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    me.message.clear();
    if me.editing == NAME {
        let id = me.renaming;
        if same(me.field.bytes(), apps.files.name(id)) {
            me.editing = 0;
            return;
        }
        let folder = me.list.folder;
        match apps.files.move_to(ME, id, folder, me.field.bytes(), false) {
            Ok(()) => me.editing = 0,
            Err(error) => me.message.set(error.text()),
        }
        refresh(state, slot);
        show_cursor(state, slot);
    } else if me.editing == PATH {
        let mut from = if me.list.bin != 0 { apps.home } else { me.list.folder };
        let mut typed = me.field.bytes();
        // `~` is the home folder, like in Terminal.
        if same(typed, b"~") {
            from = apps.home;
            typed = b".";
        } else if typed.len() > 1 && typed[0] == b'~' && is_separator(typed[1]) {
            from = apps.home;
            typed = &typed[2..];
        }
        match apps.files.find(ME, from, typed) {
            Ok(id) if apps.files.is_folder(id) => show(state, slot, id),
            Ok(id) => {
                me.editing = 0;
                apps::open_thing(state, id);
            }
            Err(error) => me.message.set(error.text()),
        }
    }
}

fn type_path(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    let mut path = Text::<PATH_TEXT>::new();
    if me.list.bin == 0 {
        let _ = apps.files.path(me.list.folder, Style::Windows, &mut path);
    }
    me.field.set(path.bytes());
    me.field.select(0, path.len());
    me.editing = PATH;
    state.window_mut(slot).focus = 0;
}

fn open(state: &mut Desktop, slot: u32, id: Id) {
    if !id.exists() || state.apps.folders[slot as usize].list.bin != 0 {
        return;
    }
    if state.apps.files.is_folder(id) {
        show(state, slot, id);
    } else {
        apps::open_thing(state, id);
    }
}

/// Scrolls until the row the keyboard is on can be seen.
fn show_cursor(state: &mut Desktop, slot: u32) {
    let me = &state.apps.folders[slot as usize];
    let row = me.list.find(me.cursor);
    if row != NONE {
        let h = state.px(ROW);
        state.scroll_to(slot, Rect::new(0, row as i32 * h, 1, h));
    }
}

// ---- Events ----

pub fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let area = state.body(slot);
    let body = Rect { x: 0, y: 0, ..area };
    let me = &mut state.apps.folders[slot as usize];
    if me.ask.is_open() {
        if matches!(input.act, Act::Key) {
            let answer = me.ask.key(input.code, 2);
            answered(state, slot, answer);
        }
        return;
    }
    match input.act {
        Act::Press => press(state, slot, body, input),
        Act::Drag => {
            if input.part == FIELD {
                press_field(state, slot, body, input.x, true);
            }
        }
        Act::Release => {}
        Act::Menu => right_click(state, slot, input),
        Act::Char => letter(state, slot, input.code),
        Act::Key => key_down(state, slot, input.code),
    }
}

/// The question was answered, or not yet if this is [`NONE`].
fn answered(state: &mut Desktop, slot: u32, answer: u32) {
    let me = &mut state.apps.folders[slot as usize];
    let about = me.ask.about;
    if answer != NONE {
        me.ask.close();
    }
    if answer == 0 {
        if about == EMPTY {
            me.select_all();
        }
        each(state, slot, Action::DeleteForGood);
    }
}

/// The arrows, the path and the row of buttons.
fn top_parts(state: &Desktop, slot: u32, plan: &Plan, ui: &mut Ui) {
    let mut i = 0;
    while i < BACK_AND_UP.len() as u32 {
        let action = BACK_AND_UP[i as usize];
        let part = Part::new(Widget::Tool, ARROWS + i, arrow(state.scale(), plan, i))
            .when(!can(state, slot, action), OFF)
            .icon(action.icon(state));
        ui.add(part, action.name(state));
        i += 1;
    }
    let me = &state.apps.folders[slot as usize];
    if me.editing == PATH {
        let part = Part::new(Widget::Field, FIELD, plan.path).with(OWN);
        ui.add_with(part, b"Folder", me.field.bytes());
    } else {
        let mut path = Text::<PATH_TEXT>::new();
        if ui.reads() {
            write_path(state, me, &mut path);
        }
        let part = Part::new(Widget::Button, PATH_BAR, plan.path).with(OWN);
        ui.add_with(part, b"Folder", path.bytes());
    }
    place::tools(state, slot, plan.tools, tools(me), 1, ui);
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let me = &state.apps.folders[slot as usize];
    let scale = state.scale();
    if me.ask.is_open() {
        let (title, text) = question(me);
        return me.ask.parts(scale, body, title.bytes(), text.bytes(), &ANSWERS, ui);
    }
    let plan = plan(scale, body);
    top_parts(state, slot, &plan, ui);
    let old = ui.narrow(plan.side, false);
    let mut any = false;
    let mut i = 0;
    while i < HERE as u32 && !ui.finds() {
        any = any || is_place(state, me, i);
        i += 1;
    }
    let mut i = 0;
    while i < HERE as u32 && plan.side.w > 0 {
        let part = Part::new(Widget::Option, PLACES + i, side_row(scale, &plan, i)).with(OWN);
        // The Tab key stops at one of them, and the arrow keys go to the others.
        let here = any && is_place(state, me, i);
        let stop = here || !any && i == 0;
        ui.add(part.when(here, CHOSEN).when(!stop, PASS), SIDES[i as usize].name);
        i += 1;
    }
    ui.widen(old, false);
    if ui.open(Part::new(Widget::List, LIST, plan.list), words!("Files in this folder")) {
        let old = ui.narrow(plan.list, true);
        if me.editing == NAME {
            let part = Part::new(Widget::Field, FIELD, field_place(state, slot, &plan)).with(OWN);
            ui.add_with(part, b"New name", me.field.bytes());
        }
        let scroll = state.window(slot).scroll;
        let mut row = (scroll / scale.px(ROW)) as u32;
        while row < me.list.count && !ui.is_done() {
            let place = row_place(scale, plan.list, scroll, row);
            if place.y >= plan.list.bottom() {
                break;
            }
            let id = me.list.row(row);
            let mut about = Text::<80>::new();
            if ui.reads()
                && let Ok(info) = state.apps.files.info(id)
            {
                if info.kind == FOLDER {
                    about.add(b"folder");
                } else {
                    file_kind(state.apps.files.name(id), &mut about);
                    about.add(b", ");
                    amount(info.size as u64, &mut about);
                }
            }
            let part = Part::new(Widget::Row, FILES + row, place).with(OWN);
            let part = part.when(me.is_selected(id), CHOSEN);
            ui.add_with(part, state.apps.files.windows_name(id), about.bytes());
            row += 1;
        }
        ui.widen(old, true);
        ui.close();
    }
    let mut about = Text::<120>::new();
    if ui.reads() {
        me.in_words(&mut about);
    }
    ui.add_with(Part::new(Widget::Note, FOOT, plan.foot).with(OWN), b"Status", about.bytes());
}

/// The row of one file, which is as wide as the list.
fn row_place(scale: Scale, list: Rect, scroll: i32, row: u32) -> Rect {
    let h = scale.px(ROW);
    Rect { y: list.y - scroll + row as i32 * h, h, ..list }
}

/// True if this window shows one of the places on the left.
fn is_place(state: &Desktop, me: &State, number: u32) -> bool {
    if number as usize == HERE - 1 {
        return me.list.bin != 0;
    }
    let path = SIDES[number as usize].path.bytes();
    let there = state.apps.files.find(ME, state.apps.home, path);
    me.list.bin == 0 && there == Ok(me.list.folder)
}

fn tools(me: &State) -> &'static [Action] {
    if me.list.bin != 0 { &BIN_TOOLS } else { &TOOLS }
}

pub fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
    let me = &state.apps.folders[slot as usize];
    let plan = plan(state.scale(), state.body(slot));
    !me.ask.is_open() && me.editing != 0 && field_place(state, slot, &plan).contains(x, y)
}

/// Where the text box is now, for a window with these parts.
fn field_place(state: &Desktop, slot: u32, plan: &Plan) -> Rect {
    let me = &state.apps.folders[slot as usize];
    if me.editing == PATH {
        return plan.path;
    }
    let row = me.list.find(me.renaming);
    let row = if row == NONE { 0 } else { row };
    name_box(state.scale(), plan.list, state.window(slot).scroll, row)
}

fn press_field(state: &mut Desktop, slot: u32, body: Rect, x: i32, select: bool) {
    let scale = state.scale();
    let place = field_place(state, slot, &plan(scale, body));
    let me = &mut state.apps.folders[slot as usize];
    me.field.press(&state.metrics, scale, place, x, select);
}

fn press(state: &mut Desktop, slot: u32, body: Rect, input: &Input) {
    if state.apps.folders[slot as usize].editing != 0 {
        if input.part == FIELD {
            press_field(state, slot, body, input.x, state.held & SHIFT != 0);
            return;
        }
        // A click somewhere else keeps a new name, but drops a half typed path.
        if state.apps.folders[slot as usize].editing == NAME {
            finish_typing(state, slot);
        }
        let me = &mut state.apps.folders[slot as usize];
        // The name was refused. Nothing else happens, so that the reason can be read.
        let refused = me.editing == NAME;
        me.editing = 0;
        if refused {
            // Not even the button that was clicked.
            state.apps.pressed = 0;
            return;
        }
    }
    if input.part != LIST && input.part < FILES {
        return;
    }
    let row = input.part.wrapping_sub(FILES);
    let held = state.held;
    let me = &mut state.apps.folders[slot as usize];
    me.message.clear();
    if row >= me.list.count {
        if held & (CTRL | SHIFT) == 0 {
            me.select_none();
        }
        return;
    }
    let id = me.list.row(row);
    if input.code == 1 {
        open(state, slot, id);
    } else if held & CTRL != 0 {
        me.select(id, !me.is_selected(id));
        me.cursor = id;
        me.anchor = id;
    } else {
        me.go_to(row, held);
    }
}

/// A button was pressed and released.
fn pressed(state: &mut Desktop, slot: u32, id: u32) {
    let me = &state.apps.folders[slot as usize];
    if me.ask.is_open() {
        let answer = me.ask.answer(id, 2);
        answered(state, slot, answer);
    } else if id == PATH_BAR {
        type_path(state, slot);
    } else if id >= PLACES {
        go_to_place(state, slot, id - PLACES);
    } else {
        let action = if id >= ARROWS {
            BACK_AND_UP[(id - ARROWS) as usize]
        } else if id > 0 && id <= tools(me).len() as u32 {
            tools(me)[id as usize - 1]
        } else {
            return;
        };
        if can(state, slot, action) {
            perform(state, slot, action);
        }
    }
}

fn go_to_place(state: &mut Desktop, slot: u32, number: u32) {
    if number as usize == HERE - 1 {
        show(state, slot, Id::NONE);
        return;
    }
    let path = SIDES[number as usize].path.bytes();
    match state.apps.files.find(ME, state.apps.home, path) {
        Ok(id) => show(state, slot, id),
        Err(error) => state.apps.folders[slot as usize].message.set(error.text()),
    }
}

fn right_click(state: &mut Desktop, slot: u32, input: &Input) {
    if state.apps.folders[slot as usize].editing == NAME {
        finish_typing(state, slot);
    }
    state.apps.folders[slot as usize].editing = 0;
    let me = &mut state.apps.folders[slot as usize];
    let id = me.list.row(input.part.wrapping_sub(FILES));
    if !id.exists() {
        me.select_none();
    } else if !me.is_selected(id) {
        me.select_only(id);
    }
}

/// Types into the text box, or jumps to the next name that starts with a letter.
fn letter(state: &mut Desktop, slot: u32, code: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    if me.editing != 0 {
        me.field.typed(code);
        return;
    }
    if code > 127 || me.list.count == 0 {
        return;
    }
    let from = me.list.find(me.cursor).wrapping_add(1);
    let mut i = 0;
    while i < me.list.count {
        let row = (from + i) % me.list.count;
        let name = apps.files.name(me.list.row(row));
        if !name.is_empty() && lower(name[0]) == lower(code as u8) {
            me.go_to(row, 0);
            show_cursor(state, slot);
            return;
        }
        i += 1;
    }
}

fn key_down(state: &mut Desktop, slot: u32, code: u32) {
    const A: u32 = b'A' as u32;
    const C: u32 = b'C' as u32;
    const L: u32 = b'L' as u32;
    const N: u32 = b'N' as u32;
    const V: u32 = b'V' as u32;
    const X: u32 = b'X' as u32;
    let held = state.held;
    let (ctrl, shift, alt) = (held & CTRL != 0, held & SHIFT != 0, held & ALT != 0);
    let apps = &mut state.apps;
    let me = &mut apps.folders[slot as usize];
    if me.editing != 0 {
        match code {
            key::ENTER | key::TAB => finish_typing(state, slot),
            key::ESCAPE => me.editing = 0,
            _ => me.field.key(code, held, &mut apps.clipboard),
        }
        return;
    }
    let action = match code {
        key::LEFT if alt => Action::Back,
        key::RIGHT if alt => Action::Forward,
        key::UP if alt => Action::Up,
        key::BACKSPACE => Action::Up,
        key::ENTER => Action::Open,
        key::F2 => Action::Rename,
        key::DELETE if shift || me.list.bin != 0 => Action::DeleteForGood,
        key::DELETE => Action::Delete,
        A if ctrl => Action::SelectAll,
        C if ctrl => Action::Copy,
        X if ctrl => Action::Cut,
        V if ctrl => Action::Paste,
        N if ctrl && shift => Action::NewFolder,
        _ => Action::None,
    };
    if !matches!(action, Action::None) {
        if can(state, slot, action) {
            perform(state, slot, action);
        }
        return;
    }
    if code == L && ctrl {
        type_path(state, slot);
        return;
    }
    if code == key::ESCAPE {
        me.select_none();
        return;
    }
    if me.list.count == 0 {
        return;
    }
    let last = me.list.count - 1;
    let now = me.list.find(me.cursor);
    let page = max(apps::view(state, slot).h / state.px(ROW) - 1, 1) as u32;
    let down = |by: u32| if now + by < last { now + by } else { last };
    let row = match code {
        key::HOME => 0,
        key::END => last,
        key::UP | key::DOWN | key::PAGE_UP | key::PAGE_DOWN if now == NONE => 0,
        key::UP => now.saturating_sub(1),
        key::DOWN => down(1),
        key::PAGE_UP => now.saturating_sub(page),
        key::PAGE_DOWN => down(page),
        _ => return,
    };
    state.apps.folders[slot as usize].go_to(row, held);
    show_cursor(state, slot);
}

// ---- Drawing ----

pub fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.folders[slot as usize];
    let plan = plan(p.scale, body);
    let active = state.active == slot;
    let pressed = state.pressed_in(slot);
    let asking = me.ask.is_open();
    let typing = active && state.caret_on() && !asking;
    let mouse = p.mouse;
    if asking {
        p.mouse = AWAY;
    }
    let (quiet, line) = (p.colour(Role::Quiet), p.colour(Role::Outline));

    top_parts(state, slot, &plan, &mut Ui::paint(p, pressed));
    if me.editing == PATH {
        me.field.draw(p, &state.metrics, plan.path, typing);
    } else {
        draw_path(state, me, plan.path, p);
    }
    let under = tool_under(state, me, &plan, p);
    p.fill(Rect { y: plan.head.y - 1, h: 1, ..body }, 0, line);
    if plan.side.w > 0 {
        draw_side(state, me, &plan, pressed, p);
        p.fill(Rect { x: plan.side.right() - 1, w: 1, ..plan.side }, 0, line);
    }

    let heads: [Words; 4] = if me.list.bin != 0 {
        [words!("Name"), words!("Deleted"), words!("Came from"), words!("Size")]
    } else {
        [words!("Name"), words!("Changed"), words!("Kind"), words!("Size")]
    };
    let places = columns(p.scale, plan.head);
    let mut i = 0;
    while i < places.len() {
        if places[i].w > 0 {
            let align = if i == 3 { Align::Right } else { Align::Left };
            p.text(Face::Caption, places[i], align, heads[i], quiet);
        }
        i += 1;
    }
    let old = p.narrow(plan.list);
    draw_rows(state, slot, me, plan.list, p);
    if me.editing == NAME {
        me.field.draw(p, &state.metrics, field_place(state, slot, &plan), typing);
    }
    p.widen(old);

    draw_foot(state, me, &plan, under, p);
    if asking {
        p.mouse = mouse;
        let (title, text) = question(me);
        me.ask.draw(p, body, title.bytes(), text.bytes(), &ANSWERS, pressed);
    }
}

const ANSWERS: [Words; 2] = [words!("Delete"), words!("Cancel")];

/// What is asked before something is gone for good.
fn question(me: &State) -> (Words, Text<80>) {
    let empty = me.ask.about == EMPTY;
    let title = if empty { words!("Empty the Recycle Bin?") } else { words!("Delete for good?") };
    let count = if empty { me.list.count } else { me.chosen().0 };
    let mut text = Text::<80>::new();
    text.number(count as u64);
    text.add(if count == 1 { b" item" } else { b" items" });
    text.add(b" will be gone. This cannot be undone.");
    (title, text)
}

/// The button that the mouse is on. Its name is shown below, because there may only be room
/// for its icon.
fn tool_under(state: &Desktop, me: &State, plan: &Plan, p: &Painter) -> Action {
    let mut i = 0;
    while i < BACK_AND_UP.len() as u32 {
        if p.over(&arrow(p.scale, plan, i)) {
            return BACK_AND_UP[i as usize];
        }
        i += 1;
    }
    let mut i = 0;
    while i < tools(me).len() as u32 {
        if p.over(&place::tool(state, plan.tools, tools(me), i)) {
            return tools(me)[i as usize];
        }
        i += 1;
    }
    Action::None
}

fn write_path(state: &Desktop, me: &State, out: &mut Text<PATH_TEXT>) {
    if me.list.bin != 0 {
        out.set(b"Recycle Bin");
    } else if state.apps.files.path(me.list.folder, Style::Windows, out).is_err() {
        out.clear();
    }
}

fn draw_path(state: &Desktop, me: &State, area: Rect, p: &mut Painter) {
    p.fill(area, p.px(5), p.colour(Role::Control));
    p.outline(area, p.px(5), 1.0, p.colour(Role::Outline));
    p.hover(area, p.px(5), false);
    let mut path = Text::<PATH_TEXT>::new();
    write_path(state, me, &mut path);
    let size = p.px(16);
    let mark = Rect::new(area.x + p.px(8), area.y + (area.h - size) / 2, size, size);
    if me.list.bin != 0 {
        p.icon(Icon::Bin, mark, icon::WEIGHT, p.colour(Role::Quiet));
    } else {
        icon::picture(p, Icon::YellowFolder, mark);
    }
    let left = mark.right() + p.px(8);
    let rest = Rect { x: left, w: area.right() - left - p.px(8), ..area };
    p.text(Face::Body, rest, Align::Left, path.bytes(), p.colour(Role::Text));
}

fn draw_side(state: &Desktop, me: &State, plan: &Plan, pressed: u32, p: &mut Painter) {
    let old = p.narrow(plan.side);
    let mut i = 0;
    while i < HERE as u32 {
        let side = &SIDES[i as usize];
        let row = side_row(p.scale, plan, i);
        if is_place(state, me, i) {
            p.fill(row, p.px(5), p.colour(Role::Chosen));
            let bar = Rect::new(row.x, row.y + p.px(8), p.px(3), row.h - p.px(16));
            p.fill(bar, p.px(1), p.look.accent());
        }
        p.hover(row, p.px(5), pressed == PLACES + i);
        let inside = Rect { x: row.x + p.px(4), w: row.w - p.px(4), ..row };
        p.labelled(inside, side.icon, side.name.bytes(), p.colour(Role::Text));
        i += 1;
    }
    p.widen(old);
}

fn draw_rows(state: &Desktop, slot: u32, me: &State, list: Rect, p: &mut Painter) {
    let h = p.px(ROW);
    let scroll = state.window(slot).scroll;
    let files = &state.apps.files;
    let active = state.active == slot;
    let mut row = (scroll / h) as u32;
    while row < me.list.count {
        let place = row_place(p.scale, list, scroll, row);
        if place.y >= list.bottom() {
            break;
        }
        let id = me.list.row(row);
        row += 1;
        if p.hidden(&place) {
            continue;
        }
        let Ok(info) = files.info(id) else { continue };
        let pad = p.px(4);
        let back = Rect { x: place.x + pad, w: place.w - pad - p.px(14), ..place }.inset(1);
        p.row(back, me.is_selected(id), active);
        if active && state.by_keyboard != 0 && me.cursor == id && me.editing == 0 {
            p.outline(back, p.px(4), p.px(1) as f32, p.colour(Role::Text));
        }
        let [name, date, kind, size] = columns(p.scale, place);
        let picture = Rect::new(name.x, name.y + (h - p.px(16)) / 2, p.px(16), p.px(16));
        if info.kind == FOLDER {
            icon::picture(p, Icon::YellowFolder, picture);
        } else if is_archive(state, id) {
            icon::picture(p, Icon::Zip, picture);
        } else {
            icon::picture(p, Icon::Paper, picture);
        }
        if me.editing == NAME && me.renaming == id {
            continue;
        }
        // Something that was cut is faint until it is pasted.
        let strength = if state.apps.clipboard.is_cut(id) { 50 } else { 100 };
        let ink = fade(p.colour(Role::Text), strength);
        let quiet = fade(p.colour(Role::Quiet), strength);
        let left = name.x + p.px(24);
        let words = Rect { x: left, w: name.right() - left, ..name };
        p.text(Face::Body, words, Align::Left, files.windows_name(id), ink);
        if date.w > 0 {
            let when = if me.list.bin != 0 { info.deleted_at } else { info.changed };
            let mut text = Text::<32>::new();
            if when > 0 {
                clock::format(b"%d/%m/%Y %H:%M", when, state.apps.system.zone, &mut text);
            }
            p.text(Face::Body, date, Align::Left, text.bytes(), quiet);
        }
        if kind.w > 0 {
            let mut text = Text::<80>::new();
            if me.list.bin != 0 {
                text.add(files.name(info.old_parent));
            } else if info.kind == FOLDER {
                text.add(b"Folder");
            } else {
                file_kind(files.name(id), &mut text);
            }
            p.text(Face::Body, kind, Align::Left, text.bytes(), quiet);
        }
        if size.w > 0 && info.kind == FILE {
            let mut text = Text::<32>::new();
            // Rounded up, so that only an empty file has no size.
            text.number((info.size as u64).div_ceil(1024));
            text.add(b" KB");
            p.text(Face::Body, size, Align::Right, text.bytes(), quiet);
        }
    }
    if me.list.count == 0 {
        let text = if me.list.bin != 0 {
            words!("The Recycle Bin is empty")
        } else {
            words!("This folder is empty")
        };
        let place = Rect { y: list.y + p.px(16), h: p.px(30), ..list };
        p.text(Face::Body, place, Align::Middle, text, p.colour(Role::Quiet));
    }
}

/// Such as "Text" for `.txt`, or "MD file" for `.md`.
fn file_kind(name: &[u8], out: &mut Text<80>) {
    let dot = ending(name, false);
    let end = if dot < name.len() { &name[dot + 1..] } else { &name[..0] };
    if same_word(end, b"txt") {
        out.add(b"Text");
        return;
    }
    let mut i = 0;
    while i < end.len() && end.len() <= 5 {
        out.push(end[i].to_ascii_uppercase());
        i += 1;
    }
    out.add(if i > 0 { b" file" } else { b"File" });
}

fn draw_foot(state: &Desktop, me: &State, plan: &Plan, under: Action, p: &mut Painter) {
    let foot = plan.foot;
    p.fill(Rect { h: 1, ..foot }, 0, p.colour(Role::Outline));
    let pad = p.px(12);
    let inside = Rect { x: foot.x + pad, w: foot.w - 2 * pad, ..foot };
    let quiet = p.colour(Role::Quiet);
    let used = state.apps.files.usage();
    let mut space = Text::<48>::new();
    amount((BLOCKS as u64 - used.blocks as u64) * BLOCK as u64, &mut space);
    space.add(b" free, kept in memory only");
    p.text(Face::Caption, inside, Align::Right, space.bytes(), quiet);

    let mut text = Text::<120>::new();
    // What went wrong comes before the name of the button that is under the mouse.
    if me.message.is_empty() && !matches!(under, Action::None) {
        text.add(under.name(state).bytes());
    } else {
        me.in_words(&mut text);
    }
    let w = inside.w - p.width(Face::Caption, space.bytes()) - pad;
    let left = Rect { w, ..inside };
    p.text(Face::Caption, left, Align::Left, text.bytes(), quiet);
}

pub fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
    let me = &state.apps.folders[slot as usize];
    if me.history_len == 0 || me.history_len as usize > STEPS || me.history_at >= me.history_len {
        return Err("Files lost its history");
    }
    if me.editing == NAME && me.list.find(me.renaming) == NONE {
        return Err("Files is renaming something that is not there");
    }
    let mut i = 0;
    while i < me.list.count {
        let id = me.list.row(i);
        if me.list.bin == 0 && state.apps.files.parent(id) != Ok(me.list.folder) {
            return Err("Files shows something that is not in the folder");
        }
        i += 1;
    }
    me.field.check()
}
