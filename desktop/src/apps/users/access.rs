//! The page about one file or folder: who owns it, what others may do with it, and what that
//! comes to for every account.

use chos_shell::files::{Id, Info, PATH_TEXT, READ, Style, WRITE, Who};
use chos_shell::text::Text;

use super::{accounts, choose_user, group_at, group_row, may_manage};
use super::{user_at, user_row};
use crate::apps::{Act, Input, ME};
use crate::control::{Label, OFF, ON, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::form;
use crate::geom::{Rect, Scale, max, min};
use crate::icon::Icon;
use crate::orders::{self, add_word};
use crate::picker::Outcome;
use crate::state::State as Desktop;
use crate::table::{Cell, Column, Table};
use crate::theme::Role;
use crate::words;
use crate::words::Words;

pub const PATH: u32 = 20;
const CHOOSE: u32 = 21;
const ABOVE: u32 = 22;
const OWNER: u32 = 23;
const GROUP: u32 = 24;
const NOTE: u32 = 25;
/// Nine check boxes: for the owner, the group and everyone else, what each may do.
const RIGHTS: u32 = 60;
const LAST: u32 = 68;

/// How much room everything above the list takes, at 100%.
pub const HEIGHT: i32 = 232;

/// The bit that lets someone into a folder. On a file it means nothing to chos.
const ENTER: u32 = chos_shell::files::PASS;

// ---- Which file ----

/// Goes to a file or folder, which has to exist.
pub fn show(state: &mut Desktop, id: Id) {
    let apps = &mut state.apps;
    let mut path = Text::<PATH_TEXT>::new();
    if apps.files.path(id, Style::Windows, &mut path).is_err() {
        path.clear();
    }
    apps.users.file = id;
    apps.users.path.set(path.bytes());
}

/// Some files changed, perhaps this one.
pub fn refresh(state: &mut Desktop) {
    let apps = &mut state.apps;
    let me = &mut apps.users;
    if me.picking != 0 {
        me.picker.refresh(&apps.files);
    }
    if !me.file.exists() {
        return;
    }
    let mut path = Text::<PATH_TEXT>::new();
    if !apps.files.is_there(me.file) || apps.files.path(me.file, Style::Windows, &mut path).is_err()
    {
        me.file = Id::NONE;
        me.path.set(b"");
    }
}

/// Goes where the box says.
pub fn go(state: &mut Desktop) {
    let apps = &state.apps;
    match apps.files.find(ME, apps.home, apps.users.path.bytes()) {
        Ok(id) => show(state, id),
        Err(error) => state.notice(error.text()),
    }
}

pub fn press(state: &mut Desktop, slot: u32, id: u32) {
    let apps = &mut state.apps;
    let file = apps.users.file;
    match id {
        CHOOSE => {
            let mut folder = if apps.files.is_folder(file) { file } else { apps.home };
            if file.exists() && !apps.files.is_folder(file) {
                folder = apps.files.parent(file).unwrap_or(apps.home);
            }
            apps.users.picker.open(&apps.files, folder, apps.home, false, b"");
            apps.users.picking = 1;
            let window = state.window_mut(slot);
            window.scroll = 0;
            window.focus = 0;
        }
        ABOVE => {
            if let Ok(folder) = apps.files.parent(file) {
                show(state, folder);
            }
        }
        _ => {}
    }
}

// ---- Choosing one from a list ----

pub fn pick_press(state: &mut Desktop, slot: u32, id: u32) {
    let apps = &mut state.apps;
    let outcome = apps.users.picker.press(&apps.files, id);
    come_out(state, slot, outcome);
}

pub fn pick_event(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, held) = (state.scale(), state.held);
    let body = Rect { x: 0, y: 0, ..state.body(slot) };
    let apps = &mut state.apps;
    let picker = &mut apps.users.picker;
    let outcome =
        picker.event(scale, &state.metrics, body, &apps.files, &mut apps.clipboard, held, input);
    let by_key = matches!(input.act, Act::Key) && matches!(outcome, Outcome::Nothing);
    come_out(state, slot, outcome);
    let picker = &state.apps.users.picker;
    if by_key && picker.has_cursor() {
        let row = picker.cursor(scale);
        state.scroll_to(slot, row);
    }
}

fn come_out(state: &mut Desktop, slot: u32, outcome: Outcome) {
    let apps = &mut state.apps;
    let me = &mut apps.users;
    match outcome {
        Outcome::Nothing => return,
        Outcome::Cancelled => {}
        Outcome::Chosen => {
            let folder = me.picker.folder();
            match apps.files.find(ME, folder, me.picker.name()) {
                Ok(id) if apps.files.is_folder(id) => return me.picker.enter(&apps.files, id),
                Ok(id) => show(state, id),
                Err(error) => return me.picker.complain(error.text()),
            }
        }
    }
    state.apps.users.picking = 0;
    state.window_mut(slot).scroll = 0;
}

// ---- Changing it ----

/// Runs `chown` or `chgrp` for the file.
fn give(state: &mut Desktop, command: Words, name: &[u8]) {
    let mut path = Text::<PATH_TEXT>::new();
    if state.apps.files.path(state.apps.users.file, Style::Linux, &mut path).is_err() {
        return;
    }
    let mut line = Text::<600>::new();
    line.add(command.bytes());
    add_word(name, &mut line);
    add_word(path.bytes(), &mut line);
    orders::act(state, line.bytes());
}

pub fn set(state: &mut Desktop, id: u32, value: i32) {
    let file = state.apps.users.file;
    let Ok(info) = state.apps.files.info(file) else { return };
    match id {
        OWNER => {
            if let Some(i) = user_at(state, value as u32) {
                let name = accounts(state).users[i].name;
                give(state, words!("chown"), name.bytes());
            }
        }
        GROUP => {
            if let Some(i) = group_at(state, value as u32) {
                let name = accounts(state).groups[i].name;
                give(state, words!("chgrp"), name.bytes());
            }
        }
        RIGHTS..=LAST => {
            let bit = 0o400 >> (id - RIGHTS);
            let mode = if value != 0 { info.mode | bit } else { info.mode & !bit };
            if let Err(error) = state.apps.files.set_mode(ME, file, mode) {
                state.notice(error.text());
            }
            state.changed = 1;
        }
        _ => {}
    }
}

pub fn options(state: &Desktop, id: u32) -> u32 {
    match id {
        OWNER => accounts(state).user_count(),
        GROUP => accounts(state).group_count(),
        _ => 0,
    }
}

pub fn option(state: &Desktop, id: u32, number: u32, out: &mut Label) {
    if id == OWNER {
        if let Some(i) = user_at(state, number) {
            out.add(accounts(state).users[i].name.bytes());
        }
    } else if let Some(i) = group_at(state, number) {
        out.add(accounts(state).groups[i].name.bytes());
    }
}

// ---- What it comes to ----

/// True if someone can get to this, through all the folders above it.
fn can_reach(state: &Desktop, who: Who, id: Id) -> bool {
    let files = &state.apps.files;
    let mut at = id;
    while at != Id::TOP {
        let Ok(folder) = files.parent(at) else { return false };
        if files.allowed(who, folder, ENTER).is_err() {
            return false;
        }
        at = folder;
    }
    true
}

/// Every account, with what it may really do.
pub struct List;

impl Table for List {
    const NAME: Words = words!("Who may use it");
    const COLUMNS: u32 = 2;
    const MARKS: bool = false;

    fn column(number: u32) -> Column {
        match number {
            0 => Column::new(words!("Account"), 150),
            _ => Column::new(words!("What it may do"), 0),
        }
    }

    fn count(state: &Desktop) -> u32 {
        if state.apps.users.file.exists() { accounts(state).user_count() } else { 0 }
    }

    fn chosen(state: &Desktop) -> u32 {
        user_row(state, state.apps.users.user)
    }

    fn choose(state: &mut Desktop, row: u32) {
        choose_user(state, row);
    }

    fn cell(state: &Desktop, row: u32, column: u32, out: &mut Cell) {
        let Some(i) = user_at(state, row) else { return };
        if column == 0 {
            return out.add(accounts(state).users[i].name.bytes());
        }
        let who = accounts(state).who(i);
        let file = state.apps.users.file;
        if !can_reach(state, who, file) {
            return out.add(b"Nothing, because a folder above it is closed");
        }
        let files = &state.apps.files;
        let may = |want: u32| files.allowed(who, file, want).is_ok();
        let text = if files.is_folder(file) {
            match (may(READ), may(ENTER), may(ENTER | WRITE)) {
                (true, _, true) => words!("See what is in it, add and delete"),
                (true, true, _) => words!("See and open what is in it"),
                (true, false, _) => words!("See only the names in it"),
                (_, _, true) => words!("Add and delete, but not see what is in it"),
                (_, true, _) => words!("Open things in it by name"),
                _ => words!("Nothing"),
            }
        } else {
            match (may(READ), may(WRITE)) {
                (true, true) => words!("Read and change"),
                (true, false) => words!("Only read"),
                (false, true) => words!("Change, but not read"),
                _ => words!("Nothing"),
            }
        };
        out.add(text.bytes());
    }

    fn empty(_state: &Desktop) -> Words {
        words!("Choose a file or folder first.")
    }
}

// ---- Where things are ----

const ROW: i32 = 30;
/// Where the check boxes start, below the page.
const GRID: i32 = 88;

/// The box with the path, and the two buttons after it.
fn path_place(scale: Scale, area: Rect, id: u32) -> Rect {
    let (h, gap, choose) = (scale.px(32), scale.px(6), scale.px(96));
    let above = area.right() - h;
    match id {
        ABOVE => Rect::new(above, area.y, h, h),
        CHOOSE => Rect::new(above - gap - choose, area.y, choose, h),
        _ => Rect::new(area.x, area.y, max(above - 2 * gap - choose - area.x, 0), h),
    }
}

/// The label of the owner or the group, and the drop-down after it.
fn owner_place(scale: Scale, area: Rect, group: bool, label: bool) -> Rect {
    let half = min(area.w / 2, scale.px(320));
    let name = scale.px(64);
    let x = area.x + if group { half } else { 0 };
    let y = area.y + scale.px(44);
    if label {
        Rect::new(x, y, name, scale.px(32))
    } else {
        Rect::new(x + name, y, half - name - scale.px(16), scale.px(32))
    }
}

/// A check box, or with column 0 the name of the row.
fn right_place(scale: Scale, area: Rect, row: u32, column: u32) -> Rect {
    let (first, w) = (scale.px(130), scale.px(124));
    let x = if column == 0 { 0 } else { first + (column as i32 - 1) * w };
    let y = area.y + scale.px(GRID) + row as i32 * scale.px(ROW);
    Rect::new(area.x + x, y, if column == 0 { first } else { w }, scale.px(ROW))
}

fn note_place(scale: Scale, area: Rect) -> Rect {
    let y = area.y + scale.px(GRID + 3 * ROW + 8);
    Rect { y, h: scale.px(24), ..area }
}

const fn row_name(row: u32) -> Words {
    match row {
        0 => words!("Its owner"),
        1 => words!("Its group"),
        _ => words!("Everyone else"),
    }
}

const fn right_name(column: u32, folder: bool) -> Words {
    match column {
        0 if folder => words!("See names"),
        0 => words!("Read"),
        1 => words!("Change"),
        _ => words!("Enter"),
    }
}

// ---- Drawing ----

/// Who can change the check boxes and the owner.
fn note(state: &Desktop, info: &Info) -> Words {
    match (info.owner == ME.user, may_manage(state)) {
        (true, true) => words!("You own this, and you are an administrator. You can change all."),
        (true, false) => words!("Only an administrator can change the owner and the group."),
        (false, true) => words!("Only the owner can change the ticks. You can change the owner."),
        _ => words!("You cannot change this, because it belongs to someone else."),
    }
}

pub fn controls(state: &Desktop, area: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.users;
    let files = &state.apps.files;
    let at = |id: u32| path_place(scale, area, id);
    let part = Part::new(Widget::Field, PATH, at(PATH)).with(OWN);
    ui.add_with(part, b"File or folder", me.path.bytes());
    ui.add(Part::new(Widget::Button, CHOOSE, at(CHOOSE)), words!("Choose file"));
    let top = !me.file.exists() || me.file == Id::TOP;
    let part = Part::new(Widget::Tool, ABOVE, at(ABOVE)).icon(Icon::Up).when(top, OFF);
    ui.add(part, words!("The folder it is in"));
    let Ok(info) = files.info(me.file) else { return };

    let able = may_manage(state);
    let mut name = Text::<32>::new();
    accounts(state).write_user(info.owner, &mut name);
    let last = accounts(state).user_count() as i32 - 1;
    let part = Part::new(Widget::Choice, OWNER, owner_place(scale, area, false, false));
    let part = part.value(user_row(state, info.owner) as i32, 0, last, 1).when(!able, OFF);
    ui.add_with(part, b"Owner", name.bytes());

    name.clear();
    accounts(state).write_group(info.group, &mut name);
    let last = accounts(state).group_count() as i32 - 1;
    let part = Part::new(Widget::Choice, GROUP, owner_place(scale, area, true, false));
    let part = part.value(group_row(state, info.group) as i32, 0, last, 1).when(!able, OFF);
    ui.add_with(part, b"Group", name.bytes());

    let folder = files.is_folder(me.file);
    let mut i = 0;
    while i < 9 {
        let (row, column) = (i / 3, i % 3);
        if column < 2 || folder {
            let place = right_place(scale, area, row, column + 1);
            let part = Part::new(Widget::CheckBox, RIGHTS + i, place)
                .when(info.mode & (0o400 >> i) != 0, ON)
                .when(info.owner != ME.user, OFF);
            ui.add_with(part, right_name(column, folder).bytes(), row_name(row).bytes());
        }
        i += 1;
    }
    let part = Part::new(Widget::Note, NOTE, note_place(scale, area)).with(OWN);
    ui.add(part, note(state, &info));
}

pub fn draw(state: &Desktop, slot: u32, area: Rect, p: &mut Painter) {
    let me = &state.apps.users;
    let place = path_place(p.scale, area, PATH);
    form::draw(state, slot, PATH, &me.path, place, words!("Type where it is"), p);
    let Ok(info) = state.apps.files.info(me.file) else { return };
    let quiet = p.colour(Role::Quiet);
    let scale = p.scale;
    p.text(Face::Body, owner_place(scale, area, false, true), Align::Left, words!("Owner"), quiet);
    p.text(Face::Body, owner_place(scale, area, true, true), Align::Left, words!("Group"), quiet);
    let mut row = 0;
    while row < 3 {
        p.text(Face::Body, right_place(scale, area, row, 0), Align::Left, row_name(row), quiet);
        row += 1;
    }
    p.text(Face::Body, note_place(scale, area), Align::Left, note(state, &info), quiet);
}
