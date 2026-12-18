//! Making services and scheduled tasks, from a file or from a line. A line is turned into such
//! a file first, so the engine checks both in the same way.

use chos_services::commands::Reply;
use chos_services::define::Fault;
use chos_services::service::Code;
use chos_shell::files::{Error, Id, Who};
use chos_shell::text::{Text, find_byte, lower, same, same_word, starts_with};

use super::{Line, refuse, reply, say, say_about};
use crate::jobs::{self, RUN};
use crate::state::State;
use crate::words;
use crate::words::Words;

/// Gives the file in [`jobs::Jobs::file`] to the engine. If that goes wrong, the page says
/// why.
fn install(state: &mut State, who: Who) -> bool {
    let may = jobs::permission(&state.apps.files, who);
    let jobs = &mut state.apps.jobs;
    let mut fault = Fault::NONE;
    let good = jobs.install_file(&may, &mut fault);
    if !good {
        fault.write(&mut jobs.page);
        jobs.page.push(b'\n');
    }
    good
}

/// `systemctl link`: adds the service or task that a file describes.
pub fn link(state: &mut State, who: Who, folder: Id, line: &Line) -> Reply {
    if line.count != 3 {
        return say(state, 1, words!("Use: systemctl link FILE"));
    }
    if let Err(error) = read_file(state, who, folder, line.get(2)) {
        return say(state, 1, error.text());
    }
    if !install(state, who) {
        return reply(1);
    }
    let log = &state.apps.jobs.engine().log;
    let name = log.get(log.newest()).name;
    say_about(state, 0, words!("Added: "), name.bytes())
}

fn read_file(state: &mut State, who: Who, folder: Id, path: &[u8]) -> Result<(), Error> {
    const CHUNK: usize = 256;
    let apps = &mut state.apps;
    let file = &mut apps.jobs.file;
    file.clear();
    let id = apps.files.find(who, folder, path)?;
    loop {
        let mut chunk = [0; CHUNK];
        let len = apps.files.read(who, id, file.len(), &mut chunk)?;
        file.add(&chunk[..len]);
        // There is room for a little more than the engine takes, so it sees a file that is
        // too long.
        if len < CHUNK || file.is_full() {
            return Ok(());
        }
    }
}

/// Adds a line such as `name = value` to the file that is being made.
fn setting(state: &mut State, name: Words, value: &[u8]) {
    let file = &mut state.apps.jobs.file;
    file.add(name.bytes());
    file.add(b" = ");
    file.add(value);
    file.push(b'\n');
}

fn begin_file(state: &mut State, head: Words, name: &[u8], about: &[u8]) {
    let file = &mut state.apps.jobs.file;
    file.clear();
    file.add(head.bytes());
    file.push(b'\n');
    setting(state, words!("name"), name);
    if !about.is_empty() {
        setting(state, words!("description"), about);
    }
}

fn run_as(state: &mut State, command: &[u8], account: &[u8]) {
    setting(state, words!("program"), RUN.bytes());
    setting(state, words!("options"), command);
    setting(state, words!("account"), account);
}

/// The name of the account that someone uses.
fn name_of(state: &State, who: Who) -> Text<32> {
    let mut name = Text::new();
    state.apps.files.accounts.write_user(who.user, &mut name);
    name
}

const SC_HELP: Words = words!(
    "Use: sc create NAME binpath= \"COMMAND\" [start= auto, delayed-auto, demand or disabled] \
     [depend= NAME/NAME] [displayname= \"TEXT\"]"
);

/// The word in our files for what Windows calls it.
fn start_word(word: &[u8]) -> Option<Words> {
    if same_word(word, b"auto") {
        Some(words!("startup"))
    } else if same_word(word, b"delayed-auto") {
        Some(words!("delayed"))
    } else if same_word(word, b"demand") {
        Some(words!("demand"))
    } else if same_word(word, b"disabled") {
        Some(words!("disabled"))
    } else {
        None
    }
}

/// `sc create`: a service that runs one command line.
pub fn service(state: &mut State, who: Who, line: &Line) -> Reply {
    let name = line.get(2);
    let (mut command, mut about, mut needs) = (0, 0, 0);
    let mut start = words!("demand");
    let mut at = 3;
    while at + 1 < line.count {
        if line.is(at, b"binpath=") {
            command = at + 1;
        } else if line.is(at, b"displayname=") {
            about = at + 1;
        } else if line.is(at, b"depend=") {
            needs = at + 1;
        } else if line.is(at, b"start=") {
            match start_word(line.get(at + 1)) {
                Some(word) => start = word,
                None => return say(state, 1639, SC_HELP),
            }
        } else {
            return say(state, 1639, SC_HELP);
        }
        at += 2;
    }
    if at != line.count || name.is_empty() || command == 0 {
        return say(state, 1639, SC_HELP);
    }
    if state.apps.jobs.engine().find_service(name).is_some() {
        return say(state, 1073, words!("[SC] FAILED 1073:\n\nThis name is already in use."));
    }
    begin_file(state, words!("[service]"), name, if about > 0 { line.get(about) } else { &[] });
    let account = name_of(state, who);
    run_as(state, line.get(command), account.bytes());
    setting(state, words!("start"), start.bytes());
    if needs > 0 {
        // Windows puts slashes between the names.
        let mut names = Text::<200>::new();
        let from = line.get(needs);
        let mut i = 0;
        while i < from.len() {
            names.push(if from[i] == b'/' { b',' } else { from[i] });
            i += 1;
        }
        setting(state, words!("needs"), names.bytes());
    }
    if !install(state, who) {
        return reply(1);
    }
    say(state, 0, words!("[SC] CreateService SUCCESS"))
}

pub fn delete_service(state: &mut State, who: Who, line: &Line) -> Reply {
    if line.count != 3 {
        return say(state, 1639, words!("Use: sc delete NAME"));
    }
    let may = jobs::permission(&state.apps.files, who);
    let engine = state.apps.jobs.engine_mut();
    let Some(i) = engine.find_service(line.get(2)) else {
        let text = words!("[SC] FAILED 1060:\n\nThere is no service with this name.");
        return say(state, 1060, text);
    };
    match engine.remove_service(&may, i).code {
        Code::Done => say(state, 0, words!("[SC] DeleteService SUCCESS")),
        Code::Busy => {
            say(state, 1056, words!("[SC] FAILED 1056:\n\nIt is still in use. Stop it first."))
        }
        _ => refuse(state),
    }
}

const TASK_HELP: Words = words!(
    "Use: schtasks /create /tn NAME /tr \"COMMAND\" /sc once, minute, hourly, daily, weekly, \
     monthly or onstart [/mo N] [/d mon,thu or 1 to 31] [/st HH:MM] [/sd 2026-12-24] [/f]"
);

/// Which words of `schtasks /create` say what. 0 for what was not given.
#[derive(Clone, Copy)]
struct Asked {
    name: usize,
    command: usize,
    kind: usize,
    every: usize,
    days: usize,
    time: usize,
    date: usize,
    account: usize,
    about: usize,
    replace: bool,
}

impl Asked {
    /// If the line makes no sense, the answer to it is the error.
    fn read(state: &mut State, line: &Line) -> Result<Asked, Reply> {
        let mut asked = Asked {
            name: 0,
            command: 0,
            kind: 0,
            every: 0,
            days: 0,
            time: 0,
            date: 0,
            account: 0,
            about: 0,
            replace: false,
        };
        let mut at = 2;
        while at < line.count {
            if line.is(at, b"/f") {
                asked.replace = true;
                at += 1;
                continue;
            }
            let place = if line.is(at, b"/tn") {
                &mut asked.name
            } else if line.is(at, b"/tr") {
                &mut asked.command
            } else if line.is(at, b"/sc") {
                &mut asked.kind
            } else if line.is(at, b"/mo") {
                &mut asked.every
            } else if line.is(at, b"/d") {
                &mut asked.days
            } else if line.is(at, b"/st") {
                &mut asked.time
            } else if line.is(at, b"/sd") {
                &mut asked.date
            } else if line.is(at, b"/ru") {
                &mut asked.account
            } else if line.is(at, b"/desc") {
                &mut asked.about
            } else {
                let text = words!("ERROR: This is not known here: ");
                return Err(say_about(state, 1, text, line.get(at)));
            };
            *place = at + 1;
            at += 2;
        }
        // The last word may be one that needs another after it.
        if asked.name == 0 || at != line.count { Err(say(state, 1, TASK_HELP)) } else { Ok(asked) }
    }
}

/// `schtasks /create`: a task that runs a command line, or starts a service.
pub fn task(state: &mut State, who: Who, line: &Line) -> Reply {
    let asked = match Asked::read(state, line) {
        Ok(asked) => asked,
        Err(reply) => return reply,
    };
    if asked.command == 0 || asked.kind == 0 {
        return say(state, 1, TASK_HELP);
    }
    let mut when = Text::<96>::new();
    if let Some(wrong) = write_when(line, &asked, &mut when) {
        return say(state, 1, wrong);
    }
    let name = line.get(asked.name);
    if state.apps.jobs.engine().find_task(name).is_some() && !asked.replace {
        let text = words!("ERROR: There is a task with this name. To replace it, add /f.");
        return say(state, 1, text);
    }
    let about = if asked.about > 0 { line.get(asked.about) } else { &[] };
    begin_file(state, words!("[task]"), name, about);
    let mut account = name_of(state, who);
    if asked.account > 0 {
        account.set(line.get(asked.account));
    }
    what_to_run(state, line.get(asked.command), account.bytes());
    setting(state, words!("when"), when.bytes());
    if !install(state, who) {
        return reply(1);
    }
    say(state, 0, words!("SUCCESS: The task was created."))
}

fn what_to_run(state: &mut State, command: &[u8], account: &[u8]) {
    let service = service_in(command);
    if service.is_empty() {
        run_as(state, command, account);
        // Only one command line runs at a time, so none may keep the others waiting for ever.
        setting(state, words!("time-limit"), b"5m");
    } else {
        setting(state, words!("service"), service);
    }
}

/// `schtasks /change` with another time or another command. Everything else about the task
/// stays as it is.
pub fn change_task(state: &mut State, who: Who, line: &Line) -> Reply {
    let asked = match Asked::read(state, line) {
        Ok(asked) => asked,
        Err(reply) => return reply,
    };
    let mut when = Text::<96>::new();
    if asked.kind > 0
        && let Some(wrong) = write_when(line, &asked, &mut when)
    {
        return say(state, 1, wrong);
    }
    let Some(t) = state.apps.jobs.engine().find_task(line.get(asked.name)) else {
        return say(state, 1, words!("ERROR: There is no task with this name."));
    };
    let mut account = name_of(state, who);
    let old = state.apps.jobs.engine().tasks[t].about.account;
    if !old.is_empty() {
        account.set(old.bytes());
    }
    let jobs = &mut state.apps.jobs;
    jobs.file.clear();
    jobs.file.add(b"[task]\n");
    if asked.command > 0 {
        what_to_run(state, line.get(asked.command), account.bytes());
    }
    if asked.kind > 0 {
        setting(state, words!("when"), when.bytes());
    }
    let jobs = &mut state.apps.jobs;
    jobs.task_as_file(t);
    let text = jobs.page.bytes();
    let mut at = 0;
    while at < text.len() {
        let end = (at + find_byte(&text[at..], b'\n') + 1).min(text.len());
        let one = &text[at..end];
        at = end;
        let key = &one[..find_byte(one, b' ')];
        let gone = one[0] == b'['
            || asked.kind > 0 && same(key, b"when")
            || asked.command > 0 && is_about_running(key);
        if !gone {
            jobs.file.add(one);
        }
    }
    jobs.page.clear();
    if !install(state, who) {
        return reply(1);
    }
    say(state, 0, words!("SUCCESS: The task was changed."))
}

/// True for what belongs to the old command.
fn is_about_running(key: &[u8]) -> bool {
    same(key, b"program")
        || same(key, b"options")
        || same(key, b"account")
        || same(key, b"service")
        || same(key, b"time-limit")
}

/// The service that a command line starts, if that is all it does. The engine can then wait
/// for it and say how it went.
pub fn service_in(command: &[u8]) -> &[u8] {
    let start = if starts_with(command, b"systemctl start ") {
        16
    } else if starts_with(command, b"net start ") {
        10
    } else {
        return &[];
    };
    let name = &command[start..];
    let mut i = 0;
    while i < name.len() {
        let plain = name[i].is_ascii_alphanumeric() || matches!(name[i], b'-' | b'_' | b'.');
        if !plain {
            return &[];
        }
        i += 1;
    }
    name
}

/// Turns the words of Windows into the line that says when a task runs. The engine checks the
/// numbers in it. Returns what is wrong, if anything.
fn write_when(line: &Line, asked: &Asked, out: &mut Text<96>) -> Option<Words> {
    let kind = asked.kind;
    if line.is(kind, b"onstart") {
        out.add(b"startup");
        return None;
    }
    let every = if asked.every > 0 { line.get(asked.every) } else { b"1" };
    let minutes = line.is(kind, b"minute");
    if minutes || line.is(kind, b"hourly") {
        out.add(b"every ");
        out.add(every);
        out.push(if minutes { b'm' } else { b'h' });
        return None;
    }
    if !same(every, b"1") {
        return Some(words!("ERROR: /mo only works with /sc minute and /sc hourly."));
    }
    if asked.time == 0 {
        return Some(words!("ERROR: This needs a time, such as /st 18:00."));
    }
    let weekly = line.is(kind, b"weekly");
    if line.is(kind, b"once") {
        if asked.date == 0 {
            return Some(words!("ERROR: This needs a date, such as /sd 2026-12-24."));
        }
        out.add(b"once ");
        out.add(line.get(asked.date));
    } else if line.is(kind, b"daily") {
        out.add(b"daily");
    } else if weekly || line.is(kind, b"monthly") {
        if asked.days == 0 {
            return Some(words!("ERROR: This needs a day, such as /d mon or /d 1."));
        }
        out.add(if weekly { b"weekly ".as_slice() } else { b"monthly " });
        let days = line.get(asked.days);
        let mut i = 0;
        while i < days.len() {
            out.push(lower(days[i]));
            i += 1;
        }
    } else {
        return Some(TASK_HELP);
    }
    out.push(b' ');
    out.add(line.get(asked.time));
    None
}
