//! What each command does.
//!
//! [`Shell::begin`] gets a command ready and [`Shell::turn`] does one small step of it.
//! `phase` says which step comes next.

mod changing;
mod listing;
mod reading;

use crate::clock;
use crate::files::{ADMIN, BLOCK, BLOCKS, ENTRIES, Error, PASS, Style};
use crate::help::{self};
use crate::parse::VARIABLES;
use crate::shell::{NO_WORD, Shell, World};
use crate::system::{ASK_CLOSE, ASK_STOP, TELL_ASKED, TELL_FIREWALL, TELL_NOTHING, TELL_READY};
use crate::text::{find_byte, parse_number, same, same_word};

const VERSION_LEN: usize = env!("CARGO_PKG_VERSION").len();

/// The version of the OS, for `ver` and `uname`.
static VERSION: [u8; VERSION_LEN] = {
    let text = env!("CARGO_PKG_VERSION").as_bytes();
    let mut bytes = [0; VERSION_LEN];
    let mut i = 0;
    while i < VERSION_LEN {
        bytes[i] = text[i];
        i += 1;
    }
    bytes
};

/// Text is shown in pieces of this many bytes.
const PIECE: usize = 256;

impl Shell {
    /// Runs once, after the options have been read.
    pub(crate) fn begin(&mut self, s: usize, w: &mut World) {
        match self.stages[s].command {
            help::FIND => self.begin_find(s, w),
            help::GREP => self.begin_grep(s, w),
            _ => {}
        }
    }

    /// Does one step. Returns false if the command has to wait for input.
    pub(crate) fn turn(&mut self, s: usize, w: &mut World) -> bool {
        match self.stages[s].command {
            help::CAT => return self.cat(s, w),
            help::GREP => return self.grep(s, w),
            help::HEAD => return self.head(s, w),
            help::TAIL => return self.tail(s, w),
            help::WC => return self.wc(s, w),
            help::SORT => return self.sort(s, w),
            help::ASSIGN => self.assign(s, w),
            help::LS => self.ls(s, w),
            help::DIR => self.dir(s, w),
            help::CD => self.cd(s, w),
            help::PWD => self.pwd(s, w),
            help::ECHO => self.echo(s, w),
            help::MKDIR => self.mkdir(s, w),
            help::RM | help::RMDIR => self.rm(s, w),
            help::CP => self.cp(s, w),
            help::MV => self.mv(s, w),
            help::REN => self.ren(s, w),
            help::TOUCH => self.touch(s, w),
            help::FIND => self.find_files(s, w),
            help::CLEAR => {
                self.row.push(0x0c); // The console takes this as "clear".
                self.send(s, w);
                self.finish(s, w, 0);
            }
            help::DATE => self.date(s, w),
            help::UNAME => self.uname(s, w),
            help::VER => {
                self.add_version();
                self.row.push(b'\n');
                self.send(s, w);
                self.finish(s, w, 0);
            }
            help::WHOAMI => {
                self.row.add(self.user.bytes());
                self.row.push(b'\n');
                self.send(s, w);
                self.finish(s, w, 0);
            }
            help::CHMOD => self.chmod(s, w),
            help::PS => self.ps(s, w),
            help::KILL => self.kill(s, w),
            help::FREE => self.free(s, w),
            help::DF => self.df(s, w),
            help::HISTORY => self.history(s, w),
            help::HELP => self.help(s, w),
            help::SET => self.set(s, w),
            help::UNSET => {
                let word = self.next_operand(s);
                if word == NO_WORD {
                    self.finish(s, w, 0);
                } else {
                    self.variables.remove(self.words.get(word));
                }
            }
            help::TRASH => self.trash(s, w),
            help::RESTORE => self.restore(s, w),
            help::OPEN => self.open(s, w),
            help::DESCRIBE => self.ask_desktop(s, w, TELL_ASKED),
            help::FIREWALL | help::UFW => self.ask_desktop(s, w, TELL_FIREWALL),
            help::NOTIFY => self.notify(s, w),
            help::EXIT => {
                self.closing = 1;
                self.finish(s, w, 0);
            }
            help::FALSE => self.finish(s, w, 1),
            _ => self.finish(s, w, 0),
        }
        true
    }

    fn phase(&mut self, s: usize, phase: u32) {
        self.stages[s].phase = phase;
    }

    /// Adds `count` things with the right ending, such as `3 files`.
    fn add_count(&mut self, count: u64, one: &[u8], many: &[u8]) {
        self.row.grouped(count, 0);
        self.row.push(b' ');
        self.row.add(if count == 1 { one } else { many });
    }

    fn add_version(&mut self) {
        self.row.add(b"chos");
        self.row.push(b' ');
        self.row.add(&VERSION);
    }

    fn add_user(&mut self, user: u32) {
        if user == self.who.user {
            self.row.add(self.user.bytes());
        } else if user == ADMIN {
            self.row.add(b"root");
        } else {
            self.row.number(user as u64);
        }
    }

    fn add_time(&mut self, w: &World, seconds: u64) {
        clock::format(b"%Y-%m-%d %H:%M", seconds, w.system.zone, &mut self.row);
    }

    // ---- Variables ----

    /// `NAME=value` as a command of its own.
    fn assign(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if self.next_operand(s) != NO_WORD {
            let text = b"Setting a variable for just one command is not supported. Put ; after it.";
            self.complain(s, w, NO_WORD, text);
            return self.finish(s, w, 2);
        }
        self.assign_word(s, w, word);
        self.finish_as_is(s, w);
    }

    fn assign_word(&mut self, s: usize, w: &mut World, word: u32) {
        let text = self.words.get(word);
        let split = find_byte(text, b'=');
        if split == text.len() {
            return; // `export NAME` has nothing to do: every variable is exported.
        }
        if let Err(error) = self.variables.set(&text[..split], &text[split + 1..]) {
            self.complain(s, w, word, error.text());
        }
    }

    fn set(&mut self, s: usize, w: &mut World) {
        let count = self.operands(s);
        if count == 0 {
            // List one for each turn.
            let index = self.stages[s].counts[0] as usize;
            self.stages[s].counts[0] += 1;
            if index >= self.variables.count() {
                return self.finish(s, w, 0);
            }
            self.row.add(self.variables.name(index));
            self.row.push(b'=');
            self.row.add(self.variables.value(index));
            self.row.push(b'\n');
            return self.send(s, w);
        }
        if self.stages[s].windows == 0 {
            let word = self.next_operand(s);
            if word == NO_WORD {
                return self.finish_as_is(s, w);
            }
            return self.assign_word(s, w, word);
        }
        // Windows takes the rest of the line, with its spaces: `set NAME=two words`.
        self.row.clear();
        loop {
            let word = self.next_operand(s);
            if word == NO_WORD {
                break;
            }
            if !self.row.is_empty() {
                self.row.push(b' ');
            }
            self.row.add(self.words.get(word));
        }
        let text = self.row.bytes();
        let split = find_byte(text, b'=');
        let result = if split < text.len() {
            self.variables.set(&text[..split], &text[split + 1..])
        } else {
            let index = self.variables.position(text);
            self.row.clear();
            if index == VARIABLES {
                self.complain(s, w, NO_WORD, b"There is no such variable.");
            } else {
                self.row.add(self.variables.name(index));
                self.row.push(b'=');
                self.row.add(self.variables.value(index));
                self.row.push(b'\n');
                self.send(s, w);
            }
            Ok(())
        };
        self.row.clear();
        if let Err(error) = result {
            self.complain(s, w, NO_WORD, error.text());
        }
        self.finish_as_is(s, w);
    }

    // ---- Small ones ----

    fn echo(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        let first = self.stages[s].counts[0] == 0;
        if word == NO_WORD {
            if self.stages[s].counts[1] == 0 {
                self.row.push(b'\n');
                self.send(s, w);
            }
            return self.finish_as_is(s, w);
        }
        let text = self.words.get(word);
        if first && same(text, b"-n") && !self.words.is_quoted(word) {
            self.stages[s].counts[1] = 1;
            return;
        }
        if !first {
            self.row.push(b' ');
        }
        self.row.add(text);
        self.stages[s].counts[0] = 1;
        self.send(s, w);
    }

    fn pwd(&mut self, s: usize, w: &mut World) {
        let style = if self.has(s, b'W') { Style::Windows } else { Style::Linux };
        match w.files.path(self.folder, style, &mut self.path) {
            Ok(()) => {
                self.row.add(self.path.bytes());
                self.row.push(b'\n');
                self.send(s, w);
                self.finish_as_is(s, w);
            }
            Err(error) => {
                self.complain(s, w, NO_WORD, error.text());
                self.finish(s, w, 1);
            }
        }
    }

    fn cd(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if self.next_operand(s) != NO_WORD {
            self.complain(s, w, NO_WORD, b"Put a name with spaces in quotes.");
            return self.finish(s, w, 2);
        }
        let back = word != NO_WORD && same(self.words.get(word), b"-");
        let found = if back {
            if w.files.is_there(self.old_folder) { Ok(self.old_folder) } else { Err(Error::Gone) }
        } else if word == NO_WORD {
            w.files.find(self.who, self.folder, self.variables.get(b"HOME"))
        } else {
            self.find(w, word)
        };
        let checked = match found {
            Ok(id) if !w.files.is_folder(id) => Err(Error::NotFolder),
            Ok(id) => w.files.allowed(self.who, id, PASS).map(|_| id),
            Err(error) => Err(error),
        };
        match checked {
            Ok(id) => {
                self.old_folder = self.folder;
                self.folder = id;
                self.folder_changed(w.files);
                if back {
                    self.row.add(self.variables.get(b"PWD"));
                    self.row.push(b'\n');
                    self.send(s, w);
                }
                self.finish(s, w, 0);
            }
            Err(error) => {
                self.complain(s, w, word, error.text());
                self.finish(s, w, 1);
            }
        }
    }

    /// Asks the desktop to open a file or folder in a window.
    fn open(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if self.next_operand(s) != NO_WORD {
            self.complain(
                s,
                w,
                NO_WORD,
                b"Open one thing at a time. Put a name with spaces in quotes.",
            );
            return self.finish(s, w, 2);
        }
        let found = if word == NO_WORD { Ok(self.folder) } else { self.find(w, word) };
        match found {
            Ok(id) => {
                w.system.open = id;
                self.finish(s, w, 0);
            }
            Err(error) => {
                self.complain(s, w, word, error.text());
                self.finish(s, w, 1);
            }
        }
    }

    /// Asks the desktop for the screen in words, or passes the words of a `firewall` command
    /// on to it. Then shows the answer, line by line.
    fn ask_desktop(&mut self, s: usize, w: &mut World, what: u32) {
        /// How often to look before giving up.
        const PATIENCE: u64 = 100;
        let [tried, from, ..] = self.stages[s].counts;
        let from = from as usize;
        // Another terminal may be showing its own answer just now.
        if self.stages[s].phase == 0 && (w.system.tell == TELL_NOTHING || tried > PATIENCE) {
            if what == TELL_FIREWALL {
                self.pass_words(s, w);
            }
            w.system.tell = what;
            self.stages[s].counts[0] = 0;
            return self.phase(s, 1);
        }
        if self.stages[s].phase == 0 || w.system.tell != TELL_READY {
            // The desktop answers after this step, so end the step here.
            self.waits = 1;
            self.stages[s].counts[0] += 1;
            if self.stages[s].phase != 0 && tried > PATIENCE {
                w.system.tell = TELL_NOTHING;
                let text: &[u8] = if what == TELL_FIREWALL {
                    b"There is no firewall here."
                } else {
                    b"There is no screen to describe."
                };
                self.complain(s, w, NO_WORD, text);
                self.finish(s, w, 1);
            }
            return;
        }
        let told = w.system.told.bytes();
        if from >= told.len() {
            w.system.tell = TELL_NOTHING;
            return self.finish(s, w, w.system.wrong);
        }
        let mut end = from + find_byte(&told[from..], b'\n') + 1;
        end = end.min(told.len()).min(from + PIECE);
        self.row.add(&told[from..end]);
        self.stages[s].counts[1] = end as u64;
        self.send(s, w);
    }

    fn pass_words(&mut self, s: usize, w: &mut World) {
        let ufw = self.stages[s].command == help::UFW;
        w.system.question.set(if ufw { b"ufw\n" } else { b"firewall\n" });
        loop {
            let word = self.next_operand(s);
            if word == NO_WORD {
                return;
            }
            w.system.question.add(self.words.get(word));
            w.system.question.push(b'\n');
        }
    }

    fn notify(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if word == NO_WORD {
            return self.finish_as_is(s, w);
        }
        if self.stages[s].counts[0] > 0 {
            w.system.notify.push(b' ');
        } else {
            w.system.notify.clear();
        }
        self.stages[s].counts[0] += 1;
        w.system.notify.add(self.words.get(word));
    }

    fn date(&mut self, s: usize, w: &mut World) {
        let zone = if self.has(s, b'u') { 0 } else { w.system.zone };
        let word = self.next_operand(s);
        let text = self.words.get(word);
        let known = if word != NO_WORD {
            if text.is_empty() || text[0] != b'+' {
                let text = b"The date cannot be set here. A format starts with +.";
                self.complain(s, w, word, text);
                return self.finish(s, w, 1);
            }
            clock::format(&text[1..], w.system.now, zone, &mut self.row)
        } else if self.has(s, b't') {
            clock::format(b"%a %Y-%m-%d", w.system.now, zone, &mut self.row)
        } else {
            clock::format(b"%a %b %e %H:%M:%S %Z %Y", w.system.now, zone, &mut self.row)
        };
        if !known {
            self.row.clear();
            self.complain(s, w, word, b"The format has a % code that is not supported.");
            return self.finish(s, w, 1);
        }
        self.row.push(b'\n');
        self.send(s, w);
        self.finish_as_is(s, w);
    }

    fn uname(&mut self, s: usize, w: &mut World) {
        let all = self.has(s, b'a');
        let only_name = self.stages[s].small == 0;
        // The system is its own name on the network too, until Phase 6 adds one.
        if all || only_name || self.has(s, b's') || self.has(s, b'n') {
            self.row.add(b"chos");
        }
        if all || self.has(s, b'r') || self.has(s, b'v') {
            if !self.row.is_empty() {
                self.row.push(b' ');
            }
            self.row.add(&VERSION);
        }
        if all || self.has(s, b'm') {
            if !self.row.is_empty() {
                self.row.push(b' ');
            }
            self.row.add(w.system.machine.bytes());
        }
        self.row.push(b'\n');
        self.send(s, w);
        self.finish_as_is(s, w);
    }

    fn history(&mut self, s: usize, w: &mut World) {
        if self.has(s, b'c') {
            w.console.history.clear();
            return self.finish(s, w, 0);
        }
        let history = &w.console.history;
        let number = self.stages[s].counts[0].max(history.start());
        if number >= history.end() {
            return self.finish_as_is(s, w);
        }
        self.row.number_right(number + 1, 5, b' ');
        self.row.add(b"  ");
        self.row.add(history.line(number));
        self.row.push(b'\n');
        self.stages[s].counts[0] = number + 1;
        self.send(s, w);
    }

    fn help(&mut self, s: usize, w: &mut World) {
        let mut word = self.stages[s].extra_word;
        if word == NO_WORD {
            word = self.next_operand(s);
        }
        if word != NO_WORD {
            // `cp --help` has put the name of the command itself here.
            let name = self.words.get(word);
            let found = help::find(name);
            if found.command == help::UNKNOWN {
                self.complain(s, w, word, help::usage(help::UNKNOWN));
                return self.finish(s, w, 1);
            }
            self.row.add(help::usage(found.command));
            self.send(s, w);
            return self.finish_as_is(s, w);
        }
        let line = self.stages[s].counts[0] as usize;
        if line == help::LIST_LINES {
            return self.finish_as_is(s, w);
        }
        self.stages[s].counts[0] += 1;
        self.row.add(help::list_line(line));
        self.send(s, w);
    }

    // ---- The system ----

    fn free(&mut self, s: usize, w: &mut World) {
        let total = w.system.memory_total_kib;
        let used = w.system.memory_used_kib.min(total);
        self.row.add(b"               total        used        free\nMem:    ");
        for value in [total, used, total - used] {
            if self.has(s, b'h') {
                self.row.size(value * 1024, 12);
            } else if self.has(s, b'm') {
                self.row.number_right(value / 1024, 12, b' ');
            } else {
                self.row.number_right(value, 12, b' ');
            }
        }
        self.row.push(b'\n');
        self.send(s, w);
        self.finish_as_is(s, w);
    }

    fn df(&mut self, s: usize, w: &mut World) {
        let usage = w.files.usage();
        let (total, used) = (BLOCKS as u64, usage.blocks as u64);
        let human = self.has(s, b'h');
        self.row.add(if human { b"Drive        Size" } else { b"Drive         KiB" });
        self.row.add(b"      Used      Free  Use%  Files\nC:     ");
        for blocks in [total, used, total - used] {
            let kib = blocks * (BLOCK as u64 / 1024);
            if human {
                self.row.size(kib * 1024, 10);
            } else {
                self.row.number_right(kib, 10, b' ');
            }
        }
        self.row.number_right((used * 100).div_ceil(total), 5, b' ');
        self.row.add(b"%  ");
        self.row.number(usage.entries as u64);
        self.row.add(b" of ");
        self.row.number(ENTRIES as u64);
        self.row.add(b"\nThis drive is kept in memory. Turning off the PC erases it.\n");
        self.send(s, w);
        self.finish_as_is(s, w);
    }

    fn ps(&mut self, s: usize, w: &mut World) {
        let windows = self.stages[s].windows != 0;
        if self.stages[s].phase == 0 {
            let word = self.next_operand(s);
            if word != NO_WORD {
                if !same(self.words.get(word), b"aux") {
                    self.unknown_option(s, w, word);
                    return self.finish(s, w, 2);
                }
                self.stages[s].small |= help::letters(b"a");
            }
            self.row.add(b"    PID  USER        MEMORY  NAME\n");
            self.phase(s, 1);
            return self.send(s, w);
        }
        let index = self.stages[s].counts[0] as usize;
        if index >= w.system.count() {
            return self.finish_as_is(s, w);
        }
        self.stages[s].counts[0] += 1;
        let task = &w.system.tasks[index];
        let everyone = windows
            || self.has(s, b'a')
            || self.has(s, b'e')
            || self.has(s, b'x')
            || self.has(s, b'A');
        if !everyone && task.user != self.who.user {
            return;
        }
        self.row.number_right(task.id as u64, 7, b' ');
        self.row.add(b"  ");
        self.add_user(task.user);
        self.row.pad_to(17);
        self.row.size(task.memory_kib * 1024, 10);
        self.row.add(b"  ");
        self.row.add(task.name.bytes());
        self.row.push(b'\n');
        self.send(s, w);
    }

    /// Handles one name or number. What it asks for is done by the desktop.
    fn kill(&mut self, s: usize, w: &mut World) {
        let word = self.next_operand(s);
        if word == NO_WORD {
            if self.stages[s].counts[0] == 0 && self.stages[s].status == 0 {
                self.complain(s, w, NO_WORD, b"This needs the number of a program. See ps.");
            }
            return self.finish_as_is(s, w);
        }
        let text = self.words.get(word);
        if text.len() > 1 && text[0] == b'-' {
            let signal = &text[1..];
            if same(signal, b"9") || same_word(signal, b"KILL") {
                self.stages[s].small |= help::letters(b"f");
            } else if !same(signal, b"15") && !same_word(signal, b"TERM") {
                self.complain(s, w, word, b"Only -9 and -15 are supported.");
                return self.finish(s, w, 2);
            }
            return;
        }
        self.stages[s].counts[0] += 1;
        let by_name = self.has(s, b'm');
        let number = parse_number(text);
        if !by_name && number.is_none() {
            let text = b"This is not a number. To see the numbers of programs, type ps.";
            return self.complain(s, w, word, text);
        }
        let ask = if self.has(s, b'f') { ASK_STOP } else { ASK_CLOSE };
        let mut found = false;
        for i in 0..w.system.count() {
            let task = &mut w.system.tasks[i];
            let fits = if by_name {
                same_word(task.name.bytes(), self.words.get(word))
            } else {
                Some(task.id as u64) == number
            };
            if !fits {
                continue;
            }
            found = true;
            if task.protected != 0 {
                self.complain(s, w, word, b"This is part of the system and has to keep running.");
                continue;
            }
            if self.who.user != ADMIN && self.who.user != task.user {
                self.complain(s, w, word, Error::NotAllowed.text());
                continue;
            }
            task.ask = task.ask.max(ask);
            if self.stages[s].windows != 0 {
                self.row.add(if ask == ASK_STOP { b"Stopping " } else { b"Asked to close: " });
                self.row.add(task.name.bytes());
                self.row.add(b", number ");
                self.row.number(task.id as u64);
                self.row.add(b".\n");
                self.send(s, w);
            }
        }
        if !found {
            self.complain(s, w, word, b"There is no such program. To see them, type ps.");
        }
    }
}
