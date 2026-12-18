//! The files that describe services and scheduled tasks.
//!
//! A file is treated as hostile: every line is checked, anything unknown is
//! refused, and nothing is kept unless the whole file is right.

use chos_abi::capability::Rights;

use crate::clock::{Kind, When};
use crate::text::{
    DAY, HOUR, MINUTE, Name, SECOND, Text, find, is_name, is_readable, next_word, parse_number,
    parse_size, parse_time, same, starts_with, trim, words,
};

/// The longest file, in bytes.
pub const FILE_MAX: usize = 8192;
/// How many things one program may be given.
pub const ALLOW_MAX: usize = 8;
/// How many names `needs` and the settings like it can hold.
pub const LIST_MAX: usize = 16;
/// The most automatic restarts a file can ask for.
pub const RESTART_MAX: usize = 16;

/// The name of chos itself in the log. An array, because the GPU compiler cannot
/// translate a fixed slice.
pub const SYSTEM_NAME: &[u8; 6] = b"system";

words! {
    /// When a service starts.
    Start {
        /// Only when a person, a task or another service asks.
        Demand = b"demand",
        Startup = b"startup",
        /// A while after start-up, when the PC is less busy.
        Delayed = b"delayed",
        /// When something first uses its channel or port.
        Used = b"used",
        /// Never, whoever asks.
        Disabled = b"disabled",
    }
}

words! {
    /// How we know that a service is ready to be used.
    Ready {
        /// It is ready once it has started.
        Started = b"started",
        /// It says so itself.
        Signal = b"signal",
    }
}

words! {
    Restart {
        OnFailure = b"on-failure",
        No = b"no",
        Always = b"always",
    }
}

words! {
    /// What a service listens on.
    Listen { Nothing = b"nothing", Port = b"port", Channel = b"channel", }
}

words! {
    /// What happens to a run that was due while the PC was off.
    Missed { Skip = b"skip", Run = b"run", }
}

words! {
    /// What happens when a task is due and its last run has not ended.
    Overlap {
        /// Leave this one out.
        No = b"no",
        /// Run once more afterwards.
        Wait = b"wait",
        /// Run at the same time.
        Yes = b"yes",
    }
}

words! {
    /// Every setting. Both kinds of file have those up to `StopLimit`, then come
    /// the ones for services, and from `When` on the ones for tasks.
    Key {
        Name = b"name",
        Description = b"description",
        Program = b"program",
        Options = b"options",
        Account = b"account",
        Memory = b"memory",
        GpuTime = b"gpu-time",
        Allow = b"allow",
        StopLimit = b"stop-limit",
        Start = b"start",
        Listen = b"listen",
        Needs = b"needs",
        Wants = b"wants",
        After = b"after",
        Conflicts = b"conflicts",
        Ready = b"ready",
        StartLimit = b"start-limit",
        Restart = b"restart",
        RestartDelay = b"restart-delay",
        RestartLimit = b"restart-limit",
        Heartbeat = b"heartbeat",
        When = b"when",
        Service = b"service",
        Missed = b"missed",
        Overlap = b"overlap",
        TimeLimit = b"time-limit",
    }
}

impl Key {
    fn is_for(self, task: bool) -> bool {
        let key = self as u32;
        key <= Key::StopLimit as u32 || (key >= Key::When as u32) == task
    }

    /// What to write after the equals sign.
    fn hint(self) -> &'static [u8] {
        match self {
            Key::Name | Key::Account | Key::Service => {
                b"Use one name: up to 32 of a to z, 0 to 9, and - _ . after the first."
            }
            Key::Needs | Key::Wants | Key::After | Key::Conflicts => {
                b"Use names with commas between them, up to 16 in all."
            }
            Key::Description => b"Use up to 120 bytes of text.",
            Key::Program => b"Use the full path of a program, starting with /, up to 96 bytes.",
            Key::Options => b"Use up to 96 bytes of text.",
            Key::Memory => b"Use a size such as 64M, from 1K to 64G.",
            Key::GpuTime => b"Use a share from 1% to 100%.",
            Key::Allow => {
                b"Use a thing and then rights: read, write, run, share or revoke. \
                  Up to 8 lines, each thing once."
            }
            Key::StopLimit | Key::StartLimit => b"Use a time such as 30s, from 1s to 1h.",
            Key::Start => b"Use startup, delayed, delayed 5m, demand, used or disabled.",
            Key::Listen => b"Use port 445 or channel print.",
            Key::Ready => b"Use started or signal.",
            Key::Restart => b"Use no, on-failure or always.",
            Key::RestartDelay => b"Use 1s, or 1s to 1m for a wait that grows. From 100ms to 1h.",
            Key::RestartLimit => b"Use 5 in 10m. Up to 16 times, in 1s to 1d.",
            Key::Heartbeat => b"Use a time such as 15s, from 1s to 1h.",
            Key::When => {
                b"Use one of: once 2026-12-24 18:00, every 15m, daily 02:30, \
                  weekly mon,thu 09:00, monthly 31 04:00, startup, event disk-full."
            }
            Key::Missed => b"Use skip or run.",
            Key::Overlap => b"Use no, wait or yes.",
            Key::TimeLimit => b"Use a time such as 1h, from 1s to 30d.",
        }
    }
}

/// One thing a program may reach, and how. The kernel turns this into a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Allow {
    pub thing: Text<64>,
    pub rights: Rights,
}

/// What services and tasks have in common: the program and its limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct About {
    pub name: Name,
    pub description: Text<120>,
    pub program: Text<96>,
    pub options: Text<96>,
    pub account: Name,
    /// Its share of the GPU's time, out of 100.
    pub gpu_percent: u32,
    pub memory_kib: u64,
    /// How long it may take to stop after being asked.
    pub stop_ms: u64,
    pub allow: [Allow; ALLOW_MAX],
    /// How many of `allow` are in use. It gets these and nothing else.
    pub allow_count: u32,
    unused: u32,
}

/// The rest of a service's file, apart from the names of other services.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Rules {
    pub start: Start,
    pub ready: Ready,
    pub restart: Restart,
    pub listen: Listen,
    pub port: u32,
    pub channel: Name,
    /// For `delayed`: how long after start-up.
    pub delay_ms: u64,
    pub start_ms: u64,
    /// The first wait before a restart. It doubles up to `retry_max_ms`.
    pub retry_ms: u64,
    pub retry_max_ms: u64,
    /// No more than `restarts` automatic restarts in any `window_ms`.
    pub window_ms: u64,
    /// Zero means that it does not send heartbeats.
    pub heartbeat_ms: u64,
    pub restarts: u32,
    unused: u32,
}

/// The rest of a task's file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Plan {
    pub when: When,
    pub event: Name,
    /// The service to start. Empty if the task has a program of its own.
    pub service: Name,
    pub missed: Missed,
    pub overlap: Overlap,
    /// Zero means no limit.
    pub time_ms: u64,
}

/// Names of other services.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct List {
    count: u32,
    names: [Name; LIST_MAX],
}

impl List {
    pub fn names(&self) -> &[Name] {
        &self.names[..self.count as usize]
    }

    fn has(&self, name: &[u8]) -> bool {
        let mut i = 0;
        while i < self.count as usize {
            if same(self.names[i].bytes(), name) {
                return true;
            }
            i += 1;
        }
        false
    }
}

/// A file that has been read but not put to use yet. It is kept in the engine
/// because it is too large for the stack of a GPU thread.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Draft {
    /// 1 for a task, 0 for a service.
    pub is_task: u32,
    /// Which settings the file had, one bit for each [`Key`].
    seen: u32,
    pub about: About,
    pub rules: Rules,
    pub plan: Plan,
    /// `needs`, `wants`, `after` and `conflicts`.
    pub lists: [List; 4],
}

words! {
    /// What is wrong with a file.
    Problem {
        None = b"Nothing is wrong.",
        TooLong = b"The file is longer than 8192 bytes.",
        NoHeader = b"The file has to begin with [service] or [task].",
        SecondHeader = b"Only one [service] or [task] fits in a file.",
        BadText = b"This line has a tab or another character that cannot be shown.",
        NoEquals = b"A line looks like: name = value.",
        UnknownKey = b"There is no setting with this name",
        WrongKind = b"This setting is for the other kind of file",
        Twice = b"This setting was already given",
        BadValue = b"This value is not right for",
        Missing = b"The file needs a line for",
        /// `listen` without `start = used`.
        NotUsed = b"This only works together with start = used",
        /// A program and its limits, for a task that starts a service.
        HasService = b"The service has its own settings, so leave this out",
        Itself = b"It names itself",
        Clash = b"It cannot need or want this and also conflict with it",
        /// It would look like the system's own entries in the log.
        Reserved = b"This name belongs to chos itself. Choose another",
        // The rest come from the engine.
        Loop = b"These wait for each other for ever",
        Full = b"There is no room for more.",
        InUse = b"It is in use. Stop it first",
        NotAllowed = b"You are not allowed to do this.",
    }
}

/// What is wrong and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Fault {
    /// Counted from 1. Zero if it is about the whole file.
    pub line: u32,
    pub problem: Problem,
    /// The setting it is about, if `has_key` is not 0.
    pub key: Key,
    has_key: u32,
    /// The part that is wrong.
    pub word: Text<200>,
}

impl Fault {
    pub const NONE: Fault =
        Fault { line: 0, problem: Problem::None, key: Key::Name, has_key: 0, word: Text::new() };

    pub(crate) fn set(&mut self, line: u32, problem: Problem, word: &[u8]) -> bool {
        self.line = line;
        self.problem = problem;
        self.has_key = 0;
        self.word.clear();
        self.word.add_safely(word);
        false
    }

    fn about(&mut self, line: u32, problem: Problem, key: Key, word: &[u8]) -> bool {
        self.set(line, problem, word);
        self.key = key;
        self.has_key = 1;
        false
    }

    /// Writes a sentence for people, such as
    /// `Line 4: There is no setting with this name: programm`.
    pub fn write<const N: usize>(&self, out: &mut Text<N>) {
        if self.line > 0 {
            out.add(b"Line ");
            out.number(self.line as u64);
            out.add(b": ");
        }
        out.add(self.problem.word());
        if self.problem == Problem::BadValue {
            out.push(b' ');
            out.add(self.key.word());
        }
        if !self.word.is_empty() {
            out.add(b": ");
            out.add(self.word.bytes());
        }
        if self.problem == Problem::Missing {
            out.add(b": ");
            out.add(self.key.word());
        }
        if self.has_key != 0 && matches!(self.problem, Problem::BadValue | Problem::Missing) {
            out.add(b". ");
            out.add(self.key.hint());
        }
    }
}

/// Reads a file into `draft`. If it returns false, `fault` says why and `draft`
/// must not be used.
pub fn parse(text: &[u8], draft: &mut Draft, fault: &mut Fault) -> bool {
    if text.len() > FILE_MAX {
        return fault.set(0, Problem::TooLong, b"");
    }
    clear(draft);
    // Some Windows editors put this mark at the start.
    let mut rest = if starts_with(text, b"\xef\xbb\xbf") { &text[3..] } else { text };
    let mut number = 0;
    let mut started = false;
    while !rest.is_empty() {
        let end = find(rest, b'\n');
        let line = trim(&rest[..end]);
        rest = &rest[(end + 1).min(rest.len())..];
        number += 1;
        if line.is_empty() || line[0] == b'#' || line[0] == b';' {
            continue;
        }
        if !is_readable(line) {
            return fault.set(number, Problem::BadText, b"");
        }
        let is_service = same(line, b"[service]");
        if is_service || same(line, b"[task]") {
            if started {
                return fault.set(number, Problem::SecondHeader, b"");
            }
            started = true;
            draft.is_task = !is_service as u32;
            continue;
        }
        if !started {
            return fault.set(number, Problem::NoHeader, b"");
        }
        if !read_line(line, number, draft, fault) {
            return false;
        }
    }
    if !started {
        return fault.set(0, Problem::NoHeader, b"");
    }
    check(draft, fault)
}

/// What a file gets if it says nothing else.
fn clear(draft: &mut Draft) {
    draft.seen = 0;
    draft.is_task = 0;
    let about = &mut draft.about;
    about.name.clear();
    about.description.clear();
    about.program.clear();
    about.options.clear();
    about.account.clear();
    about.gpu_percent = 10;
    about.memory_kib = 64 * 1024;
    about.stop_ms = 20 * SECOND;
    about.allow_count = 0;
    draft.rules = Rules {
        start: Start::Demand,
        ready: Ready::Started,
        restart: Restart::OnFailure,
        listen: Listen::Nothing,
        port: 0,
        channel: Name::new(),
        delay_ms: 2 * MINUTE,
        start_ms: 30 * SECOND,
        retry_ms: SECOND,
        retry_max_ms: MINUTE,
        window_ms: 10 * MINUTE,
        heartbeat_ms: 0,
        restarts: 5,
        unused: 0,
    };
    draft.plan = Plan {
        when: When::EMPTY,
        event: Name::new(),
        service: Name::new(),
        missed: Missed::Skip,
        overlap: Overlap::No,
        time_ms: 0,
    };
    let mut i = 0;
    while i < 4 {
        draft.lists[i].count = 0;
        i += 1;
    }
}

fn read_line(line: &[u8], number: u32, draft: &mut Draft, fault: &mut Fault) -> bool {
    let equals = find(line, b'=');
    if equals == line.len() {
        return fault.set(number, Problem::NoEquals, b"");
    }
    let word = trim(&line[..equals]);
    let value = trim(&line[equals + 1..]);
    let Some(key) = Key::from_word(word) else {
        return fault.set(number, Problem::UnknownKey, word);
    };
    if !key.is_for(draft.is_task != 0) {
        return fault.set(number, Problem::WrongKind, word);
    }
    let bit = 1 << key as u32;
    let repeats = matches!(key, Key::Allow | Key::Needs | Key::Wants | Key::After | Key::Conflicts);
    if draft.seen & bit != 0 && !repeats {
        return fault.set(number, Problem::Twice, word);
    }
    draft.seen |= bit;
    if value.is_empty() || !read_value(key, value, draft) {
        return fault.about(number, Problem::BadValue, key, value);
    }
    true
}

fn read_value(key: Key, value: &[u8], draft: &mut Draft) -> bool {
    let (about, rules, plan) = (&mut draft.about, &mut draft.rules, &mut draft.plan);
    match key {
        Key::Name => read_name(value, &mut about.name),
        Key::Account => read_name(value, &mut about.account),
        Key::Service => read_name(value, &mut plan.service),
        Key::Description => read_text(value, &mut about.description),
        Key::Options => read_text(value, &mut about.options),
        Key::Program => value[0] == b'/' && read_text(value, &mut about.program),
        Key::Memory => {
            about.memory_kib = parse_size(value).unwrap_or(0);
            about.memory_kib >= 1 && about.memory_kib <= 64 * 1024 * 1024
        }
        Key::GpuTime => {
            let digits = &value[..value.len() - 1];
            about.gpu_percent = parse_number(digits).unwrap_or(0).min(101) as u32;
            value[value.len() - 1] == b'%' && about.gpu_percent >= 1 && about.gpu_percent <= 100
        }
        Key::Allow => read_allow(value, about),
        Key::StopLimit => read_time(value, SECOND, HOUR, &mut about.stop_ms),
        Key::StartLimit => read_time(value, SECOND, HOUR, &mut rules.start_ms),
        Key::Heartbeat => read_time(value, SECOND, HOUR, &mut rules.heartbeat_ms),
        Key::TimeLimit => read_time(value, SECOND, 30 * DAY, &mut plan.time_ms),
        Key::Start => {
            let mut rest = value;
            let Some(start) = Start::from_word(next_word(&mut rest, b' ')) else { return false };
            rules.start = start;
            let delay = trim(rest);
            delay.is_empty()
                || start == Start::Delayed && read_time(delay, SECOND, DAY, &mut rules.delay_ms)
        }
        Key::Listen => {
            let mut rest = value;
            let word = next_word(&mut rest, b' ');
            let what = trim(rest);
            if same(word, b"port") {
                rules.listen = Listen::Port;
                rules.port = parse_number(what).unwrap_or(0).min(65_536) as u32;
                rules.port >= 1 && rules.port <= 65_535
            } else {
                rules.listen = Listen::Channel;
                same(word, b"channel") && read_name(what, &mut rules.channel)
            }
        }
        Key::Needs => read_list(value, &mut draft.lists[0]),
        Key::Wants => read_list(value, &mut draft.lists[1]),
        Key::After => read_list(value, &mut draft.lists[2]),
        Key::Conflicts => read_list(value, &mut draft.lists[3]),
        Key::Ready => match Ready::from_word(value) {
            Some(ready) => {
                rules.ready = ready;
                true
            }
            None => false,
        },
        Key::Restart => match Restart::from_word(value) {
            Some(restart) => {
                rules.restart = restart;
                true
            }
            None => false,
        },
        Key::RestartDelay => {
            let mut rest = value;
            if !read_time(next_word(&mut rest, b' '), 100, HOUR, &mut rules.retry_ms) {
                return false;
            }
            // One time on its own means that the wait does not grow.
            rules.retry_max_ms = rules.retry_ms;
            let to = next_word(&mut rest, b' ');
            to.is_empty()
                || same(to, b"to")
                    && read_time(trim(rest), rules.retry_ms, HOUR, &mut rules.retry_max_ms)
        }
        Key::RestartLimit => {
            let mut rest = value;
            let most = RESTART_MAX as u64;
            let count = parse_number(next_word(&mut rest, b' ')).unwrap_or(0);
            rules.restarts = count.min(most) as u32;
            count >= 1
                && count <= most
                && same(next_word(&mut rest, b' '), b"in")
                && read_time(trim(rest), SECOND, DAY, &mut rules.window_ms)
        }
        Key::When => {
            let mut event: &[u8] = b"";
            let Some(when) = When::parse(value, &mut event) else { return false };
            plan.when = when;
            when.kind != Kind::Event || read_name(event, &mut plan.event)
        }
        Key::Missed => match Missed::from_word(value) {
            Some(missed) => {
                plan.missed = missed;
                true
            }
            None => false,
        },
        Key::Overlap => match Overlap::from_word(value) {
            Some(overlap) => {
                plan.overlap = overlap;
                true
            }
            None => false,
        },
    }
}

fn read_name(value: &[u8], to: &mut Name) -> bool {
    to.set(value);
    is_name(value)
}

fn read_text<const N: usize>(value: &[u8], to: &mut Text<N>) -> bool {
    to.set(value);
    value.len() <= N
}

fn read_time(value: &[u8], least: u64, most: u64, to: &mut u64) -> bool {
    *to = parse_time(value).unwrap_or(0);
    *to >= least && *to <= most
}

fn read_list(value: &[u8], list: &mut List) -> bool {
    let mut rest = value;
    loop {
        let name = next_word(&mut rest, b',');
        if name.is_empty() {
            return true;
        }
        if !is_name(name) || list.has(name) || list.count as usize == LIST_MAX {
            return false;
        }
        list.names[list.count as usize].set(name);
        list.count += 1;
    }
}

words! {
    Right { Read = b"read", Write = b"write", Run = b"run", Share = b"share", Revoke = b"revoke", }
}

impl Right {
    fn rights(self) -> Rights {
        match self {
            Right::Read => Rights::READ,
            Right::Write => Rights::WRITE,
            Right::Run => Rights::RUN,
            Right::Share => Rights::SHARE,
            Right::Revoke => Rights::REVOKE,
        }
    }
}

/// The rights come last, and everything before them is the thing. So a path may
/// have spaces in it.
fn read_allow(value: &[u8], about: &mut About) -> bool {
    let mut rights = Rights::NONE;
    let mut thing = value;
    loop {
        let mut start = thing.len();
        while start > 0 && thing[start - 1] != b' ' {
            start -= 1;
        }
        let Some(right) = Right::from_word(&thing[start..]) else { break };
        if rights.includes(right.rights()) {
            return false;
        }
        rights = rights.or(right.rights());
        thing = trim(&thing[..start]);
    }
    let mut i = 0;
    while i < about.allow_count as usize {
        if same(about.allow[i].thing.bytes(), thing) {
            return false;
        }
        i += 1;
    }
    let fits = !thing.is_empty() && thing.len() <= 64 && i < ALLOW_MAX;
    if !fits || rights == Rights::NONE {
        return false;
    }
    about.allow[i].thing.set(thing);
    about.allow[i].rights = rights;
    about.allow_count += 1;
    true
}

/// Checks that go further than one line.
fn check(draft: &Draft, fault: &mut Fault) -> bool {
    let has = |key: Key| draft.seen >> key as u32 & 1 != 0;
    if !has(Key::Name) {
        return fault.about(0, Problem::Missing, Key::Name, b"");
    }
    if same(draft.about.name.bytes(), SYSTEM_NAME) {
        return fault.set(0, Problem::Reserved, SYSTEM_NAME);
    }
    if draft.is_task != 0 {
        if !has(Key::When) {
            return fault.about(0, Problem::Missing, Key::When, b"");
        }
        if has(Key::Service) {
            let mut i = Key::Program as u64;
            while let Some(key) = Key::from_number(i) {
                if has(key) && !matches!(key, Key::When | Key::Service | Key::Missed) {
                    return fault.set(0, Problem::HasService, key.word());
                }
                i += 1;
            }
            return true;
        }
    }
    if !has(Key::Program) {
        return fault.about(0, Problem::Missing, Key::Program, b"");
    }
    if !has(Key::Account) {
        return fault.about(0, Problem::Missing, Key::Account, b"");
    }
    if draft.rules.start == Start::Used && !has(Key::Listen) {
        return fault.about(0, Problem::Missing, Key::Listen, b"");
    }
    if draft.rules.start != Start::Used && has(Key::Listen) {
        return fault.set(0, Problem::NotUsed, Key::Listen.word());
    }
    let name = draft.about.name.bytes();
    let mut k = 0;
    while k < 4 {
        if draft.lists[k].has(name) {
            return fault.set(0, Problem::Itself, name);
        }
        k += 1;
    }
    let conflicts = draft.lists[3].names();
    let mut i = 0;
    while i < conflicts.len() {
        let other = conflicts[i].bytes();
        if draft.lists[0].has(other) || draft.lists[1].has(other) {
            return fault.set(0, Problem::Clash, other);
        }
        i += 1;
    }
    true
}

fn write_key<const N: usize>(key: Key, out: &mut Text<N>) {
    out.add(key.word());
    out.add(b" = ");
}

fn write_text<const N: usize>(key: Key, value: &[u8], out: &mut Text<N>) {
    if !value.is_empty() {
        write_key(key, out);
        out.add(value);
        out.push(b'\n');
    }
}

fn write_length<const N: usize>(key: Key, ms: u64, out: &mut Text<N>) {
    if ms != 0 {
        write_key(key, out);
        out.exact_time(ms);
        out.push(b'\n');
    }
}

/// Writes a size in the largest unit that fits exactly.
pub fn write_size<const N: usize>(kib: u64, out: &mut Text<N>) {
    let (size, unit) = if kib.is_multiple_of(1024 * 1024) {
        (1024 * 1024, b'G')
    } else if kib.is_multiple_of(1024) {
        (1024, b'M')
    } else {
        (1, b'K')
    };
    out.number(kib / size);
    out.push(unit);
}

pub fn write_rights<const N: usize>(rights: Rights, out: &mut Text<N>) {
    let mut i = 0;
    while let Some(right) = Right::from_number(i) {
        if rights.includes(right.rights()) {
            out.push(b' ');
            out.add(right.word());
        }
        i += 1;
    }
}

impl About {
    /// Writes the lines that both kinds of file have.
    pub(crate) fn write<const N: usize>(&self, has_program: bool, out: &mut Text<N>) {
        write_text(Key::Name, self.name.bytes(), out);
        write_text(Key::Description, self.description.bytes(), out);
        if !has_program {
            return;
        }
        write_text(Key::Program, self.program.bytes(), out);
        write_text(Key::Options, self.options.bytes(), out);
        write_text(Key::Account, self.account.bytes(), out);
        write_key(Key::Memory, out);
        write_size(self.memory_kib, out);
        out.push(b'\n');
        write_key(Key::GpuTime, out);
        out.number(self.gpu_percent as u64);
        out.add(b"%\n");
        let mut i = 0;
        while i < self.allow_count as usize {
            write_key(Key::Allow, out);
            out.add(self.allow[i].thing.bytes());
            write_rights(self.allow[i].rights, out);
            out.push(b'\n');
            i += 1;
        }
        write_length(Key::StopLimit, self.stop_ms, out);
    }
}

impl Rules {
    pub(crate) fn write<const N: usize>(&self, out: &mut Text<N>) {
        write_key(Key::Start, out);
        out.add(self.start.word());
        if self.start == Start::Delayed {
            out.push(b' ');
            out.exact_time(self.delay_ms);
        }
        out.push(b'\n');
        if self.listen != Listen::Nothing {
            write_key(Key::Listen, out);
            out.add(self.listen.word());
            out.push(b' ');
            match self.listen {
                Listen::Port => out.number(self.port as u64),
                _ => out.add(self.channel.bytes()),
            }
            out.push(b'\n');
        }
        write_text(Key::Ready, self.ready.word(), out);
        write_length(Key::StartLimit, self.start_ms, out);
        write_text(Key::Restart, self.restart.word(), out);
        write_key(Key::RestartDelay, out);
        out.exact_time(self.retry_ms);
        out.add(b" to ");
        out.exact_time(self.retry_max_ms);
        out.push(b'\n');
        write_key(Key::RestartLimit, out);
        out.number(self.restarts as u64);
        out.add(b" in ");
        out.exact_time(self.window_ms);
        out.push(b'\n');
        write_length(Key::Heartbeat, self.heartbeat_ms, out);
    }
}

impl Plan {
    pub(crate) fn write<const N: usize>(&self, out: &mut Text<N>) {
        write_key(Key::When, out);
        self.when.write(out);
        if self.when.kind == Kind::Event {
            out.push(b' ');
            out.add(self.event.bytes());
        }
        out.push(b'\n');
        write_text(Key::Service, self.service.bytes(), out);
        write_text(Key::Missed, self.missed.word(), out);
        if self.service.is_empty() {
            write_text(Key::Overlap, self.overlap.word(), out);
            write_length(Key::TimeLimit, self.time_ms, out);
        }
    }
}

/// The setting that holds list number `k`.
pub(crate) fn list_key(k: usize) -> Key {
    [Key::Needs, Key::Wants, Key::After, Key::Conflicts][k]
}
