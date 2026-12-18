//! The commands that people know from Linux and from Windows, for the terminal.
//!
//! A command only looks at the engine or asks it for something, and writes text. It
//! never waits. So where Linux and Windows say "started", these say "starting":
//! nothing here claims more than the engine knows.

use chos_abi::capability::{Capability, Rights};

use crate::clock::{Kind, NEVER, write_cron, write_minute, write_second};
use crate::define::{Listen, Start};
use crate::engine::{Engine, may};
use crate::graph::{NEEDS, SERVICES, take};
use crate::log::{Entry, Level, SYSTEM};
use crate::service::{Answer, Code, State};
use crate::task::{TASKS, write_result};
use crate::text::{
    Name, Page, SECOND, Text, ends_with, is_space, parse_number, same, same_word, starts_with,
    words,
};

words! {
    /// Every command this knows.
    Command {
        Systemctl = b"systemctl", Journalctl = b"journalctl", Sc = b"sc",
        Net = b"net", Schtasks = b"schtasks", Crontab = b"crontab",
    }
}

words! {
    /// What `systemctl` can do with one service.
    Verb {
        Status = b"status", IsActive = b"is-active", IsEnabled = b"is-enabled", Cat = b"cat",
        Start = b"start", Stop = b"stop", Restart = b"restart",
        Enable = b"enable", Disable = b"disable", Mask = b"mask", Unmask = b"unmask",
    }
}

words! {
    ScVerb { Query = b"query", Qc = b"qc", Start = b"start", Stop = b"stop", Config = b"config", }
}

words! {
    TaskVerb {
        Query = b"/query", Run = b"/run", End = b"/end", Change = b"/change", Delete = b"/delete",
    }
}

impl Command {
    /// The command a line begins with, in capitals or not.
    pub fn find(word: &[u8]) -> Option<Command> {
        Command::from_word(lower(word).bytes())
    }
}

/// Commands from Windows do not care about capitals.
fn lower(word: &[u8]) -> Name {
    let mut out = Name::new();
    let mut i = 0;
    while i < word.len() {
        out.push(word[i].to_ascii_lowercase());
        i += 1;
    }
    out
}

/// How long `systemctl poweroff` gives everything to stop.
const SHUTDOWN_MS: u64 = 90 * SECOND;

/// How a command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    /// 0 is success. Others are the number its own system uses, where it has one.
    pub code: u32,
    /// Not 0 if the command goes on, as `journalctl -f` does. Run the same line
    /// again with this as `after` to get what is new.
    pub follow: u64,
}

const fn reply(code: u32) -> Reply {
    Reply { code, follow: 0 }
}

/// The words of a line. Quotes keep spaces together.
struct Words<'a> {
    words: [&'a [u8]; 12],
    count: usize,
}

impl<'a> Words<'a> {
    /// `None` if there are too many.
    fn split(line: &'a [u8]) -> Option<Self> {
        let mut words = Words { words: [b""; 12], count: 0 };
        let mut at = 0;
        loop {
            while at < line.len() && is_space(line[at]) {
                at += 1;
            }
            if at == line.len() {
                return Some(words);
            }
            if words.count == words.words.len() {
                return None;
            }
            let quoted = line[at] == b'"';
            at += quoted as usize;
            let start = at;
            while at < line.len() && if quoted { line[at] != b'"' } else { !is_space(line[at]) } {
                at += 1;
            }
            words.words[words.count] = &line[start..at];
            words.count += 1;
            at += (quoted && at < line.len()) as usize;
        }
    }

    /// A word, or nothing at all if there are fewer.
    fn get(&self, i: usize) -> &'a [u8] {
        if i < self.count { self.words[i] } else { b"" }
    }

    /// Refuses a line that goes on after `most` words. Leaving the rest out without a
    /// word would do something else than what was asked.
    fn too_many(&self, most: usize, page: &mut Page) -> bool {
        let more = self.count > most;
        if more {
            unknown_word(self.get(most), b"Give one name at a time. Nothing was done.\n", page);
        }
        more
    }
}

/// Runs one line and writes what it shows to `page`. `after` is 0 the first time;
/// see [`Reply::follow`].
pub fn command(
    engine: &mut Engine,
    who: &Capability,
    line: &[u8],
    after: u64,
    page: &mut Page,
) -> Reply {
    page.clear();
    let Some(words) = Words::split(line) else {
        page.add(b"There are too many words on this line.\n");
        return reply(1);
    };
    let name = words.get(0);
    let reply = match Command::find(name) {
        Some(Command::Systemctl) => systemctl(engine, who, &words, page),
        Some(Command::Journalctl) => journalctl(engine, who, &words, after, page),
        Some(Command::Sc) => sc(engine, who, &words, page),
        Some(Command::Net) => net(engine, who, &words, page),
        Some(Command::Schtasks) => schtasks(engine, who, &words, page),
        Some(Command::Crontab) => crontab(engine, who, &words, page),
        None => {
            page.add(b"This command is not known: ");
            page.add_safely(name);
            page.push(b'\n');
            reply(127)
        }
    };
    if page.is_full() {
        page.end_with(b"\nThe rest did not fit. Ask about one at a time.\n");
    }
    reply
}

// ---- Shared ----

fn can_see(who: &Capability, id: u64) -> bool {
    may(who, id, Rights::READ)
}

fn unknown_word(word: &[u8], help: &[u8], page: &mut Page) -> Reply {
    if !word.is_empty() {
        page.add(b"This is not known here: ");
        page.add_safely(word);
        page.push(b'\n');
    }
    page.add(help);
    reply(1)
}

/// Finds a service by name, with or without the `.service` that Linux adds.
fn find_service(engine: &Engine, name: &[u8]) -> Option<usize> {
    let found = engine.find_service(name);
    if found.is_none() && ends_with(name, b".service") {
        return engine.find_service(&name[..name.len() - 8]);
    }
    found
}

/// A service that the caller may look at.
fn seen_service(engine: &Engine, who: &Capability, name: &[u8]) -> Option<usize> {
    match find_service(engine, name) {
        Some(i) if can_see(who, engine.services[i].id) => Some(i),
        _ => None,
    }
}

fn no_service(name: &[u8], page: &mut Page) {
    if name.is_empty() {
        page.add(b"Give the name of a service.\n");
        return;
    }
    page.add(b"There is no service with this name, or you may not see it: ");
    page.add_safely(name);
    page.push(b'\n');
}

/// Says in words why a request was refused, or that it was accepted.
fn write_answer(engine: &Engine, answer: Answer, name: &[u8], page: &mut Page) {
    let other = engine.services[answer.about as usize % SERVICES].about.name;
    let text: &[u8] = match answer.code {
        Code::Done => b"Accepted.",
        Code::Already => b"Nothing to do. It already is that way.",
        Code::Unknown => return no_service(name, page),
        Code::NotAllowed => b"You may not do this. You need the right to control: ",
        Code::Disabled => b"It is disabled. To allow it again: systemctl unmask ",
        Code::NeedMissing => b"It needs a service that is not installed: ",
        Code::NeedDisabled => b"It needs a service that is disabled: ",
        Code::NeedFailed => b"It needs a service that has failed: ",
        Code::Conflict => b"It cannot run together with something it needs, or with: ",
        Code::Busy => b"It is still running.",
        Code::Closing => b"The PC is shutting down.",
    };
    page.add(text);
    if ends_with(text, b" ") {
        page.add(other.bytes());
    }
    page.push(b'\n');
}

fn write_since(engine: &Engine, i: usize, page: &mut Page) {
    let service = &engine.services[i];
    if service.since_utc != 0 {
        page.add(b" since ");
        write_minute(service.since_utc as i64 + engine.clock.zone as i64 * 60, page);
    }
    page.add(b" (");
    page.rough_time(engine.clock.up_ms.saturating_sub(service.since_ms));
    page.add(b" ago)");
}

fn write_start(start: Start, page: &mut Page) {
    page.add(match start {
        Start::Demand => b"on demand",
        Start::Startup => b"at start-up",
        Start::Delayed => b"some time after start-up",
        Start::Used => b"when it is first used",
        Start::Disabled => b"never, it is disabled",
    });
}

/// When a task runs next.
fn write_next(engine: &Engine, t: usize, out: &mut Text<48>) {
    let task = &engine.tasks[t];
    let clock = &engine.clock;
    match task.plan.when.kind {
        _ if task.enabled == 0 => out.add(b"never"),
        Kind::Startup => out.add(b"at start-up"),
        Kind::Event => {
            out.add(b"on ");
            out.add(task.plan.event.bytes());
        }
        Kind::Every if task.next_ms == 0 => out.add(b"soon"),
        Kind::Every => {
            out.add(b"in ");
            out.rough_time(task.next_ms.saturating_sub(clock.up_ms));
        }
        _ if clock.utc == 0 => out.add(b"unknown, no clock"),
        _ if task.next == NEVER => out.add(b"never"),
        _ if task.next == 0 => out.add(b"soon"),
        _ => write_minute(task.next, out),
    }
}

// ---- systemctl ----

fn systemctl(engine: &mut Engine, who: &Capability, words: &Words, page: &mut Page) -> Reply {
    let verb = words.get(1);
    let name = words.get(2);
    let alone = same(verb, b"poweroff") || same(verb, b"reboot") || starts_with(verb, b"list-");
    if words.too_many(if alone { 2 } else { 3 }, page) {
        return reply(1);
    }
    if verb.is_empty() || same(verb, b"list-units") || same(verb, b"list-unit-files") {
        return list_units(engine, who, page);
    }
    if same(verb, b"list-timers") {
        return list_timers(engine, who, page);
    }
    if same(verb, b"poweroff") || same(verb, b"reboot") {
        if engine.shut_down(who, same(verb, b"reboot"), SHUTDOWN_MS) {
            page.add(b"Shutting down. Everything is asked to stop first.\n");
            return reply(0);
        }
        page.add(b"You may not shut down this PC.\n");
        return reply(1);
    }
    if same(verb, b"status") && name.is_empty() {
        return overview(engine, who, page);
    }
    let Some(verb) = Verb::from_word(verb) else {
        return unknown_word(
            verb,
            b"Use: systemctl status, start, stop, restart, enable, disable, mask, unmask, \
              is-active, is-enabled or cat, with the name of a service. Or: list-units, \
              list-timers, poweroff, reboot.\n",
            page,
        );
    };
    let Some(i) = seen_service(engine, who, name) else {
        no_service(name, page);
        return reply(if matches!(verb, Verb::Status | Verb::IsActive) { 4 } else { 5 });
    };
    let start = engine.services[i].start;
    let answer = match verb {
        Verb::Status => return status(engine, i, page),
        Verb::IsActive => {
            page.add(active_word(engine.state(i)));
            page.push(b'\n');
            return reply(if engine.state(i) == State::Running { 0 } else { 3 });
        }
        Verb::IsEnabled => {
            page.add(enabled_word(start));
            page.push(b'\n');
            return reply(if same(enabled_word(start), b"enabled") { 0 } else { 1 });
        }
        Verb::Cat => {
            engine.write_service(i, page);
            return reply(0);
        }
        Verb::Start => engine.start_service(who, i),
        Verb::Stop => engine.stop_service(who, i),
        Verb::Restart => engine.restart_service(who, i),
        Verb::Enable if start == Start::Disabled => Answer::new(Code::Disabled, i),
        Verb::Enable => {
            // Back to what its file says, if that starts it by itself.
            let own = engine.services[i].rules.start;
            let by_itself = matches!(own, Start::Startup | Start::Delayed | Start::Used);
            engine.change_start(who, i, if by_itself { own } else { Start::Startup })
        }
        Verb::Disable if start == Start::Disabled => Answer::new(Code::Already, i),
        Verb::Disable => engine.change_start(who, i, Start::Demand),
        Verb::Mask => engine.change_start(who, i, Start::Disabled),
        Verb::Unmask if start != Start::Disabled => Answer::new(Code::Already, i),
        Verb::Unmask => engine.change_start(who, i, Start::Demand),
    };
    match answer.code {
        // Like on Linux, asking for what is already so is fine.
        Code::Already => reply(0),
        Code::Done => {
            if matches!(verb, Verb::Start | Verb::Stop | Verb::Restart) {
                page.add(if verb == Verb::Stop { b"Stopping " } else { b"Starting " });
                page.add(engine.services[i].about.name.bytes());
                page.add(b". See how it goes with: systemctl status ");
                page.add(engine.services[i].about.name.bytes());
                page.push(b'\n');
            } else {
                page.add(engine.services[i].about.name.bytes());
                page.add(b" now starts: ");
                write_start(engine.services[i].start, page);
                page.add(b".\n");
            }
            reply(0)
        }
        _ => {
            write_answer(engine, answer, name, page);
            reply(if answer.code == Code::NotAllowed { 4 } else { 1 })
        }
    }
}

fn active_word(state: State) -> &'static [u8] {
    match state {
        State::Running => b"active",
        State::Starting | State::Waiting => b"activating",
        State::Stopping => b"deactivating",
        State::Failed => b"failed",
        State::Stopped => b"inactive",
    }
}

/// Linux says "disabled" for what Windows calls "on demand", and "masked" for what
/// Windows calls "disabled".
fn enabled_word(start: Start) -> &'static [u8] {
    match start {
        Start::Startup | Start::Delayed | Start::Used => b"enabled",
        Start::Demand => b"disabled",
        Start::Disabled => b"masked",
    }
}

fn list_units(engine: &Engine, who: &Capability, page: &mut Page) -> Reply {
    page.add(b"UNIT                     ACTIVE       STATE     START    DESCRIPTION\n");
    let mut look = engine.installed();
    let mut count = 0;
    while look != 0 {
        let i = take(&mut look);
        let service = &engine.services[i];
        if !can_see(who, service.id) {
            continue;
        }
        count += 1;
        let state = engine.state(i);
        page.column(service.about.name.bytes(), 24);
        page.column(active_word(state), 12);
        page.column(state.word(), 9);
        page.column(enabled_word(service.start), 8);
        page.add(service.about.description.bytes());
        page.push(b'\n');
    }
    page.number(count);
    page.add(b" services.\n");
    reply(0)
}

fn overview(engine: &Engine, who: &Capability, page: &mut Page) -> Reply {
    let mut counts = [0u64; 6];
    let mut look = engine.installed();
    while look != 0 {
        let i = take(&mut look);
        if can_see(who, engine.services[i].id) {
            counts[engine.state(i) as usize] += 1;
        }
    }
    let failed = counts[State::Failed as usize];
    page.add(if engine.is_closing() {
        b"The PC is shutting down.\n"
    } else if failed > 0 {
        b"Some services have failed. See them with: systemctl list-units\n"
    } else if can_see(who, 0) {
        b"No service has failed.\n"
    } else {
        b"None of the services that you may see has failed.\n"
    });
    let mut s = 0;
    while let Some(state) = State::from_number(s) {
        page.add(b"  ");
        page.column(state.word(), 9);
        page.number(counts[s as usize]);
        page.push(b'\n');
        s += 1;
    }
    reply(0)
}

fn status(engine: &Engine, i: usize, page: &mut Page) -> Reply {
    let service = &engine.services[i];
    let state = engine.state(i);
    page.add(service.about.name.bytes());
    if !service.about.description.is_empty() {
        page.add(b" - ");
        page.add(service.about.description.bytes());
    }
    page.add(b"\n   Active: ");
    page.add(active_word(state));
    page.add(b" (");
    page.add(state.word());
    page.push(b')');
    write_since(engine, i, page);
    page.add(b"\n      Why: ");
    engine.explain(i, page);
    page.add(b"\n   Starts: ");
    write_start(service.start, page);
    match service.rules.listen {
        Listen::Nothing => {}
        Listen::Port => {
            page.add(b" (port ");
            page.number(service.rules.port as u64);
            page.push(b')');
        }
        Listen::Channel => {
            page.add(b" (channel ");
            page.add(service.rules.channel.bytes());
            page.push(b')');
        }
    }
    page.add(b"\n  Program: ");
    page.add(service.about.program.bytes());
    if service.task != 0 {
        page.add(b"\n     Task: ");
        page.number(service.task);
    }
    page.add(b"\n  Account: ");
    page.add(service.about.account.bytes());
    let mut needs = engine.graph.links[i][NEEDS];
    if needs != 0 {
        page.add(b"\n    Needs:");
        while needs != 0 {
            let other = take(&mut needs);
            page.push(b' ');
            page.add(engine.services[other].about.name.bytes());
        }
    }
    page.add(b"\n\n");
    let name = service.about.name;
    let filter = Filter { name, any_name: false, services: true, tasks: false, worst: 7 };
    show_log(engine, &filter, 10, 0, page);
    reply(if state == State::Running { 0 } else { 3 })
}

fn list_timers(engine: &Engine, who: &Capability, page: &mut Page) -> Reply {
    page.add(b"NEXT              LAST              TASK                     WHEN\n");
    let mut t = 0;
    while t < TASKS {
        let task = &engine.tasks[t];
        if engine.has_task(t) && can_see(who, task.id) {
            let mut text = Text::<48>::new();
            write_next(engine, t, &mut text);
            page.column(text.bytes(), 17);
            text.clear();
            write_last(engine, t, &mut text);
            page.column(text.bytes(), 17);
            page.column(task.about.name.bytes(), 24);
            task.plan.when.write(page);
            page.push(b'\n');
        }
        t += 1;
    }
    reply(0)
}

fn write_last(engine: &Engine, t: usize, out: &mut Text<48>) {
    let task = &engine.tasks[t];
    if task.runs == 0 {
        out.add(b"never");
    } else if task.last_utc == 0 {
        out.add(b"unknown, no clock");
    } else {
        write_minute(task.last_utc as i64 + engine.clock.zone as i64 * 60, out);
    }
}

// ---- journalctl ----

/// Which entries to show.
struct Filter {
    name: Name,
    /// Every entry, whatever the name.
    any_name: bool,
    /// Those of a service with the name. A task can have the same one, and seeing one
    /// of them does not mean that the caller may see the other.
    services: bool,
    tasks: bool,
    /// Only this bad or worse. Lower is worse, as in `journalctl -p`.
    worst: u64,
}

impl Filter {
    fn takes(&self, entry: &Entry) -> bool {
        let kind = if entry.source < SERVICES as u32 { self.services } else { self.tasks };
        // What was removed before a restart is kept under the system's number.
        let kind = if entry.source == SYSTEM { self.services && self.tasks } else { kind };
        let named = self.any_name || kind && entry.name == self.name;
        entry.level.number() <= self.worst && named
    }
}

fn journalctl(
    engine: &Engine,
    who: &Capability,
    words: &Words,
    after: u64,
    page: &mut Page,
) -> Reply {
    let name = Name::new();
    let mut filter = Filter { name, any_name: true, services: true, tasks: true, worst: 7 };
    let mut count = 0;
    let mut follow = false;
    let mut at = 1;
    while at < words.count {
        let word = words.get(at);
        at += 1;
        if same(word, b"-f") || same(word, b"--follow") {
            follow = true;
            continue;
        }
        let short = word.len() >= 2 && word[0] == b'-' && matches!(word[1], b'u' | b'p' | b'n');
        if !short {
            return unknown_word(
                word,
                b"Use: journalctl with -u name, -p err, -n 20 or -f.\n",
                page,
            );
        }
        // Both `-u name` and `-uname`.
        let value = if word.len() > 2 {
            &word[2..]
        } else {
            at += 1;
            words.get(at - 1)
        };
        let good = match word[1] {
            b'u' => {
                let first = filter.any_name;
                filter.any_name = false;
                // The service may be gone while its entries are still here.
                filter.name = match find_service(engine, value) {
                    Some(i) => engine.services[i].about.name,
                    None => Name::new(),
                };
                if filter.name.is_empty() {
                    filter.name.add(value);
                }
                first && !value.is_empty()
            }
            b'p' => {
                filter.worst = priority(value).unwrap_or(8);
                filter.worst < 8
            }
            _ => {
                count = parse_number(value).unwrap_or(0);
                count > 0
            }
        };
        if !good {
            return unknown_word(value, b"This does not fit the option before it.\n", page);
        }
    }
    if !can_see(who, 0) {
        let name = filter.name.bytes();
        filter.services = seen_service(engine, who, name).is_some();
        filter.tasks = match engine.find_task(name) {
            Some(t) => can_see(who, engine.tasks[t].id),
            None => false,
        };
    }
    if !(filter.services || filter.tasks) || filter.any_name && !can_see(who, 0) {
        page.add(b"You may not see these entries.\n");
        return reply(1);
    }
    let usual = if follow { 10 } else { 50 };
    let next = show_log(engine, &filter, if count > 0 { count } else { usual }, after, page);
    if after == 0 && page.is_empty() && !follow {
        page.add(b"No entries.\n");
    }
    Reply { code: 0, follow: if follow { next } else { 0 } }
}

/// The names and numbers that `journalctl -p` takes, and the ones Windows uses.
fn priority(word: &[u8]) -> Option<u64> {
    let names: [(&[u8], u64); 11] = [
        (b"emerg", 0),
        (b"alert", 1),
        (b"crit", 2),
        (b"critical", 2),
        (b"err", 3),
        (b"error", 3),
        (b"warning", 4),
        (b"notice", 5),
        (b"info", 6),
        (b"information", 6),
        (b"debug", 7),
    ];
    let mut i = 0;
    while i < names.len() {
        if same_word(word, names[i].0) {
            return Some(names[i].1);
        }
        i += 1;
    }
    match parse_number(word) {
        // Nothing here is worse than critical, so 0 and 1 show that too.
        Some(number) if number < 8 => Some(number.max(2)),
        _ => None,
    }
}

/// Shows the newest `count` entries, or everything from number `after` on if that
/// is not 0. Returns the number to go on from.
fn show_log(engine: &Engine, filter: &Filter, count: u64, after: u64, page: &mut Page) -> u64 {
    let log = &engine.log;
    let room = page.room();
    let mut place = log.newest();
    let mut first = 0;
    let (mut found, mut size) = (0, 0);
    while place != 0 {
        let entry = log.get(place);
        if after != 0 && entry.number < after {
            break;
        }
        if filter.takes(entry) {
            size += entry_size(entry);
            // The newest ones matter most, unless none may be left out.
            if after == 0 && (found == count || size > room) {
                break;
            }
            found += 1;
            first = place;
        }
        place = log.before(place);
    }
    while first != 0 {
        let entry = log.get(first);
        if filter.takes(entry) {
            if entry_size(entry) > page.room() {
                return entry.number;
            }
            write_entry(engine, entry, page);
        }
        first = log.after(first);
    }
    log.last_number() + 1
}

/// The most bytes that [`write_entry`] uses.
fn entry_size(entry: &Entry) -> usize {
    entry.name.len() + entry.text.len() + 40
}

fn write_entry(engine: &Engine, entry: &Entry, page: &mut Page) {
    if entry.utc == 0 {
        page.column(b"(clock not set)", 19);
    } else {
        write_second(entry.utc as i64 + engine.clock.zone as i64 * 60, page);
        page.push(b' ');
    }
    page.add(entry.name.bytes());
    if entry.level != Level::Info {
        page.push(b' ');
        page.add(entry.level.word());
    }
    page.add(b": ");
    page.add(entry.text.bytes());
    page.push(b'\n');
}

// ---- sc and net ----

/// The number and the word Windows uses for a state.
fn windows_state(state: State) -> (u64, &'static [u8]) {
    match state {
        State::Stopped | State::Failed => (1, b"STOPPED"),
        State::Starting | State::Waiting => (2, b"START_PENDING"),
        State::Stopping => (3, b"STOP_PENDING"),
        State::Running => (4, b"RUNNING"),
    }
}

/// The error number Windows gives for the same problem.
fn windows_error(code: Code, starting: bool) -> u32 {
    match code {
        Code::Done => 0,
        Code::Already if starting => 1056,
        Code::Already => 1062,
        Code::Unknown => 1060,
        Code::NotAllowed => 5,
        Code::Disabled | Code::NeedDisabled => 1058,
        Code::NeedMissing => 1075,
        Code::NeedFailed => 1068,
        Code::Conflict | Code::Busy => 1056,
        Code::Closing => 1115,
    }
}

fn sc(engine: &mut Engine, who: &Capability, words: &Words, page: &mut Page) -> Reply {
    let verb = words.get(1);
    let name = words.get(2);
    if same_word(verb, b"query") && name.is_empty() {
        let mut look = engine.installed();
        while look != 0 {
            let i = take(&mut look);
            if can_see(who, engine.services[i].id) {
                sc_query(engine, i, page);
            }
        }
        return reply(0);
    }
    let Some(verb) = ScVerb::from_word(lower(verb).bytes()) else {
        return unknown_word(
            verb,
            b"Use: sc query, or sc query, qc, start, stop or config with the name of a \
              service. For config, add: start= auto, delayed-auto, demand or disabled.\n",
            page,
        );
    };
    let most = match verb {
        ScVerb::Config if same_word(words.get(3), b"start=") => 5,
        ScVerb::Config => 4,
        _ => 3,
    };
    if words.too_many(most, page) {
        return reply(1);
    }
    let Some(i) = seen_service(engine, who, name) else {
        page.add(b"[SC] FAILED 1060:\n\n");
        no_service(name, page);
        return reply(1060);
    };
    let answer = match verb {
        ScVerb::Query => {
            sc_query(engine, i, page);
            return reply(0);
        }
        ScVerb::Qc => {
            sc_config(engine, i, page);
            return reply(0);
        }
        ScVerb::Start => engine.start_service(who, i),
        ScVerb::Stop => {
            // Windows does not stop a service that others are using.
            let needers = running_needers(engine, i);
            if needers != 0 {
                page.add(b"[SC] FAILED 1051:\n\nThese running services need it:");
                write_names(engine, needers, page);
                page.push(b'\n');
                return reply(1051);
            }
            engine.stop_service(who, i)
        }
        ScVerb::Config => {
            let word = words.get(3);
            // Both `start= auto` and `start=auto`.
            let value = if same_word(word, b"start=") {
                words.get(4)
            } else if word.len() > 6 && same_word(&word[..6], b"start=") {
                &word[6..]
            } else {
                b""
            };
            let Some(start) = windows_start(value) else {
                return unknown_word(
                    value,
                    b"Use: sc config name start= auto, delayed-auto, demand or disabled\n",
                    page,
                );
            };
            let answer = engine.change_start(who, i, start);
            if answer.code == Code::Already { Answer::new(Code::Done, i) } else { answer }
        }
    };
    if answer.code == Code::Done {
        if verb == ScVerb::Config {
            page.add(b"[SC] ChangeServiceConfig SUCCESS\n");
        } else {
            sc_query(engine, i, page);
        }
        return reply(0);
    }
    let error = windows_error(answer.code, verb == ScVerb::Start);
    page.add(b"[SC] FAILED ");
    page.number(error as u64);
    page.add(b":\n\n");
    write_answer(engine, answer, name, page);
    reply(error)
}

fn windows_start(word: &[u8]) -> Option<Start> {
    if same_word(word, b"auto") {
        Some(Start::Startup)
    } else if same_word(word, b"delayed-auto") {
        Some(Start::Delayed)
    } else if same_word(word, b"demand") {
        Some(Start::Demand)
    } else if same_word(word, b"disabled") {
        Some(Start::Disabled)
    } else {
        None
    }
}

fn sc_line(name: &[u8], page: &mut Page) {
    page.add(b"        ");
    page.column(name, 18);
    page.add(b": ");
}

fn sc_query(engine: &Engine, i: usize, page: &mut Page) {
    let service = &engine.services[i];
    let (number, word) = windows_state(engine.state(i));
    page.add(b"SERVICE_NAME: ");
    page.add(service.about.name.bytes());
    page.push(b'\n');
    sc_line(b"STATE", page);
    page.number(number);
    page.add(b"  ");
    page.add(word);
    page.push(b'\n');
    sc_line(b"REASON", page);
    engine.explain(i, page);
    page.add(b"\n\n");
}

fn sc_config(engine: &Engine, i: usize, page: &mut Page) {
    let service = &engine.services[i];
    page.add(b"SERVICE_NAME: ");
    page.add(service.about.name.bytes());
    page.push(b'\n');
    sc_line(b"START_TYPE", page);
    page.add(match service.start {
        Start::Startup => b"2  AUTO_START",
        Start::Delayed => b"2  AUTO_START (DELAYED)",
        // Windows has no word of its own for this, and calls it a trigger.
        Start::Used => b"3  DEMAND_START (TRIGGER)",
        Start::Demand => b"3  DEMAND_START",
        Start::Disabled => b"4  DISABLED",
    });
    page.push(b'\n');
    sc_line(b"BINARY_PATH_NAME", page);
    page.add(service.about.program.bytes());
    if !service.about.options.is_empty() {
        page.push(b' ');
        page.add(service.about.options.bytes());
    }
    page.push(b'\n');
    sc_line(b"DISPLAY_NAME", page);
    page.add(service.about.description.bytes());
    page.push(b'\n');
    sc_line(b"DEPENDENCIES", page);
    write_names(engine, engine.graph.links[i][NEEDS], page);
    page.push(b'\n');
    sc_line(b"SERVICE_START_NAME", page);
    page.add(service.about.account.bytes());
    page.add(b"\n\n");
}

fn write_names(engine: &Engine, set: u64, page: &mut Page) {
    let mut look = set;
    while look != 0 {
        page.push(b' ');
        page.add(engine.services[take(&mut look)].about.name.bytes());
    }
}

/// Services that would have to stop together with this one.
fn running_needers(engine: &Engine, i: usize) -> u64 {
    engine.graph.needed_by[i] & (engine.wanted | engine.alive())
}

fn net(engine: &mut Engine, who: &Capability, words: &Words, page: &mut Page) -> Reply {
    let verb = words.get(1);
    let name = words.get(2);
    let start = same_word(verb, b"start");
    if !start && !same_word(verb, b"stop") {
        return unknown_word(verb, b"Use: net start, net start name or net stop name\n", page);
    }
    let sure = !start && same_word(words.get(3), b"/y");
    if words.too_many(if sure { 4 } else { 3 }, page) {
        return reply(2);
    }
    if start && name.is_empty() {
        page.add(b"These services are running:\n\n");
        let mut look = engine.installed();
        while look != 0 {
            let i = take(&mut look);
            let service = &engine.services[i];
            if engine.state(i) == State::Running && can_see(who, service.id) {
                page.add(b"   ");
                page.add(service.about.name.bytes());
                page.push(b'\n');
            }
        }
        return reply(0);
    }
    let Some(i) = seen_service(engine, who, name) else {
        no_service(name, page);
        return reply(2);
    };
    let answer = if start {
        engine.start_service(who, i)
    } else {
        // Windows asks first. A command here cannot wait for an answer.
        let needers = running_needers(engine, i);
        if needers != 0 && !sure {
            page.add(b"These services need it and would stop too:");
            write_names(engine, needers, page);
            page.add(b"\nTo stop them all, add /y to the command.\n");
            return reply(2);
        }
        engine.stop_service(who, i)
    };
    if answer.code == Code::Done {
        page.add(b"The ");
        page.add(engine.services[i].about.name.bytes());
        page.add(if start { b" service is starting.\n" } else { b" service is stopping.\n" });
        return reply(0);
    }
    write_answer(engine, answer, name, page);
    reply(2)
}

// ---- Scheduled tasks ----

fn schtasks(engine: &mut Engine, who: &Capability, words: &Words, page: &mut Page) -> Reply {
    let verb = words.get(1);
    let mut name: &[u8] = b"";
    let mut turn = None;
    let mut at = 2;
    while at < words.count {
        let word = words.get(at);
        at += 1;
        if same_word(word, b"/tn") {
            name = words.get(at);
            at += 1;
        } else if same_word(word, b"/enable") || same_word(word, b"/disable") {
            turn = Some(same_word(word, b"/enable"));
        } else if !same_word(word, b"/f") {
            return unknown_word(word, b"", page);
        }
    }
    // Windows keeps tasks in folders. Here there is only one.
    if !name.is_empty() && name[0] == b'\\' {
        name = &name[1..];
    }
    let found = match engine.find_task(name) {
        Some(t) if can_see(who, engine.tasks[t].id) => Some(t),
        _ => None,
    };
    if (verb.is_empty() || same_word(verb, b"/query")) && (name.is_empty() || found.is_some()) {
        return query_tasks(engine, who, found, page);
    }
    let known = TaskVerb::from_word(lower(verb).bytes());
    let changes = known == Some(TaskVerb::Change);
    let (Some(known), true) = (known, changes == turn.is_some()) else {
        return unknown_word(
            verb,
            b"Use: schtasks /query, or /run, /end or /delete with /tn name, or /change /tn \
              name with /enable or /disable.\n",
            page,
        );
    };
    let Some(t) = found else {
        page.add(b"ERROR: There is no task with this name, or you may not see it.\n");
        return reply(1);
    };
    let answer = match known {
        TaskVerb::Query => return query_tasks(engine, who, found, page),
        TaskVerb::Run => engine.run_task(who, t),
        TaskVerb::End => engine.end_task(who, t),
        TaskVerb::Change => engine.enable_task(who, t, turn == Some(true)),
        TaskVerb::Delete => engine.remove_task(who, t),
    };
    let text: &[u8] = match answer.code {
        Code::Done => match known {
            TaskVerb::Run => b"SUCCESS: The task was asked to run.",
            TaskVerb::End => b"SUCCESS: The task was asked to stop.",
            TaskVerb::Change => b"SUCCESS: The task was changed.",
            _ => b"SUCCESS: The task was removed.",
        },
        Code::Already if known == TaskVerb::End => b"The task is not running.",
        Code::Already => b"Nothing to do. It already is that way.",
        Code::NotAllowed => b"ERROR: You may not do this.",
        Code::Busy => b"ERROR: The task is still running.",
        Code::Closing => b"ERROR: The PC is shutting down.",
        _ => b"ERROR: Its service cannot start now. See: journalctl",
    };
    page.add(text);
    page.push(b'\n');
    reply(!matches!(answer.code, Code::Done | Code::Already) as u32)
}

fn query_tasks(engine: &Engine, who: &Capability, only: Option<usize>, page: &mut Page) -> Reply {
    page.add(b"TaskName                 Next Run Time     Status    Last Result\n");
    page.add(b"======================== ================= ========= ===========\n");
    let mut t = 0;
    while t < TASKS {
        let task = &engine.tasks[t];
        let wanted = only.is_none() || only == Some(t);
        if engine.has_task(t) && can_see(who, task.id) && wanted {
            page.column(task.about.name.bytes(), 24);
            let mut next = Text::<48>::new();
            write_next(engine, t, &mut next);
            page.column(next.bytes(), 17);
            page.column(
                if task.copies_running() > 0 {
                    b"Running"
                } else if task.enabled == 0 {
                    b"Disabled"
                } else {
                    b"Ready"
                },
                9,
            );
            write_result(&task.last, page);
            page.push(b'\n');
        }
        t += 1;
    }
    reply(0)
}

fn crontab(engine: &Engine, who: &Capability, words: &Words, page: &mut Page) -> Reply {
    if !same(words.get(1), b"-l") || words.count > 2 {
        return unknown_word(
            words.get(1),
            b"Use: crontab -l. To add a task, install a file that begins with [task].\n",
            page,
        );
    }
    let mut t = 0;
    while t < TASKS {
        let task = &engine.tasks[t];
        if engine.has_task(t) && can_see(who, task.id) {
            page.add(b"# ");
            page.add(task.about.name.bytes());
            if task.enabled == 0 {
                page.add(b", turned off");
            }
            page.push(b'\n');
            let mut line = Text::<32>::new();
            let fits = write_cron(&task.plan.when, &mut line);
            if !fits {
                page.add(b"# cron cannot say this: ");
                task.plan.when.write(page);
                page.push(b' ');
            } else if task.enabled == 0 {
                page.add(b"# ");
            }
            page.add(line.bytes());
            page.push(b' ');
            if task.plan.service.is_empty() {
                page.add(task.about.program.bytes());
                page.push(b' ');
                page.add(task.about.options.bytes());
            } else {
                page.add(b"systemctl start ");
                page.add(task.plan.service.bytes());
            }
            page.push(b'\n');
        }
        t += 1;
    }
    reply(0)
}
