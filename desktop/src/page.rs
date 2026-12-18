//! A small page to write on: a few lines of text that wrap at the edge, with what people
//! expect when they edit. Sticky notes are made of it. The Text Editor has its own, which can
//! hold far more but does not wrap.

use chos_shell::files::{Error, Files, Id, Who};
use chos_shell::text::{Text, encode, is_middle};

use crate::clipboard::Clipboard;
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::{Face, next_char};
use crate::geom::{Rect, Scale, max, min};
use crate::metrics::Metrics;
use crate::place::Action;
use crate::state::{CTRL, SHIFT};
use crate::theme::{Role, fade};

/// The longest text, in bytes.
pub const LONGEST: usize = 2000;

/// The height of a line at 100%.
pub const LINE: i32 = 20;

// What kind of change the last one was. Several of the same kind are undone together.
const OTHER: u32 = 0;
const TYPED: u32 = 1;
const ERASED: u32 = 2;

#[repr(C)]
pub struct Page {
    text: Text<LONGEST>,
    /// Where typing goes, in bytes, and the other end of the selection.
    at: u32,
    anchor: u32,
    /// Where Up and Down aim for, in pixels plus one, or zero.
    goal: i32,
    kind: u32,
    /// The text before the last change, and 1 if there is one to go back to.
    old: Text<LONGEST>,
    can_undo: u32,
}

/// One line on the page: what is shown ends at `end`, and the next line starts at `next`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line {
    start: usize,
    end: usize,
    next: usize,
    last: bool,
}

/// How wide the page is, and how to find out how wide letters are.
#[derive(Clone, Copy)]
pub struct Paper<'a> {
    pub metrics: &'a Metrics,
    pub scale: Scale,
    pub width: i32,
}

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    Nothing,
    Moved,
    Changed,
    /// The text would have become too long.
    Full,
}

impl Page {
    pub fn bytes(&self) -> &[u8] {
        self.text.bytes()
    }

    /// Starts again with another text. Only letters that can be shown are taken over, and a
    /// tab becomes a space.
    pub fn set(&mut self, text: &[u8]) {
        self.text.clear();
        self.old.clear();
        self.can_undo = 0;
        self.put(0, 0, text);
        self.move_to(0, false);
    }

    /// Reads a file from `from` to its end, which must not be too long. Nothing of it is on the
    /// stack of the GPU, where there is little room.
    pub fn load(&mut self, files: &Files, who: Who, id: Id, from: usize) -> Result<(), Error> {
        self.old.clear();
        self.can_undo = 0;
        self.text.resize(LONGEST);
        let read = files.read(who, id, from, self.text.bytes_mut());
        let len = read.unwrap_or(0);
        let bytes = self.text.bytes_mut();
        let (mut at, mut i) = (0, 0);
        while i < LONGEST {
            let byte = if i < len { clean(bytes[i]) } else { 0 };
            bytes[i] = 0;
            if byte != 0 {
                bytes[at] = byte;
                at += 1;
            }
            i += 1;
        }
        self.text.resize(at);
        self.move_to(0, false);
        read.map(|_| ())
    }

    fn selection(&self) -> (usize, usize) {
        let (a, b) = (self.at as usize, self.anchor as usize);
        if a < b { (a, b) } else { (b, a) }
    }

    fn move_to(&mut self, at: usize, select: bool) {
        self.at = at as u32;
        if !select {
            self.anchor = self.at;
        }
        self.goal = 0;
        self.kind = OTHER;
    }

    // ---- Lines ----

    /// The line that starts at `start`. It breaks after a space if there is one.
    fn line(&self, paper: &Paper, start: usize) -> Line {
        let text = self.text.bytes();
        let room = paper.width * 64;
        let (mut at, mut pen, mut word) = (start, 0, start);
        while at < text.len() {
            if text[at] == b'\n' {
                return Line { start, end: at, next: at + 1, last: false };
            }
            let next = next_char(text, at);
            pen += paper.metrics.advance(paper.scale, next.c);
            if pen > room && at > start {
                if text[at] == b' ' {
                    return Line { start, end: at, next: at + 1, last: false };
                }
                let end = if word > start { word } else { at };
                return Line { start, end, next: end, last: false };
            }
            at += next.bytes;
            if text[at - 1] == b' ' {
                word = at;
            }
        }
        Line { start, end: at, next: at, last: true }
    }

    /// The line that the typing mark is on, and its number.
    fn here(&self, paper: &Paper) -> (Line, i32) {
        let (mut line, mut number) = (self.line(paper, 0), 0);
        while !line.last && self.at as usize >= line.next {
            line = self.line(paper, line.next);
            number += 1;
        }
        (line, number)
    }

    pub fn line_count(&self, paper: &Paper) -> i32 {
        let (mut line, mut count) = (self.line(paper, 0), 1);
        while !line.last {
            line = self.line(paper, line.next);
            count += 1;
        }
        count
    }

    /// The place in a line that is nearest to `x`.
    fn near(&self, paper: &Paper, line: Line, x: i32) -> usize {
        line.start + paper.metrics.nearest(paper.scale, &self.bytes()[line.start..line.end], x)
    }

    /// Where the typing mark is, from the top left corner of the page.
    pub fn mark(&self, paper: &Paper) -> Rect {
        let (line, number) = self.here(paper);
        let end = min(self.at as i32, line.end as i32) as usize;
        let x = paper.metrics.width(paper.scale, &self.bytes()[line.start..end]);
        let h = paper.scale.px(LINE);
        Rect::new(x, number * h, paper.scale.px(1), h)
    }

    // ---- Changes ----

    /// Puts text in place of a part. Returns false if it does not fit.
    fn put(&mut self, from: usize, to: usize, text: &[u8]) -> bool {
        let (mut wanted, mut i) = (0, 0);
        while i < text.len() {
            wanted += (clean(text[i]) != 0) as usize;
            i += 1;
        }
        if wanted > self.text.room() + (to - from) {
            return false;
        }
        // The rest moves once, however long the new text is.
        let (old, tail) = (self.text.len(), self.text.len() - to);
        let new = from + wanted + tail;
        if new > old {
            self.text.resize(new);
            let bytes = self.text.bytes_mut();
            let mut i = tail;
            while i > 0 {
                i -= 1;
                bytes[from + wanted + i] = bytes[to + i];
            }
        } else {
            let bytes = self.text.bytes_mut();
            let mut i = 0;
            while i < tail {
                bytes[from + wanted + i] = bytes[to + i];
                i += 1;
            }
            // Nothing is left behind, so that the same text always gives the same bytes.
            let mut i = new;
            while i < old {
                bytes[i] = 0;
                i += 1;
            }
            self.text.resize(new);
        }
        let bytes = self.text.bytes_mut();
        let (mut at, mut i) = (from, 0);
        while i < text.len() {
            let byte = clean(text[i]);
            if byte != 0 {
                bytes[at] = byte;
                at += 1;
            }
            i += 1;
        }
        self.at = at as u32;
        self.anchor = self.at;
        self.goal = 0;
        true
    }

    fn edit(&mut self, from: usize, to: usize, text: &[u8], kind: u32) -> Did {
        if from == to && text.is_empty() {
            return Did::Nothing;
        }
        if text.len() > self.text.room() + (to - from) {
            return Did::Full;
        }
        if kind == OTHER || kind != self.kind {
            self.old.set(self.text.bytes());
            self.can_undo = 1;
        }
        self.put(from, to, text);
        self.kind = kind;
        Did::Changed
    }

    /// Goes back to the text before the last change, or forward again.
    fn undo(&mut self) {
        let (now, before) = (self.text.len(), self.old.len());
        let most = if now > before { now } else { before };
        self.text.resize(most);
        self.old.resize(most);
        let mut i = 0;
        while i < most {
            let (a, b) = (self.text.bytes()[i], self.old.bytes()[i]);
            self.text.bytes_mut()[i] = if i < before { b } else { 0 };
            self.old.bytes_mut()[i] = if i < now { a } else { 0 };
            i += 1;
        }
        self.text.resize(before);
        self.old.resize(now);
        self.move_to(before, false);
    }

    pub fn typed(&mut self, code: u32) -> Did {
        let mut bytes = [0u8; 4];
        let len = encode(code, &mut bytes);
        let (from, to) = self.selection();
        let kind = if from == to { TYPED } else { OTHER };
        let did = self.edit(from, to, &bytes[..len], kind);
        self.kind = TYPED;
        did
    }

    pub fn can(&self, action: Action, clipboard: &Clipboard) -> bool {
        match action {
            Action::Undo => self.can_undo != 0,
            Action::Cut | Action::Copy => self.at != self.anchor,
            Action::Paste => !clipboard.text().is_empty(),
            Action::SelectAll => !self.text.is_empty(),
            _ => false,
        }
    }

    pub fn perform(&mut self, action: Action, clipboard: &mut Clipboard) -> Did {
        if !self.can(action, clipboard) {
            return Did::Nothing;
        }
        let (from, to) = self.selection();
        match action {
            Action::Undo => {
                self.undo();
                Did::Changed
            }
            Action::Cut | Action::Copy => {
                clipboard.set(&self.bytes()[from..to]);
                if matches!(action, Action::Copy) {
                    return Did::Nothing;
                }
                self.edit(from, to, &[], OTHER)
            }
            Action::Paste => self.edit(from, to, clipboard.text(), OTHER),
            _ => {
                self.move_to(self.text.len(), false);
                self.anchor = 0;
                Did::Moved
            }
        }
    }

    // ---- Keys and the mouse ----

    fn left_of(&self, mut at: usize) -> usize {
        while at > 0 {
            at -= 1;
            if !is_middle(self.bytes()[at]) {
                break;
            }
        }
        at
    }

    fn right_of(&self, mut at: usize) -> usize {
        while at < self.text.len() {
            at += 1;
            if at == self.text.len() || !is_middle(self.bytes()[at]) {
                break;
            }
        }
        at
    }

    fn is_gap(&self, at: usize) -> bool {
        matches!(self.bytes()[at], b' ' | b'\n')
    }

    fn word_left(&self, mut at: usize) -> usize {
        while at > 0 && self.is_gap(at - 1) {
            at -= 1;
        }
        while at > 0 && !self.is_gap(at - 1) {
            at -= 1;
        }
        at
    }

    fn word_right(&self, mut at: usize) -> usize {
        while at < self.text.len() && !self.is_gap(at) {
            at += 1;
        }
        while at < self.text.len() && self.is_gap(at) {
            at += 1;
        }
        at
    }

    /// Handles every key that edits. `rows` is how far Page Up and Page Down go.
    pub fn key(
        &mut self,
        code: u32,
        held: u32,
        rows: i32,
        paper: &Paper,
        clipboard: &mut Clipboard,
    ) -> Did {
        const A: u32 = b'A' as u32;
        const C: u32 = b'C' as u32;
        const V: u32 = b'V' as u32;
        const X: u32 = b'X' as u32;
        const Y: u32 = b'Y' as u32;
        const Z: u32 = b'Z' as u32;
        let (ctrl, shift) = (held & CTRL != 0, held & SHIFT != 0);
        let (from, to) = self.selection();
        let at = self.at as usize;
        let target = match code {
            A if ctrl => return self.perform(Action::SelectAll, clipboard),
            C if ctrl => return self.perform(Action::Copy, clipboard),
            V if ctrl => return self.perform(Action::Paste, clipboard),
            X if ctrl => return self.perform(Action::Cut, clipboard),
            Y | Z if ctrl => return self.perform(Action::Undo, clipboard),
            key::ENTER => return self.edit(from, to, b"\n", OTHER),
            key::BACKSPACE | key::DELETE if from != to => return self.edit(from, to, &[], OTHER),
            key::BACKSPACE if ctrl => return self.edit(self.word_left(at), at, &[], OTHER),
            key::DELETE if ctrl => return self.edit(at, self.word_right(at), &[], OTHER),
            key::BACKSPACE => return self.edit(self.left_of(at), at, &[], ERASED),
            key::DELETE => return self.edit(at, self.right_of(at), &[], ERASED),
            key::UP => return self.go(-1, shift, paper),
            key::DOWN => return self.go(1, shift, paper),
            key::PAGE_UP => return self.go(-rows, shift, paper),
            key::PAGE_DOWN => return self.go(rows, shift, paper),
            key::LEFT if from != to && !shift && !ctrl => from,
            key::RIGHT if from != to && !shift && !ctrl => to,
            key::LEFT if ctrl => self.word_left(at),
            key::RIGHT if ctrl => self.word_right(at),
            key::LEFT => self.left_of(at),
            key::RIGHT => self.right_of(at),
            key::HOME if ctrl => 0,
            key::END if ctrl => self.text.len(),
            key::HOME => self.here(paper).0.start,
            key::END => self.line_end(self.here(paper).0),
            _ => return Did::Nothing,
        };
        self.move_to(target, shift);
        Did::Moved
    }

    /// The last place that still counts as this line. After a break at a space, the end of
    /// what is shown would be the start of the next line.
    fn line_end(&self, line: Line) -> usize {
        if line.last || line.next > line.end { line.end } else { self.left_of(line.end) }
    }

    /// Up or down by some lines. At the first and last line, to the very start and end.
    fn go(&mut self, rows: i32, select: bool, paper: &Paper) -> Did {
        let x = if self.goal > 0 { self.goal - 1 } else { self.mark(paper).x };
        let (mut line, number) = self.here(paper);
        let wanted = number + rows;
        if wanted < 0 {
            self.move_to(0, select);
        } else if rows > 0 && line.last {
            self.move_to(self.text.len(), select);
        } else {
            let mut at = if rows > 0 { number } else { 0 };
            if rows < 0 {
                line = self.line(paper, 0);
            }
            while at < wanted && !line.last {
                line = self.line(paper, line.next);
                at += 1;
            }
            let target = min(self.near(paper, line, x) as i32, self.line_end(line) as i32);
            self.move_to(target as usize, select);
        }
        self.goal = x + 1;
        Did::Moved
    }

    /// The mouse went down at a place on the page, or moved there while down.
    pub fn press(&mut self, paper: &Paper, x: i32, y: i32, select: bool) {
        let wanted = max(y, 0) / paper.scale.px(LINE);
        let (mut line, mut number) = (self.line(paper, 0), 0);
        while number < wanted && !line.last {
            line = self.line(paper, line.next);
            number += 1;
        }
        let at = min(self.near(paper, line, x) as i32, self.line_end(line) as i32);
        self.move_to(at as usize, select);
    }

    /// True if a place on the page is inside the selection.
    pub fn is_selected(&self, paper: &Paper, x: i32, y: i32) -> bool {
        let (from, to) = self.selection();
        let wanted = max(y, 0) / paper.scale.px(LINE);
        let (mut line, mut number) = (self.line(paper, 0), 0);
        while number < wanted && !line.last {
            line = self.line(paper, line.next);
            number += 1;
        }
        let at = self.near(paper, line, x);
        from < to && at >= from && at <= to
    }

    /// Selects the word under the typing mark, as a double click does.
    pub fn select_word(&mut self) {
        let mut from = self.at as usize;
        while from > 0 && !self.is_gap(from - 1) {
            from -= 1;
        }
        let mut to = self.at as usize;
        while to < self.text.len() && !self.is_gap(to) {
            to += 1;
        }
        self.move_to(from, false);
        self.move_to(to, true);
    }

    // ---- Drawing ----

    /// Draws the page with its top left corner at `area`, which is as wide as the paper.
    /// `mark` says whether the typing mark shows just now.
    pub fn draw(&self, p: &mut Painter, metrics: &Metrics, area: Rect, mark: bool) {
        let paper = Paper { metrics, scale: p.scale, width: area.w };
        let (from, to) = self.selection();
        let (ink, h) = (p.colour(Role::Text), p.px(LINE));
        let mut line = self.line(&paper, 0);
        let mut y = area.y;
        loop {
            let place = Rect { y, h, ..area };
            if !p.hidden(&place) {
                let text = &self.bytes()[line.start..line.end];
                let (a, b) = (limit(from, line), limit(to, line));
                if from < line.next && to > line.start && from < to {
                    let x = metrics.width(p.scale, &text[..a]);
                    // A little extra shows that the end of the line is selected too.
                    let more = if to >= line.next && line.next > line.end { p.px(5) } else { 0 };
                    let right = metrics.width(p.scale, &text[..b]) + more;
                    let marked = Rect { x: area.x + x, w: right - x, ..place };
                    p.fill(marked, 0, fade(p.look.accent(), 35));
                }
                // So wide that the text is never shortened.
                p.text(Face::Body, Rect { w: 1 << 14, ..place }, Align::Left, text, ink);
            }
            if line.last {
                break;
            }
            line = self.line(&paper, line.next);
            y += h;
        }
        if mark {
            let place = self.mark(&paper);
            p.fill(place.moved(area.x, area.y).middle(place.w, p.px(17)), 0, ink);
        }
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let len = self.text.len();
        let whole = |at: u32| {
            let at = at as usize;
            at == len || at < len && !is_middle(self.bytes()[at])
        };
        if whole(self.at) && whole(self.anchor) { Ok(()) } else { Err("a page lost its place") }
    }
}

/// How far into the shown part of a line a place in the text is.
fn limit(at: usize, line: Line) -> usize {
    if at < line.start {
        0
    } else if at > line.end {
        line.end - line.start
    } else {
        at - line.start
    }
}

/// What a byte becomes on the page. Zero for those that are left out.
fn clean(byte: u8) -> u8 {
    match byte {
        b'\t' => b' ',
        b'\n' => b'\n',
        0..0x20 | 0x7f => 0,
        _ => byte,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;
    use crate::font::{Font, file};

    fn metrics() -> Box<Metrics> {
        // SAFETY: zero bytes are a valid start.
        let mut metrics: Box<Metrics> = Box::new(unsafe { core::mem::zeroed() });
        metrics.start(&Font::new(file()));
        metrics
    }

    fn page(text: &str) -> Box<Page> {
        // SAFETY: zero bytes are a valid start.
        let mut page: Box<Page> = Box::new(unsafe { core::mem::zeroed() });
        page.set(text.as_bytes());
        page
    }

    fn clipboard() -> Box<Clipboard> {
        // SAFETY: zero bytes are a valid start, and they are made on the heap.
        unsafe {
            Box::from_raw(std::alloc::alloc_zeroed(std::alloc::Layout::new::<Clipboard>()).cast())
        }
    }

    fn lines(page: &Page, paper: &Paper) -> Vec<String> {
        let mut all = Vec::new();
        let mut line = page.line(paper, 0);
        loop {
            let text = &page.bytes()[line.start..line.end];
            all.push(String::from_utf8_lossy(text).to_string());
            if line.last {
                return all;
            }
            assert!(line.next > line.start, "a line that never ends");
            line = page.line(paper, line.next);
        }
    }

    #[test]
    fn lines_break_at_spaces_and_lose_nothing() {
        let metrics = metrics();
        let paper = Paper { metrics: &metrics, scale: Scale { step: 0 }, width: 120 };
        let all = |text: &str| lines(&page(text), &paper);
        assert_eq!(all(""), [""]);
        assert_eq!(all("a\n"), ["a", ""]);
        assert_eq!(all("Milk, bread and a bit of cheese"), ["Milk, bread and a ", "bit of cheese"]);
        assert!(all("Donaudampfschifffahrtsgesellschaft").len() > 1);
        for width in [1, 20, 77, 200] {
            let paper = Paper { width, ..paper };
            let text = "One two  three\n\nfour é€ five-six-seven ";
            let page = page(text);
            let shown = lines(&page, &paper).concat();
            let letters = |s: &str| s.replace([' ', '\n'], "");
            assert_eq!(letters(&shown), letters(text));
            assert_eq!(lines(&page, &paper).len() as i32, page.line_count(&paper));
        }
    }

    #[test]
    fn typing_is_undone_in_one_go_and_comes_back() {
        let metrics = metrics();
        let paper = Paper { metrics: &metrics, scale: Scale { step: 0 }, width: 120 };
        let mut clip = clipboard();
        let mut page = page("");
        "Tea and milk".chars().for_each(|c| assert_eq!(page.typed(c as u32), Did::Changed));
        page.key(key::BACKSPACE, CTRL, 1, &paper, &mut clip);
        assert_eq!(page.bytes(), b"Tea and ");
        page.key(b'Z' as u32, CTRL, 1, &paper, &mut clip);
        assert_eq!(page.bytes(), b"Tea and milk");
        page.key(b'Z' as u32, CTRL, 1, &paper, &mut clip);
        assert_eq!(page.bytes(), b"Tea and ");
        page.key(b'A' as u32, CTRL, 1, &paper, &mut clip);
        page.key(b'X' as u32, CTRL, 1, &paper, &mut clip);
        assert_eq!((page.bytes(), clip.text()), (&b""[..], &b"Tea and "[..]));
        clip.set(b"a\tb\r\nc\0");
        page.key(b'V' as u32, CTRL, 1, &paper, &mut clip);
        assert_eq!(page.bytes(), b"a b\nc");
    }

    #[test]
    fn a_full_page_stays_as_it_is() {
        let mut page = page(&"x".repeat(LONGEST));
        assert_eq!(page.typed('y' as u32), Did::Full);
        assert_eq!(page.bytes().len(), LONGEST);
        page.move_to(1, false);
        page.move_to(0, true);
        assert_eq!(page.typed('y' as u32), Did::Changed);
        assert_eq!(page.bytes()[..2], *b"yx");
    }

    /// Compares with a plain `String` that is changed in the same way.
    #[test]
    fn random_editing_matches_a_simple_text() {
        let metrics = metrics();
        let mut chance = Chance::new(7);
        let mut clip = clipboard();
        for round in 0..20 {
            let mut page = page("");
            let mut text: Vec<char> = Vec::new();
            for _ in 0..3000 {
                let width = [60, 150, 400][chance.below(3) as usize];
                let scale = Scale { step: chance.below(3) };
                let paper = Paper { metrics: &metrics, scale, width };
                let held = [0, 0, SHIFT, CTRL][chance.below(4) as usize];
                let (from, to) = page.selection();
                let count =
                    |end: usize| String::from_utf8_lossy(&page.bytes()[..end]).chars().count();
                let (from, to) = (count(from), count(to));
                match chance.below(8) {
                    0..4 => {
                        let c = [' ', 'a', 'W', 'é', '€', '.', 'i'][chance.below(7) as usize];
                        if text.len() < 300 {
                            page.typed(c as u32);
                            text.splice(from..to, [c]);
                        }
                    }
                    4 if text.len() < 300 => {
                        page.key(key::ENTER, held, 3, &paper, &mut clip);
                        text.splice(from..to, ['\n']);
                    }
                    5 if held == 0 => {
                        page.key(key::BACKSPACE, held, 3, &paper, &mut clip);
                        let from = if from == to { from.saturating_sub(1) } else { from };
                        text.splice(from..to, []);
                    }
                    6 => {
                        let (x, y) = (chance.below(500) as i32 - 50, chance.below(400) as i32 - 50);
                        page.press(&paper, x, y, held == SHIFT);
                    }
                    _ => {
                        let keys = [key::UP, key::DOWN, key::LEFT, key::RIGHT, key::HOME, key::END];
                        let code = keys[chance.below(6) as usize];
                        page.key(code, held, 3, &paper, &mut clip);
                    }
                }
                page.check().unwrap();
                let wanted: String = text.iter().collect();
                assert_eq!(page.bytes(), wanted.as_bytes(), "round {round}");
                // The typing mark is on the page.
                let mark = page.mark(&paper);
                assert!(mark.x >= 0 && mark.y < page.line_count(&paper) * scale.px(LINE));
            }
        }
    }
}
