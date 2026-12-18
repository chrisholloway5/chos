//! The text of one file while it is being edited, and how to undo every change.
//!
//! The text lies in two parts with a gap between them. Typing fills the gap, so the
//! rest of the text only moves when the typing goes on somewhere else.

use chos_shell::bulk;
use chos_shell::files::{Error, Files, Id, TEXT_MAX, Who};
use chos_shell::text::{Letter, decode, is_middle};

/// The longest text.
pub const SIZE: usize = TEXT_MAX;
/// How many changes can be undone, and how much text they can hold in all. Replacing
/// the longest text by another one that long still fits.
const CHANGES: usize = 512;
const KEPT: usize = 2 * SIZE;
/// How far to look ahead at once when counting lines.
const STEP: usize = 256;
/// No change leads back to what is in the file.
const NEVER: u64 = u64::MAX;

/// Text that was replaced. The old text and then the new text are in `kept`.
#[derive(Clone, Copy)]
#[repr(C)]
struct Change {
    start: u64,
    at: u32,
    removed: u32,
    added: u32,
    _unused: u32,
}

/// The start of a line. Finding a line near a known one takes less time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Point {
    pub line: u32,
    pub at: u32,
}

impl Point {
    pub const TOP: Point = Point { line: 0, at: 0 };
}

#[repr(C)]
pub struct Buffer {
    gap_start: u32,
    gap_end: u32,
    /// How many lines end. There is always one more, which may be empty.
    ends: u32,
    /// 1 if the next letter belongs to the same change as the last one.
    joining: u32,

    /// Changes are numbered for ever. Number `n` is kept in place `n % CHANGES`.
    first: u64,
    now: u64,
    end: u64,
    /// The value of `now` when the text was the same as in the file.
    saved: u64,
    /// How many bytes were ever put in `kept`.
    kept_end: u64,
    log: [Change; CHANGES],
    kept: [u8; KEPT],
    bytes: [u8; SIZE],
}

impl Buffer {
    /// Starts again with an empty text. Needed before anything else.
    pub fn clear(&mut self) {
        self.gap_start = 0;
        self.gap_end = SIZE as u32;
        self.ends = 0;
        self.joining = 0;
        self.first = 0;
        self.now = 0;
        self.end = 0;
        self.saved = 0;
        self.kept_end = 0;
    }

    /// Reads a whole file. If that is not allowed or not possible, the text stays as it was.
    pub fn load(&mut self, files: &Files, who: Who, id: Id) -> Result<(), Error> {
        // Only a part of it would be lost for good when it is saved.
        if files.info(id)?.size as usize > SIZE {
            return Err(Error::TooLong);
        }
        let len = files.read(who, id, 0, &mut self.bytes)?;
        self.clear();
        self.gap_start = len as u32;
        self.ends = bulk::count(&self.bytes[..len], b'\n') as u32;
        Ok(())
    }

    pub fn len(&self) -> usize {
        SIZE - (self.gap_end - self.gap_start) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The number of the last line, counted from 0.
    pub fn last_line(&self) -> u32 {
        self.ends
    }

    /// The whole text, in the two parts it lies in.
    pub fn parts(&self) -> (&[u8], &[u8]) {
        (&self.bytes[..self.gap_start as usize], &self.bytes[self.gap_end as usize..])
    }

    /// The text from `from` to `to`, or as much of it as lies together. Never empty if
    /// `from` is before `to`.
    pub fn piece(&self, from: usize, to: usize) -> &[u8] {
        let (start, gap) = (self.gap_start as usize, (self.gap_end - self.gap_start) as usize);
        if from < start {
            &self.bytes[from..if to < start { to } else { start }]
        } else {
            &self.bytes[from + gap..to + gap]
        }
    }

    /// The same, but as much as lies together before `to`.
    fn piece_before(&self, from: usize, to: usize) -> &[u8] {
        let (start, gap) = (self.gap_start as usize, (self.gap_end - self.gap_start) as usize);
        if to > start {
            &self.bytes[(if from > start { from } else { start }) + gap..to + gap]
        } else {
            &self.bytes[from..to]
        }
    }

    /// Where the bytes that are `wanted` end, going on from `at`. See [`bulk::run`].
    pub fn run(&self, at: usize, wanted: impl Fn(u64) -> u64 + Copy) -> usize {
        let (mut i, len) = (at, self.len());
        while i < len {
            let piece = self.piece(i, len);
            let count = bulk::run(piece, wanted);
            i += count;
            if count < piece.len() {
                break;
            }
        }
        i
    }

    /// Where the bytes that are `wanted` start, going back from `at`.
    pub fn run_back(&self, at: usize, wanted: impl Fn(u64) -> u64 + Copy) -> usize {
        let mut i = at;
        while i > 0 {
            let piece = self.piece_before(0, i);
            let count = bulk::run_back(piece, wanted);
            i -= count;
            if count < piece.len() {
                break;
            }
        }
        i
    }

    /// Copies the text from `from` to `to`, for which there must be room.
    pub fn copy(&self, from: usize, to: usize, out: &mut [u8]) {
        let mut i = from;
        while i < to {
            i += bulk::copy(&mut out[i - from..], self.piece(i, to));
        }
    }

    /// How many lines end between `from` and `to`.
    fn lines(&self, from: usize, to: usize) -> u32 {
        let (mut i, mut count) = (from, 0);
        while i < to {
            let piece = self.piece(i, to);
            count += bulk::count(piece, b'\n');
            i += piece.len();
        }
        count as u32
    }

    /// Where the line that `at` is in starts.
    fn start_of_line(&self, at: usize) -> usize {
        self.run_back(at, |w| !bulk::is(w, b'\n'))
    }

    // Looking at a letter happens more often than anything else here, and calling a
    // function takes a GPU thread longer than that.
    #[inline(always)]
    pub fn byte(&self, at: usize) -> u8 {
        let gap = (self.gap_end - self.gap_start) as usize;
        self.bytes[if at < self.gap_start as usize { at } else { at + gap }]
    }

    /// The letter that starts at `at`, which must be before the end.
    #[inline(always)]
    pub fn letter(&self, at: usize) -> Letter {
        let first = self.byte(at);
        if first < 0x80 {
            return Letter { code: first as u32, len: 1 };
        }
        self.long_letter(at, first)
    }

    fn long_letter(&self, at: usize, first: u8) -> Letter {
        let mut bytes = [first, 0, 0, 0];
        let mut count = 1;
        while count < 4 && at + count < self.len() {
            bytes[count] = self.byte(at + count);
            count += 1;
        }
        decode(&bytes[..count])
    }

    /// Where the letter before `at` starts.
    pub fn before(&self, at: usize) -> usize {
        let mut to = at;
        // The same steps as `letter`, so damaged text also goes one byte at a time.
        let mut back = 1;
        while back <= 4 && back <= at {
            let start = at - back;
            if !is_middle(self.byte(start)) {
                let len = self.letter(start).len as usize;
                return if len == back { start } else { at - 1 };
            }
            back += 1;
        }
        to = to.saturating_sub(1);
        to
    }

    /// Where the letter at `at` ends.
    pub fn after(&self, at: usize) -> usize {
        if at < self.len() { at + self.letter(at).len as usize } else { at }
    }

    // ---- Finding lines ----

    /// Where the line that `at` is in ends: at its `\n`, or at the end of the text.
    pub fn end_of_line(&self, at: usize) -> usize {
        self.run(at, |w| !bulk::is(w, b'\n'))
    }

    /// The start of the line that `at` is in. `near` is any known start of a line.
    pub fn point_at(&self, near: Point, at: usize) -> Point {
        let near = self.nearest(near, |p| (p.at as i64 - at as i64).unsigned_abs());
        let i = near.at as usize;
        let line =
            if i <= at { near.line + self.lines(i, at) } else { near.line - self.lines(at, i) };
        Point { line, at: self.start_of_line(at) as u32 }
    }

    /// The start of a line with this number, or of the last line.
    pub fn point_of_line(&self, near: Point, wanted: u32) -> Point {
        let wanted = if wanted < self.ends { wanted } else { self.ends };
        let near = self.nearest(near, |p| (p.line as i64 - wanted as i64).unsigned_abs());
        let (mut line, mut i) = (near.line, near.at as usize);
        // First in large steps that do not go past it, then byte by byte.
        while line < wanted && self.len() - i >= STEP {
            let count = self.lines(i, i + STEP);
            if line + count >= wanted {
                break;
            }
            line += count;
            i += STEP;
        }
        while line < wanted {
            line += (self.byte(i) == b'\n') as u32;
            i += 1;
        }
        while line > wanted && i >= STEP {
            let count = self.lines(i - STEP, i);
            if line - count <= wanted {
                break;
            }
            line -= count;
            i -= STEP;
        }
        while line > wanted {
            i -= 1;
            line -= (self.byte(i) == b'\n') as u32;
        }
        Point { line, at: self.start_of_line(i) as u32 }
    }

    /// The best place to start looking: `near`, or the start or end of the text.
    fn nearest(&self, near: Point, far: impl Fn(Point) -> u64) -> Point {
        let end = Point { line: self.ends, at: self.len() as u32 };
        let mut best = near;
        if far(Point::TOP) < far(best) {
            best = Point::TOP;
        }
        if far(end) < far(best) {
            best = end;
        }
        best
    }

    // ---- Changing ----

    fn move_gap(&mut self, at: usize) {
        let (start, end) = (self.gap_start as usize, self.gap_end as usize);
        let to = at + end - start;
        if at < start {
            bulk::shift(&mut self.bytes, at, to, start - at);
        } else {
            bulk::shift(&mut self.bytes, end, start, at - start);
        }
        self.gap_start = at as u32;
        self.gap_end = to as u32;
    }

    /// Takes away the bytes after `at`, and leaves the gap there.
    fn take(&mut self, at: usize, count: usize) {
        self.move_gap(at);
        let end = self.gap_end as usize;
        self.ends -= bulk::count(&self.bytes[end..end + count], b'\n') as u32;
        self.gap_end += count as u32;
    }

    /// Notes that the `count` bytes after the gap's start now belong to the text.
    fn grow(&mut self, count: usize) {
        let start = self.gap_start as usize;
        self.ends += bulk::count(&self.bytes[start..start + count], b'\n') as u32;
        self.gap_start += count as u32;
    }

    /// Puts `text` in place of the part from `from` to `to`. Returns false and does
    /// nothing if the text would become too long.
    pub fn replace(&mut self, from: usize, to: usize, text: &[u8]) -> bool {
        let removed = to - from;
        if self.len() - removed + text.len() > SIZE {
            return false;
        }
        if removed == 0 && text.is_empty() {
            return true;
        }
        // What was undone can no longer be redone.
        if self.end != self.now {
            self.end = self.now;
            self.joining = 0;
        }
        if self.saved > self.now {
            self.saved = NEVER;
        }
        self.make_room((removed + text.len()) as u64);
        let last = (self.now.wrapping_sub(1) % CHANGES as u64) as usize;
        let joins = self.joining != 0
            && removed == 0
            && self.now > self.first
            && self.now != self.saved
            && self.log[last].at + self.log[last].added == from as u32;
        if joins {
            self.log[last].added += text.len() as u32;
        } else {
            self.log[(self.now % CHANGES as u64) as usize] = Change {
                start: self.kept_end,
                at: from as u32,
                removed: removed as u32,
                added: text.len() as u32,
                _unused: 0,
            };
            self.now += 1;
            self.end = self.now;
        }
        // Behind the gap, all that goes away lies together.
        self.move_gap(from);
        let (start, end) = (self.gap_start as usize, self.gap_end as usize);
        keep(&mut self.kept, &mut self.kept_end, &self.bytes[end..end + removed]);
        self.take(from, removed);
        keep(&mut self.kept, &mut self.kept_end, text);
        bulk::copy(&mut self.bytes[start..], text);
        self.grow(text.len());
        self.joining = (removed == 0 && text[text.len() - 1] != b'\n') as u32;
        true
    }

    /// Forgets the oldest changes until there is room for another one.
    fn make_room(&mut self, bytes: u64) {
        while self.first < self.now
            && (self.now - self.first >= CHANGES as u64
                || self.kept_end + bytes - self.log[(self.first % CHANGES as u64) as usize].start
                    > KEPT as u64)
        {
            self.first += 1;
        }
        if self.saved < self.first {
            self.saved = NEVER;
        }
    }

    /// The next letter starts a new change, because the typing mark moved.
    pub fn pause(&mut self) {
        self.joining = 0;
    }

    pub fn can_undo(&self) -> bool {
        self.now > self.first
    }

    pub fn can_redo(&self) -> bool {
        self.now < self.end
    }

    /// Where the next undo or redo will change something.
    pub fn next_change(&self, undo: bool) -> usize {
        let number = if undo { self.now.wrapping_sub(1) } else { self.now };
        self.log[(number % CHANGES as u64) as usize].at as usize
    }

    /// Goes one change back, or forward again. Returns the part that came back.
    pub fn step(&mut self, undo: bool) -> (usize, usize) {
        if undo && !self.can_undo() || !undo && !self.can_redo() {
            return (0, 0);
        }
        self.joining = 0;
        self.now = if undo { self.now - 1 } else { self.now };
        let change = self.log[(self.now % CHANGES as u64) as usize];
        self.now = if undo { self.now } else { self.now + 1 };
        let (old, new) = (change.removed as u64, change.added as u64);
        let (gone, back, start) =
            if undo { (new, old, change.start) } else { (old, new, change.start + old) };
        let at = change.at as usize;
        self.take(at, gone as usize);
        // It can go on at the start of `kept`.
        let (from, back) = (start as usize % KEPT, back as usize);
        let first = if back < KEPT - from { back } else { KEPT - from };
        let to = &mut self.bytes[at..at + back];
        bulk::copy(to, &self.kept[from..from + first]);
        bulk::copy(&mut to[first..], &self.kept[..back - first]);
        self.grow(back);
        (at, at + back)
    }

    // ---- Saving ----

    pub fn is_saved(&self) -> bool {
        self.now == self.saved
    }

    pub fn note_saved(&mut self) {
        self.saved = self.now;
    }

    /// The file is gone, so nothing matches it any more.
    pub fn note_lost(&mut self) {
        self.saved = NEVER;
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let whole = self.gap_start <= self.gap_end && self.gap_end as usize <= SIZE;
        let log = self.first <= self.now
            && self.now <= self.end
            && self.end - self.first <= CHANGES as u64;
        if whole && log { Ok(()) } else { Err("the text of an editor is damaged") }
    }
}

/// Adds to the end of `kept`, which goes round and round.
fn keep(kept: &mut [u8; KEPT], end: &mut u64, text: &[u8]) {
    let done = bulk::copy(&mut kept[*end as usize % KEPT..], text);
    bulk::copy(kept, &text[done..]);
    *end += text.len() as u64;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storm::Storm;

    fn empty() -> Box<Buffer> {
        // SAFETY: all zero bytes is a valid `Buffer`, as its users rely on.
        let mut b: Box<Buffer> = unsafe { Box::new_zeroed().assume_init() };
        b.clear();
        b
    }

    fn text(b: &Buffer) -> Vec<u8> {
        let (a, z) = b.parts();
        [a, z].concat()
    }

    /// Compares everything with a plain `Vec` that keeps every old version.
    #[test]
    fn a_hundred_thousand_random_edits_match_a_simple_list_of_versions() {
        let mut b = empty();
        let mut random = Storm::new(5);
        let mut versions: Vec<Vec<u8>> = vec![vec![]];
        let mut now = 0;
        let mut near = Point::TOP;
        let mut undone = 0;
        for i in 0..100_000 {
            let len = versions[now].len() as u32;
            if random.below(3) == 0 {
                let undo = random.below(5) < 3;
                let could = if undo { b.can_undo() } else { b.can_redo() };
                b.step(undo);
                if could {
                    now = if undo { now - 1 } else { now + 1 };
                    undone += 1;
                } else {
                    // Only the first version, or one too old to keep.
                    assert!(!undo && now + 1 == versions.len() || undo && (now == 0 || now >= 400));
                }
            } else {
                let from = random.below(len + 1);
                let to = (from + random.below(1 + (len - from).min(40))) as usize;
                let from = from as usize;
                let mut add = vec![0u8; random.below(30) as usize];
                add.iter_mut().for_each(|c| *c = b"ab\n\xc3\xa9"[random.below(5) as usize]);
                if from == to && add.is_empty() {
                    continue;
                }
                // Each edit is a version of its own.
                b.pause();
                assert!(b.replace(from, to, &add));
                versions.truncate(now + 1);
                let mut next = versions[now].clone();
                next.splice(from..to, add);
                versions.push(next);
                now += 1;
            }
            b.check().unwrap();
            assert!(text(&b) == versions[now], "after step {i}");
            let want = &versions[now];
            assert_eq!(b.last_line() as usize, want.iter().filter(|&&c| c == b'\n').count());
            // Finding lines, starting from wherever the last search ended.
            near = b.point_at(Point::TOP, (near.at as usize).min(want.len()));
            let at = random.below(want.len() as u32 + 1) as usize;
            let start = want[..at].iter().rposition(|&c| c == b'\n').map_or(0, |p| p + 1);
            let line = want[..at].iter().filter(|&&c| c == b'\n').count() as u32;
            let point = Point { line, at: start as u32 };
            assert_eq!(b.point_at(near, at), point);
            assert_eq!(b.point_of_line(near, line), point);
            near = point;
        }
        assert!(undone > 10_000);
    }

    #[test]
    fn typing_is_undone_in_one_go_but_not_past_the_saved_text() {
        let mut b = empty();
        for (i, c) in b"hello".iter().enumerate() {
            b.replace(i, i, &[*c]);
        }
        b.note_saved();
        b.replace(5, 5, b"!");
        assert!(!b.is_saved());
        b.step(true);
        assert_eq!(text(&b), b"hello");
        assert!(b.is_saved());
        b.step(true);
        assert!(b.is_empty() && !b.is_saved() && !b.can_undo());
        b.step(false);
        assert!(b.is_saved());
        // After going back and typing something else, the saved text cannot return.
        b.step(true);
        b.replace(0, 0, b"x");
        b.step(true);
        b.step(false);
        assert!(!b.is_saved());
    }

    #[test]
    fn the_longest_text_can_be_replaced_and_brought_back() {
        let mut b = empty();
        let (one, two) = (vec![b'1'; SIZE], vec![b'2'; SIZE]);
        assert!(b.replace(0, 0, &one));
        assert!(!b.replace(0, 0, b"x"), "there is no room for more");
        assert!(b.replace(0, SIZE, &two));
        b.step(true);
        assert!(text(&b) == one);
        b.step(false);
        assert!(text(&b) == two);
    }

    /// What was replaced is kept in a place that goes round and round.
    #[test]
    fn a_change_that_is_kept_in_two_parts_comes_back_whole() {
        let mut random = Storm::new(8);
        let mut b = empty();
        let mut some =
            |len: usize| -> Vec<u8> { (0..len).map(|_| random.below(256) as u8).collect() };
        b.replace(0, 0, &some(70_001));
        for _ in 0..40 {
            let old = text(&b);
            let new = some(70_001);
            b.replace(0, old.len(), &new);
            // Nothing of it may still lie in the gap by chance.
            b.step(true);
            assert!(text(&b) == old);
            b.step(false);
            assert!(text(&b) == new);
            let gap = b.gap_start as usize..b.gap_end as usize;
            b.bytes[gap].fill(0);
            b.step(true);
            assert!(text(&b) == old);
            let gap = b.gap_start as usize..b.gap_end as usize;
            b.bytes[gap].fill(0);
            b.step(false);
            assert!(text(&b) == new);
        }
    }

    #[test]
    fn letters_of_several_bytes_are_not_split() {
        let mut b = empty();
        b.replace(0, 0, "aé€\u{1f600}b".as_bytes());
        let stops = [0, 1, 3, 6, 10, 11];
        for pair in stops.windows(2) {
            assert_eq!(b.after(pair[0]), pair[1]);
            assert_eq!(b.before(pair[1]), pair[0]);
        }
        // Damaged text goes by single bytes, the same in both directions.
        b.replace(0, 11, b"\xe2\x82\xff\xa9");
        for i in 0..4 {
            assert_eq!((b.after(i), b.before(i + 1)), (i + 1, i));
        }
    }
}
