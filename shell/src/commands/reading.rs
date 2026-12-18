//! Commands that read text: `cat`, `head`, `tail`, `wc`, `sort` and `grep`.

use super::PIECE;
use crate::help;
use crate::parse::OPTION;
use crate::pattern::Reading;
use crate::shell::{HOLD, ITEMS, Input, NO_WORD, Shell, World};
use crate::text;

impl Shell {
    // ---- Text ----

    pub(super) fn cat(&mut self, s: usize, w: &mut World) -> bool {
        match self.fill(s, w) {
            Input::Wait => return false,
            Input::Again => {}
            Input::AllDone => self.finish_as_is(s, w),
            Input::End => self.close(s),
            _ => {}
        }
        let numbers = self.has(s, b'n');
        while self.has_chunk(s) && self.stages[s].done == 0 {
            // `counts[1]` is 1 in the middle of a line.
            if numbers && self.stages[s].counts[1] == 0 {
                self.stages[s].counts[0] += 1;
                self.row.number_right(self.stages[s].counts[0], 6, b' ');
                self.row.add(b"  ");
            }
            let byte = self.take(s);
            self.row.push(byte);
            self.stages[s].counts[1] = (byte != b'\n') as u64;
            if self.row.room() < 64 {
                self.send(s, w);
            }
        }
        self.send(s, w);
        true
    }

    /// Shows `==> name <==` above each of several files.
    fn add_header(&mut self, s: usize, w: &World) {
        if self.operands(s) > 1 {
            if self.stages[s].totals[0] != 0 {
                self.row.push(b'\n');
            }
            self.stages[s].totals[0] = 1;
            self.row.add(b"==> ");
            self.add_source_name(s, w);
            self.row.add(b" <==\n");
        }
    }

    /// How many lines or bytes `head` and `tail` show.
    fn wanted(&self, s: usize) -> u64 {
        if self.has(s, b'n') || self.has(s, b'c') { self.stages[s].number as u64 } else { 10 }
    }

    pub(super) fn head(&mut self, s: usize, w: &mut World) -> bool {
        match self.fill(s, w) {
            Input::Wait => return false,
            Input::Again => {}
            Input::Opened => {
                self.stages[s].counts[0] = self.wanted(s);
                self.add_header(s, w);
                if self.stages[s].counts[0] == 0 {
                    self.close(s);
                }
            }
            Input::AllDone => self.finish_as_is(s, w),
            Input::End => self.close(s),
            _ => {}
        }
        let bytes = self.has(s, b'c');
        while self.has_chunk(s) {
            let byte = self.take(s);
            self.row.push(byte);
            if bytes || byte == b'\n' {
                self.stages[s].counts[0] -= 1;
                if self.stages[s].counts[0] == 0 {
                    self.close(s);
                }
            }
        }
        self.send(s, w);
        true
    }

    /// Keeps the text in `hold`, which goes round, and then looks back for the start.
    pub(super) fn tail(&mut self, s: usize, w: &mut World) -> bool {
        // counts: 0 is how many bytes came in, 1 how many lines to go, 2 the position.
        let wanted = self.wanted(s);
        match self.stages[s].phase {
            0 => match self.fill(s, w) {
                Input::Wait => return false,
                Input::Again => {}
                Input::Opened => {
                    self.stages[s].counts[0] = 0;
                    self.stages[s].counts[1] = wanted;
                    self.add_header(s, w);
                    self.send(s, w);
                }
                Input::AllDone => self.finish_as_is(s, w),
                Input::End if self.stages[s].plus != 0 => self.close(s),
                Input::End => {
                    self.close(s);
                    self.stages[s].counts[2] = self.stages[s].counts[0];
                    self.phase(s, 1);
                }
                _ if self.stages[s].plus != 0 => self.tail_from(s, w),
                _ => {
                    while self.has_chunk(s) {
                        let byte = self.take(s);
                        let at = self.stages[s].counts[0] as usize % HOLD;
                        self.stages[s].hold[at] = byte;
                        self.stages[s].counts[0] += 1;
                    }
                }
            },
            1 => {
                let total = self.stages[s].counts[0];
                let oldest = total.saturating_sub(HOLD as u64);
                let bytes = self.has(s, b'c');
                self.spent += PIECE as u32 / 32;
                for _ in 0..PIECE {
                    let at = self.stages[s].counts[2];
                    let enough = if bytes {
                        total - at == wanted
                    } else {
                        // The new line at the very end does not start another line.
                        let before =
                            at > oldest && self.stages[s].hold[(at - 1) as usize % HOLD] == b'\n';
                        let full = at < total && before || wanted == 0;
                        if full && self.stages[s].counts[1] > 0 {
                            self.stages[s].counts[1] -= 1;
                        }
                        full && self.stages[s].counts[1] == 0
                    };
                    if enough || at == 0 {
                        self.phase(s, 2);
                        break;
                    }
                    if at == oldest {
                        let text = b"This is too much to hold, so only the last part is shown.";
                        self.complain(s, w, NO_WORD, text);
                        self.phase(s, 2);
                        break;
                    }
                    self.stages[s].counts[2] -= 1;
                }
            }
            _ => {
                for _ in 0..PIECE {
                    let at = self.stages[s].counts[2];
                    if at == self.stages[s].counts[0] {
                        self.phase(s, 0);
                        break;
                    }
                    self.row.push(self.stages[s].hold[at as usize % HOLD]);
                    self.stages[s].counts[2] += 1;
                }
                self.send(s, w);
            }
        }
        true
    }

    /// `tail -n +N`: leaves out the first lines and shows the rest.
    fn tail_from(&mut self, s: usize, w: &mut World) {
        let bytes = self.has(s, b'c');
        while self.has_chunk(s) {
            let byte = self.take(s);
            // Line 1 is the first, and line 0 is treated the same.
            if self.stages[s].counts[1] <= 1 {
                self.row.push(byte);
            } else if bytes || byte == b'\n' {
                self.stages[s].counts[1] -= 1;
            }
        }
        self.send(s, w);
    }

    pub(super) fn wc(&mut self, s: usize, w: &mut World) -> bool {
        // counts: lines, words, bytes, and whether we are in a word.
        match self.fill(s, w) {
            Input::Wait => return false,
            Input::Again => {}
            Input::Opened => self.stages[s].counts = [0; 4],
            Input::AllDone => {
                if self.operands(s) > 1 && self.stages[s].done == 0 {
                    self.stages[s].counts = self.stages[s].totals;
                    self.add_wc_row(s);
                    self.row.add(b" total\n");
                    self.send(s, w);
                }
                self.finish_as_is(s, w);
            }
            Input::End => {
                self.add_wc_row(s);
                if self.stages[s].word != NO_WORD {
                    self.row.push(b' ');
                    self.add_source_name(s, w);
                }
                self.row.push(b'\n');
                self.send(s, w);
                self.close(s);
                for i in 0..3 {
                    self.stages[s].totals[i] += self.stages[s].counts[i];
                }
            }
            _ => {
                while self.has_chunk(s) {
                    let byte = self.take(s);
                    let counts = &mut self.stages[s].counts;
                    let space = text::is_space(byte);
                    counts[0] += (byte == b'\n') as u64;
                    counts[1] += (!space && counts[3] == 0) as u64;
                    counts[2] += 1;
                    counts[3] = !space as u64;
                }
            }
        }
        true
    }

    fn add_wc_row(&mut self, s: usize) {
        let all = self.stages[s].small == 0;
        let chosen = [all || self.has(s, b'l'), all || self.has(s, b'w'), all || self.has(s, b'c')];
        let columns = chosen[0] as u32 + chosen[1] as u32 + chosen[2] as u32;
        let width = if columns == 1 && self.operands(s) < 2 { 0 } else { 7 };
        for (i, &wanted) in chosen.iter().enumerate() {
            if wanted {
                if !self.row.is_empty() {
                    self.row.push(b' ');
                }
                self.row.number_right(self.stages[s].counts[i], width, b' ');
            }
        }
    }

    pub(super) fn sort(&mut self, s: usize, w: &mut World) -> bool {
        let held = self.stages[s].held as usize;
        match self.stages[s].phase {
            // Collect everything.
            0 => match self.fill(s, w) {
                Input::Wait => return false,
                Input::Again => {}
                Input::AllDone => {
                    self.stages[s].offset = 0;
                    self.phase(s, 1);
                }
                Input::End => {
                    if held > 0 && self.stages[s].hold[held - 1] != b'\n' {
                        self.hold_byte(s, w, b'\n');
                    }
                    self.close(s);
                }
                _ => {
                    while self.has_chunk(s) && self.stages[s].done == 0 {
                        let byte = self.take(s);
                        self.hold_byte(s, w, byte);
                    }
                }
            },
            // Find where the lines start.
            1 => {
                for _ in 0..PIECE {
                    let at = self.stages[s].offset as usize;
                    if at == held {
                        let count = self.stages[s].counts[0] as u32;
                        self.start_sort(s, count);
                        self.stages[s].counts[1] = 0;
                        self.stages[s].offset = 0;
                        self.phase(s, 2);
                        break;
                    }
                    if at == 0 || self.stages[s].hold[at - 1] == b'\n' {
                        let count = self.stages[s].counts[0] as usize;
                        if count == ITEMS {
                            let text = b"There are too many lines to sort. The limit is 32,768.";
                            self.complain(s, w, NO_WORD, text);
                            self.finish(s, w, 2);
                            break;
                        }
                        self.stages[s].items[0][count] = at as u32;
                        self.stages[s].counts[0] += 1;
                    }
                    self.stages[s].offset += 1;
                }
                self.spent += PIECE as u32 / 32;
            }
            2 => {
                if self.sort_step(s, w) {
                    self.reset_compare(s);
                    self.phase(s, 3);
                }
            }
            // Choose the next line.
            3 => {
                let index = self.stages[s].counts[1] as u32;
                if index as u64 == self.stages[s].counts[0] {
                    self.finish_as_is(s, w);
                    return true;
                }
                let line = self.sorted(s, index);
                if self.has(s, b'u') && index > 0 {
                    let before = self.sorted(s, index - 1);
                    match self.compare(s, w, before, line) {
                        None => return true, // Ask again.
                        Some(0) => {
                            self.reset_compare(s);
                            self.stages[s].counts[1] += 1;
                            return true;
                        }
                        Some(_) => {}
                    }
                }
                self.reset_compare(s);
                self.stages[s].offset = line;
                self.phase(s, 4);
            }
            // Show it.
            _ => {
                for _ in 0..PIECE {
                    let byte = self.stages[s].hold[self.stages[s].offset as usize];
                    self.stages[s].offset += 1;
                    self.row.push(byte);
                    if byte == b'\n' {
                        self.stages[s].counts[1] += 1;
                        self.phase(s, 3);
                        break;
                    }
                }
                self.send(s, w);
            }
        }
        true
    }

    /// Adds a byte to what the command holds. Ends the command if there is no room.
    fn hold_byte(&mut self, s: usize, w: &mut World, byte: u8) {
        let stage = &mut self.stages[s];
        if stage.held as usize == HOLD {
            self.complain(s, w, NO_WORD, b"This is too much text at once. The limit is 256 KiB.");
            return self.finish(s, w, 2);
        }
        stage.hold[stage.held as usize] = byte;
        stage.held += 1;
    }

    // ---- Finding text ----

    pub(super) fn begin_grep(&mut self, s: usize, w: &mut World) {
        let windows = self.stages[s].windows != 0;
        // `/c:"two words"` takes the text as a whole.
        let whole = self.stages[s].extra_word != NO_WORD;
        let word = if whole { self.stages[s].extra_word } else { self.next_operand(s) };
        if self.has(s, b'R') {
            self.stages[s].small |= help::letters(b"r");
        }
        if word == NO_WORD {
            self.complain(s, w, NO_WORD, b"This needs the text to look for.");
            return self.finish(s, w, 2);
        }
        let text = self.words.get(word);
        let how = Reading {
            // findstr has /l for plain text. /c is plain text too, unless /r is there.
            plain: self.has(s, b'F')
                || windows && (self.has(s, b'f') || whole && !self.has(s, b'e')),
            extended: self.has(s, b'E'),
            ignore_case: self.has(s, b'i'),
            split_at_spaces: windows && !whole,
        };
        let text = if whole { &text[3..] } else { text };
        if let Err(error) = self.stages[s].pattern.read(text, how) {
            self.complain(s, w, word, error.text());
            return self.finish(s, w, 2);
        }
        // From here on, the operands are the files.
        self.words.marks[word as usize] = OPTION;
    }

    pub(super) fn grep(&mut self, s: usize, w: &mut World) -> bool {
        // counts: the line number, how many lines fit in this file, and in all files.
        if self.stages[s].phase == 1 {
            self.grep_print(s, w);
            return true;
        }
        match self.fill(s, w) {
            Input::Wait => return false,
            Input::Again => {}
            Input::Opened => {
                self.stages[s].counts[0] = 0;
                self.stages[s].counts[1] = 0;
                self.stages[s].held = 0;
                self.stages[s].search = self.stages[s].pattern.begin();
            }
            Input::AllDone => {
                // Finding nothing is not an error, but `&&` should be able to tell.
                let status = match (self.stages[s].status, self.stages[s].counts[2]) {
                    (0, 0) => 1,
                    (0, _) => 0,
                    _ => 2,
                };
                self.finish(s, w, status);
            }
            Input::End => {
                if self.stages[s].held > 0 {
                    self.grep_line(s, w); // The last line has no new line after it.
                } else {
                    self.grep_file_done(s, w);
                }
            }
            _ => {
                while self.has_chunk(s) {
                    let byte = self.take(s);
                    if byte == b'\n' {
                        self.grep_line(s, w);
                        break;
                    }
                    let stage = &mut self.stages[s];
                    stage.pattern.feed(&mut stage.search, byte);
                    self.hold_byte(s, w, byte);
                    if self.stages[s].done != 0 {
                        break;
                    }
                }
            }
        }
        true
    }

    /// A line is complete. Decides whether to show it.
    fn grep_line(&mut self, s: usize, w: &mut World) {
        let stage = &mut self.stages[s];
        let found = stage.pattern.finish(&stage.search);
        stage.search = stage.pattern.begin();
        stage.counts[0] += 1;
        stage.offset = 0;
        if found == self.has(s, b'v') {
            self.stages[s].held = 0;
            return;
        }
        self.stages[s].counts[1] += 1;
        self.stages[s].counts[2] += 1;
        if self.has(s, b'q') {
            return self.finish(s, w, 0);
        }
        if self.has(s, b'l') {
            self.add_source_name(s, w);
            self.row.push(b'\n');
            self.send(s, w);
            self.stages[s].held = 0;
            return self.close(s);
        }
        if self.has(s, b'c') {
            self.stages[s].held = 0;
            return;
        }
        self.add_grep_prefix(s, w);
        if self.has(s, b'n') {
            self.row.number(self.stages[s].counts[0]);
            self.row.push(b':');
        }
        self.phase(s, 1);
    }

    /// Shows the next piece of the line in `hold`.
    fn grep_print(&mut self, s: usize, w: &mut World) {
        let from = self.stages[s].offset as usize;
        let held = self.stages[s].held as usize;
        let to = held.min(from + PIECE);
        self.row.add(&self.stages[s].hold[from..to]);
        self.stages[s].offset = to as u32;
        if to == held {
            self.row.push(b'\n');
            self.stages[s].held = 0;
            self.phase(s, 0);
        }
        self.send(s, w);
    }

    /// Adds `name:` if more than one file is being searched.
    fn add_grep_prefix(&mut self, s: usize, w: &World) {
        let several = self.operands(s) > 1 || self.has(s, b'r') || self.has(s, b'H');
        if several && !self.has(s, b'h') {
            self.add_source_name(s, w);
            self.row.push(b':');
        }
    }

    fn grep_file_done(&mut self, s: usize, w: &mut World) {
        if self.has(s, b'c') && !self.has(s, b'l') && !self.has(s, b'q') {
            self.add_grep_prefix(s, w);
            self.row.number(self.stages[s].counts[1]);
            self.row.push(b'\n');
            self.send(s, w);
        }
        self.close(s);
    }
}
