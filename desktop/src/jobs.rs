//! What chos does in the background. The engine in the services crate decides what runs and
//! when. This carries it out, and reports back what really happened.
//!
//! There are two kinds of work so far:
//!
//! - Jobs of the desktop itself, such as finding files for the start menu. Each stops for
//!   real when its service is stopped. See [`start`] and [`tick`].
//! - Command lines, for services and tasks that people add. They run in one hidden command
//!   line, one after another. See [`Runner`].
//!
//! Programs of other kinds cannot run in the background until the kernel can start them.

use chos_services::clock::write_second;
use chos_services::define::Fault;
use chos_services::engine::{Begin, Cause, Engine, Fact, Order, permit};
use chos_services::log::Level;
use chos_services::save::{Loaded, Progress, Record, Saved};
use chos_services::text::{self as plain, Page, parse_number, same};

use chos_abi::capability::{Capability, Issuer, Rights};
use chos_shell::console::{Console, ERROR, cell_code, cell_style};
use chos_shell::files::{ADMIN, Error, FILE, FOLDER, Files, Id, Who};
use chos_shell::shell::{Shell, State as Progressing, World};
use chos_shell::text::{Text, encode, name_start};

use crate::apps::{App, ME, services};
use crate::shelf::Shelf;
use crate::state::{NONE, Popup, State, WINDOWS};
use crate::words;
use crate::words::Words;

/// chos itself, for what no person does.
pub const ROOT: Who = Who { user: ADMIN, group: ADMIN };
/// The account names in our own files.
const ISSUER: Issuer = Issuer { machine: 1, boot: 1 };

// The jobs of the desktop, which a file names with a path below /system.
pub const NOTIFICATIONS: u32 = 0;
pub const ALERTS: u32 = 1;
pub const SEARCH: u32 = 2;
pub const LOG_FILE: u32 = 3;
pub const START_UP: u32 = 4;
pub const CLEAN_BIN: u32 = 5;
pub const CLEAN_TEMPORARY: u32 = 6;
pub const REMINDERS: u32 = 7;
const PARTS: usize = 8;
/// Not one of those: a command line.
const COMMAND: u32 = 8;

/// The path of the program that runs a command line.
pub const RUN: Words = words!("/system/run");

const fn path(part: u32) -> Words {
    match part {
        NOTIFICATIONS => words!("/system/notifications"),
        ALERTS => words!("/system/alerts"),
        SEARCH => words!("/system/search"),
        LOG_FILE => words!("/system/log-file"),
        START_UP => words!("/system/start-up"),
        CLEAN_BIN => words!("/system/clean-bin"),
        CLEAN_TEMPORARY => words!("/system/clean-temporary"),
        REMINDERS => words!("/system/reminders"),
        _ => RUN,
    }
}

const OWN_FILES: u32 = 8;

const COPYING: u32 = 1;
/// The copy did not work. Start with only our own services, rather than half of the others.
const EMPTY: u32 = 2;

/// The files of the services and tasks that chos comes with.
const fn own_file(number: u32) -> Words {
    match number {
        0 => words!(
            "[service]\n\
             name = notifications\n\
             description = Shows messages from programs, and keeps a list\n\
             program = /system/notifications\n\
             account = root\n\
             start = startup\n"
        ),
        1 => words!(
            "[service]\n\
             name = alerts\n\
             description = Tells you when a service or a scheduled task fails\n\
             program = /system/alerts\n\
             account = root\n\
             start = startup\n\
             needs = notifications\n"
        ),
        2 => words!(
            "[service]\n\
             name = search\n\
             description = Finds your files when you type in the start menu\n\
             program = /system/search\n\
             account = root\n\
             start = startup\n"
        ),
        3 => words!(
            "[service]\n\
             name = log-file\n\
             description = Copies the system log to a text file\n\
             program = /system/log-file\n\
             options = /var/log/system.log\n\
             account = root\n\
             start = startup\n"
        ),
        4 => words!(
            "[service]\n\
             name = start-up\n\
             description = Opens the programs you chose, once, when chos starts\n\
             program = /system/start-up\n\
             account = root\n\
             start = startup\n\
             after = notifications, alerts, search, log-file\n\
             restart = no\n"
        ),
        5 => words!(
            "[service]\n\
             name = reminders\n\
             description = Lets alarms, the timer and reminders go off\n\
             program = /system/reminders\n\
             account = root\n\
             start = startup\n\
             needs = notifications\n"
        ),
        6 => words!(
            "[task]\n\
             name = recycle-bin\n\
             description = Deletes what has been in the Recycle Bin for 30 days\n\
             program = /system/clean-bin\n\
             options = 30\n\
             account = root\n\
             when = daily 03:00\n\
             missed = run\n"
        ),
        _ => words!(
            "[task]\n\
             name = temporary-files\n\
             description = Deletes files in C:\\tmp that nobody changed for 10 days\n\
             program = /system/clean-temporary\n\
             options = 10\n\
             account = root\n\
             when = daily 03:30\n\
             missed = run\n"
        ),
    }
}

/// How many command lines can wait for their turn.
const WAITING: usize = 16;
/// The most lines of a command that go to the log.
const LINES: usize = 20;
/// How much work a command may do in one go, as in a Terminal window.
const WORK: u32 = 64;

/// The hidden command line. Zero bytes are a valid start.
#[repr(C)]
struct Runner {
    shell: Shell,
    console: Console,
    /// Jobs that want to run a command line. The first one is running if `running` is not 0.
    jobs: [u64; WAITING],
    count: u32,
    running: u32,
}

/// Going through old files, a few at a time.
#[derive(Clone, Copy)]
#[repr(C)]
struct Cleaning {
    at: Id,
    /// Where they are, unless it is about the bin.
    folder: Id,
    deleted: u32,
    days: u32,
}

#[repr(C)]
pub struct Jobs {
    /// The second one is empty, and takes over when chos starts again.
    engines: [Engine; 2],
    which: u32,
    /// How many of our own files were read.
    installed: u32,
    /// 1 once the engine has started.
    begun: u32,
    /// [`COPYING`] while everything goes to the empty engine, to start again.
    moving: u32,
    /// How far clearing the old engine is.
    cleared: u32,
    last_ms: u32,
    /// How long chos is running.
    up_ms: u64,
    /// The second in which the engine last heard the time.
    told: u64,
    save: Progress,
    load: Progress,
    record: Record,
    /// Which job runs each part, or 0.
    parts: [u64; PARTS],
    cleaning: [Cleaning; 2],
    /// Everything up to these numbers in the log is in the file, and was looked at.
    written: u64,
    alerted: u64,
    /// The next start-up program to open.
    opening: u32,
    unused: u32,
    runner: Runner,
    /// What the last command answered.
    pub page: Page,
    /// Room for the file of a service or a task.
    pub file: plain::Text<8200>,
    /// What opens when chos starts.
    pub startup: Shelf,
}

impl Jobs {
    pub fn engine(&self) -> &Engine {
        &self.engines[self.which as usize]
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engines[self.which as usize]
    }

    /// For running a command: the engine, and the page that it writes on.
    pub fn engine_and_page(&mut self) -> (&mut Engine, &mut Page) {
        (&mut self.engines[self.which as usize], &mut self.page)
    }

    /// Writes on `page` the file that makes a task what it is.
    pub fn task_as_file(&mut self, t: usize) {
        self.page.clear();
        self.engines[self.which as usize].write_task(t, &mut self.page);
    }

    /// Adds the service or task in `file`. If that fails, `fault` says why.
    pub fn install_file(&mut self, who: &Capability, fault: &mut Fault) -> bool {
        self.engines[self.which as usize].install(who, self.file.bytes(), fault)
    }

    /// True while chos starts or starts again. Then there is nothing to ask of it yet.
    pub fn is_starting(&self) -> bool {
        self.begun == 0
    }

    /// True if this part of the desktop works. Until the services have started, all do.
    pub fn is_on(&self, part: u32) -> bool {
        self.begun == 0 || self.parts[part as usize] != 0
    }

    pub fn is_busy(&self) -> bool {
        self.begun == 0
            || self.moving != 0
            || self.runner.count > 0
            || self.parts[START_UP as usize] != 0
            || self.parts[CLEAN_BIN as usize] != 0
            || self.parts[CLEAN_TEMPORARY as usize] != 0
    }

    /// Tells the engine that a job is over. Anything but zero means that it failed.
    fn ended(&mut self, job: u64, code: u32) {
        let mut part = 0;
        while part < PARTS {
            if self.parts[part] == job {
                self.parts[part] = 0;
            }
            part += 1;
        }
        self.engine_mut().fact(&Fact::ended(job, Cause::Exit, code));
    }
}

/// What someone may do with services and tasks.
pub fn permission(files: &Files, who: Who) -> Capability {
    let all = Rights::READ.or(Rights::RUN).or(Rights::WRITE);
    let rights = if files.accounts.is_admin(who.user) { all } else { Rights::READ };
    permit(ISSUER, 0, rights)
}

// ---- As time goes by ----

/// Called at every tick. Each step is small, because it all happens on one GPU thread.
pub fn tick(state: &mut State) {
    /// Longer than any real pause between two ticks.
    const HOUR: u32 = 3_600_000;
    let now = state.apps.system.now;
    let ms = state.ms;
    let jobs = &mut state.apps.jobs;
    jobs.up_ms += ms.wrapping_sub(jobs.last_ms).min(HOUR) as u64;
    jobs.last_ms = ms;
    clear_old(jobs);
    if jobs.moving != 0 {
        move_on(state);
        return;
    }
    let second = jobs.up_ms / 1000;
    if jobs.begun == 0 {
        // The log is of more use with the right time in it, but do not wait for ever.
        if now == 0 && second < 5 {
            return;
        }
        tell_time(state);
        let jobs = &mut state.apps.jobs;
        if jobs.installed < OWN_FILES {
            install_one(jobs);
            return;
        }
        jobs.begun = 1;
        jobs.engine_mut().begin(Begin::PowerOn);
        settle(state);
        return;
    }
    if second != jobs.told {
        tell_time(state);
        settle(state);
        write_log(state);
        alert(state);
        services::second(state);
    }
    open_next(state);
    clean(state, CLEAN_BIN);
    clean(state, CLEAN_TEMPORARY);
    run(state);
    settle(state);
}

fn tell_time(state: &mut State) {
    let (now, zone) = (state.apps.system.now, state.apps.system.zone);
    let jobs = &mut state.apps.jobs;
    jobs.told = jobs.up_ms / 1000;
    let up_ms = jobs.up_ms;
    jobs.engine_mut().fact(&Fact::time(up_ms, now, zone));
}

fn install_one(jobs: &mut Jobs) {
    let text = own_file(jobs.installed);
    jobs.installed += 1;
    let me = permit(ISSUER, 0, Rights::WRITE);
    let mut fault = Fault::NONE;
    // These are ours, and a test makes sure that nothing is wrong with them.
    jobs.engine_mut().install(&me, text.bytes(), &mut fault);
}

// ---- Doing what the engine decided ----

/// Carries out everything that the engine wants done. Called after everything that could have
/// changed its mind.
pub fn settle(state: &mut State) {
    /// More than one command or fact can lead to.
    const MOST: u32 = 512;
    let mut left = MOST;
    while left > 0 {
        left -= 1;
        let Some(action) = state.apps.jobs.engine_mut().next_action() else { return };
        // What the windows about services show is different now.
        state.changed = 1;
        match action.order {
            Order::Start => start(state, action.job),
            Order::AskStop | Order::EndNow => stop(state, action.job),
            Order::PowerOff | Order::Reboot => power_off(state, action.order == Order::Reboot),
        }
    }
}

fn part_of(path_wanted: &[u8]) -> Option<u32> {
    let mut part = 0;
    while part <= COMMAND {
        if same(path(part).bytes(), path_wanted) {
            return Some(part);
        }
        part += 1;
    }
    None
}

/// Codes for a job that could not start. The log has the reason in words.
const NO_PROGRAM: u32 = 2;
const IN_USE: u32 = 16;
const TOO_MANY: u32 = 11;
const NO_ACCOUNT: u32 = 1;

fn refuse(jobs: &mut Jobs, job: u64, code: u32, why: Words) {
    let engine = jobs.engine_mut();
    engine.say(job, Level::Warning, why.bytes());
    engine.fact(&Fact::not_started(job, code));
}

fn start(state: &mut State, job: u64) {
    let jobs = &mut state.apps.jobs;
    let Some(about) = jobs.engine().program(job) else { return };
    let days = parse_number(about.options.bytes()).unwrap_or(0) as u32;
    let Some(part) = part_of(about.program.bytes()) else {
        let why = words!("There is no such program. To run a command line, use /system/run.");
        return refuse(jobs, job, NO_PROGRAM, why);
    };
    if part == COMMAND {
        if jobs.runner.count as usize == WAITING {
            let why = words!("Too many commands are waiting for their turn.");
            return refuse(jobs, job, TOO_MANY, why);
        }
        // It has started once it is its turn, see `run`.
        jobs.runner.jobs[jobs.runner.count as usize] = job;
        jobs.runner.count += 1;
        return;
    }
    if jobs.parts[part as usize] != 0 {
        let why = words!("Another service is doing this already.");
        return refuse(jobs, job, IN_USE, why);
    }
    jobs.parts[part as usize] = job;
    // The desktop is task number 1, and does this itself.
    jobs.engine_mut().fact(&Fact::started(job, 1));
    let newest = jobs.engine().log.last_number();
    match part {
        ALERTS => jobs.alerted = newest,
        START_UP => jobs.opening = 0,
        CLEAN_BIN | CLEAN_TEMPORARY => {
            let files = &state.apps.files;
            let folder = files.find(ROOT, Id::TOP, b"/tmp").unwrap_or(Id::NONE);
            let at = if part == CLEAN_BIN {
                files.first_in_bin(ROOT)
            } else {
                files.first(ROOT, folder).unwrap_or(Id::NONE)
            };
            let place = (part - CLEAN_BIN) as usize;
            state.apps.jobs.cleaning[place] = Cleaning { at, folder, deleted: 0, days };
        }
        SEARCH => search_again(state),
        LOG_FILE => write_log(state),
        _ => {}
    }
}

/// The start menu shows files only while the search runs.
fn search_again(state: &mut State) {
    if matches!(state.popup, Popup::Start) {
        state.search_files();
        state.settle_start();
        state.changed = 1;
    }
}

fn stop(state: &mut State, job: u64) {
    let apps = &mut state.apps;
    let runner = &mut apps.jobs.runner;
    let mut i = 0;
    while i < runner.count as usize && runner.jobs[i] != job {
        i += 1;
    }
    let mut code = 0;
    if i < runner.count as usize {
        if i == 0 && runner.running != 0 {
            let Runner { shell, console, .. } = runner;
            let mut world = World { files: &mut apps.files, system: &mut apps.system, console };
            shell.stop(&mut world);
            code = shell.status();
        }
        runner.drop(i);
    }
    let searched = apps.jobs.parts[SEARCH as usize] == job;
    apps.jobs.ended(job, code);
    if searched {
        search_again(state);
    }
}

// ---- Command lines ----

impl Runner {
    fn drop(&mut self, at: usize) {
        self.running &= (at != 0) as u32;
        self.count -= 1;
        let mut i = at;
        while i < self.count as usize {
            self.jobs[i] = self.jobs[i + 1];
            i += 1;
        }
        self.jobs[self.count as usize] = 0;
    }
}

/// Goes on with the command line whose turn it is.
fn run(state: &mut State) {
    let apps = &mut state.apps;
    if apps.jobs.runner.count == 0 {
        return;
    }
    if apps.jobs.runner.running == 0 {
        begin_command(state);
        return;
    }
    let Runner { shell, console, .. } = &mut apps.jobs.runner;
    let mut world = World { files: &mut apps.files, system: &mut apps.system, console };
    // A terminal may have something to show too, which is not from here.
    let before = !world.system.notify.is_empty();
    let busy = shell.step(&mut world, WORK) == Progressing::Busy;
    let code = shell.status();
    let job = apps.jobs.runner.jobs[0];
    if !before && !apps.system.notify.is_empty() {
        show_message(state, job);
    }
    if busy {
        return;
    }
    let apps = &mut state.apps;
    log_lines(&mut apps.jobs, job);
    apps.jobs.runner.drop(0);
    apps.jobs.ended(job, code);
    state.changed = 1;
}

/// Shows what `notify` said in a service or task, under its name.
fn show_message(state: &mut State, job: u64) {
    let mut text = Text::<120>::new();
    text.set(state.apps.system.notify.bytes());
    state.apps.system.notify.clear();
    let engine = state.apps.jobs.engine();
    let mut name = Text::<32>::new();
    if let Some(about) = engine.program(job) {
        name.set(about.name.bytes());
    }
    let task = engine.find_task(name.bytes()).is_some();
    state.notify(if task { App::Schedule } else { App::Services }, name.bytes(), text.bytes());
}

fn begin_command(state: &mut State) {
    let apps = &mut state.apps;
    let job = apps.jobs.runner.jobs[0];
    let which = apps.jobs.which as usize;
    let Jobs { engines, runner, .. } = &mut apps.jobs;
    let Some(about) = engines[which].program(job) else { return runner.drop(0) };
    let Some(row) = apps.files.accounts.user(about.account.bytes()) else {
        runner.drop(0);
        let why = words!("There is no account with the name that it should run as.");
        return refuse(&mut apps.jobs, job, NO_ACCOUNT, why);
    };
    runner.running = 1;
    runner.console.start(chos_shell::console::COLUMNS, LINES);
    let who = apps.files.accounts.who(row);
    runner.shell.start(&apps.files, who, about.account.bytes());
    let console = &mut runner.console;
    let mut world = World { files: &mut apps.files, system: &mut apps.system, console };
    runner.shell.run(about.options.bytes(), &mut world);
    engines[which].fact(&Fact::started(job, 1));
}

/// Puts what a command showed in the log, under the name of its service or task.
fn log_lines(jobs: &mut Jobs, job: u64) {
    let which = jobs.which as usize;
    let Jobs { engines, runner, .. } = jobs;
    let (engine, console) = (&mut engines[which], &runner.console);
    let hidden = console.lines_total().saturating_sub(LINES);
    let mut line = Text::<200>::new();
    if hidden > 0 {
        line.number(hidden as u64);
        line.add(b" earlier lines were left out.");
        engine.say(job, Level::Info, line.bytes());
    }
    let mut row = 0;
    while row < LINES {
        let cells = console.row(row);
        row += 1;
        line.clear();
        let mut level = Level::Info;
        let mut i = 0;
        while i < cells.len() {
            let mut bytes = [0; 4];
            let len = encode(cell_code(cells[i]), &mut bytes);
            line.add(&bytes[..len]);
            if cell_style(cells[i]) == ERROR {
                level = Level::Warning;
            }
            i += 1;
        }
        if !line.is_empty() {
            engine.say(job, level, line.bytes());
        }
    }
}

// ---- Old files ----

/// Looks at a few more files, and deletes those that are too old.
fn clean(state: &mut State, part: u32) {
    const AT_ONCE: u32 = 16;
    const DAY: u64 = 86_400;
    let apps = &mut state.apps;
    let job = apps.jobs.parts[part as usize];
    if job == 0 {
        return;
    }
    let files = &mut apps.files;
    let me = &mut apps.jobs.cleaning[(part - CLEAN_BIN) as usize];
    let mut looks = 0;
    while me.at.exists() && looks < AT_ONCE {
        looks += 1;
        let at = me.at;
        if part == CLEAN_TEMPORARY && files.parent(at).unwrap_or(Id::NONE) != me.folder {
            // Somebody moved it since the last look, and what comes after it there is not ours.
            me.at = files.first(ROOT, me.folder).unwrap_or(Id::NONE);
            continue;
        }
        let next = if part == CLEAN_BIN { files.next_in_bin(ROOT, at) } else { next(files, at) };
        let (since, kind) = match files.info(at) {
            Ok(info) if part == CLEAN_BIN => (info.deleted_at, FILE),
            Ok(info) => (info.changed, info.kind),
            Err(_) => (0, FILE),
        };
        // Without a date, nobody can say that it is old.
        let old = since != 0 && files.now.saturating_sub(since) >= me.days as u64 * DAY;
        if old && kind == FILE && files.remove_tree(ROOT, at).is_ok() {
            me.deleted += 1;
        }
        me.at = next;
    }
    if me.at.exists() {
        return;
    }
    let mut text = Text::<64>::new();
    text.add(b"Deleted ");
    text.number(me.deleted as u64);
    text.add(if me.deleted == 1 { b" old item." } else { b" old items." });
    apps.jobs.engine_mut().say(job, Level::Info, text.bytes());
    apps.jobs.ended(job, 0);
}

fn next(files: &Files, at: Id) -> Id {
    files.next(at).unwrap_or(Id::NONE)
}

// ---- Start-up programs ----

/// Opens one program at a time.
fn open_next(state: &mut State) {
    let jobs = &mut state.apps.jobs;
    let job = jobs.parts[START_UP as usize];
    if job == 0 {
        return;
    }
    match jobs.startup.app(jobs.opening) {
        Some(app) => {
            jobs.opening += 1;
            state.open(app);
        }
        None => jobs.ended(job, 0),
    }
}

// ---- Reminders ----

/// Something in Clock or Calendar goes off. The log gets `what`, which is nothing private,
/// because everybody who uses the PC can read it.
pub fn remind(state: &mut State, app: App, what: &[u8], title: &[u8], text: &[u8]) {
    if !state.apps.jobs.is_on(REMINDERS) {
        return;
    }
    let mut line = Text::<96>::new();
    line.add(app.name().bytes());
    line.add(b": ");
    line.add(what);
    let jobs = &mut state.apps.jobs;
    let job = jobs.parts[REMINDERS as usize];
    jobs.engine_mut().say(job, Level::Info, line.bytes());
    state.notify(app, title, text);
}

// ---- Alerts ----

/// Shows the newest failure since the last look. The rest is in the log.
fn alert(state: &mut State) {
    let jobs = &mut state.apps.jobs;
    if jobs.parts[ALERTS as usize] == 0 {
        return;
    }
    let seen = jobs.alerted;
    let log = &jobs.engines[jobs.which as usize].log;
    jobs.alerted = log.last_number();
    let mut place = log.newest();
    while place != 0 && log.get(place).number > seen {
        let entry = log.get(place);
        if entry.level as u32 >= Level::Error as u32 {
            let mut title = Text::<64>::new();
            title.add(b"Problem with ");
            title.add(entry.name.bytes());
            let mut text = Text::<160>::new();
            text.add(entry.text.bytes());
            state.notify(App::Services, title.bytes(), text.bytes());
            return;
        }
        place = log.before(place);
    }
}

// ---- The log as a file ----

/// When the file is this large, it gets another name and a new one begins.
const FULL: u32 = 200 * 1024;
const OLD_LOG: Words = words!("system.old.log");

/// Adds what is new to the file, a few lines at a time.
fn write_log(state: &mut State) {
    let apps = &mut state.apps;
    let job = apps.jobs.parts[LOG_FILE as usize];
    if job == 0 {
        return;
    }
    let zone = apps.system.zone as i64 * 60;
    let jobs = &mut apps.jobs;
    let log = &jobs.engines[jobs.which as usize].log;
    // Back from the newest to the first one that is not in the file.
    let (mut place, mut first) = (log.newest(), 0);
    while place != 0 && log.get(place).number > jobs.written {
        first = place;
        place = log.before(place);
    }
    let mut lines = plain::Text::<1024>::new();
    let mut written = jobs.written;
    while first != 0 {
        let entry = log.get(first);
        if lines.room() < entry.text.len() + 80 {
            break;
        }
        if entry.utc != 0 {
            write_second(entry.utc as i64 + zone, &mut lines);
            lines.push(b' ');
        }
        lines.add(entry.name.bytes());
        lines.push(b' ');
        lines.add(entry.level.word());
        lines.add(b": ");
        lines.add(entry.text.bytes());
        lines.push(b'\n');
        written = entry.number;
        first = log.after(first);
    }
    if lines.is_empty() {
        return;
    }
    let Some(about) = jobs.engine().program(job) else { return };
    match add_to_file(&mut apps.files, about.options.bytes(), lines.bytes()) {
        Ok(()) => jobs.written = written,
        Err(error) => {
            // Stop, so that the problem shows. The engine tries again later.
            jobs.engine_mut().say(job, Level::Warning, error.text());
            jobs.ended(job, error as u32);
        }
    }
}

/// Adds text to the end of a file. Makes the file, and the folders on the way there.
fn add_to_file(files: &mut Files, path: &[u8], text: &[u8]) -> Result<(), Error> {
    let start = name_start(path);
    let mut folder = Id::TOP;
    let mut at = 0;
    while at < start {
        let mut end = at;
        while end < start && path[end] != b'/' {
            end += 1;
        }
        if end > at {
            folder = match files.find(ROOT, folder, &path[at..end]) {
                Err(Error::NotFound) => files.create(ROOT, folder, &path[at..end], FOLDER)?,
                found => found?,
            };
        }
        at = end + 1;
    }
    let name = &path[start..];
    let mut id = match files.find(ROOT, folder, name) {
        Err(Error::NotFound) => Id::NONE,
        found => found?,
    };
    if id.exists() && files.info(id)?.size > FULL {
        files.move_to(ROOT, id, folder, OLD_LOG.bytes(), true)?;
        id = Id::NONE;
    }
    if !id.exists() {
        id = files.create(ROOT, folder, name, FILE)?;
        // For administrators only, because it says what everyone does.
        files.set_owner(ROOT, id, Who { user: ADMIN, group: chos_shell::accounts::ADMINS })?;
        files.set_mode(ROOT, id, 0o640)?;
    }
    let size = files.info(id)?.size as usize;
    files.write(ROOT, id, size, text)
}

// ---- Turning off and starting again ----

/// Stops everything in order. The power goes off, or chos starts again, once the engine says
/// that nothing is running any more.
pub fn shut_down(state: &mut State, reboot: bool) {
    /// How long everything together may take to stop.
    const LIMIT_MS: u64 = 20_000;
    let jobs = &mut state.apps.jobs;
    let me = permit(ISSUER, 0, Rights::RUN);
    if jobs.begun == 0 || jobs.moving != 0 {
        // Nothing is running yet.
        return power_off(state, reboot);
    }
    jobs.engine_mut().shut_down(&me, reboot, LIMIT_MS);
    settle(state);
}

fn power_off(state: &mut State, reboot: bool) {
    if reboot {
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            state.close(slot);
            slot += 1;
        }
        state.popup = Popup::None;
        state.icon = NONE;
        state.notice(b"Starting chos again.");
    } else {
        state.quit = 1;
    }
    let jobs = &mut state.apps.jobs;
    if jobs.begun != 0 && jobs.moving == 0 {
        // Also after turning off: if the power stays on after all, chos starts again.
        jobs.moving = COPYING;
        jobs.begun = 0;
        // Whatever did not end in time ends here.
        jobs.parts = [0; PARTS];
        while jobs.runner.count > 0 {
            jobs.runner.drop(0);
        }
        jobs.save = Progress::default();
        jobs.load = Progress::default();
    }
    state.changed = 1;
}

/// How much of the old engine is cleared at a time, in steps of 8 bytes.
const CLEAR: usize = 4096;
const WHOLE: usize = size_of::<Engine>() / 8;

/// Clears the engine that is not in use, a piece at a time, so that it can be used again.
fn clear_old(jobs: &mut Jobs) {
    if jobs.cleared == 0 {
        return;
    }
    let from = (jobs.cleared - 1) as usize * CLEAR;
    let old = &mut jobs.engines[1 - jobs.which as usize];
    let start = (old as *mut Engine).cast::<u64>();
    let mut i = from;
    while i < from + CLEAR && i < WHOLE {
        // SAFETY: this stays inside the engine, whose alignment and size are those of whole
        // 8 byte numbers. All zero bytes is the valid empty engine.
        unsafe { start.add(i).write(0) };
        i += 1;
    }
    jobs.cleared = if i == WHOLE { 0 } else { jobs.cleared + 1 };
}

const _: () = assert!(size_of::<Engine>().is_multiple_of(8) && align_of::<Engine>() == 8);

/// Copies the services, tasks and the log to the empty engine, some at a time, the way they
/// will be saved to a drive one day. Then that one starts.
fn move_on(state: &mut State) {
    const AT_ONCE: u32 = 16;
    let jobs = &mut state.apps.jobs;
    if jobs.cleared != 0 {
        return;
    }
    let (from, to) = (jobs.which as usize, 1 - jobs.which as usize);
    let mut i = 0;
    while i < AT_ONCE && jobs.moving == COPYING {
        i += 1;
        let saved = jobs.engines[from].save_next(&mut jobs.save, &mut jobs.record);
        let loaded = jobs.engines[to].load_next(&mut jobs.load, jobs.record.bytes());
        if saved == Saved::Done && loaded == Loaded::Done {
            return take_over(jobs);
        }
        if saved != Saved::More || loaded != Loaded::More {
            jobs.moving = EMPTY;
            jobs.cleared = 1;
            return;
        }
    }
    if jobs.moving == EMPTY {
        jobs.installed = 0;
        take_over(jobs);
    }
}

/// The other engine takes over, and this one is cleared.
fn take_over(jobs: &mut Jobs) {
    jobs.which = 1 - jobs.which;
    jobs.moving = 0;
    jobs.cleared = 1;
    // Its clock goes on from the old one, and expects ours to start again.
    jobs.up_ms = 0;
    jobs.told = 0;
}

pub fn check(state: &State) -> Result<(), &'static str> {
    let jobs = &state.apps.jobs;
    if jobs.runner.count as usize > WAITING || jobs.runner.running > 1 {
        return Err("the hidden command line lost count");
    }
    let mut part = 0;
    while part < PARTS {
        let job = jobs.parts[part];
        if job != 0 && jobs.engine().program(job).is_none() {
            return Err("something runs that the services know nothing about");
        }
        part += 1;
    }
    Ok(())
}

/// The person at the keyboard, for the programs about services.
pub fn mine(state: &State) -> Capability {
    permission(&state.apps.files, ME)
}
