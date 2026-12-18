//! One command line window: the screen, the line being typed and the running commands.
//!
//! The desktop keeps one [`Terminal`] for each window and calls [`Terminal::step`] often.

use crate::console::{Action, Console, ERROR, Key, LINE, PLAIN, PROMPT, is_control};
use crate::files::{Files, Id, NAME_MAX, Who};
use crate::help;
use crate::parse::{self, WORD_MAX};
use crate::shell::{Shell, State, World};
use crate::system::System;
use crate::text::{self, Text, is_separator, name_start, starts_with};

/// Zeroed memory, then [`Terminal::start`].
#[repr(C)]
pub struct Terminal {
    pub console: Console,
    pub shell: Shell,
    /// 1 while a command line is running.
    running: u32,
    /// What was typed after pressing Enter while a command was still running. Each `\n` is
    /// an Enter. It waits here until that command has ended.
    ahead: Text<LINE>,
    /// 1 if Tab was the last key, so the next Tab lists what is possible.
    tabbed: u32,
    /// The end of the name that Tab fills in, and how many names fit.
    rest: Text<{ NAME_MAX + 4 }>,
    fits: u32,
    /// The word before the cursor, without quotes.
    word: Text<WORD_MAX>,
}

/// How many names Tab lists at most.
const LISTED: u32 = 100;

impl Terminal {
    /// Opens the window for someone. `columns` and `rows` are the size in characters.
    pub fn start(&mut self, files: &Files, who: Who, name: &[u8], columns: usize, rows: usize) {
        self.console.start(columns, rows);
        self.shell.start(files, who, name);
        self.running = 0;
        self.ahead.clear();
        self.tabbed = 0;
        self.console.write(b"chos command line. Type help to see what it can do.\n\n", PLAIN);
        self.show_prompt(files);
    }

    /// Starts again in another folder. Only for a window that was just opened.
    pub fn start_in(&mut self, files: &Files, folder: Id) {
        self.shell.go_to(files, folder);
        self.console.clear();
        self.show_prompt(files);
    }

    fn show_prompt(&mut self, files: &Files) {
        let mut prompt = Text::<PROMPT>::new();
        self.shell.prompt(files, &mut prompt);
        self.console.ask(prompt.bytes());
    }

    pub fn is_busy(&self) -> bool {
        self.running != 0
    }

    /// Types one character, given its Unicode number.
    pub fn type_letter(&mut self, code: u32) {
        self.tabbed = 0;
        if self.ahead.is_empty() {
            self.console.type_letter(code);
            return;
        }
        let mut bytes = [0; 4];
        let len = text::encode(code, &mut bytes);
        if !is_control(code) && len <= self.ahead.room() {
            self.ahead.add(&bytes[..len]);
        }
    }

    /// Types text from the clipboard. See [`Console::paste`].
    pub fn paste(&mut self, text: &[u8]) {
        if self.ahead.is_empty() {
            self.console.paste(text);
            return;
        }
        let mut i = 0;
        while i < text.len() && self.ahead.room() >= 4 {
            let letter = text::decode(&text[i..]);
            i += letter.len as usize;
            self.type_letter(if is_control(letter.code) { ' ' as u32 } else { letter.code });
        }
    }

    /// Keeps a key for after the running command. Returns false if it can be used now.
    fn keep_for_later(&mut self, key: Key) -> bool {
        if self.running == 0 || self.ahead.is_empty() && !matches!(key, Key::Enter) {
            return false;
        }
        match key {
            Key::Enter => self.ahead.push(b'\n'),
            Key::Backspace => {
                let typed = self.ahead.bytes();
                let mut end = typed.len() - 1;
                if typed[end] != b'\n' {
                    while text::is_middle(typed[end]) {
                        end -= 1;
                    }
                    self.ahead.resize(end);
                }
            }
            Key::Interrupt | Key::ClearScreen | Key::Paste | Key::PageUp | Key::PageDown => {
                return false;
            }
            _ => {}
        }
        true
    }

    /// Types what was kept, up to and with the next Enter.
    fn type_kept(&mut self, files: &mut Files, system: &mut System) {
        let mut i = 0;
        while i < self.ahead.len() {
            let letter = text::decode(&self.ahead.bytes()[i..]);
            i += letter.len as usize;
            if letter.code == '\n' as u32 {
                let len = self.ahead.len();
                self.word.set(&self.ahead.bytes()[i..len]);
                self.ahead.set(self.word.bytes());
                self.run_line(files, system);
                return;
            }
            self.console.type_letter(letter.code);
        }
        self.ahead.clear();
    }

    /// Handles a key. `Copy`, `Cut` and `Paste` come back for the desktop to carry out,
    /// because the clipboard belongs to it.
    pub fn press(
        &mut self,
        key: Key,
        shift: bool,
        files: &mut Files,
        system: &mut System,
    ) -> Action {
        let tabbed = self.tabbed != 0;
        self.tabbed = 0;
        if self.keep_for_later(key) {
            return Action::None;
        }
        match self.console.press(key, shift) {
            Action::Run => self.run_line(files, system),
            Action::Complete => self.complete(files, tabbed),
            Action::Stop => self.interrupt(files, system),
            other => return other,
        }
        Action::None
    }

    fn run_line(&mut self, files: &mut Files, system: &mut System) {
        // Copied, because the console is also written to while the line runs.
        self.word.set(self.console.line());
        self.console.remember_line();
        self.console.end_line(false);
        self.running = 1;
        let mut world = World { files, system, console: &mut self.console };
        self.shell.run(self.word.bytes(), &mut world);
    }

    /// Ends the running command, because the window closes.
    pub fn stop(&mut self, files: &mut Files, system: &mut System) {
        let mut world = World { files, system, console: &mut self.console };
        self.shell.stop(&mut world);
        self.running = 0;
    }

    fn interrupt(&mut self, files: &mut Files, system: &mut System) {
        if self.running != 0 {
            let mut world = World { files, system, console: &mut self.console };
            self.shell.stop(&mut world);
            self.console.fresh_line();
        } else {
            self.console.end_line(false);
        }
        self.console.write(b"^C\n", ERROR);
        self.running = 0;
        self.ahead.clear();
        self.show_prompt(files);
    }

    /// Does some work on the running command line, if there is one. See [`Shell::step`].
    pub fn step(&mut self, files: &mut Files, system: &mut System, work: u32) -> State {
        if self.running == 0 {
            return State::Idle;
        }
        let mut world = World { files, system, console: &mut self.console };
        let state = self.shell.step(&mut world, work);
        if state == State::Idle {
            self.running = 0;
            self.show_prompt(files);
            self.type_kept(files, system);
            if self.running != 0 {
                return State::Busy;
            }
        }
        state
    }

    // ---- Tab ----

    /// Fills in the rest of the command or name before the cursor. If there are several,
    /// fills in what they have in common, and a second Tab lists them.
    fn complete(&mut self, files: &Files, again: bool) {
        let at = self.console.position();
        let line = self.console.line();
        // Find the word the cursor is in, and whether it is a command.
        let mut start = 0;
        let mut quote = 0;
        let mut first = true;
        let mut i = 0;
        while i < at {
            let byte = line[i];
            i += 1;
            if quote != 0 {
                quote = if byte == quote { 0 } else { quote };
            } else if byte == b'"' || byte == b'\'' {
                quote = byte;
            } else if matches!(byte, b'|' | b'&' | b';') {
                start = i;
                first = true;
            } else if matches!(byte, b' ' | b'<' | b'>') {
                // A space before a command does not end it.
                first = first && text::width(&line[start..i - 1]) == 0 && byte == b' ';
                start = i;
            }
        }
        let quoted = start < at && matches!(line[start], b'"' | b'\'');
        self.word.clear();
        for &byte in &line[start..at] {
            if byte != b'"' && byte != b'\'' {
                self.word.push(byte);
            }
        }
        self.rest.clear();
        self.fits = 0;

        let typed = self.word.bytes();
        let from = name_start(typed);
        let mut folder = Id::NONE;
        if first && from == 0 {
            for i in 0..help::NAMES {
                let mut name = Text::<8>::new();
                let mut packed = help::name(i).packed;
                while packed != 0 {
                    name.push(packed as u8);
                    packed >>= 8;
                }
                self.consider(name.bytes(), 0, b' ');
            }
        } else if let Some(id) = self.folder_to_complete(files, from) {
            folder = id;
            let mut child = files.first(self.shell.who, folder).unwrap_or(Id::NONE);
            let dot = starts_with(&self.word.bytes()[from..], b".");
            while child.exists() {
                let name = files.name(child);
                if dot || !starts_with(name, b".") {
                    let end = if files.is_folder(child) { b'/' } else { b' ' };
                    self.consider(name, from, end);
                }
                child = files.next(child).unwrap_or(Id::NONE);
            }
        }
        if self.fits == 0 {
            return;
        }
        if self.rest.is_empty() && self.fits > 1 {
            if again {
                self.list_fits(files, folder, from);
            }
            self.tabbed = 1;
            return;
        }
        self.insert_rest(start, at, quoted);
        self.tabbed = 1;
    }

    /// The folder in which to look for the word, or `None` if there is no such folder.
    fn folder_to_complete(&self, files: &Files, from: usize) -> Option<Id> {
        let path = &self.word.bytes()[..from];
        let home = self.shell.home();
        let found = if path.is_empty() {
            Ok(self.shell.folder())
        } else if path[0] == b'~' && path.len() > 1 && is_separator(path[1]) {
            match files.find(self.shell.who, Id::TOP, home) {
                Ok(id) if path.len() == 2 => Ok(id),
                Ok(id) => files.find(self.shell.who, id, &path[2..]),
                Err(error) => Err(error),
            }
        } else {
            files.find(self.shell.who, self.shell.folder(), path)
        };
        found.ok()
    }

    fn fits(&self, name: &[u8], from: usize) -> bool {
        let typed = &self.word.bytes()[from..];
        name.len() >= typed.len() && text::same_word(&name[..typed.len()], typed)
    }

    /// Takes a name into account if it starts with what was typed. `end` goes after it
    /// if it turns out to be the only one.
    fn consider(&mut self, name: &[u8], from: usize, end: u8) {
        if !self.fits(name, from) {
            return;
        }
        let typed = self.word.len() - from;
        let rest = &name[typed..];
        self.fits += 1;
        if self.fits == 1 {
            self.rest.set(rest);
            self.rest.push(end);
            return;
        }
        // Keep only what all names so far have in common, in whole characters.
        let mut same = 0;
        let known = self.rest.bytes();
        while same < known.len()
            && same < rest.len()
            && text::lower(known[same]) == text::lower(rest[same])
        {
            same += 1;
        }
        while same > 0 && same < rest.len() && text::is_middle(rest[same]) {
            same -= 1;
        }
        self.rest.resize(same);
    }

    /// Puts `rest` in the line, with quotes if the name needs them.
    fn insert_rest(&mut self, start: usize, at: usize, quoted: bool) {
        let mut end = 0;
        if self.fits == 1 {
            end = self.rest.bytes()[self.rest.len() - 1];
            self.rest.resize(self.rest.len() - 1);
        }
        let needs_quotes = !quoted && has_special(self.rest.bytes());
        let mut at = at;
        // `~` only means the home folder outside quotes, so the quote goes after it.
        let tilde = self.word.len() >= 2
            && self.word.bytes()[0] == b'~'
            && is_separator(self.word.bytes()[1]);
        if needs_quotes {
            let place = if tilde { start + 2 } else { start };
            if !self.console.replace(place, place, b"\"") {
                return;
            }
            at += 1;
        }
        let quoted = quoted || needs_quotes;
        if end == b'/' {
            // Go on the way the path was started.
            let typed = self.word.bytes();
            let linux = text::find_byte(typed, b'/') < typed.len();
            self.rest.push(if linux { b'/' } else { b'\\' });
        } else if end == b' ' {
            if quoted {
                let line = self.console.line();
                let place = if needs_quotes { at } else { start };
                let quote = if needs_quotes { b'"' } else { line[place] };
                self.rest.push(quote);
            }
            self.rest.push(b' ');
        }
        self.console.replace(at, at, self.rest.bytes());
    }

    /// Shows the names that fit below the line, and the line again below that.
    fn list_fits(&mut self, files: &Files, folder: Id, from: usize) {
        self.console.end_line(true);
        let mut shown = 0;
        if folder.exists() {
            let mut child = files.first(self.shell.who, folder).unwrap_or(Id::NONE);
            let dot = starts_with(&self.word.bytes()[from..], b".");
            while child.exists() && shown < LISTED {
                let name = files.name(child);
                if self.fits(name, from) && (dot || !starts_with(name, b".")) {
                    self.list_one(name);
                    shown += 1;
                }
                child = files.next(child).unwrap_or(Id::NONE);
            }
        } else {
            for i in 0..help::NAMES {
                let mut name = Text::<8>::new();
                let mut packed = help::name(i).packed;
                while packed != 0 {
                    name.push(packed as u8);
                    packed >>= 8;
                }
                if self.fits(name.bytes(), from) {
                    self.list_one(name.bytes());
                    shown += 1;
                }
            }
        }
        if self.fits > shown {
            let mut more = Text::<32>::new();
            more.add(b"and ");
            more.number((self.fits - shown) as u64);
            more.add(b" more");
            self.console.write(more.bytes(), PLAIN);
        }
        self.show_prompt(files);
    }

    fn list_one(&mut self, name: &[u8]) {
        self.console.write(name, PLAIN);
        self.console.write(b"  ", PLAIN);
    }
}

/// True if the command line would read something else in this than a name.
fn has_special(name: &[u8]) -> bool {
    let mut i = 0;
    while i < name.len() {
        if matches!(name[i], b' ' | b'&' | b';' | b'\'' | b'$' | b'%' | b'`' | b'#') {
            return true;
        }
        i += 1;
    }
    false
}

/// The parser and the Tab key must agree on how long a line can be.
const _: () = assert!(parse::WORD_MAX == crate::console::LINE);
