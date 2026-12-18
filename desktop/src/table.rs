//! A list with columns, for programs that show one. A program says what is in it with a
//! [`Table`], and the functions here draw it, describe it and move through it.

use chos_shell::text::Text;

use crate::apps::{self, Act, Input};
use crate::control::{CHOSEN, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max};
use crate::state::{NONE, State};
use crate::theme::Role;
use crate::words::Words;

/// The part that is the list. Only one table can be in a window at a time.
pub const LIST: u32 = 0xf000;
const HEADS: u32 = 0xf001;
const EMPTY: u32 = 0xf0ff;
const ROWS: u32 = 0x1_0000;

const ROW: i32 = 30;
const HEAD: i32 = 28;

/// What stands in one place of the table.
pub type Cell = Text<160>;

#[derive(Clone, Copy)]
pub struct Column {
    pub name: Words,
    /// At 100%. 0 for the one that gets the rest of the room.
    width: i32,
    /// It is left out of a table that is not as wide as this.
    least: i32,
}

impl Column {
    pub const fn new(name: Words, width: i32) -> Column {
        Column { name, width, least: 0 }
    }

    pub const fn from(self, least: i32) -> Column {
        Column { least, ..self }
    }

    fn fits(&self, scale: Scale, area: Rect) -> bool {
        area.w >= scale.px(self.least)
    }
}

/// What a program shows in a table.
pub trait Table {
    const NAME: Words;
    const COLUMNS: u32;

    fn column(number: u32) -> Column;

    fn count(state: &State) -> u32;

    /// The row that is chosen, or [`NONE`].
    fn chosen(state: &State) -> u32;

    fn choose(state: &mut State, row: u32);

    /// Writes what is in a column. The first one says what the row is.
    fn cell(state: &State, row: u32, column: u32, out: &mut Cell);

    /// True if rows can have a dot in front of them.
    const MARKS: bool = false;

    /// The colour of that dot, or 0 for none. It only repeats what one of the columns says.
    fn mark(_state: &State, _row: u32) -> u32 {
        0
    }

    /// What stands there if there are no rows.
    fn empty(state: &State) -> Words;
}

/// What came of something that happened in a table.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Did {
    Nothing = 0,
    Chose = 1,
    /// A double click or Enter on a row.
    Opened = 2,
}

/// Where the rows are, which is what scrolls. `area` is the whole table.
pub fn list(scale: Scale, area: Rect) -> Rect {
    let head = scale.px(HEAD);
    Rect { y: area.y + head, h: max(area.h - head, 0), ..area }
}

pub fn height<T: Table>(state: &State) -> i32 {
    T::count(state) as i32 * state.px(ROW)
}

/// The place of a column in a row, without the room between columns.
fn place<T: Table>(scale: Scale, area: Rect, column: u32) -> Rect {
    let right = area.right() - scale.px(16);
    let mut free = right - area.x - scale.px(16);
    let mut i = 0;
    while i < T::COLUMNS {
        let one = T::column(i);
        if one.fits(scale, area) {
            free -= scale.px(one.width);
        }
        i += 1;
    }
    let mut x = area.x + scale.px(16);
    let mut i = 0;
    loop {
        let one = T::column(i);
        let w = match one.width {
            _ if !one.fits(scale, area) => 0,
            0 => max(free, 0),
            w => scale.px(w),
        };
        if i == column {
            return Rect { x, w: max(w - scale.px(10), 0), ..area };
        }
        x += w;
        i += 1;
    }
}

fn row_place(state: &State, slot: u32, list: Rect, row: u32) -> Rect {
    let h = state.px(ROW);
    Rect { y: list.y - state.window(slot).scroll + row as i32 * h, h, ..list }
}

pub fn parts<T: Table>(state: &State, slot: u32, area: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let head = Rect { h: scale.px(HEAD), ..area };
    let mut i = 0;
    while i < T::COLUMNS {
        let at = place::<T>(scale, head, i);
        if at.w > 0 {
            ui.add(Part::new(Widget::Note, HEADS + i, at).with(OWN), T::column(i).name);
        }
        i += 1;
    }
    let list = list(scale, area);
    if !ui.open(Part::new(Widget::List, LIST, list), T::NAME) {
        return;
    }
    let old = ui.narrow(list, true);
    let (count, chosen) = (T::count(state), T::chosen(state));
    if count == 0 {
        ui.add(Part::new(Widget::Note, EMPTY, empty_place(scale, list)).with(OWN), T::empty(state));
    }
    let mut row = first_row(state, slot);
    while row < count && !ui.is_done() {
        let at = row_place(state, slot, list, row);
        if at.y >= list.bottom() {
            break;
        }
        let (mut name, mut about) = (Cell::new(), Text::<400>::new());
        if ui.reads() {
            T::cell(state, row, 0, &mut name);
            let mut i = 1;
            while i < T::COLUMNS {
                let mut cell = Cell::new();
                T::cell(state, row, i, &mut cell);
                if !cell.is_empty() {
                    about.add(if about.is_empty() { b"" } else { b", " });
                    about.add(cell.bytes());
                }
                i += 1;
            }
        }
        let part = Part::new(Widget::Row, ROWS + row, at).when(row == chosen, CHOSEN);
        ui.add_with(part, name.bytes(), about.bytes());
        row += 1;
    }
    ui.widen(old, true);
    ui.close();
}

fn first_row(state: &State, slot: u32) -> u32 {
    (max(state.window(slot).scroll, 0) / state.px(ROW)) as u32
}

fn empty_place(scale: Scale, list: Rect) -> Rect {
    let h = scale.px(ROW).min(list.h);
    Rect { x: list.x + scale.px(16), w: max(list.w - scale.px(32), 0), h, ..list }
}

/// What is left of the first column for its words, after the dot.
fn after_mark(scale: Scale, at: Rect) -> Rect {
    let by = scale.px(18);
    Rect { x: at.x + by, w: max(at.w - by, 0), ..at }
}

pub fn draw<T: Table>(state: &State, slot: u32, area: Rect, p: &mut Painter) {
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let head = Rect { h: p.px(HEAD), ..area };
    let mut i = 0;
    while i < T::COLUMNS {
        let mut at = place::<T>(p.scale, head, i);
        if i == 0 && T::MARKS {
            at = after_mark(p.scale, at);
        }
        p.text(Face::Caption, at, Align::Left, T::column(i).name, quiet);
        i += 1;
    }
    p.fill(Rect { y: head.bottom() - 1, h: 1, ..head }, 0, p.colour(Role::Outline));

    let list = list(p.scale, area);
    let old = p.narrow(list);
    let (count, chosen) = (T::count(state), T::chosen(state));
    if count == 0 {
        p.text(Face::Body, empty_place(p.scale, list), Align::Left, T::empty(state), quiet);
    }
    let mut row = first_row(state, slot);
    while row < count {
        let at = row_place(state, slot, list, row);
        if at.y >= list.bottom() {
            break;
        }
        let back = Rect { x: at.x + p.px(6), w: at.w - p.px(20), ..at }.inset(1);
        p.row(back, row == chosen, state.active == slot);
        let colour = T::mark(state, row);
        let mut i = 0;
        while i < T::COLUMNS {
            let mut here = place::<T>(p.scale, at, i);
            if i == 0 && T::MARKS {
                if colour != 0 {
                    let size = p.px(8);
                    let dot = Rect::new(here.x, here.y + (here.h - size) / 2, size, size);
                    p.fill(dot, size / 2, colour);
                }
                here = after_mark(p.scale, here);
            }
            if here.w > 0 {
                let mut cell = Cell::new();
                T::cell(state, row, i, &mut cell);
                let ink = if i == 0 { text } else { quiet };
                p.text(Face::Body, here, Align::Left, cell.bytes(), ink);
            }
            i += 1;
        }
        row += 1;
    }
    p.widen(old);
}

/// Handles the mouse on the rows, and the keys that go from row to row.
pub fn event<T: Table>(state: &mut State, slot: u32, input: &Input) -> Did {
    match input.act {
        Act::Press | Act::Menu => {
            let row = input.part.wrapping_sub(ROWS);
            if input.part < ROWS || row >= T::count(state) {
                return Did::Nothing;
            }
            T::choose(state, row);
            let twice = matches!(input.act, Act::Press) && input.code == 1;
            if twice { Did::Opened } else { Did::Chose }
        }
        Act::Key => key::<T>(state, slot, input.code),
        _ => Did::Nothing,
    }
}

fn key<T: Table>(state: &mut State, slot: u32, code: u32) -> Did {
    let count = T::count(state) as i32;
    let chosen = T::chosen(state);
    if count == 0 {
        return Did::Nothing;
    }
    let page = max(apps::view(state, slot).h / state.px(ROW) - 1, 1);
    let row = if chosen == NONE { -1 } else { chosen as i32 };
    let wanted = match code {
        key::UP => row - 1,
        key::DOWN => row + 1,
        key::PAGE_UP => row - page,
        key::PAGE_DOWN => row + page,
        key::HOME => 0,
        key::END => count - 1,
        key::ENTER if chosen != NONE => return Did::Opened,
        _ => return Did::Nothing,
    };
    let wanted = limit(wanted, 0, count - 1);
    T::choose(state, wanted as u32);
    show(state, slot, wanted as u32);
    Did::Chose
}

/// Scrolls until a row can be seen.
pub fn show(state: &mut State, slot: u32, row: u32) {
    let h = state.px(ROW);
    state.scroll_to(slot, Rect::new(0, row as i32 * h, 1, h));
}
