//! The commands about services, tasks, accounts and turning off, for the Terminal and for the
//! programs with windows. Both come through [`run`], so clicking and typing do the same.
//!
//! Those about the firewall are in `guard/command.rs`.
//! The services crate does most of those about services. What it cannot know is here: making
//! services and tasks from a line, the start-up programs, and in `accounts.rs` who there is.

mod accounts;
mod create;

pub use create::service_in;

use chos_services::commands::{self, Reply};
use chos_services::text::Page;
use chos_shell::files::{Id, Who};
use chos_shell::request::{ANSWERED, ASKED, FREE, ORDER};
use chos_shell::text::{Text, find_byte, same_word, starts_with};

use crate::apps::{App, COUNT, ME};
use crate::guard;
use crate::jobs;
use crate::state::State;
use crate::words;
use crate::words::Words;

/// The words of a line. Quotes keep spaces together, and two quotes stand for one.
pub struct Line {
    text: Text<600>,
    /// Where each word ends in `text`.
    ends: [u32; Line::MOST],
    count: usize,
}

impl Line {
    const MOST: usize = 24;

    /// `None` if there are too many words.
    fn split(line: &[u8]) -> Option<Line> {
        let mut words = Line { text: Text::new(), ends: [0; Line::MOST], count: 0 };
        let mut at = 0;
        loop {
            while at < line.len() && line[at] == b' ' {
                at += 1;
            }
            if at == line.len() {
                return Some(words);
            }
            if words.count == Line::MOST {
                return None;
            }
            let mut quoted = false;
            while at < line.len() && (quoted || line[at] != b' ') {
                if line[at] != b'"' {
                    words.text.push(line[at]);
                } else if quoted && at + 1 < line.len() && line[at + 1] == b'"' {
                    words.text.push(b'"');
                    at += 1;
                } else {
                    quoted = !quoted;
                }
                at += 1;
            }
            words.ends[words.count] = words.text.len() as u32;
            words.count += 1;
        }
    }

    /// A word, or nothing at all if there are fewer.
    pub fn get(&self, i: usize) -> &[u8] {
        if i >= self.count {
            return &[];
        }
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.text.bytes()[start..self.ends[i] as usize]
    }

    fn is(&self, i: usize, word: &[u8]) -> bool {
        i < self.count && same_word(self.get(i), word)
    }

    fn has(&self, word: &[u8]) -> bool {
        let mut i = 0;
        while i < self.count && !self.is(i, word) {
            i += 1;
        }
        i < self.count
    }
}

/// Adds a word to a line, in quotes so that it stays one word.
pub fn add_word<const N: usize>(word: &[u8], out: &mut Text<N>) {
    out.add(b" \"");
    let mut i = 0;
    while i < word.len() {
        if word[i] == b'"' {
            out.push(b'"');
        }
        out.push(word[i]);
        i += 1;
    }
    out.push(b'"');
}

pub const fn reply(code: u32) -> Reply {
    Reply { code, follow: 0 }
}

fn page(state: &mut State) -> &mut Page {
    &mut state.apps.jobs.page
}

/// Answers with one sentence.
fn say(state: &mut State, code: u32, text: impl AsRef<[u8]>) -> Reply {
    let page = page(state);
    page.add(text.as_ref());
    page.push(b'\n');
    reply(code)
}

/// The same, with a name after it.
fn say_about(state: &mut State, code: u32, text: Words, name: &[u8]) -> Reply {
    let page = page(state);
    page.add(text.bytes());
    page.add_safely(name);
    page.push(b'\n');
    reply(code)
}

/// Answers a command line that is waiting, if there is one.
pub fn answer(state: &mut State) {
    /// Ticks, of which there are about a hundred every second.
    const PATIENCE: u64 = 100;
    let request = &mut state.apps.system.request;
    if request.state != ASKED {
        request.unseen += (request.state == ANSWERED) as u64;
        if request.unseen > PATIENCE {
            request.state = FREE;
            request.unseen = 0;
        }
        return;
    }
    let (who, folder, after) = (request.who, request.folder, request.after);
    let mut line = Text::<ORDER>::new();
    line.add(request.line.bytes());
    let done = run(state, who, folder, line.bytes(), after);
    let apps = &mut state.apps;
    let request = &mut apps.system.request;
    request.answer.set(apps.jobs.page.bytes());
    request.code = done.code;
    request.follow = done.follow;
    request.unseen = 0;
    request.state = ANSWERED;
}

/// Runs one line for someone. What it shows is in [`jobs::Jobs::page`]. `after` is 0 unless
/// the command goes on, see [`Reply::follow`].
pub fn run(state: &mut State, who: Who, folder: Id, text: &[u8], after: u64) -> Reply {
    page(state).clear();
    if state.apps.jobs.is_starting() {
        return say(state, 1, words!("chos is still starting. Try again in a moment."));
    }
    let Some(line) = Line::split(text) else {
        return say(state, 1, words!("There are too many words on this line."));
    };
    let done = match own(state, who, folder, &line) {
        Some(done) => done,
        None => {
            let may = jobs::permission(&state.apps.files, who);
            let (engine, page) = state.apps.jobs.engine_and_page();
            commands::command(engine, &may, text, after, page)
        }
    };
    jobs::settle(state);
    done
}

/// Runs a line for a program with a window. If that fails, a short message says why.
pub fn act(state: &mut State, line: &[u8]) -> bool {
    let done = run(state, ME, Id::TOP, line, 0);
    state.changed = 1;
    if done.code == 0 {
        return true;
    }
    let mut short = Text::<120>::new();
    let told = state.apps.jobs.page.bytes();
    // Windows begins its messages with a number, which is of no use here.
    let mut at = if starts_with(told, b"[SC]") { find_byte(told, b'\n') } else { 0 };
    let mut space = false;
    while at < told.len() {
        if matches!(told[at], b'\n' | b' ') {
            space = !short.is_empty();
        } else {
            if space {
                short.push(b' ');
            }
            space = false;
            short.push(told[at]);
        }
        at += 1;
    }
    state.notice(short.bytes());
    false
}

/// The commands that are done here. `None` for the others.
fn own(state: &mut State, who: Who, folder: Id, line: &Line) -> Option<Reply> {
    if line.is(0, b"shutdown") || line.is(0, b"poweroff") || line.is(0, b"reboot") {
        return Some(turn_off(state, who, line));
    }
    if line.is(0, b"systemctl") {
        if line.is(1, b"poweroff") || line.is(1, b"reboot") {
            return Some(leave(state, who, line.is(1, b"reboot")));
        }
        return if line.is(1, b"link") {
            Some(create::link(state, who, folder, line))
        } else {
            None
        };
    }
    if line.is(0, b"sc") && line.is(1, b"create") {
        return Some(create::service(state, who, line));
    }
    if line.is(0, b"sc") && line.is(1, b"delete") {
        return Some(create::delete_service(state, who, line));
    }
    if line.is(0, b"schtasks") && line.is(1, b"/create") {
        return Some(create::task(state, who, line));
    }
    let changes = line.is(0, b"schtasks") && line.is(1, b"/change");
    if changes && (line.has(b"/sc") || line.has(b"/tr")) {
        return Some(create::change_task(state, who, line));
    }
    if line.is(0, b"startup") {
        return Some(startup(state, line));
    }
    if line.is(0, b"firewall") || line.is(0, b"ufw") {
        return Some(guard::command::run(state, who, line));
    }
    accounts::run(state, who, folder, line)
}

pub fn is_admin(state: &State, who: Who) -> bool {
    state.apps.files.accounts.is_admin(who.user)
}

/// Says that only administrators may do this.
fn refuse(state: &mut State) -> Reply {
    say(state, 1, words!("You have to be an administrator for this."))
}

// ---- Turning off ----

fn turn_off(state: &mut State, who: Who, line: &Line) -> Reply {
    let mut reboot = line.is(0, b"reboot");
    let mut i = 1;
    while i < line.count {
        if line.is(i, b"/r") || line.is(i, b"-r") {
            reboot = true;
        } else if line.is(i, b"/t") && line.is(i + 1, b"0") {
            i += 1;
        } else if !(line.is(i, b"/s") || line.is(i, b"-h") || line.is(i, b"now")) {
            let text = words!("Use: shutdown /s to turn off, or shutdown /r to start again.");
            return say(state, 1, text);
        }
        i += 1;
    }
    leave(state, who, reboot)
}

/// The same as the button in the start menu: programs with unsaved work ask first.
fn leave(state: &mut State, who: Who, reboot: bool) -> Reply {
    if !is_admin(state, who) {
        return refuse(state);
    }
    state.leaving = if reboot { 2 } else { 1 };
    state.leave();
    if reboot {
        say(state, 0, words!("Starting chos again. Programs with unsaved work ask first."))
    } else {
        say(state, 0, words!("Shutting down. Programs with unsaved work ask first."))
    }
}

// ---- Start-up programs ----

/// The program with this name, if it is one that people can open.
fn app_named(name: &[u8]) -> Option<App> {
    let mut i = 0;
    while i < COUNT as usize {
        let app = App::ALL[i];
        if app.is_built() && same_word(app.name().bytes(), name) {
            return Some(app);
        }
        i += 1;
    }
    None
}

fn list_startup(state: &mut State) -> Reply {
    let jobs = &mut state.apps.jobs;
    if jobs.startup.count == 0 {
        return say(state, 0, words!("No programs open when chos starts."));
    }
    jobs.page.add(b"These open when chos starts:\n");
    let mut i = 0;
    while let Some(app) = jobs.startup.app(i) {
        jobs.page.add(b"  ");
        jobs.page.add(app.name().bytes());
        jobs.page.push(b'\n');
        i += 1;
    }
    reply(0)
}

fn startup(state: &mut State, line: &Line) -> Reply {
    if line.count == 1 {
        return list_startup(state);
    }
    let add = line.is(1, b"add");
    if !add && !line.is(1, b"remove") || line.count < 3 {
        let text = words!("Use: startup, startup add PROGRAM or startup remove PROGRAM");
        return say(state, 1, text);
    }
    // Names such as Task Manager work without quotes too.
    let mut name = Text::<64>::new();
    let mut i = 2;
    while i < line.count {
        if i > 2 {
            name.push(b' ');
        }
        name.add(line.get(i));
        i += 1;
    }
    let Some(app) = app_named(name.bytes()) else {
        return say_about(state, 1, words!("There is no program with this name: "), name.bytes());
    };
    state.changed = 1;
    let shelf = &mut state.apps.jobs.startup;
    if add {
        shelf.add(app);
        say_about(state, 0, words!("Opens when chos starts: "), app.name().bytes())
    } else if shelf.has(app) {
        shelf.remove(app);
        say_about(state, 0, words!("No longer opens when chos starts: "), app.name().bytes())
    } else {
        say_about(state, 1, words!("It did not open when chos starts: "), app.name().bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        let line = Line::split(line.as_bytes()).unwrap();
        (0..line.count).map(|i| String::from_utf8(line.get(i).to_vec()).unwrap()).collect()
    }

    #[test]
    fn quotes_keep_words_together() {
        assert_eq!(words("  sc  create x "), ["sc", "create", "x"]);
        assert_eq!(words("a \"b c\" d"), ["a", "b c", "d"]);
        assert_eq!(words("a=\"b c\""), ["a=b c"]);
        assert_eq!(words("\"say \"\"hello\"\" now\" x"), ["say \"hello\" now", "x"]);
        assert_eq!(words("a \"\" b"), ["a", "", "b"]);
        assert!(Line::split("a ".repeat(25).as_bytes()).is_none());
    }

    #[test]
    fn a_word_survives_being_written_and_read() {
        for word in ["plain", "two words", "with \"quotes\" in it", "", "\"", "a\"\"b"] {
            let mut line = Text::<100>::new();
            line.add(b"x");
            add_word(word.as_bytes(), &mut line);
            assert_eq!(words(std::str::from_utf8(line.bytes()).unwrap()), ["x", word]);
        }
    }
}
