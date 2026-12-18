//! `ls`, `dir` and `find`.

use crate::console::{FOLDER as FOLDER_STYLE, PLAIN};
use crate::files::{
    BLOCK, BLOCKS, ENTRIES, Error, FILE, FOLDER, Id, NAME_MAX, PASS, READ, STICKY, Style,
    blocks_for,
};
use crate::help::{self, DIGIT_ONE, NEEDS_FILES, NEEDS_FOLDERS};
use crate::parse::OPTION;
use crate::pattern::wildcard;
use crate::shell::{NO_WORD, Shell, TO_SCREEN, World};
use crate::text::{self, find_byte, name_start, parse_number, same, width};

/// How wide the columns of `dir /w` are.
const NAME_WIDTH: usize = 24;

/// Stands for `.` in [`Shell::ls_row`], when no name was typed.
const HERE: u32 = NO_WORD - 1;

/// As on Linux, a name that starts with a dot is only shown when asked for.
fn is_hidden(name: &[u8]) -> bool {
    !name.is_empty() && name[0] == b'.'
}

impl Shell {
    // ---- Listing ----

    /// Adds permissions, such as `drwxr-xr-x`.
    fn add_mode(&mut self, kind: u32, mode: u32) {
        self.row.push(if kind == FOLDER { b'd' } else { b'-' });
        for bit in (0..9).rev() {
            let set = mode >> bit & 1 != 0;
            let letter = b"xwr"[bit % 3];
            let sticky = bit == 0 && mode & STICKY != 0;
            self.row.push(match (sticky, set) {
                (true, true) => b't',
                (true, false) => b'T',
                (false, true) => letter,
                (false, false) => b'-',
            });
        }
    }

    /// Shows one file the way `ls` does.
    fn ls_row(&mut self, s: usize, w: &mut World, id: Id, typed: u32) {
        let Ok(info) = w.files.info(id) else { return };
        if self.has(s, b'l') {
            self.add_mode(info.kind, info.mode);
            self.row.add(b" 1 ");
            w.files.accounts.write_user(info.owner, &mut self.row);
            self.row.pad_to(22);
            self.row.push(b' ');
            w.files.accounts.write_group(info.group, &mut self.row);
            self.row.pad_to(31);
            self.row.push(b' ');
            if self.has(s, b'h') {
                self.row.size(info.size as u64, 7);
            } else {
                self.row.number_right(info.size as u64, 7, b' ');
            }
            self.row.push(b' ');
            self.add_time(w, info.changed);
            self.row.push(b' ');
            self.send(s, w);
        }
        self.ls_name(w, id, typed);
        let folder = info.kind == FOLDER;
        self.send_styled(s, w, if folder { FOLDER_STYLE } else { PLAIN });
        if folder && self.has(s, b'F') {
            self.row.push(b'/');
        }
        self.row.push(b'\n');
        self.send(s, w);
    }

    /// The name of something in a folder, or what was typed for it.
    fn ls_name(&mut self, w: &World, id: Id, typed: u32) {
        if typed == NO_WORD {
            self.row.add(w.files.name(id));
        } else if typed == HERE {
            self.row.push(b'.');
        } else {
            self.row.add(self.words.get(typed));
        }
    }

    /// Goes to the next name to list. Returns false when there are no more.
    fn next_to_list(&mut self, s: usize) -> bool {
        let word = self.next_operand(s);
        if word == NO_WORD && self.stages[s].sources > 0 {
            return false;
        }
        self.stages[s].sources += 1;
        self.stages[s].word = word;
        true
    }

    /// Goes to the next folder inside the one being listed. Returns false while still
    /// looking. Afterwards `at` is that folder, or nothing if there are no more.
    fn next_folder(&mut self, s: usize, w: &mut World, hidden: bool) -> bool {
        let (top, at) = (self.stages[s].top, self.stages[s].at);
        let shown = at == top || hidden || !is_hidden(w.files.name(at));
        let into = shown && w.files.allowed(self.who, at, READ | PASS).is_ok();
        match w.files.walk(self.who, top, at, into) {
            Ok(next) => {
                self.stages[s].at = next;
                !next.exists()
                    || w.files.is_folder(next) && (hidden || !is_hidden(w.files.name(next)))
            }
            Err(_) => {
                self.stages[s].at = Id::NONE; // It was deleted in the meantime.
                true
            }
        }
    }

    pub(super) fn ls(&mut self, s: usize, w: &mut World) {
        let hidden = self.has(s, b'a') || self.has(s, b'A');
        let count = self.stages[s].counts[0] as usize;
        match self.stages[s].phase {
            // Take the next name.
            0 => {
                if !self.next_to_list(s) {
                    return self.finish_as_is(s, w);
                }
                let word = self.stages[s].word;
                let found = if word == NO_WORD { Ok(self.folder) } else { self.find(w, word) };
                match found {
                    Ok(id) if w.files.is_folder(id) && !self.has(s, b'd') => {
                        self.stages[s].top = id;
                        self.stages[s].at = id;
                        self.phase(s, 1);
                    }
                    Ok(id) if word == NO_WORD => self.ls_row(s, w, id, HERE),
                    Ok(id) => {
                        // Keep it apart from what is in the folder before it.
                        if self.stages[s].counts[2] == 2 {
                            self.row.push(b'\n');
                            self.send(s, w);
                        }
                        self.ls_row(s, w, id, word);
                        self.stages[s].counts[2] = 1;
                    }
                    Err(error) => self.complain(s, w, word, error.text()),
                }
            }
            // Open a folder.
            1 => {
                let at = self.stages[s].at;
                if self.operands(s) > 1 || self.has(s, b'R') {
                    if self.stages[s].counts[2] != 0 {
                        self.row.push(b'\n');
                    }
                    let word = self.stages[s].word;
                    self.row.add(if word == NO_WORD { b"." } else { self.words.get(word) });
                    self.add_below(w, self.stages[s].top, at);
                    self.row.add(b":\n");
                    self.send(s, w);
                }
                self.stages[s].counts[2] = 2;
                self.stages[s].counts[0] = 0;
                self.stages[s].counts[1] = 0;
                match w.files.first(self.who, at) {
                    Ok(id) => {
                        self.stages[s].to = id;
                        self.phase(s, 2);
                    }
                    Err(error) => {
                        self.complain_about(s, w, at, error.text());
                        self.phase(s, 5);
                    }
                }
            }
            // Note down what is in it.
            2 => {
                let id = self.stages[s].to;
                if !id.exists() {
                    self.start_sort(s, count as u32);
                    let sorted = self.has(s, b't') || self.has(s, b'S');
                    if self.has(s, b'l') {
                        self.row.add(b"total ");
                        self.row.number(self.stages[s].counts[1]);
                        self.row.push(b'\n');
                        self.send(s, w);
                    }
                    self.stages[s].offset = 0;
                    return self.phase(s, if sorted { 3 } else { 4 });
                }
                if hidden || !is_hidden(w.files.name(id)) {
                    self.stages[s].items[0][count] = id.number();
                    self.stages[s].counts[0] += 1;
                    let size = w.files.info(id).map_or(0, |info| info.size as usize);
                    self.stages[s].counts[1] += (blocks_for(size) * BLOCK / 1024) as u64;
                }
                self.stages[s].to = w.files.next(id).unwrap_or(Id::NONE);
            }
            3 => {
                if self.sort_step(s, w) {
                    self.phase(s, 4);
                }
            }
            4 => self.ls_print(s, w, count),
            // Go to the next folder, with -R.
            _ => {
                if !self.has(s, b'R') {
                    return self.phase(s, 0);
                }
                if self.next_folder(s, w, hidden) {
                    let more = self.stages[s].at.exists();
                    self.phase(s, if more { 1 } else { 0 });
                }
            }
        }
    }

    /// Shows one row of a folder.
    fn ls_print(&mut self, s: usize, w: &mut World, count: usize) {
        let row = self.stages[s].offset as usize;
        self.stages[s].offset += 1;
        let sorted = self.has(s, b't') || self.has(s, b'S');
        // Sorting already took care of -r.
        let backwards = self.has(s, b'r') && !sorted;
        let pick = |index: usize| (if backwards { count - 1 - index } else { index }) as u32;
        let single = self.stages[s].output != TO_SCREEN
            || self.has(s, b'l')
            || self.stages[s].small & DIGIT_ONE != 0;
        if single {
            if row >= count {
                return self.phase(s, 5);
            }
            let id = w.files.with_number(self.sorted(s, pick(row)));
            return self.ls_row(s, w, id, NO_WORD);
        }
        if row == 0 {
            // Find the widest name first, to know how many columns fit.
            let mut widest = 0;
            for i in 0..count {
                let id = w.files.with_number(self.sorted(s, i as u32));
                widest = widest.max(width(w.files.name(id)));
            }
            self.spent += count as u32 / 8;
            self.stages[s].counts[3] = widest as u64 + 2 + self.has(s, b'F') as u64;
        }
        let column = self.stages[s].counts[3] as usize;
        let columns = (w.console.columns() / column).max(1);
        let rows = count.div_ceil(columns);
        if row >= rows {
            return self.phase(s, 5);
        }
        let mut index = row;
        while index < count {
            let id = w.files.with_number(self.sorted(s, pick(index)));
            let folder = w.files.is_folder(id);
            let mark = folder && self.has(s, b'F');
            let length = width(w.files.name(id)) + mark as usize;
            self.row.add(w.files.name(id));
            self.send_styled(s, w, if folder { FOLDER_STYLE } else { PLAIN });
            if mark {
                self.row.push(b'/');
            }
            index += rows;
            if index < count {
                self.row.pad_to(column - length + mark as usize);
            } else {
                self.row.push(b'\n');
            }
            self.send(s, w);
        }
    }

    /// The Windows way to list a folder.
    pub(super) fn dir(&mut self, s: usize, w: &mut World) {
        let bare = self.has(s, b'b');
        let hidden = self.has(s, b'a');
        let count = self.stages[s].counts[0] as usize;
        match self.stages[s].phase {
            // Take the next name, which can end in a pattern.
            0 => {
                if !self.next_to_list(s) {
                    return self.phase(s, 6);
                }
                self.stages[s].counts[2] = 0;
                let word = self.stages[s].word;
                let result = self.dir_open(s, w, word);
                if let Err(error) = result {
                    self.complain(s, w, word, error.text());
                } else {
                    self.phase(s, 1);
                }
            }
            1 => {
                self.stages[s].counts[0] = 0;
                let at = self.stages[s].at;
                match w.files.first(self.who, at) {
                    Ok(id) => {
                        self.stages[s].to = id;
                        self.phase(s, 2);
                    }
                    Err(error) => {
                        self.complain_about(s, w, at, error.text());
                        self.phase(s, 5);
                    }
                }
            }
            2 => {
                let id = self.stages[s].to;
                if !id.exists() {
                    self.start_sort(s, count as u32);
                    let sorted = self.has(s, b't') || self.has(s, b'z');
                    self.stages[s].offset = 0;
                    if count == 0 && (self.has(s, b's') || !self.stages[s].name.is_empty()) {
                        return self.phase(s, 5); // Do not show folders without a match.
                    }
                    if !bare {
                        let _ = w.files.path(self.stages[s].at, Style::Windows, &mut self.path);
                        self.row.add(b"\n Folder of ");
                        self.row.add(self.path.bytes());
                        self.row.add(b"\n\n");
                        self.send(s, w);
                    }
                    self.stages[s].counts[2] += 1;
                    self.stages[s].counts[1] = 0;
                    self.stages[s].counts[3] = 0;
                    return self.phase(s, if sorted { 3 } else { 4 });
                }
                let name = w.files.name(id);
                let folder = w.files.is_folder(id);
                let filter = self.stages[s].name.bytes();
                let small = self.stages[s].small;
                let fits = (hidden || !is_hidden(name))
                    && !(folder && small & NEEDS_FILES != 0)
                    && !(!folder && small & NEEDS_FOLDERS != 0)
                    && (filter.is_empty() || wildcard(filter, name, true));
                if fits {
                    self.stages[s].items[0][count] = id.number();
                    self.stages[s].counts[0] += 1;
                }
                self.stages[s].to = w.files.next(id).unwrap_or(Id::NONE);
            }
            3 => {
                if self.sort_step(s, w) {
                    self.phase(s, 4);
                }
            }
            4 => self.dir_print(s, w, count),
            // Go to the next folder, with /s.
            5 => {
                if self.has(s, b's') && !self.next_folder(s, w, hidden) {
                    return;
                }
                if self.has(s, b's') && self.stages[s].at.exists() {
                    return self.phase(s, 1);
                }
                let filtered = !self.stages[s].name.is_empty();
                if self.stages[s].counts[2] == 0 && (filtered || self.has(s, b's')) {
                    let word = self.stages[s].word;
                    self.complain(s, w, word, b"Nothing fits.");
                }
                self.phase(s, 0);
            }
            _ => {
                if !bare && self.stages[s].totals[2] > 1 {
                    self.row.add(b"\n In total: ");
                    self.dir_counts(s, true);
                    self.row.push(b'\n');
                    self.send(s, w);
                }
                self.finish_as_is(s, w);
            }
        }
    }

    /// Finds the folder to list, and puts the pattern for its names in `name`.
    fn dir_open(&mut self, s: usize, w: &World, word: u32) -> Result<(), Error> {
        self.stages[s].name.clear();
        let mut folder = self.folder;
        if word != NO_WORD {
            let text = self.words.get(word);
            let mut from = name_start(text);
            if from == 0 && text.len() > 2 && text[1] == b':' {
                from = 2;
            }
            let last = &text[from..];
            let wild = find_byte(last, b'*') < last.len() || find_byte(last, b'?') < last.len();
            let found = if wild { Id::NONE } else { self.find(w, word)? };
            if w.files.is_folder(found) {
                folder = found;
            } else {
                // A pattern, or the name of one file.
                if from > 0 {
                    folder = w.files.find(self.who, self.folder, &text[..from])?;
                }
                if last.len() > 2 * NAME_MAX {
                    return Err(Error::NameTooLong);
                }
                self.stages[s].name.set(if same(last, b"*.*") { b"*" } else { last });
            }
        }
        if !w.files.is_folder(folder) {
            return Err(Error::NotFolder);
        }
        self.stages[s].top = folder;
        self.stages[s].at = folder;
        Ok(())
    }

    fn dir_print(&mut self, s: usize, w: &mut World, count: usize) {
        let index = self.stages[s].offset as usize;
        self.stages[s].offset += 1;
        let wide = self.has(s, b'w');
        if index >= count {
            if !self.has(s, b'b') {
                if wide && !count.is_multiple_of(self.dir_columns(w)) {
                    self.row.push(b'\n');
                }
                self.row.add(b"\n ");
                self.dir_counts(s, false);
                self.row.add(b", ");
                let free = (BLOCKS - w.files.usage().blocks as usize) * BLOCK;
                self.add_count(free as u64, b"byte free\n", b"bytes free\n");
                self.send(s, w);
            }
            self.stages[s].totals[2] += 1;
            return self.phase(s, 5);
        }
        let sorted = self.has(s, b't') || self.has(s, b'z');
        let backwards = self.has(s, b'r') && !sorted;
        let pick = if backwards { count - 1 - index } else { index };
        let id = w.files.with_number(self.sorted(s, pick as u32));
        let Ok(info) = w.files.info(id) else { return };
        let folder = info.kind == FOLDER;
        let stage = &mut self.stages[s];
        if folder {
            stage.totals[1] += 1;
        } else {
            stage.counts[3] += 1;
            stage.counts[1] += info.size as u64;
            stage.totals[0] += 1;
            stage.totals[3] += info.size as u64;
        }
        if self.has(s, b'b') {
            // With /s, Windows shows the whole path here.
            if self.has(s, b's') && w.files.path(id, Style::Windows, &mut self.path).is_ok() {
                self.row.add(self.path.bytes());
            } else {
                self.row.add(w.files.name(id));
            }
            self.row.push(b'\n');
            return self.send(s, w);
        }
        let style = if folder { FOLDER_STYLE } else { PLAIN };
        if wide {
            if folder {
                self.row.push(b'[');
            }
            self.row.add(w.files.name(id));
            if folder {
                self.row.push(b']');
            }
            self.row.pad_to(NAME_WIDTH);
            self.send_styled(s, w, style);
            if (index + 1).is_multiple_of(self.dir_columns(w)) {
                self.row.push(b'\n');
                self.send(s, w);
            }
            return;
        }
        self.add_time(w, info.changed);
        if folder {
            self.row.add(b"    <DIR>          ");
        } else {
            self.row.grouped(info.size as u64, 18);
            self.row.push(b' ');
        }
        self.send(s, w);
        self.row.add(w.files.name(id));
        self.send_styled(s, w, style);
        self.row.push(b'\n');
        self.send(s, w);
    }

    /// How many names `dir /w` puts next to each other.
    fn dir_columns(&self, w: &World) -> usize {
        (w.console.columns() / NAME_WIDTH).max(1)
    }

    fn dir_counts(&mut self, s: usize, total: bool) {
        let stage = &self.stages[s];
        let (files, folders, bytes) = if total {
            (stage.totals[0], stage.totals[1], stage.totals[3])
        } else {
            (stage.counts[3], stage.counts[0] - stage.counts[3], stage.counts[1])
        };
        self.add_count(files, b"file", b"files");
        self.row.add(b" (");
        self.add_count(bytes, b"byte", b"bytes");
        self.row.add(b"), ");
        self.add_count(folders, b"folder", b"folders");
    }

    // ---- Finding files ----

    pub(super) fn begin_find(&mut self, s: usize, w: &mut World) {
        // `find "text" file` is how Windows searches in files. Linux has no options with
        // a slash, and would not put a path in quotes unless it existed.
        let mut first = NO_WORD;
        for index in (self.stages[s].name_word + 1..self.stages[s].last).rev() {
            if self.words.marks[index as usize] == 0 {
                first = index;
            }
        }
        let quoted = first != NO_WORD
            && self.words.is_quoted(first)
            && !text::starts_with(self.words.get(first), b"-")
            && self.find(w, first).is_err();
        if self.stages[s].small != 0 || quoted {
            self.stages[s].command = help::GREP;
            self.stages[s].big |= help::letters(b"F");
            return self.begin_grep(s, w);
        }
        self.stages[s].offset = u32::MAX; // How many folders deep to go.
        let mut index = self.stages[s].name_word + 1;
        while index < self.stages[s].last {
            let current = index;
            index += 1;
            let word = self.words.get(current);
            if self.words.marks[current as usize] != 0 || word.is_empty() || word[0] != b'-' {
                continue;
            }
            let value = if index < self.stages[s].last { self.words.get(index) } else { b"" };
            let known = if same(word, b"-name") || same(word, b"-iname") {
                self.stages[s].extra_word = index;
                self.stages[s].counts[1] = same(word, b"-iname") as u64;
                !value.is_empty()
            } else if same(word, b"-type") {
                let kind = match value {
                    [b'f'] => FILE,
                    [b'd'] => FOLDER,
                    _ => 0,
                };
                self.stages[s].counts[2] = kind as u64;
                kind != 0
            } else if same(word, b"-maxdepth") {
                let number = parse_number(value);
                self.stages[s].offset = number.unwrap_or(0).min(ENTRIES as u64) as u32;
                number.is_some()
            } else if same(word, b"-print") {
                self.words.marks[current as usize] = OPTION;
                continue;
            } else {
                self.unknown_option(s, w, current);
                return self.finish(s, w, 2);
            };
            if !known {
                self.complain(s, w, current, b"What comes after this is missing or wrong.");
                return self.finish(s, w, 2);
            }
            self.words.marks[current as usize] = OPTION;
            self.words.marks[index as usize] = OPTION;
            index += 1;
        }
    }

    pub(super) fn find_files(&mut self, s: usize, w: &mut World) {
        let (top, at) = (self.stages[s].top, self.stages[s].at);
        match self.stages[s].phase {
            0 => {
                if !self.next_to_list(s) {
                    return self.finish_as_is(s, w);
                }
                let word = self.stages[s].word;
                match if word == NO_WORD { Ok(self.folder) } else { self.find(w, word) } {
                    Ok(id) => {
                        self.stages[s].top = id;
                        self.stages[s].at = id;
                        self.phase(s, 1);
                    }
                    Err(error) => self.complain(s, w, word, error.text()),
                }
            }
            1 => {
                self.phase(s, 2);
                let word = self.stages[s].word;
                let pattern = self.words.get(self.stages[s].extra_word);
                let ignore_case = self.stages[s].counts[1] != 0;
                let kind = self.stages[s].counts[2] as u32;
                let named = self.stages[s].extra_word != NO_WORD;
                let Ok(info) = w.files.info(at) else { return };
                let fits = (!named || wildcard(pattern, w.files.name(at), ignore_case))
                    && (kind == 0 || kind == info.kind);
                if fits {
                    self.row.add(if word == NO_WORD { b"." } else { self.words.get(word) });
                    self.add_below(w, top, at);
                    self.row.push(b'\n');
                    self.send(s, w);
                }
            }
            _ => {
                let depth = w.files.depth_below(top, at).unwrap_or(0);
                let into = depth < self.stages[s].offset as usize;
                let next = match w.files.walk(self.who, top, at, into) {
                    Err(Error::NotAllowed) => {
                        self.complain_about(s, w, at, Error::NotAllowed.text());
                        w.files.walk(self.who, top, at, false)
                    }
                    other => other,
                };
                match next {
                    Ok(id) if id.exists() => {
                        self.stages[s].at = id;
                        self.phase(s, 1);
                    }
                    Ok(_) => self.phase(s, 0),
                    Err(error) => {
                        self.complain(s, w, NO_WORD, error.text());
                        self.phase(s, 0);
                    }
                }
            }
        }
    }
}
