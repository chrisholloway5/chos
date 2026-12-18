//! Storage: what takes up room in the file tree, the largest files, and emptying the bin.
//! Everything is counted again whenever a file changes.

use chos_shell::files::{BLOCK, BLOCKS, ENTRIES, FILE, Files, Id, READ, Style};
use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, ME, Program, folders, paint_parts};
use crate::ask::Ask;
use crate::control::{CHOSEN, MAIN, OFF, OWN, PASS, Part, Ui, Widget};
use crate::draw::{AWAY, Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, max, min};
use crate::icon::{self, Icon};
use crate::place::Action;
use crate::state::{NONE, State as Desktop};
use crate::theme::{Role, fade};
use crate::tile;
use crate::words;
use crate::words::{Words, amount};

#[repr(C)]
pub struct State {
    /// The folder that is taken apart.
    folder: Id,
    /// The selected row, or nothing.
    chosen: Id,
    /// What the list shows, the largest first.
    rows: [Id; ENTRIES],
    count: u32,
    /// 1 for the largest files of all, 0 for what is in `folder`.
    largest: u32,
    ask: Ask,
    /// How many things are in the bin, and how many bytes.
    binned: u32,
    binned_bytes: u32,
    /// For each file or folder, by its number: the bytes of all files in it, and how many.
    bytes: [u32; ENTRIES],
    inside: [u32; ENTRIES],
}

pub type Memory = State;

// The numbers of the parts.
const USED: u32 = 1;
const EMPTY: u32 = 2;
const FOLDERS: u32 = 4;
const LARGEST: u32 = 5;
const UP: u32 = 7;
const PATH: u32 = 8;
const LIST: u32 = 9;
const SHOW: u32 = 10;
const DELETE: u32 = 11;
const HINT: u32 = 12;
const ROWS: u32 = 0x1_0000;

/// [`Ask::about`].
const EMPTYING: u32 = 1;

pub struct This;

impl Program for This {
    const APP: App = App::Storage;
    const NAME: Words = words!("Storage");
    const WORDS: Words = words!("disk space room clean up usage largest files du df bin");
    const GROUP: Group = Group::System;
    const ICON: Icon = Icon::Storage;
    const SIZE: [i32; 2] = [700, 560];
    const SMALLEST: [i32; 2] = [480, 380];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const FIRST: u32 = LIST;

    fn start(state: &mut Desktop, _slot: u32) {
        let me = &mut state.apps.storage;
        me.folder = Id::TOP;
        me.chosen = Id::NONE;
        me.largest = 0;
        me.ask.close();
        count(state);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        if state.apps.storage.ask.is_open() {
            let mut text = Line::new();
            question(state, &mut text);
            let ask = &state.apps.storage.ask;
            ask.parts(state.scale(), body, QUESTION.bytes(), text.bytes(), &ANSWERS, ui);
        } else {
            parts(state, slot, body, ui);
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        let mouse = p.mouse;
        let asking = state.apps.storage.ask.is_open();
        if asking {
            p.mouse = AWAY;
        }
        draw(state, slot, body, p);
        if asking {
            parts(state, slot, body, &mut Ui::paint(p, 0));
            p.mouse = mouse;
            let mut text = Line::new();
            question(state, &mut text);
            let pressed = state.pressed_in(slot);
            let ask = &state.apps.storage.ask;
            ask.draw(p, body, QUESTION.bytes(), text.bytes(), &ANSWERS, pressed);
        } else {
            paint_parts::<Self>(state, slot, body, p);
        }
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        let me = &mut state.apps.storage;
        if me.ask.is_open() {
            let answer = me.ask.answer(id, ANSWERS.len() as u32);
            return answered(state, answer);
        }
        match id {
            EMPTY => me.ask.open(EMPTYING),
            FOLDERS | LARGEST => {
                me.largest = id - FOLDERS;
                me.chosen = Id::NONE;
                state.window_mut(slot).scroll = 0;
                count(state);
            }
            UP => go_up(state, slot),
            SHOW => show(state),
            DELETE => delete(state),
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
        state.apps.storage.count as i32 * state.px(ROW)
    }

    fn menu(state: &Desktop, _slot: u32) -> &'static [Action] {
        if state.apps.storage.chosen.exists() { &[Action::Open, Action::Delete] } else { &[] }
    }

    fn can(state: &Desktop, _slot: u32, action: Action) -> bool {
        let me = &state.apps.storage;
        matches!(action, Action::Open | Action::Delete) && me.chosen.exists() && !me.ask.is_open()
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        match action {
            Action::Open => open(state, slot),
            Action::Delete => delete(state),
            _ => {}
        }
    }

    fn is_asking(state: &Desktop, _slot: u32) -> bool {
        state.apps.storage.ask.is_open()
    }

    /// Nothing is lost if this is never answered.
    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn refresh(state: &mut Desktop, _slot: u32) {
        count(state);
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.storage;
        if me.count as usize > ENTRIES || me.largest > 1 || me.ask.about > EMPTYING {
            return Err("storage lists more than there is");
        }
        if !state.apps.files.is_folder(me.folder) {
            return Err("storage shows a folder that is gone");
        }
        Ok(())
    }
}

// ---- Counting ----

/// Adds everything up, and makes the list.
fn count(state: &mut Desktop) {
    let files = &state.apps.files;
    let me = &mut state.apps.storage;
    if !files.is_there(me.folder) {
        me.folder = Id::TOP;
    }
    me.bytes = [0; ENTRIES];
    me.inside = [0; ENTRIES];
    let mut number = 0;
    while number < ENTRIES as u32 {
        let id = files.with_number(number);
        number += 1;
        let Ok(info) = files.info(id) else { continue };
        if info.kind != FILE {
            continue;
        }
        // The file itself counts, and every folder that it is in.
        let mut at = id;
        loop {
            me.bytes[at.number() as usize] += info.size;
            me.inside[at.number() as usize] += 1;
            match files.parent(at) {
                Ok(parent) if parent != at => at = parent,
                _ => break,
            }
        }
    }

    (me.binned, me.binned_bytes) = (0, 0);
    let mut id = files.first_in_bin(ME);
    while id.exists() {
        me.binned += 1;
        me.binned_bytes += me.bytes[id.number() as usize];
        id = files.next_in_bin(ME, id);
    }
    if me.binned == 0 {
        me.ask.close();
    }

    me.count = 0;
    if me.largest != 0 {
        let mut number = 0;
        while number < ENTRIES as u32 {
            let id = files.with_number(number);
            number += 1;
            if is_open_file(files, id) {
                me.insert(id);
            }
        }
    } else {
        // A folder that is closed to us just looks empty.
        let mut id = files.first(ME, me.folder).unwrap_or(Id::NONE);
        while id.exists() {
            me.insert(id);
            id = files.next(id).unwrap_or(Id::NONE);
        }
    }
    if me.place_of(me.chosen) == NONE {
        me.chosen = Id::NONE;
    }
}

/// True for a file that is not in the bin, in a folder whose names we may read.
fn is_open_file(files: &Files, id: Id) -> bool {
    if !files.is_there(id) || files.is_folder(id) {
        return false;
    }
    match files.parent(id) {
        Ok(folder) => files.allowed(ME, folder, READ).is_ok(),
        Err(_) => false,
    }
}

impl State {
    fn bytes_in(&self, id: Id) -> u32 {
        self.bytes[id.number() as usize]
    }

    /// Puts something in the list, after everything that is at least as large.
    fn insert(&mut self, id: Id) {
        let mut at = self.count as usize;
        if at >= ENTRIES {
            return;
        }
        while at > 0 && self.bytes_in(self.rows[at - 1]) < self.bytes_in(id) {
            self.rows[at] = self.rows[at - 1];
            at -= 1;
        }
        self.rows[at] = id;
        self.count += 1;
    }

    fn place_of(&self, id: Id) -> u32 {
        let mut row = 0;
        while row < self.count {
            if self.rows[row as usize] == id {
                return row;
            }
            row += 1;
        }
        NONE
    }
}

// ---- What can be done ----

fn answered(state: &mut Desktop, answer: u32) {
    if answer == NONE {
        return;
    }
    state.apps.storage.ask.close();
    if answer != 0 {
        return;
    }
    let before = state.apps.files.usage().blocks;
    let mut id = state.apps.files.first_in_bin(ME);
    while id.exists() {
        let next = state.apps.files.next_in_bin(ME, id);
        if let Err(error) = state.apps.files.remove_tree(ME, id) {
            state.notice(error.text());
        }
        id = next;
    }
    let freed = before.saturating_sub(state.apps.files.usage().blocks) as u64;
    if state.apps.files.first_in_bin(ME).exists() {
        return;
    }
    let mut text = Text::<64>::new();
    text.add(b"The bin is empty. That made room for ");
    amount(freed * BLOCK as u64, &mut text);
    state.notice(text.bytes());
}

/// Goes into the selected folder, or shows where the selected file is.
fn open(state: &mut Desktop, slot: u32) {
    let me = &state.apps.storage;
    if state.apps.files.is_folder(me.chosen) && me.largest == 0 {
        let folder = me.chosen;
        go(state, slot, folder, Id::NONE);
    } else {
        show(state);
    }
}

fn go_up(state: &mut Desktop, slot: u32) {
    let folder = state.apps.storage.folder;
    if let Ok(parent) = state.apps.files.parent(folder)
        && parent != folder
    {
        // The folder that we came from stays in sight.
        go(state, slot, parent, folder);
    }
}

fn go(state: &mut Desktop, slot: u32, folder: Id, chosen: Id) {
    let me = &mut state.apps.storage;
    me.folder = folder;
    me.chosen = chosen;
    state.window_mut(slot).scroll = 0;
    state.window_mut(slot).focus = 0;
    count(state);
    show_chosen(state, slot);
}

/// Opens Files, at the selected folder or at the one with the selected file.
fn show(state: &mut Desktop) {
    let chosen = state.apps.storage.chosen;
    if !state.apps.files.is_there(chosen) {
        return;
    }
    let folder = if state.apps.files.is_folder(chosen) {
        chosen
    } else {
        state.apps.files.parent(chosen).unwrap_or(Id::TOP)
    };
    let window = state.open_window(App::Files);
    if window != NONE {
        folders::show(state, window, folder);
    }
}

/// Puts the selected thing in the bin, like Files does.
fn delete(state: &mut Desktop) {
    let chosen = state.apps.storage.chosen;
    if chosen.exists()
        && let Err(error) = state.apps.files.recycle(ME, chosen)
    {
        state.notice(error.text());
    }
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let me = &mut state.apps.storage;
    if me.ask.is_open() {
        if matches!(input.act, Act::Key) {
            let answer = me.ask.key(input.code, ANSWERS.len() as u32);
            answered(state, answer);
        }
        return;
    }
    match input.act {
        Act::Press | Act::Menu => {
            let row = input.part.wrapping_sub(ROWS);
            if input.part == LIST {
                me.chosen = Id::NONE;
            } else if row < me.count {
                me.chosen = me.rows[row as usize];
                if input.code == 1 && matches!(input.act, Act::Press) {
                    open(state, slot);
                }
            }
        }
        Act::Key => typed_key(state, slot, input.code),
        Act::Drag | Act::Release | Act::Char => {}
    }
}

fn typed_key(state: &mut Desktop, slot: u32, code: u32) {
    let me = &state.apps.storage;
    let last = me.count as i32 - 1;
    let now = me.place_of(me.chosen);
    let row = match code {
        key::ENTER if now != NONE => return open(state, slot),
        key::DELETE => return delete(state),
        key::BACKSPACE if me.largest == 0 => return go_up(state, slot),
        key::HOME => 0,
        key::END => last,
        key::UP if now != NONE => max(now as i32 - 1, 0),
        key::DOWN if now != NONE => min(now as i32 + 1, last),
        key::UP | key::DOWN => 0,
        _ => return,
    };
    if last >= 0 {
        state.apps.storage.chosen = state.apps.storage.rows[row as usize];
        show_chosen(state, slot);
    }
}

fn show_chosen(state: &mut Desktop, slot: u32) {
    let row = state.apps.storage.place_of(state.apps.storage.chosen);
    if row != NONE {
        let h = state.px(ROW);
        state.scroll_to(slot, Rect::new(0, row as i32 * h, 1, h));
    }
}

// ---- Where things are ----

const PAD: i32 = 16;
const ROW: i32 = 42;

struct Plan {
    card: Rect,
    empty: Rect,
    pair: Rect,
    up: Rect,
    path: Rect,
    list: Rect,
    foot: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let (pad, gap, h) = (scale.px(PAD), scale.px(8), scale.px(32));
    let card = Rect::new(body.x + pad, body.y + pad, body.w - 2 * pad, scale.px(86));
    let w = scale.px(132);
    let empty = Rect::new(card.right() - pad - w, card.y + scale.px(14), w, h);
    let pair = Rect::new(card.x, card.bottom() + scale.px(12), scale.px(236), h);
    let up = Rect { x: pair.right() + gap, w: h, ..pair };
    let path = Rect { x: up.right() + gap, w: card.right() - up.right() - gap, ..pair };
    let foot = Rect { y: body.bottom() - scale.px(56), h: scale.px(56), ..body };
    let top = pair.bottom() + gap;
    Plan {
        card,
        empty,
        pair,
        up,
        path,
        list: Rect { y: top, h: max(foot.y - top, 1), ..body },
        foot,
    }
}

fn foot_button(scale: Scale, foot: Rect, number: i32) -> Rect {
    let (w, h) = (scale.px(124), scale.px(32));
    let x = foot.right() - scale.px(PAD) - w - number * (w + scale.px(8));
    Rect::new(x, foot.y + (foot.h - h) / 2, w, h)
}

fn half(area: Rect, number: i32) -> Rect {
    let w = area.w / 2;
    Rect { x: area.x + number * w, w, ..area }
}

fn row_place(state: &Desktop, slot: u32, list: Rect, row: u32) -> Rect {
    let h = state.px(ROW);
    Rect { y: list.y - state.window(slot).scroll + row as i32 * h, h, ..list }
}

// ---- In words ----

type Line = Text<200>;

const WAYS: [Words; 2] = [words!("Folders"), words!("Largest files")];
const QUESTION: Words = words!("Empty the Recycle Bin?");
const ANSWERS: [Words; 2] = [words!("Empty it"), words!("Cancel")];

fn question(state: &Desktop, out: &mut Line) {
    let me = &state.apps.storage;
    out.number(me.binned as u64);
    out.add(if me.binned == 1 { b" thing is".as_slice() } else { b" things are" });
    out.add(b" deleted for good. This cannot be undone.");
}

/// How full it is.
fn used(state: &Desktop, out: &mut Line) {
    amount(state.apps.files.usage().blocks as u64 * BLOCK as u64, out);
    out.add(b" of ");
    amount((BLOCKS * BLOCK) as u64, out);
    out.add(b" is used");
}

fn used_more(state: &Desktop, out: &mut Line) {
    let me = &state.apps.storage;
    out.number(state.apps.files.usage().entries as u64);
    out.add(b" of ");
    out.number(ENTRIES as u64);
    out.add(b" files and folders. ");
    if me.binned == 0 {
        out.add(b"The bin is empty.");
    } else {
        amount(me.binned_bytes as u64, out);
        out.add(b" of it is in the bin.");
    }
}

/// What a row is called: its name, or the whole path in the list of the largest files.
fn name_of(state: &Desktop, id: Id, out: &mut Text<{ chos_shell::files::PATH_TEXT }>) {
    if state.apps.storage.largest == 0 {
        out.add(state.apps.files.windows_name(id));
    } else if state.apps.files.path(id, Style::Windows, out).is_err() {
        out.clear();
    }
}

/// How large a row is, and how much is in it.
fn say_size(state: &Desktop, id: Id, out: &mut Line) {
    let me = &state.apps.storage;
    let inside = me.inside[id.number() as usize];
    if inside == 0 {
        return out.add(b"Empty");
    }
    amount(me.bytes_in(id) as u64, out);
    if state.apps.files.is_folder(id) {
        out.add(b" in ");
        out.number(inside as u64);
        out.add(if inside == 1 { b" file".as_slice() } else { b" files" });
    }
}

const FOOT: Words = words!("Files are only in memory, and shutting down erases them.");

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let plan = plan(state.scale(), body);
    let me = &state.apps.storage;
    if ui.reads() {
        let (mut name, mut about) = (Line::new(), Line::new());
        used(state, &mut name);
        used_more(state, &mut about);
        let note = Rect { w: plan.empty.x - plan.card.x, ..plan.card };
        let note = Part::new(Widget::Note, USED, note).with(OWN);
        ui.add_with(note, name.bytes(), about.bytes());
    }
    let empty = Part::new(Widget::Button, EMPTY, plan.empty).when(me.binned == 0, OFF);
    ui.add(empty, words!("Empty the bin"));
    let mut i = 0;
    while i < 2 {
        let part = Part::new(Widget::Option, FOLDERS + i, half(plan.pair, i as i32)).with(OWN);
        ui.add(part.when(me.largest == i, CHOSEN).when(me.largest != i, PASS), WAYS[i as usize]);
        i += 1;
    }
    if me.largest == 0 {
        let up = Part::new(Widget::Tool, UP, plan.up).icon(Icon::Up);
        ui.add(up.when(me.folder == Id::TOP, OFF), words!("Up"));
        if ui.reads() {
            let mut path = Text::new();
            let _ = state.apps.files.path(me.folder, Style::Windows, &mut path);
            ui.add(Part::new(Widget::Note, PATH, plan.path).with(OWN), path.bytes());
        }
    }
    if ui.open(Part::new(Widget::List, LIST, plan.list).with(OWN), WAYS[me.largest as usize]) {
        let old = ui.narrow(plan.list, true);
        let mut row = 0;
        while row < me.count && !ui.is_done() {
            let id = me.rows[row as usize];
            let (mut name, mut size) = (Text::new(), Line::new());
            if ui.reads() {
                name_of(state, id, &mut name);
                say_size(state, id, &mut size);
            }
            let place = row_place(state, slot, plan.list, row);
            let part = Part::new(Widget::Row, ROWS + row, place).with(OWN);
            ui.add_with(part.when(me.chosen == id, CHOSEN), name.bytes(), size.bytes());
            row += 1;
        }
        ui.widen(old, true);
        ui.close();
    }
    if me.chosen.exists() {
        let show = Part::new(Widget::Button, SHOW, foot_button(state.scale(), plan.foot, 1));
        ui.add(show.with(MAIN), words!("Show in Files"));
        let delete = Part::new(Widget::Button, DELETE, foot_button(state.scale(), plan.foot, 0));
        ui.add(delete, words!("Delete"));
    } else if ui.reads() {
        ui.add(Part::new(Widget::Note, HINT, plan.foot).with(OWN), FOOT);
    }
}

// ---- Drawing ----

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let plan = plan(p.scale, body);
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let me = &state.apps.storage;
    draw_card(state, &plan, p);

    // Which of the two lists it is.
    let mut i = 0;
    p.fill(plan.pair, p.px(5), p.colour(Role::Control));
    while i < 2 {
        let place = half(plan.pair, i);
        let on = me.largest == i as u32;
        if on {
            p.fill(place, p.px(5), p.look.accent());
        } else {
            p.hover(place, p.px(5), false);
        }
        let ink = if on { p.look.on_accent() } else { text };
        p.text(Face::Body, place, Align::Middle, WAYS[i as usize], ink);
        i += 1;
    }
    p.outline(plan.pair, p.px(5), 1.0, p.colour(Role::Outline));
    if me.largest == 0 {
        let mut path = Text::new();
        let _ = state.apps.files.path(me.folder, Style::Windows, &mut path);
        p.text(Face::Body, plan.path, Align::Left, path.bytes(), quiet);
    }

    p.fill(Rect { h: 1, ..plan.list }, 0, p.colour(Role::Outline));
    let old = p.narrow(plan.list);
    draw_rows(state, slot, plan.list, p);
    p.widen(old);
    p.fill(Rect { h: 1, ..plan.foot }, 0, p.colour(Role::Outline));
    if !me.chosen.exists() {
        let inside =
            Rect { x: plan.foot.x + p.px(PAD), w: plan.foot.w - p.px(2 * PAD), ..plan.foot };
        p.text(Face::Body, inside, Align::Left, FOOT, quiet);
    }
}

fn draw_card(state: &Desktop, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.storage;
    let pad = p.px(PAD);
    tile::back(p, plan.card);
    let (mut name, mut about) = (Line::new(), Line::new());
    used(state, &mut name);
    used_more(state, &mut about);
    let left = plan.card.x + pad;
    let first = Rect::new(left, plan.card.y + p.px(9), plan.empty.x - pad - left, p.px(22));
    p.text(Face::Strong, first, Align::Left, name.bytes(), p.colour(Role::Text));
    let second = Rect { y: first.bottom(), h: p.px(18), ..first };
    p.text(Face::Caption, second, Align::Left, about.bytes(), p.colour(Role::Quiet));

    let h = p.px(8);
    let bar = Rect::new(left, plan.card.bottom() - p.px(14) - h, plan.card.w - 2 * pad, h);
    p.fill(bar, h / 2, p.colour(Role::Outline));
    let part = |bytes: u64| {
        let all = (BLOCKS * BLOCK) as u64;
        min((bar.w as u64 * bytes).div_ceil(all) as i32, bar.w)
    };
    let used = part(state.apps.files.usage().blocks as u64 * BLOCK as u64);
    if used > 0 {
        // A bar that is round at both ends is never narrower than it is high.
        let used = max(used, h);
        p.fill(Rect { w: used, ..bar }, h / 2, p.look.accent());
        let binned = min(part(me.binned_bytes as u64), used);
        if binned > 0 {
            let x = bar.x + used - binned;
            p.fill(Rect { x, w: binned, ..bar }, h / 2, fade(p.colour(Role::Text), 45));
        }
    }
}

fn draw_rows(state: &Desktop, slot: u32, list: Rect, p: &mut Painter) {
    let me = &state.apps.storage;
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    if me.count == 0 {
        let line = Rect { y: list.y + p.px(16), h: p.px(24), ..list };
        p.text(Face::Body, line, Align::Middle, words!("There is nothing in it"), quiet);
        return;
    }
    // The bar of each row is its part of the largest one.
    let most = max(me.bytes_in(me.rows[0]) as i32, 1) as u64;
    let mut row = (state.window(slot).scroll / p.px(ROW)) as u32;
    while row < me.count {
        let place = row_place(state, slot, list, row);
        if place.y >= list.bottom() {
            return;
        }
        let id = me.rows[row as usize];
        row += 1;
        let back = Rect { x: place.x + p.px(8), w: place.w - p.px(24), ..place }.inset(1);
        p.row(back, me.chosen == id, state.active == slot);
        let size = p.px(20);
        let mark = Rect::new(back.x + p.px(8), place.y + (place.h - size) / 2, size, size);
        let folder = state.apps.files.is_folder(id);
        icon::picture(p, if folder { Icon::YellowFolder } else { Icon::Paper }, mark);
        let left = mark.right() + p.px(10);
        let right = back.right() - p.px(8);
        let room = min((right - left) * 2 / 5, p.px(190));
        let mut words = Line::new();
        say_size(state, id, &mut words);
        let end = Rect { x: right - room, w: room, h: p.px(22), y: place.y + p.px(5) };
        p.text(Face::Body, end, Align::Right, words.bytes(), quiet);
        let mut name = Text::new();
        name_of(state, id, &mut name);
        let line = Rect { x: left, w: end.x - p.px(8) - left, ..end };
        p.text(Face::Body, line, Align::Left, name.bytes(), text);
        let bar = Rect::new(left, end.bottom() + p.px(4), right - left, p.px(4));
        p.fill(bar, p.px(2), p.colour(Role::Outline));
        let w = (bar.w as u64 * me.bytes_in(id) as u64).div_ceil(most) as i32;
        if w > 0 {
            p.fill(Rect { w: max(w, bar.h), ..bar }, p.px(2), p.look.accent());
        }
    }
}
