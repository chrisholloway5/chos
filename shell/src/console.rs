//! A text screen with scrollback, and the line being typed at the bottom of it.
//!
//! The desktop draws [`Console::row`] for each visible row and the cursor, and passes
//! on key presses. Drawing only reads, so many GPU threads can do it at once.

use crate::text::{Text, copy, decode, encode, is_middle};

/// The widest screen.
pub const COLUMNS: usize = 160;
/// How many lines are kept, counting the visible ones.
pub const LINES: usize = 512;
/// The longest command line, in bytes.
pub const LINE: usize = 1024;
/// How many past command lines are kept.
pub const HISTORY: usize = 64;
/// The longest prompt, in bytes.
pub const PROMPT: usize = 64;

/// What a piece of text is. The desktop picks a colour for each.
pub const PLAIN: u32 = 0;
pub const ERROR: u32 = 1;
pub const FOLDER: u32 = 2;
pub const PROMPTED: u32 = 3;

/// One character on the screen: the style in the top byte, the Unicode number below.
pub type Cell = u32;

pub fn cell_code(cell: Cell) -> u32 {
    cell & 0xff_ffff
}

pub fn cell_style(cell: Cell) -> u32 {
    cell >> 24
}

/// Keys that do something other than type a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Key {
    Enter = 1,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Escape,
    /// Ctrl+Left and Ctrl+Right.
    WordLeft,
    WordRight,
    /// Ctrl+Backspace or Ctrl+W.
    DeleteWord,
    /// Ctrl+U and Ctrl+K.
    DeleteToStart,
    DeleteToEnd,
    /// Ctrl+A.
    SelectAll,
    /// Ctrl+C: copies if something is selected, and otherwise stops the command.
    Interrupt,
    /// Ctrl+L.
    ClearScreen,
    /// Ctrl+X and Ctrl+V.
    Cut,
    Paste,
}

/// What the key press asks the rest of the system to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Action {
    None = 0,
    /// Run [`Console::line`].
    Run,
    /// Complete the word before the cursor.
    Complete,
    /// Stop the running command, or drop the line being typed.
    Stop,
    /// Take [`Console::copy`] to the clipboard.
    Copy,
    /// Take [`Console::cut`] to the clipboard.
    Cut,
    /// Give the clipboard to [`Console::paste`].
    Paste,
}

/// The command lines typed before.
#[repr(C)]
pub struct History {
    lines: [Text<LINE>; HISTORY],
    /// How many lines were ever added. Line `n` is kept in slot `n % HISTORY`.
    added: u64,
    /// Lines before this one are forgotten.
    start: u64,
}

impl History {
    /// The number of the oldest line kept. Numbers go up to [`History::end`].
    pub fn start(&self) -> u64 {
        let kept = self.added.saturating_sub(HISTORY as u64);
        if self.start > kept { self.start } else { kept }
    }

    /// One more than the number of the newest line.
    pub fn end(&self) -> u64 {
        self.added
    }

    pub fn line(&self, number: u64) -> &[u8] {
        if number < self.start() || number >= self.added {
            return b"";
        }
        self.lines[number as usize % HISTORY].bytes()
    }

    pub fn clear(&mut self) {
        self.start = self.added;
    }

    fn add(&mut self, line: &[u8]) {
        let repeated =
            self.added > self.start() && crate::text::same(self.line(self.added - 1), line);
        if !line.is_empty() && !repeated {
            self.lines[self.added as usize % HISTORY].set(line);
            self.added += 1;
        }
    }
}

/// A position in the text that stays the same when the screen scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Spot {
    line: u64,
    /// As wide as `line`, so there is no gap of unknown bytes after it.
    column: u64,
}

impl Spot {
    fn before(self, other: Spot) -> bool {
        self.line < other.line || self.line == other.line && self.column < other.column
    }
}

/// Where the cursor is on the screen. Off the screen when `row` is `u32::MAX`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Cursor {
    pub row: u32,
    pub column: u32,
}

/// Zeroed memory, then [`Console::start`].
#[repr(C)]
pub struct Console {
    pub history: History,
    /// Goes up whenever the picture changes, so the desktop knows when to draw.
    pub changes: u32,
    columns: u32,
    rows: u32,
    /// Lines are numbered from 0 for ever. Line `n` is kept in row `n % LINES`.
    top: u64,
    /// The line where text is being added.
    bottom: u64,
    column: u32,
    /// How many lines the view is scrolled up.
    scroll: u32,
    /// The start of a character that has not fully arrived.
    partial: Text<4>,

    /// 1 while a line can be typed.
    editing: u32,
    /// The line where the prompt starts.
    edit_top: u64,
    prompt: Text<PROMPT>,
    input: Text<LINE>,
    /// Positions in `input`, in bytes.
    at: u32,
    /// The other end of the selection in `input`. Equal to `at` if there is none.
    anchor: u32,
    cursor: Spot,
    /// Which line of the history is shown. Equal to the end for the new line.
    browsing: u64,
    /// The new line, while an old one is shown.
    draft: Text<LINE>,

    /// The selection made with the mouse. Equal if there is none.
    select_from: Spot,
    select_to: Spot,

    lengths: [u32; LINES],
    /// 1 if the line goes on in the next one because it did not fit.
    wrapped: [u32; LINES],
    cells: [[Cell; COLUMNS]; LINES],
}

/// Codes that are not something to show.
pub(crate) fn is_control(code: u32) -> bool {
    matches!(code, 0..=0x1f | 0x7f..=0x9f)
}

fn clamp(value: usize, low: usize, high: usize) -> u32 {
    (if value < low { low } else { value.min(high) }) as u32
}

impl Console {
    pub fn start(&mut self, columns: usize, rows: usize) {
        self.columns = clamp(columns, 20, COLUMNS);
        self.rows = clamp(rows, 1, LINES / 2);
        self.clear();
        // The memory may come from a window that was closed.
        self.editing = 0;
        self.input.clear();
        self.at = 0;
        self.anchor = 0;
        self.history.clear();
        self.browsing = self.history.end();
    }

    /// Forgets all text on the screen.
    pub fn clear(&mut self) {
        // Line numbers carry on, so that old selections point at nothing.
        self.bottom += 1;
        self.top = self.bottom;
        self.lengths[self.slot(self.bottom)] = 0;
        self.wrapped[self.slot(self.bottom)] = 0;
        self.column = 0;
        self.scroll = 0;
        self.partial.clear();
        self.select_none();
    }

    /// Changes the size of the screen. Lines already there are not wrapped again: a
    /// narrower screen hides their ends, and a wider one shows them again.
    pub fn set_size(&mut self, columns: usize, rows: usize) {
        self.columns = clamp(columns, 20, COLUMNS);
        self.rows = clamp(rows, 1, LINES / 2);
        self.scroll_by(0);
        if self.editing != 0 {
            self.draw_input();
        }
    }

    fn slot(&self, line: u64) -> usize {
        line as usize % LINES
    }

    // ---- What the desktop draws ----

    pub fn columns(&self) -> usize {
        self.columns as usize
    }

    pub fn rows(&self) -> usize {
        self.rows as usize
    }

    /// The line shown in the first row.
    fn first_line(&self) -> u64 {
        let shown = self.bottom + 1 - self.top;
        let above = shown.saturating_sub(self.rows as u64);
        self.top + above - (self.scroll as u64).min(above)
    }

    /// The text in a visible row, counted from 0. Anything after it is empty.
    pub fn row(&self, row: usize) -> &[Cell] {
        let line = self.first_line() + row as u64;
        if row >= self.rows() || line > self.bottom {
            return &[];
        }
        let slot = self.slot(line);
        let length = self.lengths[slot].min(self.columns) as usize;
        &self.cells[slot][..length]
    }

    pub fn cursor(&self) -> Cursor {
        let spot = if self.editing != 0 {
            self.cursor
        } else {
            Spot { line: self.bottom, column: self.column.min(self.columns - 1) as u64 }
        };
        let first = self.first_line();
        if spot.line < first || spot.line >= first + self.rows as u64 {
            return Cursor { row: u32::MAX, column: 0 };
        }
        Cursor { row: (spot.line - first) as u32, column: spot.column as u32 }
    }

    /// How many lines there are above the view and in total, for a scroll bar.
    pub fn lines_above(&self) -> usize {
        (self.first_line() - self.top) as usize
    }

    pub fn lines_total(&self) -> usize {
        (self.bottom + 1 - self.top) as usize
    }

    /// Scrolls up by `lines`, or down if it is negative.
    pub fn scroll_by(&mut self, lines: i32) {
        let most = self.lines_total().saturating_sub(self.rows()) as i64;
        let wanted = self.scroll as i64 + lines as i64;
        self.scroll = wanted.clamp(0, most) as u32;
        self.changes = self.changes.wrapping_add(1);
    }

    // ---- Adding text ----

    fn new_line(&mut self) {
        self.bottom += 1;
        self.column = 0;
        let slot = self.slot(self.bottom);
        self.lengths[slot] = 0;
        self.wrapped[slot] = 0;
        if self.bottom - self.top >= LINES as u64 {
            self.top += 1;
        }
        // Someone reading further up should not see the text move.
        if self.scroll > 0 {
            let most = self.lines_total().saturating_sub(self.rows()) as u32;
            self.scroll = (self.scroll + 1).min(most);
        }
    }

    fn put(&mut self, code: u32, style: u32) {
        if self.column >= self.columns {
            let slot = self.slot(self.bottom);
            self.wrapped[slot] = 1;
            self.new_line();
        }
        let slot = self.slot(self.bottom);
        let column = self.column as usize;
        self.cells[slot][column] = code | style << 24;
        self.column += 1;
        self.lengths[slot] = self.lengths[slot].max(self.column);
    }

    /// Adds text. Understands new lines, tabs, going back to the start of the line,
    /// and the code that clears the screen. Other control codes are left out, so
    /// showing a strange file cannot do anything strange.
    pub fn write(&mut self, text: &[u8], style: u32) {
        let mut i = 0;
        while i < text.len() {
            let byte = text[i];
            i += 1;
            if !self.partial.is_empty() {
                if is_middle(byte) {
                    self.partial.push(byte);
                    self.finish_letter(style);
                    continue;
                }
                self.partial.clear();
                self.put(crate::text::UNKNOWN, style);
            }
            match byte {
                b'\n' => self.new_line(),
                b'\r' => self.column = 0,
                b'\t' => {
                    let stop = (self.column / 8 + 1) * 8;
                    while self.column < stop && self.column < self.columns {
                        self.put(b' ' as u32, style);
                    }
                }
                0x0c => self.clear(),
                b' '..=b'~' => self.put(byte as u32, style),
                0..=0x1f | 0x7f => {}
                _ => {
                    self.partial.push(byte);
                    self.finish_letter(style);
                }
            }
        }
        self.changes = self.changes.wrapping_add(1);
    }

    /// Shows the character in `partial` once it is complete.
    fn finish_letter(&mut self, style: u32) {
        let first = self.partial.bytes()[0];
        let wanted = match first {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => 1,
        };
        if self.partial.len() >= wanted {
            let letter = decode(self.partial.bytes());
            self.partial.clear();
            self.put(letter.code, style);
        }
    }

    /// Starts a new line, unless already at the start of one.
    pub fn fresh_line(&mut self) {
        if self.column > 0 {
            self.new_line();
        }
    }

    // ---- The line being typed ----

    /// Shows a prompt and lets a line be typed. Keeps what was typed in the meantime.
    pub fn ask(&mut self, prompt: &[u8]) {
        self.partial.clear();
        self.fresh_line();
        self.prompt.set(prompt);
        self.editing = 1;
        self.edit_top = self.bottom;
        self.browsing = self.history.end();
        self.draw_input();
    }

    pub fn is_editing(&self) -> bool {
        self.editing != 0
    }

    /// The line being typed.
    pub fn line(&self) -> &[u8] {
        self.input.bytes()
    }

    /// The position of the cursor in the line, in bytes.
    pub fn position(&self) -> usize {
        self.at as usize
    }

    /// Ends typing and leaves the line on the screen. With `keep`, the text stays for
    /// the next prompt.
    pub fn end_line(&mut self, keep: bool) {
        if self.editing == 0 {
            return;
        }
        let at = self.at;
        self.at = self.input.len() as u32;
        self.anchor = self.at;
        self.draw_input();
        self.editing = 0;
        self.new_line();
        self.at = at;
        self.anchor = at;
        if !keep {
            self.input.clear();
            self.at = 0;
            self.anchor = 0;
        }
    }

    /// Remembers the line in the history.
    pub fn remember_line(&mut self) {
        self.history.add(self.input.bytes());
    }

    fn draw_input(&mut self) {
        self.changes = self.changes.wrapping_add(1);
        self.bottom = self.edit_top;
        self.column = 0;
        let slot = self.slot(self.bottom);
        self.lengths[slot] = 0;
        self.wrapped[slot] = 0;
        let mut i = 0;
        while i < self.prompt.len() {
            let letter = decode(&self.prompt.bytes()[i..]);
            self.put(letter.code, PROMPTED);
            i += letter.len as usize;
        }
        i = 0;
        loop {
            if i == self.at as usize {
                if self.column >= self.columns {
                    let slot = self.slot(self.bottom);
                    self.wrapped[slot] = 1;
                    self.new_line();
                }
                self.cursor = Spot { line: self.bottom, column: self.column as u64 };
            }
            if i >= self.input.len() {
                break;
            }
            let letter = decode(&self.input.bytes()[i..]);
            self.put(letter.code, PLAIN);
            i += letter.len as usize;
        }
    }

    /// Call after every change to the line.
    fn changed(&mut self) {
        self.scroll = 0;
        self.select_none();
        if self.editing != 0 {
            self.draw_input();
            // The start of a very long line can be above the screen.
            self.scroll = self.first_line().saturating_sub(self.cursor.line) as u32;
        }
    }

    fn selected_input(&self) -> (usize, usize) {
        let (a, b) = (self.at as usize, self.anchor as usize);
        if a < b { (a, b) } else { (b, a) }
    }

    /// Replaces part of the line. Returns false, changing nothing, if it does not fit.
    pub fn replace(&mut self, from: usize, to: usize, text: &[u8]) -> bool {
        if from > to || to > self.input.len() || text.len() > self.input.room() + (to - from) {
            return false;
        }
        self.input.delete(from, to);
        self.input.insert(from, text);
        self.at = (from + text.len()) as u32;
        self.anchor = self.at;
        self.changed();
        true
    }

    /// Types one character, given its Unicode number.
    pub fn type_letter(&mut self, code: u32) {
        let mut bytes = [0u8; 4];
        let len = encode(code, &mut bytes);
        if len > 0 && !is_control(code) {
            let (from, to) = self.selected_input();
            self.replace(from, to, &bytes[..len]);
        }
    }

    /// Puts text from the clipboard into the line. New lines become spaces, so pasting
    /// never runs anything by itself. Text that does not fit is cut off.
    pub fn paste(&mut self, text: &[u8]) {
        let (from, to) = self.selected_input();
        self.input.delete(from, to);
        let mut at = from;
        let mut end = text.len();
        while end > 0 && matches!(text[end - 1], b'\n' | b'\r') {
            end -= 1;
        }
        // Inserted in pieces, because moving the rest of the line takes time.
        let mut piece = Text::<64>::new();
        let mut i = 0;
        while i < end {
            let letter = decode(&text[i..end]);
            let len = letter.len as usize;
            if piece.room() < 4 {
                self.input.insert(at, piece.bytes());
                at += piece.len();
                piece.clear();
            }
            if len > self.input.room() - piece.len() {
                break;
            }
            if matches!(text[i], b'\t' | b'\n' | b'\r') {
                // Windows ends a line with two codes. They become one space.
                if !(text[i] == b'\n' && i > 0 && text[i - 1] == b'\r') {
                    piece.push(b' ');
                }
            } else if !is_control(letter.code) && letter.code != crate::text::UNKNOWN {
                piece.add(&text[i..i + len]);
            }
            i += len;
        }
        self.input.insert(at, piece.bytes());
        self.at = (at + piece.len()) as u32;
        self.anchor = self.at;
        self.changed();
    }

    fn left_of(&self, at: usize) -> usize {
        let mut to = at;
        while to > 0 {
            to -= 1;
            if !is_middle(self.input.bytes()[to]) {
                break;
            }
        }
        to
    }

    fn right_of(&self, at: usize) -> usize {
        let mut to = at;
        while to < self.input.len() {
            to += 1;
            if to == self.input.len() || !is_middle(self.input.bytes()[to]) {
                break;
            }
        }
        to
    }

    /// True between words. A path stops at each folder.
    fn is_gap(&self, at: usize) -> bool {
        let byte = self.input.bytes()[at];
        byte == b' ' || crate::text::is_separator(byte)
    }

    fn word_left(&self) -> usize {
        let mut to = self.at as usize;
        while to > 0 && self.is_gap(to - 1) {
            to -= 1;
        }
        while to > 0 && !self.is_gap(to - 1) {
            to -= 1;
        }
        to
    }

    fn word_right(&self) -> usize {
        let mut to = self.at as usize;
        while to < self.input.len() && !self.is_gap(to) {
            to += 1;
        }
        while to < self.input.len() && self.is_gap(to) {
            to += 1;
        }
        to
    }

    fn move_to(&mut self, at: usize, shift: bool) {
        self.at = at as u32;
        if !shift {
            self.anchor = self.at;
        }
        self.changed();
    }

    /// Deletes the selection, or else the text between the cursor and `to`.
    fn delete_to(&mut self, to: usize) {
        let (mut from, mut end) = self.selected_input();
        if from == end {
            let at = self.at as usize;
            (from, end) = if to < at { (to, at) } else { (at, to) };
        }
        self.replace(from, end, b"");
    }

    fn browse(&mut self, number: u64) {
        if number < self.history.start() || number > self.history.end() {
            return;
        }
        if self.browsing >= self.history.end() {
            self.draft = self.input;
        }
        self.browsing = number;
        if number == self.history.end() {
            self.input = self.draft;
        } else {
            self.input.set(self.history.line(number));
        }
        self.at = self.input.len() as u32;
        self.anchor = self.at;
        self.changed();
    }

    /// Handles a key. `shift` selects text while moving. The caller carries out the
    /// action that comes back.
    pub fn press(&mut self, key: Key, shift: bool) -> Action {
        let (from, to) = self.selected_input();
        match key {
            Key::Enter => return if self.editing != 0 { Action::Run } else { Action::None },
            Key::Tab => return if self.editing != 0 { Action::Complete } else { Action::None },
            Key::Interrupt => {
                let selected = from != to || self.select_from != self.select_to;
                return if selected { Action::Copy } else { Action::Stop };
            }
            Key::Cut => return if from != to { Action::Cut } else { Action::None },
            Key::Paste => return Action::Paste,
            Key::ClearScreen => {
                self.clear();
                if self.editing != 0 {
                    self.edit_top = self.bottom;
                    self.draw_input();
                }
                self.changes = self.changes.wrapping_add(1);
            }
            Key::PageUp => self.scroll_by(self.rows as i32),
            Key::PageDown => self.scroll_by(-(self.rows as i32)),
            Key::Backspace => self.delete_to(self.left_of(self.at as usize)),
            Key::Delete => self.delete_to(self.right_of(self.at as usize)),
            Key::DeleteWord => self.delete_to(self.word_left()),
            Key::DeleteToStart => self.delete_to(0),
            Key::DeleteToEnd => self.delete_to(self.input.len()),
            Key::Escape => {
                self.replace(0, self.input.len(), b"");
            }
            // Without shift, an arrow first leaves the selection.
            Key::Left if !shift && from != to => self.move_to(from, false),
            Key::Right if !shift && from != to => self.move_to(to, false),
            Key::Left => self.move_to(self.left_of(self.at as usize), shift),
            Key::Right => self.move_to(self.right_of(self.at as usize), shift),
            Key::WordLeft => self.move_to(self.word_left(), shift),
            Key::WordRight => self.move_to(self.word_right(), shift),
            Key::Home => self.move_to(0, shift),
            Key::End => self.move_to(self.input.len(), shift),
            Key::SelectAll => {
                self.at = self.input.len() as u32;
                self.anchor = 0;
                self.changed();
            }
            Key::Up => {
                if self.editing != 0 && self.browsing > 0 {
                    self.browse(self.browsing - 1);
                }
            }
            Key::Down => {
                if self.editing != 0 {
                    self.browse(self.browsing + 1);
                }
            }
        }
        Action::None
    }

    // ---- Selecting and copying ----

    fn spot(&self, row: usize, column: usize) -> Spot {
        let line = self.first_line() + row as u64;
        if line > self.bottom {
            return Spot { line: self.bottom, column: COLUMNS as u64 };
        }
        Spot { line, column: column.min(COLUMNS) as u64 }
    }

    /// The mouse went down on a cell.
    pub fn select_start(&mut self, row: usize, column: usize) {
        self.select_from = self.spot(row, column);
        self.select_to = self.select_from;
        self.changes = self.changes.wrapping_add(1);
    }

    /// The mouse was dragged. Everything up to, but not including, this cell is selected.
    pub fn select_to(&mut self, row: usize, column: usize) {
        self.select_to = self.spot(row, column);
        self.changes = self.changes.wrapping_add(1);
    }

    pub fn select_none(&mut self) {
        self.select_from = Spot { line: 0, column: 0 };
        self.select_to = self.select_from;
    }

    fn selection(&self) -> (Spot, Spot) {
        if self.select_to.before(self.select_from) {
            (self.select_to, self.select_from)
        } else {
            (self.select_from, self.select_to)
        }
    }

    /// True if anything is selected, so that drawing need not ask for every cell.
    pub fn has_selection(&self) -> bool {
        self.select_from != self.select_to || self.editing != 0 && self.at != self.anchor
    }

    /// True if a visible cell is in the selection made with the mouse or with shift.
    pub fn is_selected(&self, row: usize, column: usize) -> bool {
        let line = self.first_line() + row as u64;
        let here = Spot { line, column: column as u64 };
        let (from, to) = self.selection();
        if from != to {
            return !here.before(from) && here.before(to);
        }
        let (from, to) = self.selected_input();
        if self.editing == 0 || from == to || here.line < self.edit_top {
            return false;
        }
        // The prompt and the line fill the rows one after the other.
        let before = crate::text::width(self.prompt.bytes());
        let index = (line - self.edit_top) as usize * self.columns() + column;
        let input = self.input.bytes();
        let first = before + crate::text::width(&input[..from]);
        let last = before + crate::text::width(&input[..to]);
        index >= first && index < last
    }

    /// Copies what is selected, on the screen or else in the line. Returns the length.
    /// Text that does not fit in `out` is left out. Nothing is selected afterwards, so
    /// that the next Ctrl+C stops the running command.
    pub fn copy(&mut self, out: &mut [u8]) -> usize {
        let length = self.copy_selected(out);
        self.select_none();
        self.anchor = self.at;
        self.changes = self.changes.wrapping_add(1);
        length
    }

    fn copy_selected(&self, out: &mut [u8]) -> usize {
        let (from, to) = self.selection();
        if from == to {
            let (from, to) = self.selected_input();
            return copy(out, &self.input.bytes()[from..to]);
        }
        let mut length = 0;
        let mut line = if from.line > self.top { from.line } else { self.top };
        while line <= to.line && line <= self.bottom {
            let slot = self.slot(line);
            let end = if line == to.line {
                (to.column as u32).min(self.lengths[slot])
            } else {
                self.lengths[slot]
            };
            let start = if line == from.line { from.column as u32 } else { 0 };
            for column in start..end {
                let mut bytes = [0u8; 4];
                let count = encode(cell_code(self.cells[slot][column as usize]), &mut bytes);
                if count > out.len() - length {
                    return length;
                }
                length += copy(&mut out[length..], &bytes[..count]);
            }
            // A line that only wrapped is still one line.
            if line < to.line && self.wrapped[slot] == 0 {
                if length == out.len() {
                    return length;
                }
                out[length] = b'\n';
                length += 1;
            }
            line += 1;
        }
        length
    }

    /// Copies the selected part of the line and removes it.
    pub fn cut(&mut self, out: &mut [u8]) -> usize {
        let (from, to) = self.selected_input();
        if to - from > out.len() {
            return 0; // Never delete text that cannot be pasted back.
        }
        let length = copy(out, &self.input.bytes()[from..to]);
        self.replace(from, to, b"");
        length
    }
}

#[cfg(test)]
impl Console {
    /// Everything on the screen and above it. Lines that wrapped are put together.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for line in self.top..=self.bottom {
            let slot = self.slot(line);
            let cells = &self.cells[slot][..self.lengths[slot] as usize];
            text.extend(cells.iter().map(|&cell| char::from_u32(cell_code(cell)).unwrap()));
            if line < self.bottom && self.wrapped[slot] == 0 {
                text.push('\n');
            }
        }
        text
    }
}
