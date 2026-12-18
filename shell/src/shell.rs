//! Runs command lines, a small step at a time.
//!
//! A command line becomes one or more sets of piped commands. Each command in a set is a
//! [`Stage`]: a little machine that does a small piece of work, remembers where it got to,
//! and waits its turn. So a long job can never hold up the GPU, can always be stopped, and
//! commands in a pipe really do run side by side.
//!
//! This file is the machinery. What each command does is in `commands.rs`.

use crate::console::{Console, ERROR, LINE, PLAIN};
use crate::files::{
    Error, FILE, Files, Id, NAME_MAX, PASS, PATH_TEXT, STICKY, Style, TEXT_MAX, WRITE, Who,
};
use crate::help::{self, letters};
use crate::pack::Packer;
use crate::parse::{self, REDIRECT, STAGES, SyntaxError, Variables, WORD_MAX, Words};
use crate::pattern::{Pattern, Search, wildcard};
use crate::system::System;
use crate::text::{Text, find_byte, is_separator, name_start, parse_number, same, same_word};

/// Everything a command can reach.
pub struct World<'a> {
    pub files: &'a mut Files,
    pub system: &'a mut System,
    pub console: &'a mut Console,
}

/// What [`Shell::step`] says about the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    /// Nothing to do: ready for the next line.
    Idle = 0,
    /// There is more to do. Call again.
    Busy,
    /// `exit` was typed: close the window.
    Closed,
}

/// The most units of work that [`Shell::step`] can do beyond what it was asked for.
pub const OVER: u32 = 1200;

/// How much is read at a time.
const CHUNK: usize = 256;
/// One turn of a command never writes more than this, so it only gets a turn when the
/// pipe after it has this much room.
const ROOM: usize = 6 * 1024;
const PIPE: usize = 2 * ROOM;
/// What `sort` and `tail` can hold: any file, plus a new line if the last one is missing.
pub(crate) const HOLD: usize = TEXT_MAX + 8;
/// How many lines `sort` can sort.
pub(crate) const ITEMS: usize = 32 * 1024;

pub(crate) const NO_WORD: u32 = u32::MAX;

// Where a stage reads from.
const FROM_NOTHING: u32 = 0;
const FROM_PIPE: u32 = 1;
const FROM_FILE: u32 = 2;
/// `/dev/null`: there, but empty.
const FROM_EMPTY: u32 = 3;

// Where a stage writes to.
pub(crate) const TO_SCREEN: u32 = 0;
const TO_PIPE: u32 = 1;
const TO_FILE: u32 = 2;
const TO_NOWHERE: u32 = 3;
/// Only for errors: the same place as the output.
const TO_OUTPUT: u32 = 4;

/// What [`Shell::fill`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Input {
    /// There are unread bytes in the chunk.
    Ready,
    /// The command before this one has not written anything yet.
    Wait,
    /// A new file, or the pipe, has just been opened.
    Opened,
    /// The end of this file. Call [`Shell::close`] to go on with the next.
    End,
    /// There are no more files.
    AllDone,
    /// Nothing yet, but there was some progress. Come back later.
    Again,
}

/// One command of a pipe.
#[repr(C)]
pub(crate) struct Stage {
    /// The words of this command, as a range.
    pub first: u32,
    pub last: u32,
    /// The word with its name.
    pub name_word: u32,
    pub command: u32,
    pub windows: u32,
    /// Options, as sets of letters.
    pub small: u32,
    pub big: u32,
    pub number: u32,
    /// The number was written with a `+`.
    pub plus: u32,

    pub input: u32,
    pub input_word: u32,
    pub input_id: Id,
    pub output: u32,
    pub output_word: u32,
    /// [`parse::OUT`] or [`parse::APPEND`].
    pub output_kind: u32,
    pub output_id: Id,
    /// 1 if the file still has to be emptied, which waits for the first output.
    pub output_fresh: u32,
    pub errors: u32,

    pub done: u32,
    pub status: u32,

    // Where the command has got to. Each uses these in its own way.
    pub phase: u32,
    /// The next word to look at.
    pub next_word: u32,
    /// The name being worked on.
    pub word: u32,
    /// Another word the command keeps, such as the destination.
    pub extra_word: u32,
    pub top: Id,
    pub at: Id,
    pub to: Id,
    /// A file that is not complete yet, and that should go if the command is stopped.
    pub made: Id,
    pub copy: Id,
    pub offset: u32,
    pub counts: [u64; 4],
    pub totals: [u64; 4],
    pub name: Text<{ 2 * NAME_MAX }>,

    // Reading input, see `fill`.
    pub source: u32,
    pub source_id: Id,
    pub source_at: u32,
    /// For whole folders: the folder, and how far in it we are.
    pub walk_top: Id,
    pub walk_at: Id,
    pub walk_into: u32,
    pub sources: u32,
    pub chunk_at: u32,
    pub chunk_len: u32,
    pub chunk: [u8; CHUNK],

    /// What has been written but not yet read by the next stage. Goes round.
    pub pipe_from: u32,
    pub pipe_len: u32,
    pub pipe: [u8; PIPE],

    pub pattern: Pattern,
    pub search: Search,
    pub sorter: Sorter,
    pub held: u32,
    pub hold: [u8; HOLD],
    pub items: [[u32; ITEMS]; 2],
}

/// A merge sort that can stop after every comparison.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Sorter {
    pub count: u32,
    /// How long the runs are that are already sorted.
    width: u32,
    low: u32,
    left: u32,
    right: u32,
    out: u32,
    /// Which half of `items` has the result so far.
    pub side: u32,
    /// How many bytes of the two lines being compared are known to be the same.
    same: u32,
}

// What the shell is doing.
const IDLE: u32 = 0;
/// Taking the line apart.
const READING: u32 = 1;
/// Looking for names that fit a `*`.
const MATCHING: u32 = 2;
const STARTING: u32 = 3;
const RUNNING: u32 = 4;

/// Zeroed memory, then [`Shell::start`].
#[repr(C)]
pub struct Shell {
    pub who: Who,
    pub(crate) user: Text<32>,
    pub(crate) folder: Id,
    pub(crate) old_folder: Id,
    /// How the last command ended. 0 means it worked.
    pub(crate) status: u32,
    pub(crate) closing: u32,
    pub(crate) variables: Variables,

    mode: u32,
    /// How much work this call has done.
    pub(crate) spent: u32,
    /// 1 if this call must end now, because somebody else has to do something first.
    pub(crate) waits: u32,
    line: Text<LINE>,
    line_at: u32,
    /// What ended the commands that are running now, such as `&&`.
    joiner: u32,
    /// The `<` or `>` that is waiting for its file name.
    redirect: u32,
    pub(crate) stage_count: u32,
    starting: u32,

    // Finding names that fit a `*`.
    word: Text<WORD_MAX>,
    /// Where the part with wildcards starts.
    match_from: u32,
    match_depth: u32,
    match_folders: u32,
    match_count: u32,
    match_top: Id,
    match_at: Id,
    match_into: u32,

    pub(crate) words: Words,
    /// Room for building lines and paths.
    pub(crate) row: Text<2048>,
    message: Text<2304>,
    pub(crate) path: Text<PATH_TEXT>,
    /// For `zip` and the like, and 1 more than the number of the stage that uses it.
    pub(crate) packer: Packer,
    pub(crate) packer_user: u32,
    pub(crate) stages: [Stage; STAGES],
}

/// Writes to where a stage's output goes.
fn deliver(
    stage: &mut Stage,
    who: Who,
    w: &mut World,
    text: &[u8],
    style: u32,
) -> Result<(), Error> {
    match stage.output {
        TO_SCREEN => w.console.write(text, style),
        TO_PIPE => {
            let mut i = 0;
            while i < text.len() && (stage.pipe_len as usize) < PIPE {
                let at = (stage.pipe_from + stage.pipe_len) as usize % PIPE;
                stage.pipe[at] = text[i];
                stage.pipe_len += 1;
                i += 1;
            }
            debug_assert!(i == text.len(), "a command wrote more than its turn allows");
        }
        TO_FILE => {
            if stage.output_fresh != 0 {
                stage.output_fresh = 0;
                w.files.cut_to(who, stage.output_id, 0)?;
            }
            let size = w.files.info(stage.output_id)?.size as usize;
            w.files.write(who, stage.output_id, size, text)?;
        }
        _ => {}
    }
    Ok(())
}

/// `/dev/null` or `nul`: swallows everything and is always empty.
fn is_nowhere(path: &[u8]) -> bool {
    same(path, b"/dev/null") || same_word(path, b"nul")
}

impl Shell {
    /// Starts a session for someone, in their home folder if they have one.
    pub fn start(&mut self, files: &Files, who: Who, name: &[u8]) {
        self.who = who;
        self.user.set(name);
        self.status = 0;
        self.closing = 0;
        self.mode = IDLE;
        self.variables.clear();
        self.path.set(b"/home/");
        self.path.add(name);
        // The list is empty, so there is room for these.
        let _ = self.variables.set(b"HOME", self.path.bytes());
        let _ = self.variables.set(b"USER", name);
        let _ = self.variables.set(b"USERNAME", name);
        let _ = self.variables.set(b"TEMP", b"/tmp");
        let _ = self.variables.set(b"TMP", b"/tmp");
        self.path.set(b"C:\\Users\\");
        self.path.add(name);
        let _ = self.variables.set(b"USERPROFILE", self.path.bytes());
        self.go_home(files);
        self.old_folder = self.folder;
    }

    /// The folder commands run in.
    pub fn folder(&self) -> Id {
        self.folder
    }

    /// The path of the home folder.
    pub fn home(&self) -> &[u8] {
        self.variables.get(b"HOME")
    }

    /// How the last command line ended. 0 means it worked.
    pub fn status(&self) -> u32 {
        self.status
    }

    pub fn is_busy(&self) -> bool {
        self.mode != IDLE
    }

    fn go_home(&mut self, files: &Files) {
        let home = files.find(self.who, Id::TOP, self.variables.get(b"HOME"));
        self.folder = match home {
            Ok(id) if files.is_folder(id) && files.allowed(self.who, id, PASS).is_ok() => id,
            _ => Id::TOP,
        };
        self.folder_changed(files);
    }

    pub(crate) fn go_to(&mut self, files: &Files, folder: Id) {
        if files.is_folder(folder) && files.allowed(self.who, folder, PASS).is_ok() {
            self.folder = folder;
            self.old_folder = folder;
            self.folder_changed(files);
        }
    }

    /// Keeps the variables with the current folder right.
    pub(crate) fn folder_changed(&mut self, files: &Files) {
        if files.path(self.folder, Style::Linux, &mut self.path).is_ok() {
            let _ = self.variables.set(b"PWD", self.path.bytes());
        }
        if files.path(self.folder, Style::Windows, &mut self.path).is_ok() {
            let _ = self.variables.set(b"CD", self.path.bytes());
        }
    }

    /// Writes the prompt, such as `C:\Users\me>`. A long path loses its middle.
    pub fn prompt<const N: usize>(&mut self, files: &Files, out: &mut Text<N>) {
        out.clear();
        if files.path(self.folder, Style::Windows, &mut self.path).is_err() {
            self.path.set(b"?");
        }
        let path = self.path.bytes();
        let room = N - 2;
        if path.len() <= room {
            out.add(path);
        } else {
            let mut from = path.len() - (room - 6);
            while from < path.len() && crate::text::is_middle(path[from]) {
                from += 1;
            }
            out.add(b"C:\\...");
            out.add(&path[from..]);
        }
        out.push(b'>');
        out.push(b' ');
    }

    // ---- Running a line ----

    /// Takes on a command line. Then call [`Shell::step`] until it is done.
    pub fn run(&mut self, line: &[u8], w: &mut World) {
        self.mode = IDLE;
        self.packer_user = 0;
        self.line.set(line);
        if let Err(error) = parse::check(line) {
            self.fail_line(w, error);
            return;
        }
        if !w.files.is_there(self.folder) {
            self.go_home(w.files);
            w.console.write(b"The folder you were in is gone, so you are now in ", ERROR);
            w.console.write(self.variables.get(b"CD"), ERROR);
            w.console.write(b".\n", ERROR);
        }
        self.line_at = 0;
        self.next_commands();
    }

    fn fail_line(&mut self, w: &mut World, error: SyntaxError) {
        w.console.write(error.text(), ERROR);
        w.console.write(b"\n", ERROR);
        self.status = 2;
        self.mode = IDLE;
    }

    /// Does about `work` units of work and says whether there is more to do.
    ///
    /// A unit is one small step, or 32 bytes moved. One step can go over the amount a
    /// little, but by no more than [`OVER`].
    pub fn step(&mut self, w: &mut World, work: u32) -> State {
        w.files.now = w.system.now;
        self.spent = 0;
        self.waits = 0;
        while self.mode != IDLE && self.spent < work && self.waits == 0 {
            self.spent += 1;
            match self.mode {
                READING => self.read_word(w),
                MATCHING => self.match_names(w),
                STARTING => self.start_stage(w),
                _ => self.run_stages(w),
            }
        }
        if self.mode != IDLE {
            State::Busy
        } else if self.closing != 0 {
            State::Closed
        } else {
            State::Idle
        }
    }

    /// Stops everything, as with Ctrl+C.
    pub fn stop(&mut self, w: &mut World) {
        if self.mode == IDLE {
            return;
        }
        if self.mode == RUNNING {
            for s in 0..self.stage_count as usize {
                if self.stages[s].done == 0 && self.packer_user == s as u32 + 1 {
                    self.packer.stop(w.files);
                }
                // Half a copy would look like a whole one.
                if self.stages[s].done == 0 && self.stages[s].made.exists() {
                    let _ = w.files.remove(self.who, self.stages[s].made);
                }
            }
        }
        self.mode = IDLE;
        self.status = 130;
    }

    /// Gets ready to read the next set of piped commands.
    fn next_commands(&mut self) {
        self.mode = READING;
        self.words.clear();
        self.redirect = 0;
        self.stage_count = 0;
        self.add_stage();
    }

    fn add_stage(&mut self) {
        let first = self.words.count() as u32;
        // `check` has made sure that there are not too many.
        let stage = &mut self.stages[self.stage_count as usize];
        self.stage_count += 1;
        stage.first = first;
        stage.last = first;
        stage.name_word = NO_WORD;
        stage.command = help::UNKNOWN;
        stage.windows = 0;
        stage.small = 0;
        stage.big = 0;
        stage.number = 0;
        stage.plus = 0;
        stage.input = FROM_NOTHING;
        stage.input_word = NO_WORD;
        stage.input_id = Id::NONE;
        stage.output = TO_SCREEN;
        stage.output_word = NO_WORD;
        stage.output_kind = 0;
        stage.output_id = Id::NONE;
        stage.output_fresh = 0;
        stage.errors = TO_SCREEN;
        stage.done = 0;
        stage.status = 0;
        stage.phase = 0;
        stage.next_word = first;
        stage.word = NO_WORD;
        stage.extra_word = NO_WORD;
        stage.top = Id::NONE;
        stage.at = Id::NONE;
        stage.to = Id::NONE;
        stage.made = Id::NONE;
        stage.copy = Id::NONE;
        stage.offset = 0;
        stage.counts = [0; 4];
        stage.totals = [0; 4];
        stage.source = FROM_NOTHING;
        stage.source_id = Id::NONE;
        stage.source_at = 0;
        stage.walk_top = Id::NONE;
        stage.walk_at = Id::NONE;
        stage.walk_into = 0;
        stage.sources = 0;
        stage.chunk_at = 0;
        stage.chunk_len = 0;
        stage.pipe_from = 0;
        stage.pipe_len = 0;
        stage.held = 0;
    }

    /// Takes the next piece of the line.
    fn read_word(&mut self, w: &mut World) {
        let token = match parse::next_token(self.line.bytes(), self.line_at as usize) {
            Ok(token) => token,
            Err(error) => return self.fail_line(w, error),
        };
        self.line_at = token.end;
        let last = self.stage_count as usize - 1;
        match token.kind {
            parse::WORD => {
                let result = if self.redirect != 0 {
                    self.add_redirect(token.start as usize, token.end as usize)
                } else {
                    self.add_word(w, token.start as usize, token.end as usize)
                };
                if let Err(error) = result {
                    self.fail_line(w, error);
                }
            }
            parse::IN | parse::OUT | parse::APPEND | parse::ERRORS => self.redirect = token.kind,
            parse::ERRORS_TO_OUT => self.stages[last].errors = TO_OUTPUT,
            parse::PIPE => {
                self.stages[last].last = self.words.count() as u32;
                self.add_stage();
            }
            kind => {
                self.stages[last].last = self.words.count() as u32;
                self.joiner = kind;
                self.starting = 0;
                // Only an empty line gets here without any words.
                self.mode = if self.words.count() == 0 { IDLE } else { STARTING };
            }
        }
    }

    fn add_redirect(&mut self, start: usize, end: usize) -> Result<(), SyntaxError> {
        let raw = &self.line.bytes()[start..end];
        parse::fill_in(raw, &self.variables, self.status, &mut self.word)?;
        parse::plain_wildcards(self.word.bytes_mut());
        let index = self.words.count() as u32;
        self.words.add(self.word.bytes(), REDIRECT, 1)?;
        let stage = &mut self.stages[self.stage_count as usize - 1];
        match self.redirect {
            parse::IN => stage.input_word = index,
            parse::ERRORS => {
                // Errors can only be thrown away so far. `start_stage` reports others.
                stage.errors = if is_nowhere(self.word.bytes()) { TO_NOWHERE } else { TO_FILE };
            }
            kind => {
                stage.output_word = index;
                stage.output_kind = kind;
            }
        }
        self.redirect = 0;
        Ok(())
    }

    fn add_word(&mut self, w: &mut World, start: usize, end: usize) -> Result<(), SyntaxError> {
        let last = self.stage_count as usize - 1;
        let raw = &self.line.bytes()[start..end];
        let filled = parse::fill_in(raw, &self.variables, self.status, &mut self.word)?;
        // A variable that does not exist leaves no word behind.
        if self.word.is_empty() && filled.quoted == 0 {
            return Ok(());
        }
        if self.stages[last].name_word == NO_WORD {
            return self.add_command(start, end);
        }
        let command = self.stages[last].command;
        let before = self.words.get(self.words.count() as u32 - 1);
        let keep = command == help::DIR
            || command == help::FIND && (same(before, b"-name") || same(before, b"-iname"))
            || same(raw, b"/?");
        if filled.wild != 0 && !keep {
            self.start_matching(w);
            return Ok(());
        }
        parse::plain_wildcards(self.word.bytes_mut());
        self.words.add(self.word.bytes(), 0, filled.quoted)
    }

    /// The first word of a command: its name.
    fn add_command(&mut self, start: usize, end: usize) -> Result<(), SyntaxError> {
        parse::plain_wildcards(self.word.bytes_mut());
        let stage = &mut self.stages[self.stage_count as usize - 1];
        stage.name_word = self.words.count() as u32;

        let raw = &self.line.bytes()[start..end];
        let len = parse::name_length(raw);
        if len > 0 && len < raw.len() && raw[len] == b'=' {
            stage.command = help::ASSIGN;
            return self.words.add(self.word.bytes(), 0, 0);
        }

        // Windows allows some names without a space after them: `cd..`, `dir/b`, `echo.`
        let word = self.word.bytes();
        let mut split = 0;
        while split < word.len() && crate::text::is_letter(word[split]) {
            split += 1;
        }
        let found = help::find(&word[..split]);
        let sticks = split < word.len()
            && match found.command {
                help::UNKNOWN => false,
                help::CD => word[split] == b'.' || is_separator(word[split]),
                help::ECHO => word[split] == b'.',
                _ => found.windows != 0 && word[split] == b'/',
            };
        if sticks {
            stage.command = found.command;
            stage.windows = found.windows;
            self.words.add(&word[..split], parse::OPTION, 0)?;
            if found.command == help::ECHO {
                split += 1;
            }
            if split < word.len() {
                self.words.add(&word[split..], 0, 0)?;
            }
            return Ok(());
        }
        let found = help::find(word);
        stage.command = found.command;
        stage.windows = found.windows;
        self.words.add(word, parse::OPTION, 0)
    }

    // ---- Names that fit a `*` ----

    /// Splits the word into a folder and a pattern below it.
    fn start_matching(&mut self, w: &World) {
        let word = self.word.bytes();
        // A `*` in quotes cannot fit any name, because names cannot contain one.
        let mut possible =
            find_byte(word, b'*') == word.len() && find_byte(word, b'?') == word.len();
        let first = find_byte(word, parse::ANY_TEXT).min(find_byte(word, parse::ANY_LETTER));
        let mut from = name_start(&word[..first]);
        if from == 0 && word.len() > 2 && word[1] == b':' {
            from = 2;
        }
        let mut depth = 0;
        for i in from..word.len() {
            let starts = i == from || is_separator(word[i - 1]);
            depth += (starts && !is_separator(word[i])) as u32;
        }
        self.match_from = from as u32;
        self.match_depth = depth;
        self.match_folders = is_separator(word[word.len() - 1]) as u32;
        self.match_count = 0;
        self.match_top = self.folder;
        if from > 0 {
            self.spent += path_work(&word[..from]);
            match w.files.find(self.who, self.folder, &word[..from]) {
                Ok(folder) => self.match_top = folder,
                Err(_) => possible = false,
            }
        }
        self.match_at = if possible { self.match_top } else { Id::NONE };
        self.match_into = 1;
        parse::plain_wildcards(self.word.bytes_mut());
        self.mode = MATCHING;
    }

    /// The part of the pattern for one level below the folder.
    fn match_part(&self, depth: u32) -> &[u8] {
        let word = self.word.bytes();
        let mut start = self.match_from as usize;
        let mut left = depth;
        loop {
            while start < word.len() && is_separator(word[start]) {
                start += 1;
            }
            let mut end = start;
            while end < word.len() && !is_separator(word[end]) {
                end += 1;
            }
            if left <= 1 || end >= word.len() {
                return &word[start..end];
            }
            left -= 1;
            start = end;
        }
    }

    /// Looks at one file or folder.
    fn match_names(&mut self, w: &mut World) {
        let mut next = Id::NONE;
        if self.match_at.exists() {
            let into = self.match_into != 0;
            match w.files.walk(self.who, self.match_top, self.match_at, into) {
                Ok(id) => next = id,
                Err(Error::NotAllowed) => {
                    self.match_into = 0;
                    return;
                }
                Err(_) => {}
            }
        }
        if !next.exists() {
            self.mode = READING;
            // Without any match the word stays as it was, so that the command can say
            // that there is no such file.
            if self.match_count == 0
                && let Err(error) = self.words.add(self.word.bytes(), 0, 0)
            {
                self.fail_line(w, error);
            }
            return;
        }
        self.match_at = next;
        let depth = w.files.depth_below(self.match_top, next).unwrap_or(0) as u32;
        let part = self.match_part(depth);
        let name = w.files.name(next);
        // On Windows, `*.*` means everything, with or without a dot.
        let part = if same(part, b"*.*") { b"*" } else { part };
        let hidden = crate::text::starts_with(name, b".") && part[0] != b'.';
        let fits = !hidden && wildcard(part, name, true);
        self.match_into = (fits && depth < self.match_depth) as u32;
        if !fits || depth < self.match_depth {
            return;
        }
        if self.match_folders != 0 && !w.files.is_folder(next) {
            return;
        }
        let from = self.match_from as usize;
        let word = self.word.bytes();
        let mut slash = b'/';
        for i in (0..word.len()).rev() {
            if is_separator(word[i]) {
                slash = word[i];
            }
        }
        self.row.clear();
        let _ = w.files.path_below(self.match_top, next, slash, &mut self.row);
        // The path starts with a slash that the part before it already has.
        self.row.delete(0, 1);
        self.row.insert(0, &word[..from]);
        if self.match_folders != 0 {
            self.row.push(slash);
        }
        self.match_count += 1;
        let result = self.words.add(self.row.bytes(), 0, 0);
        self.row.clear();
        if let Err(error) = result {
            self.fail_line(w, error);
        }
    }

    // ---- Starting a command ----

    fn start_stage(&mut self, w: &mut World) {
        let s = self.starting as usize;
        let count = self.stage_count as usize;
        if s == count {
            self.mode = RUNNING;
            return;
        }
        self.starting += 1;
        if s > 0 && self.stages[s].input_word == NO_WORD {
            self.stages[s].input = FROM_PIPE;
        }
        if s + 1 < count {
            let read = self.stages[s + 1].input_word == NO_WORD;
            self.stages[s].output = if read { TO_PIPE } else { TO_NOWHERE };
        }
        if self.stages[s].errors == TO_FILE {
            self.stages[s].errors = TO_SCREEN;
            self.complain(s, w, NO_WORD, b"Errors can only go to /dev/null or to 2>&1 so far.");
            return self.finish(s, w, 2);
        }
        if !self.open_input(s, w) || !self.open_output(s, w) {
            return self.finish(s, w, 1);
        }
        if self.stages[s].command == help::UNKNOWN {
            let text = b"chos does not have this command. Type help to see the ones it has.";
            self.complain(s, w, NO_WORD, text);
            return self.finish(s, w, 127);
        }
        if !self.read_options(s, w) {
            return self.finish(s, w, 2);
        }
        let command = self.stages[s].command;
        if command != help::HELP && self.operands(s) < help::least_names(command) {
            let text = if help::least_names(command) == 2 {
                &b"This needs two names. To see how to use it, put help in front."[..]
            } else {
                &b"This needs a name. To see how to use it, put help in front."[..]
            };
            self.complain(s, w, NO_WORD, text);
            return self.finish(s, w, 2);
        }
        self.begin(s, w);
    }

    fn open_input(&mut self, s: usize, w: &mut World) -> bool {
        let word = self.stages[s].input_word;
        if word == NO_WORD {
            return true;
        }
        let path = self.words.get(word);
        if is_nowhere(path) {
            self.stages[s].input = FROM_EMPTY;
            return true;
        }
        self.spent += path_work(path);
        let found = match w.files.find(self.who, self.folder, path) {
            // Reading nothing checks that reading is possible.
            Ok(id) => w.files.read(self.who, id, 0, &mut []).map(|_| id),
            Err(error) => Err(error),
        };
        match found {
            Ok(id) => {
                self.stages[s].input = FROM_FILE;
                self.stages[s].input_id = id;
                true
            }
            Err(error) => {
                self.complain(s, w, word, error.text());
                false
            }
        }
    }

    fn open_output(&mut self, s: usize, w: &mut World) -> bool {
        let word = self.stages[s].output_word;
        if word == NO_WORD {
            return true;
        }
        let path = self.words.get(word);
        if is_nowhere(path) {
            self.stages[s].output = TO_NOWHERE;
            return true;
        }
        self.add_path_work(word);
        match self.file_to_write(w, word) {
            Ok(id) => {
                let fresh = self.stages[s].output_kind == parse::OUT;
                self.stages[s].output = TO_FILE;
                self.stages[s].output_id = id;
                self.stages[s].output_fresh = fresh as u32;
                true
            }
            Err(error) => {
                self.complain(s, w, word, error.text());
                false
            }
        }
    }

    /// Finds a file that can be written to, or creates it.
    fn file_to_write(&mut self, w: &mut World, word: u32) -> Result<Id, Error> {
        let path = self.words.get(word);
        let place = w.files.locate(self.who, self.folder, path)?;
        if place.slash != 0 || w.files.is_folder(place.found) {
            return Err(Error::IsFolder);
        }
        if place.found.exists() {
            w.files.allowed(self.who, place.found, WRITE)?;
            return Ok(place.found);
        }
        w.files.create(self.who, place.folder, place.name(path), FILE)
    }

    /// Sorts the words into options and names. Returns false after complaining.
    fn read_options(&mut self, s: usize, w: &mut World) -> bool {
        let command = self.stages[s].command;
        let windows = self.stages[s].windows != 0;
        let known = help::dash_options(command);
        let mut index = self.stages[s].name_word + 1;
        while index < self.stages[s].last {
            let current = index;
            index += 1;
            if self.words.marks[current as usize] != 0 {
                continue;
            }
            let word = self.words.get(current);
            if (same(word, b"/?") || same(word, b"--help")) && command != help::ECHO {
                self.stages[s].command = help::HELP;
                self.stages[s].extra_word = self.stages[s].name_word;
                return true;
            }
            if command == help::ECHO || command == help::ASSIGN || help::asks(command) {
                return true; // These take everything as it is.
            }
            // The text after /c: is nearly always in quotes.
            if command == help::GREP
                && windows
                && word.len() > 3
                && crate::text::same_word(&word[..3], b"/c:")
            {
                self.stages[s].extra_word = current;
                self.words.marks[current as usize] = parse::OPTION;
                continue;
            }
            if word.len() > 1 && word[0] == b'/' && !self.words.is_quoted(current) {
                let found = slash_options(command, windows, word);
                if found != 0 {
                    self.stages[s].small |= found;
                    self.words.marks[current as usize] = parse::OPTION;
                    continue;
                }
                // Anything longer could be a path, such as `dir /home`.
                if windows && word.len() == 2 {
                    return self.unknown_option(s, w, current);
                }
                continue;
            }
            // `tar xf file` is as good as `tar -xf file`.
            let bare = command == help::TAR
                && current == self.stages[s].name_word + 1
                && !word.is_empty()
                && word[0] != b'-';
            if !bare && (word.len() < 2 || word[0] != b'-' || self.words.is_quoted(current)) {
                continue;
            }
            if same(word, b"--") {
                self.words.marks[current as usize] = parse::OPTION;
                return true;
            }
            // `find -name`, `kill -9` and `chmod -w` read their own.
            let own = command == help::FIND
                || command == help::KILL
                || command == help::CHMOD && !same(word, b"-R");
            if own {
                continue;
            }
            self.words.marks[current as usize] = parse::OPTION;
            let mut at = if bare { 0 } else { 1 };
            while at < self.words.get(current).len() {
                let word = self.words.get(current);
                let letter = word[at];
                at += 1;
                let small = letter.is_ascii_lowercase();
                let big = letter.is_ascii_uppercase();
                let set = if small || big { letters(&[letter]) } else { 0 };
                if help::takes_name(command, letter) {
                    if at < word.len() && !bare || index >= self.stages[s].last {
                        let text = b"Put a space and then a name after the last letter.";
                        self.complain(s, w, current, text);
                        return false;
                    }
                    self.words.marks[index as usize] = parse::OPTION;
                    // The tar file itself, or the folder to work in.
                    if letter == b'f' {
                        self.stages[s].word = index;
                    } else {
                        self.stages[s].extra_word = index;
                    }
                    index += 1;
                } else if command == help::LS && letter == b'1' {
                    self.stages[s].small |= help::DIGIT_ONE;
                } else if small && known.small & set != 0 {
                    self.stages[s].small |= set;
                } else if big && known.big & set != 0 {
                    self.stages[s].big |= set;
                } else if known.number != 0 && (small && known.number & set != 0 || !small && !big)
                {
                    // `-n 5`, `-n5` or `-5`.
                    let from = if small { at } else { at - 1 };
                    let mut holder = current;
                    let mut value = &word[from..];
                    if value.is_empty() {
                        holder = index;
                        value =
                            if index < self.stages[s].last { self.words.get(index) } else { b"" };
                        index += 1;
                    }
                    let plus = !value.is_empty() && value[0] == b'+';
                    let digits = if plus { &value[1..] } else { value };
                    let Some(number) = parse_number(digits) else {
                        self.complain(s, w, current, b"This needs a number after it.");
                        return false;
                    };
                    let number = number.min(u32::MAX as u64) as u32;
                    self.words.marks[holder as usize] = parse::OPTION;
                    self.stages[s].small |= if small { set } else { letters(b"n") };
                    self.stages[s].number = number;
                    self.stages[s].plus = plus as u32;
                    break;
                } else {
                    return self.unknown_option(s, w, current);
                }
            }
        }
        true
    }

    pub(crate) fn unknown_option(&mut self, s: usize, w: &mut World, word: u32) -> bool {
        let text = b"There is no such option here. To see the ones there are, use help.";
        self.complain(s, w, word, text);
        false
    }

    // ---- Running a set of commands ----

    /// Gives one command a turn. Later ones go first, so that pipes stay nearly empty.
    fn run_stages(&mut self, w: &mut World) {
        let count = self.stage_count as usize;
        let mut waiting = false;
        for s in (0..count).rev() {
            if self.stages[s].done != 0 {
                continue;
            }
            waiting = true;
            let full = self.stages[s].output == TO_PIPE
                && self.stages[s + 1].done == 0
                && PIPE - (self.stages[s].pipe_len as usize) < ROOM;
            if !full && self.turn(s, w) {
                return;
            }
        }
        if waiting {
            // Every command is waiting for another. That would be a mistake in this
            // code, and stopping is better than trying for ever.
            w.console.write(b"These commands got stuck, so they were stopped.\n", ERROR);
            self.status = 1;
            self.mode = IDLE;
            return;
        }
        self.status = self.stages[count - 1].status;
        self.mode = IDLE;
        if self.closing == 0 {
            self.go_on();
        }
    }

    /// Finds the next commands to run after some have ended, following `&&` and `||`.
    fn go_on(&mut self) {
        loop {
            let wanted = match self.joiner {
                parse::THEN => true,
                parse::AND => self.status == 0,
                parse::OR => self.status != 0,
                _ => return,
            };
            if wanted {
                return self.next_commands();
            }
            // Skip to whatever comes after these. The line is short.
            loop {
                let Ok(token) = parse::next_token(self.line.bytes(), self.line_at as usize) else {
                    return;
                };
                self.line_at = token.end;
                if matches!(token.kind, parse::END | parse::AND | parse::OR | parse::THEN) {
                    self.joiner = token.kind;
                    break;
                }
            }
        }
    }

    /// Ends a command.
    pub(crate) fn finish(&mut self, s: usize, w: &mut World, status: u32) {
        let stage = &mut self.stages[s];
        if stage.done != 0 {
            return;
        }
        stage.done = 1;
        stage.status = status;
        stage.made = Id::NONE;
        // `> file` empties the file even if nothing was written.
        if stage.output == TO_FILE && stage.output_fresh != 0 {
            stage.output_fresh = 0;
            let _ = w.files.cut_to(self.who, stage.output_id, 0);
        }
    }

    /// Ends a command with the worst status seen so far.
    pub(crate) fn finish_as_is(&mut self, s: usize, w: &mut World) {
        self.finish(s, w, self.stages[s].status);
    }

    // ---- For the commands ----

    pub(crate) fn has(&self, s: usize, letter: u8) -> bool {
        let set = letters(&[letter]);
        let stage = &self.stages[s];
        let given = if letter >= b'a' { stage.small } else { stage.big };
        given & set != 0
    }

    /// The next name given to the command, or [`NO_WORD`].
    pub(crate) fn next_operand(&mut self, s: usize) -> u32 {
        let stage = &mut self.stages[s];
        while stage.next_word < stage.last {
            let index = stage.next_word;
            stage.next_word += 1;
            if self.words.marks[index as usize] == 0 {
                self.add_path_work(index);
                return index;
            }
        }
        NO_WORD
    }

    /// Counts the work of following a path: each part is looked up in a folder that can
    /// have hundreds of names.
    pub(crate) fn add_path_work(&mut self, word: u32) {
        self.spent += path_work(self.words.get(word));
    }

    /// How many names the command was given.
    pub(crate) fn operands(&self, s: usize) -> u32 {
        let mut count = 0;
        for index in self.stages[s].first..self.stages[s].last {
            count += (self.words.marks[index as usize] == 0) as u32;
        }
        count
    }

    pub(crate) fn last_operand(&self, s: usize) -> u32 {
        for index in (self.stages[s].first..self.stages[s].last).rev() {
            if self.words.marks[index as usize] == 0 {
                return index;
            }
        }
        NO_WORD
    }

    pub(crate) fn find(&self, w: &World, word: u32) -> Result<Id, Error> {
        w.files.find(self.who, self.folder, self.words.get(word))
    }

    /// Sends `row` to the output of the command, and empties it.
    pub(crate) fn send(&mut self, s: usize, w: &mut World) {
        self.send_styled(s, w, PLAIN);
    }

    pub(crate) fn send_styled(&mut self, s: usize, w: &mut World, style: u32) {
        self.spent += self.row.len() as u32 / 32;
        if self.reader_gone(s) {
            self.row.clear();
            return self.finish_as_is(s, w);
        }
        let stage = &mut self.stages[s];
        let result = if stage.done != 0 {
            Ok(())
        } else {
            deliver(stage, self.who, w, self.row.bytes(), style)
        };
        self.row.clear();
        if let Err(error) = result {
            let word = self.stages[s].output_word;
            // Do not try to send the message to the same place.
            self.stages[s].output = TO_NOWHERE;
            if self.stages[s].errors == TO_OUTPUT {
                self.stages[s].errors = TO_SCREEN;
            }
            self.complain(s, w, word, error.text());
            self.finish(s, w, 1);
        }
    }

    /// True if the next command has ended, so nobody reads what this one writes.
    fn reader_gone(&self, s: usize) -> bool {
        self.stages[s].output == TO_PIPE && self.stages[s + 1].done != 0
    }

    /// Shows an error about a word, or about the whole command, and remembers that the
    /// command did not fully work.
    pub(crate) fn complain(&mut self, s: usize, w: &mut World, word: u32, text: &[u8]) {
        self.message.clear();
        self.message.add(self.words.get(self.stages[s].name_word));
        self.message.add(b": ");
        if word != NO_WORD {
            self.message.add(self.words.get(word));
            self.message.add(b": ");
        }
        self.message.add(text);
        self.message.add(b"\n");
        self.send_message(s, w);
    }

    /// The same, for a file that was found on the way.
    pub(crate) fn complain_about(&mut self, s: usize, w: &mut World, id: Id, text: &[u8]) {
        self.message.clear();
        self.message.add(self.words.get(self.stages[s].name_word));
        self.message.add(b": ");
        if w.files.path(id, Style::Linux, &mut self.path).is_ok() {
            self.message.add(self.path.bytes());
            self.message.add(b": ");
        }
        self.message.add(text);
        self.message.add(b"\n");
        self.send_message(s, w);
    }

    fn send_message(&mut self, s: usize, w: &mut World) {
        self.spent += 4;
        let gone = self.reader_gone(s);
        let stage = &mut self.stages[s];
        if stage.status == 0 {
            stage.status = 1;
        }
        match stage.errors {
            TO_SCREEN => {
                // Start on a new line if the output stopped halfway through one.
                if stage.output == TO_SCREEN {
                    w.console.fresh_line();
                }
                w.console.write(self.message.bytes(), ERROR);
            }
            TO_OUTPUT if !gone && stage.done == 0 => {
                // If this fails there is nowhere left to say so.
                let _ = deliver(stage, self.who, w, self.message.bytes(), ERROR);
            }
            _ => {}
        }
    }

    // ---- Reading input ----

    /// Makes sure there is something to read: from the files that were named, or else
    /// from the pipe or `<`.
    pub(crate) fn fill(&mut self, s: usize, w: &mut World) -> Input {
        let stage = &mut self.stages[s];
        if stage.chunk_at < stage.chunk_len {
            return Input::Ready;
        }
        match stage.source {
            FROM_NOTHING => return self.open_next(s, w),
            FROM_EMPTY => return Input::End,
            FROM_PIPE => {
                let (before, rest) = self.stages.split_at_mut(s);
                let (from, stage) = (&mut before[s - 1], &mut rest[0]);
                if from.pipe_len == 0 {
                    return if from.done != 0 { Input::End } else { Input::Wait };
                }
                let mut count = 0;
                while count < CHUNK && from.pipe_len > 0 {
                    stage.chunk[count] = from.pipe[from.pipe_from as usize];
                    from.pipe_from = (from.pipe_from + 1) % PIPE as u32;
                    from.pipe_len -= 1;
                    count += 1;
                }
                stage.chunk_at = 0;
                stage.chunk_len = count as u32;
            }
            _ => {
                let at = stage.source_at as usize;
                match w.files.read(self.who, stage.source_id, at, &mut stage.chunk) {
                    Ok(0) => return Input::End,
                    Ok(count) => {
                        stage.chunk_at = 0;
                        stage.chunk_len = count as u32;
                        stage.source_at += count as u32;
                    }
                    Err(error) => {
                        let id = stage.source_id;
                        stage.source = FROM_EMPTY;
                        self.complain_about(s, w, id, error.text());
                        return Input::End;
                    }
                }
            }
        }
        self.spent += CHUNK as u32 / 32;
        Input::Ready
    }

    /// Takes one byte that [`Shell::fill`] got ready.
    pub(crate) fn take(&mut self, s: usize) -> u8 {
        let stage = &mut self.stages[s];
        let byte = stage.chunk[stage.chunk_at as usize];
        stage.chunk_at += 1;
        byte
    }

    pub(crate) fn has_chunk(&self, s: usize) -> bool {
        self.stages[s].chunk_at < self.stages[s].chunk_len
    }

    /// Leaves the current file, so that the next one is opened.
    pub(crate) fn close(&mut self, s: usize) {
        self.stages[s].source = FROM_NOTHING;
        self.stages[s].chunk_at = 0;
        self.stages[s].chunk_len = 0;
    }

    fn open_next(&mut self, s: usize, w: &mut World) -> Input {
        if self.stages[s].walk_top.exists() {
            return self.open_next_in_folder(s, w);
        }
        let word = self.next_operand(s);
        self.stages[s].word = word;
        if word == NO_WORD {
            // Names win over the pipe. `sources` also counts names that did not work.
            if self.stages[s].sources > 0 {
                return Input::AllDone;
            }
            return self.open_standard_input(s, w);
        }
        self.stages[s].sources += 1;
        let path = self.words.get(word);
        if same(path, b"-") {
            return self.open_standard_input(s, w);
        }
        if is_nowhere(path) {
            self.stages[s].source = FROM_EMPTY;
            return Input::Opened;
        }
        let result = match self.find(w, word) {
            Ok(id)
                if w.files.is_folder(id)
                    && self.stages[s].command == help::GREP
                    && self.has(s, b'r') =>
            {
                self.stages[s].walk_top = id;
                self.stages[s].walk_at = id;
                self.stages[s].walk_into = 1;
                return Input::Again;
            }
            Ok(id) => self.open_file(s, w, id),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => Input::Opened,
            Err(error) => {
                self.complain(s, w, word, error.text());
                Input::Again
            }
        }
    }

    fn open_standard_input(&mut self, s: usize, w: &mut World) -> Input {
        let stage = &mut self.stages[s];
        stage.sources = stage.sources.max(1);
        stage.word = NO_WORD;
        stage.source = stage.input;
        stage.source_id = stage.input_id;
        stage.source_at = 0;
        match stage.input {
            FROM_NOTHING => {
                let text = b"This needs the name of a file, or something piped into it with |.";
                self.complain(s, w, NO_WORD, text);
                self.finish(s, w, 2);
                Input::AllDone
            }
            FROM_FILE => match self.open_file(s, w, self.stages[s].input_id) {
                Ok(()) => Input::Opened,
                Err(error) => {
                    let word = self.stages[s].input_word;
                    self.complain(s, w, word, error.text());
                    self.stages[s].source = FROM_EMPTY;
                    Input::Opened
                }
            },
            _ => Input::Opened,
        }
    }

    fn open_file(&mut self, s: usize, w: &mut World, id: Id) -> Result<(), Error> {
        w.files.read(self.who, id, 0, &mut [])?;
        // Reading a file while writing to it would never end, or lose what was in it.
        for other in 0..self.stage_count as usize {
            if self.stages[other].output == TO_FILE && self.stages[other].output_id == id {
                return Err(Error::Busy);
            }
        }
        let stage = &mut self.stages[s];
        stage.source = FROM_FILE;
        stage.source_id = id;
        stage.source_at = 0;
        Ok(())
    }

    /// Finds the next file in a folder that is being searched as a whole.
    fn open_next_in_folder(&mut self, s: usize, w: &mut World) -> Input {
        let stage = &self.stages[s];
        let (top, at, into) = (stage.walk_top, stage.walk_at, stage.walk_into != 0);
        match w.files.walk(self.who, top, at, into) {
            Ok(id) if !id.exists() => self.stages[s].walk_top = Id::NONE,
            Ok(id) => {
                self.stages[s].walk_at = id;
                self.stages[s].walk_into = 1;
                if !w.files.is_folder(id) {
                    match self.open_file(s, w, id) {
                        Ok(()) => return Input::Opened,
                        // `grep -r x . > out` finds its own output. Just leave it out.
                        Err(Error::Busy) => {}
                        Err(error) => self.complain_about(s, w, id, error.text()),
                    }
                }
            }
            Err(Error::NotAllowed) => {
                self.stages[s].walk_into = 0;
                self.complain_about(s, w, at, Error::NotAllowed.text());
            }
            Err(error) => {
                self.stages[s].walk_top = Id::NONE;
                self.complain(s, w, NO_WORD, error.text());
            }
        }
        Input::Again
    }

    /// Adds the name of the file being read to `row`, as it was typed.
    pub(crate) fn add_source_name(&mut self, s: usize, w: &World) {
        let stage = &self.stages[s];
        if stage.word == NO_WORD {
            self.row.add(b"(standard input)");
            return;
        }
        self.row.add(self.words.get(stage.word));
        if stage.walk_top.exists() {
            self.add_below(w, stage.walk_top, stage.walk_at);
        }
    }

    /// Adds the path from a folder, which is at the end of `row`, to something in it.
    pub(crate) fn add_below(&mut self, w: &World, top: Id, id: Id) {
        if top == id {
            return;
        }
        let typed = self.row.bytes();
        let windows = find_byte(typed, b'\\') < typed.len();
        let ended = !typed.is_empty() && is_separator(typed[typed.len() - 1]);
        if ended {
            self.row.resize(typed.len() - 1);
        }
        let slash = if windows { b'\\' } else { b'/' };
        let _ = w.files.path_below(top, id, slash, &mut self.row);
    }

    // ---- Sorting ----

    /// Gets ready to sort the first `count` of `items[0]`.
    pub(crate) fn start_sort(&mut self, s: usize, count: u32) {
        self.stages[s].sorter =
            Sorter { count, width: 1, low: 0, left: 0, right: 1, out: 0, side: 0, same: 0 };
    }

    /// Does one comparison. Returns true once everything is in order.
    pub(crate) fn sort_step(&mut self, s: usize, w: &World) -> bool {
        let sorter = self.stages[s].sorter;
        let count = sorter.count;
        if sorter.width >= count {
            return true;
        }
        let middle = (sorter.low + sorter.width).min(count);
        let high = (middle + sorter.width).min(count);
        let side = sorter.side as usize;
        let items = &self.stages[s].items[side];
        let take_left = if sorter.left < middle && sorter.right < high {
            let (a, b) = (items[sorter.left as usize], items[sorter.right as usize]);
            match self.compare(s, w, a, b) {
                Some(order) => order <= 0,
                None => return false,
            }
        } else {
            sorter.left < middle
        };
        let stage = &mut self.stages[s];
        let next = &mut stage.sorter;
        next.same = 0;
        let from = if take_left { next.left } else { next.right };
        if take_left {
            next.left += 1;
        } else {
            next.right += 1;
        }
        let out = next.out as usize;
        next.out += 1;
        if next.out == high {
            // This pair of runs is done. Go to the next, or start again with longer runs.
            next.low = high;
            if high == count {
                next.width *= 2;
                next.low = 0;
                next.out = 0;
                next.side ^= 1;
            }
            next.left = next.low;
            next.right = (next.low + next.width).min(count);
        }
        stage.items[1 - side][out] = stage.items[side][from as usize];
        false
    }

    /// The `index`th item in order, once sorting is done.
    pub(crate) fn sorted(&self, s: usize, index: u32) -> u32 {
        let stage = &self.stages[s];
        stage.items[stage.sorter.side as usize][index as usize]
    }

    /// Forgets how far a comparison of two lines had got.
    pub(crate) fn reset_compare(&mut self, s: usize) {
        self.stages[s].sorter.same = 0;
    }

    /// Less than, equal to or greater than zero. `None` means the lines are long and
    /// the same so far: ask again.
    pub(crate) fn compare(&mut self, s: usize, w: &World, a: u32, b: u32) -> Option<i32> {
        let order = if self.stages[s].command == help::SORT {
            self.compare_lines(s, a as usize, b as usize)?
        } else {
            self.compare_files(s, w, a, b)
        };
        let reverse = self.has(s, b'r');
        Some(if reverse { -order } else { order })
    }

    fn compare_files(&self, s: usize, w: &World, a: u32, b: u32) -> i32 {
        let info = |number: u32| w.files.info(w.files.with_number(number));
        let (Ok(a), Ok(b)) = (info(a), info(b)) else { return 0 };
        // The newest and the largest come first.
        let by_time = self.has(s, b't');
        let (a, b) = if by_time { (a.changed, b.changed) } else { (a.size as u64, b.size as u64) };
        (b > a) as i32 - (a > b) as i32
    }

    fn compare_lines(&mut self, s: usize, a: usize, b: usize) -> Option<i32> {
        let by_number = self.has(s, b'n');
        let fold = self.has(s, b'f');
        let unique = self.has(s, b'u');
        let stage = &mut self.stages[s];
        if by_number && stage.sorter.same == 0 {
            let (x, y) = (leading_number(&stage.hold[a..]), leading_number(&stage.hold[b..]));
            if x != y || unique {
                return Some((x > y) as i32 - (x < y) as i32);
            }
        }
        for _ in 0..64 {
            let at = stage.sorter.same as usize;
            // The end of a line comes before any other byte.
            let value = |start: usize| match stage.hold[start + at] {
                b'\n' => -1,
                byte if fold => crate::text::lower(byte) as i32,
                byte => byte as i32,
            };
            let (x, y) = (value(a), value(b));
            if x != y || x == -1 {
                return Some(x - y);
            }
            stage.sorter.same += 1;
        }
        None
    }
}

fn path_work(path: &[u8]) -> u32 {
    let mut parts = 1;
    for &byte in path {
        parts += is_separator(byte) as u32;
    }
    parts * 2
}

/// Reads all options in a word such as `/s` or `/s/b`. 0 if there is one that the
/// command does not have.
fn slash_options(command: u32, windows: bool, word: &[u8]) -> u32 {
    let mut all = 0;
    let mut start = 1;
    while start <= word.len() {
        let end = start + find_byte(&word[start..], b'/');
        let found = help::slash_option(command, windows, &word[start..end]);
        if found == 0 {
            return 0;
        }
        all |= found;
        start = end + 1;
    }
    all
}

/// The number at the start of a line, in thousandths. Uses up to 15 digits and 3
/// decimals, and looks at no more than 64 bytes.
fn leading_number(line: &[u8]) -> i64 {
    let mut at = 0;
    while at < 32 && at < line.len() && (line[at] == b' ' || line[at] == b'\t') {
        at += 1;
    }
    let negative = at < line.len() && line[at] == b'-';
    at += negative as usize;
    let mut value = 0i64;
    let mut digits = 0;
    while at < line.len() && crate::text::is_digit(line[at]) && digits < 15 {
        value = value * 10 + (line[at] - b'0') as i64;
        digits += 1;
        at += 1;
    }
    let point = at < line.len() && line[at] == b'.';
    at += point as usize;
    for _ in 0..3 {
        value *= 10;
        if point && at < line.len() && crate::text::is_digit(line[at]) {
            value += (line[at] - b'0') as i64;
            at += 1;
        } else {
            // No more digits: stay here, and only fill up with zeros.
            at = line.len();
        }
    }
    if negative { -value } else { value }
}

/// Works out a mode such as `640` or `u+w,go-r`. `None` if it makes no sense.
pub(crate) fn read_mode(text: &[u8], old: u32, is_folder: bool) -> Option<u32> {
    if !text.is_empty() && crate::text::is_digit(text[0]) {
        let mut mode = 0;
        let mut i = 0;
        while i < text.len() {
            if text[i] < b'0' || text[i] > b'7' || i >= 4 {
                return None;
            }
            mode = mode * 8 + (text[i] - b'0') as u32;
            i += 1;
        }
        return if mode <= STICKY | 0o777 { Some(mode) } else { None };
    }
    let mut mode = old;
    let mut at = 0;
    loop {
        let mut people = 0;
        while at < text.len() {
            people |= match text[at] {
                b'u' => 0o700,
                b'g' => 0o070,
                b'o' => 0o007,
                b'a' => 0o777,
                _ => break,
            };
            at += 1;
        }
        if people == 0 {
            people = 0o777;
        }
        if at >= text.len() || !matches!(text[at], b'+' | b'-' | b'=') {
            return None;
        }
        let how = text[at];
        at += 1;
        let mut bits = 0;
        while at < text.len() && text[at] != b',' {
            bits |= match text[at] {
                b'r' => 0o444 & people,
                b'w' => 0o222 & people,
                b'x' => 0o111 & people,
                // Only for folders, and files that someone can already run.
                b'X' if is_folder || old & 0o111 != 0 => 0o111 & people,
                b'X' => 0,
                b't' => STICKY,
                _ => return None,
            };
            at += 1;
        }
        mode = match how {
            b'+' => mode | bits,
            b'-' => mode & !bits,
            _ => mode & !people | bits,
        };
        if at >= text.len() {
            return Some(mode);
        }
        at += 1; // Skip the comma.
    }
}
