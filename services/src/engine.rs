//! The engine: facts go in, decisions come out.
//!
//! The kernel reports what happened with [`Engine::fact`] and carries out what
//! [`Engine::next_action`] returns. The engine starts nothing itself, and it never
//! says that something runs until a fact has told it so.

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Issuer, Rights};

use crate::clock::Kind;
use crate::define::{About, Draft, Fault, Problem, SYSTEM_NAME, Start, list_key, parse};
use crate::graph::{Graph, SERVICES, Set, bit, take};
use crate::log::{Level, Log, SYSTEM};
use crate::service::{Answer, By, Code, Reason, Service, Why};
use crate::task::{COPIES, TASKS, Task};
use crate::text::{Name, SECOND, Text, words};

/// How many actions can wait for the kernel. When there is no room, the engine
/// keeps the decision and hands it over later, so nothing is lost.
pub const ACTIONS: usize = 256;

/// How long something may take to end once the kernel was told to end it. After
/// that the order is repeated.
pub(crate) const END_MS: u64 = 10 * SECOND;

/// The latest time the engine's own clock can show. It is thousands of years away,
/// and far enough from the largest number that no sum can overflow.
pub(crate) const LAST_MS: u64 = 1 << 48;

/// Stands for every service and task in a [`Capability`]. One service or task is
/// this number plus its own id. The kernel must not use these for anything else.
pub const CONTROL: u64 = 0x7365_7276_0000_0000;

/// Makes the capability that lets its holder see (`READ`), start and stop (`RUN`)
/// or change (`WRITE`) the service or task with this id. Id 0 is all of them, and
/// also the right to add files and to shut down.
pub const fn permit(issuer: Issuer, id: u64, rights: Rights) -> Capability {
    Capability { issuer, object: CONTROL + id, start: 0, length: 1, generation: 0, rights }
}

/// Checks a capability that the kernel has already looked up and found current.
pub fn may(who: &Capability, id: u64, right: Rights) -> bool {
    (who.object == CONTROL || who.object == CONTROL + id) && who.check_access(0, 1, right).is_ok()
}

words! {
    Event {
        /// The time. Send this at least every second.
        Time = b"time",
        /// The task for a job exists now.
        Started = b"started",
        /// The kernel could not start a job.
        NotStarted = b"not-started",
        /// The program says that it is ready.
        Ready = b"ready",
        /// The program says that it is still alive.
        Heartbeat = b"heartbeat",
        /// The task has ended, and nothing of it is left.
        Ended = b"ended",
        /// Something wants to use a port that nobody has open.
        PortUsed = b"port-used",
        /// The same for a channel.
        ChannelUsed = b"channel-used",
        /// Something happened that a task may be waiting for.
        Happened = b"happened",
    }
}

words! {
    /// How a task ended.
    Cause {
        /// By itself, with a code.
        Exit = b"exit",
        Crash = b"crash",
        /// The kernel ended it for going over its memory limit.
        Memory = b"memory",
        /// The same for its share of the GPU's time.
        GpuTime = b"gpu-time",
    }
}

/// Something the kernel reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Fact {
    pub event: Event,
    pub cause: Cause,
    pub job: u64,
    pub value: u64,
    pub utc: u64,
    /// Minutes that local time is ahead of UTC.
    pub zone: i32,
    pub name: Name,
    unused: u32,
}

impl Fact {
    const fn new(event: Event, job: u64, value: u64) -> Fact {
        let name = Name::new();
        Fact { event, cause: Cause::Exit, job, value, utc: 0, zone: 0, name, unused: 0 }
    }

    /// `up_ms` is how long the kernel has been running. `utc` is seconds since 1970,
    /// or 0 while nobody knows the time.
    pub const fn time(up_ms: u64, utc: u64, zone: i32) -> Fact {
        Fact { utc, zone, ..Fact::new(Event::Time, 0, up_ms) }
    }

    /// `task` is the kernel's own number for it.
    pub const fn started(job: u64, task: u64) -> Fact {
        Fact::new(Event::Started, job, task)
    }

    pub const fn not_started(job: u64, code: u32) -> Fact {
        Fact::new(Event::NotStarted, job, code as u64)
    }

    pub const fn ready(job: u64) -> Fact {
        Fact::new(Event::Ready, job, 0)
    }

    pub const fn heartbeat(job: u64) -> Fact {
        Fact::new(Event::Heartbeat, job, 0)
    }

    pub const fn ended(job: u64, cause: Cause, code: u32) -> Fact {
        Fact { cause, ..Fact::new(Event::Ended, job, code as u64) }
    }

    pub const fn port_used(port: u32) -> Fact {
        Fact::new(Event::PortUsed, 0, port as u64)
    }

    pub const fn channel_used(name: Name) -> Fact {
        Fact { name, ..Fact::new(Event::ChannelUsed, 0, 0) }
    }

    pub const fn happened(name: Name) -> Fact {
        Fact { name, ..Fact::new(Event::Happened, 0, 0) }
    }
}

words! {
    /// What the kernel has to do.
    Order {
        /// Start the program of this job, with only what [`Engine::program`] allows.
        Start = b"start",
        /// Ask it to stop, so that it can save its work.
        AskStop = b"ask-stop",
        /// End it now.
        EndNow = b"end-now",
        /// Everything has ended. Turn the PC off. `value` is how many jobs did not
        /// end in time.
        PowerOff = b"power-off",
        /// The same, then start again.
        Reboot = b"reboot",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Action {
    pub order: Order,
    /// 1 if this is an automatic restart after a failure.
    pub restart: u32,
    /// Names one run of one program. Never used again, so a late fact about an old
    /// run cannot be mistaken for the new one.
    pub job: u64,
    pub value: u64,
}

/// Actions waiting for the kernel, oldest first.
#[repr(C)]
pub(crate) struct Queue {
    actions: [Action; ACTIONS],
    first: u32,
    pub count: u32,
}

impl Queue {
    /// Returns false if there is no room.
    #[must_use]
    pub fn push(&mut self, order: Order, restart: u32, job: u64, value: u64) -> bool {
        if self.count as usize == ACTIONS {
            return false;
        }
        let at = (self.first + self.count) as usize % ACTIONS;
        self.actions[at] = Action { order, restart, job, value };
        self.count += 1;
        true
    }
}

/// What the engine knows about the time.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Clock {
    /// Milliseconds. Never goes back, and carries on after a restore.
    pub up_ms: u64,
    /// Seconds since 1970, or 0 if unknown.
    pub utc: u64,
    pub zone: i32,
    unused: u32,
    /// What to add to the kernel's time, which starts again with the kernel.
    pub(crate) base_ms: u64,
}

impl Clock {
    /// Seconds since 1970 as the clock on the wall shows it.
    pub fn local(&self) -> i64 {
        self.utc as i64 + self.zone as i64 * 60
    }
}

words! {
    /// Why the engine starts.
    Begin {
        /// The PC was turned on: start what each file says.
        PowerOn = b"power-on",
        /// The OS came back from saved state: start what was running before.
        Resume = b"resume",
    }
}

/// The whole service system. It holds no pointers, so it can be copied, and all
/// zero bytes is the valid empty start. Too large for the stack.
#[repr(C)]
pub struct Engine {
    /// Rows that are taken, including names that are mentioned but not installed.
    pub(crate) used: Set,
    pub(crate) installed: Set,
    pub(crate) disabled: Set,
    /// Services that someone wants to run. If a service is wanted, so is everything
    /// it needs, and nothing that conflicts with it.
    pub(crate) wanted: Set,
    // A service is in at most one of these three.
    pub(crate) starting: Set,
    pub(crate) running: Set,
    pub(crate) stopping: Set,
    /// Of those starting: the kernel has confirmed it.
    pub(crate) confirmed: Set,
    /// Of those stopping: the kernel was told to end it.
    pub(crate) ending: Set,
    /// Has to stop and then start again.
    pub(crate) again: Set,
    /// Failed, and waits before it is started again.
    pub(crate) held: Set,
    /// The next start is an automatic restart.
    pub(crate) retry: Set,
    pub(crate) failed: Set,
    /// Waits for its delay after start-up.
    pub(crate) delayed: Set,
    /// What was wanted when the state was saved.
    pub(crate) was_wanted: Set,
    /// When the next time limit of each service runs out, or 0. What it means
    /// depends on the state.
    pub(crate) due: [u64; SERVICES],
    pub graph: Graph,
    pub services: [Service; SERVICES],

    pub tasks: [Task; TASKS],
    /// One bit for each task.
    pub(crate) tasks_used: u32,
    /// Tasks with a copy running or a run waiting.
    pub(crate) tasks_busy: u32,

    pub log: Log,
    pub clock: Clock,
    pub(crate) queue: Queue,
    pub(crate) draft: Draft,
    last_run: u64,
    last_id: u64,
    /// 1 once `begin` was called.
    pub(crate) begun: u32,
    /// 1 while saved state is being loaded.
    pub(crate) loading: u32,
    /// 0 is no, 1 is asked, 2 is ending by force, 3 is done.
    closing: u32,
    reboot: u32,
    closing_due: u64,
    /// Facts about jobs that do not exist (any more).
    pub ignored: u64,
    /// Goes up with every change, so that saving notices one.
    pub(crate) changes: u64,
}

impl Engine {
    // ---- Files ----

    /// Adds a service or a task, or replaces one that is stopped. If it returns
    /// false, nothing has changed and `fault` says why.
    pub fn install(&mut self, who: &Capability, text: &[u8], fault: &mut Fault) -> bool {
        *fault = Fault::NONE;
        if !may(who, 0, Rights::WRITE) {
            return fault.set(0, Problem::NotAllowed, b"");
        }
        if !self.install_text(text, fault) {
            return false;
        }
        let name = self.draft.about.name;
        let source = if self.draft.is_task == 0 {
            self.find_service(name.bytes())
        } else {
            self.find_task(name.bytes()).map(|t| SERVICES + t)
        };
        if let Some(source) = source {
            self.note(Level::Info, source as u32).add(b"Installed.");
        }
        true
    }

    pub(crate) fn install_text(&mut self, text: &[u8], fault: &mut Fault) -> bool {
        if !parse(text, &mut self.draft, fault) {
            return false;
        }
        if self.draft.is_task != 0 { self.install_task(fault) } else { self.install_service(fault) }
    }

    fn install_service(&mut self, fault: &mut Fault) -> bool {
        let name = self.draft.about.name;
        let Some(i) = self.row_for(&name) else {
            return fault.set(0, Problem::Full, b"");
        };
        if (self.wanted | self.alive()) & bit(i) != 0 {
            return fault.set(0, Problem::InUse, name.bytes());
        }
        let mut links = [0; 4];
        let mut k = 0;
        while k < 4 {
            let mut n = 0;
            while n < self.draft.lists[k].names().len() {
                let other = self.draft.lists[k].names()[n];
                let Some(row) = self.row_for(&other) else {
                    self.forget_unused();
                    return fault.set(0, Problem::Full, b"");
                };
                links[k] |= bit(row);
                n += 1;
            }
            k += 1;
        }
        let old = self.graph.links[i];
        self.graph.links[i] = links;
        let stuck = self.graph.rebuild(self.used);
        if stuck != 0 {
            fault.set(0, Problem::Loop, b"");
            let services = &self.services;
            self.graph.write_loop(stuck, |i| services[i].about.name.bytes(), &mut fault.word);
            self.graph.links[i] = old;
            self.forget_unused();
            return false;
        }
        let is_new = self.installed & bit(i) == 0;
        let service = &mut self.services[i];
        // An update keeps what a person chose, unless the file itself now says
        // something else.
        let start = if is_new || service.rules.start != self.draft.rules.start {
            self.draft.rules.start
        } else {
            service.start
        };
        service.about = self.draft.about;
        service.rules = self.draft.rules;
        if is_new {
            self.last_id += 1;
            service.id = self.last_id;
            service.reason = Reason::NONE;
            service.starts = 0;
        }
        service.forget_tries();
        if is_new {
            self.mark_time(i);
        }
        self.installed |= bit(i);
        // A start that is still to come stays, unless the file no longer wants it.
        let delayed = self.delayed & bit(i);
        let due = self.due[i];
        self.clear_marks(i);
        self.set_start(i, start);
        if delayed != 0 && matches!(start, Start::Startup | Start::Delayed) {
            self.delayed |= delayed;
            self.due[i] = due;
        }
        self.forget_unused();
        true
    }

    /// Takes out a service that is stopped.
    pub fn remove_service(&mut self, who: &Capability, i: usize) -> Answer {
        if i >= SERVICES || self.installed & bit(i) == 0 {
            return Answer::new(Code::Unknown, i);
        }
        if !may(who, 0, Rights::WRITE) {
            return Answer::new(Code::NotAllowed, i);
        }
        if (self.wanted | self.alive()) & bit(i) != 0 {
            return Answer::new(Code::Busy, i);
        }
        self.note(Level::Info, i as u32).add(b"Removed.");
        self.installed &= !bit(i);
        self.disabled &= !bit(i);
        self.clear_marks(i);
        self.graph.links[i] = [0; 4];
        self.forget_unused();
        Answer::new(Code::Done, i)
    }

    fn clear_marks(&mut self, i: usize) {
        self.failed &= !bit(i);
        self.held &= !bit(i);
        self.retry &= !bit(i);
        self.delayed &= !bit(i);
        self.was_wanted &= !bit(i);
        self.due[i] = 0;
    }

    /// Frees the rows of names that no file mentions any more.
    fn forget_unused(&mut self) {
        self.used = self.installed | self.graph.mentioned();
        self.graph.rebuild(self.used);
    }

    /// Finds the row of a service, whether it is installed or only mentioned.
    fn row(&self, name: &[u8]) -> Option<usize> {
        let mut look = self.used;
        while look != 0 {
            let i = take(&mut look);
            if crate::text::same(self.services[i].about.name.bytes(), name) {
                return Some(i);
            }
        }
        None
    }

    /// The same, but takes a new row if there is none yet.
    fn row_for(&mut self, name: &Name) -> Option<usize> {
        let row = self.row(name.bytes());
        if row.is_some() || self.used == Set::MAX {
            return row;
        }
        let i = (!self.used).trailing_zeros() as usize;
        self.used |= bit(i);
        self.services[i].about.name = *name;
        Some(i)
    }

    /// Finds an installed service by its name.
    pub fn find_service(&self, name: &[u8]) -> Option<usize> {
        match self.row(name) {
            Some(i) if self.installed & bit(i) != 0 => Some(i),
            _ => None,
        }
    }

    pub fn find_task(&self, name: &[u8]) -> Option<usize> {
        let mut t = 0;
        while t < TASKS {
            let used = self.tasks_used >> t & 1 != 0;
            if used && crate::text::same(self.tasks[t].about.name.bytes(), name) {
                return Some(t);
            }
            t += 1;
        }
        None
    }

    pub(crate) fn set_start(&mut self, i: usize, start: Start) {
        self.services[i].start = start;
        if start == Start::Disabled {
            self.disabled |= bit(i);
        } else {
            self.disabled &= !bit(i);
        }
    }

    /// Writes a service as a file again. Reading that gives the same service.
    pub fn write_service<const N: usize>(&self, i: usize, out: &mut Text<N>) {
        let service = &self.services[i];
        out.add(b"[service]\n");
        service.about.write(true, out);
        service.rules.write(out);
        let mut k = 0;
        while k < 4 {
            let mut names = self.graph.links[i][k];
            let mut mark: &[u8] = b"";
            if names != 0 {
                out.add(list_key(k).word());
                out.add(b" = ");
            }
            while names != 0 {
                out.add(mark);
                out.add(self.services[take(&mut names)].about.name.bytes());
                mark = b", ";
            }
            if !mark.is_empty() {
                out.push(b'\n');
            }
            k += 1;
        }
    }

    // ---- Facts ----

    /// Tells the engine what happened and lets it decide what to do next. Anything
    /// but `Ok` means that the fact was about a job that is over or never existed,
    /// and nothing has changed.
    pub fn fact(&mut self, fact: &Fact) -> Status {
        if self.loading != 0 {
            return Status::Unsupported;
        }
        let status = match fact.event {
            Event::Time => {
                self.time(fact);
                Status::Ok
            }
            Event::PortUsed | Event::ChannelUsed => {
                self.listener_used(fact);
                Status::Ok
            }
            Event::Happened => {
                self.tasks_on(Kind::Event, fact.name.bytes());
                Status::Ok
            }
            _ => self.job_fact(fact),
        };
        self.settle();
        status
    }

    fn job_fact(&mut self, fact: &Fact) -> Status {
        let row = (fact.job & 0xff) as usize;
        let current = if row < SERVICES {
            self.services[row].job == fact.job
        } else if row < SERVICES + TASKS * COPIES {
            let at = row - SERVICES;
            self.tasks[at / COPIES].copies[at % COPIES].job == fact.job
        } else {
            false
        };
        if fact.job == 0 || !current {
            self.ignored += 1;
            let issued = fact.job >> 8 != 0 && fact.job >> 8 <= self.last_run;
            return if issued { Status::StaleHandle } else { Status::BadHandle };
        }
        if row < SERVICES {
            self.service_fact(row, fact);
        } else {
            let at = row - SERVICES;
            self.copy_fact(at / COPIES, at % COPIES, fact);
        }
        Status::Ok
    }

    fn time(&mut self, fact: &Fact) {
        let up = self.clock.base_ms.saturating_add(fact.value).min(LAST_MS);
        let passed = up.saturating_sub(self.clock.up_ms);
        self.clock.up_ms += passed;
        let shift = self.set_clock(fact, passed);
        self.services_due();
        self.tasks_due(shift);
        self.close_due();
    }

    /// Hands out the next job number for a row.
    pub(crate) fn next_job(&self, row: usize) -> u64 {
        (self.last_run + 1) << 8 | row as u64
    }

    pub(crate) fn job_used(&mut self) {
        self.last_run += 1;
    }

    /// What a job runs, what it may use and as whom. The kernel reads this when it
    /// gets `Order::Start`. `None` if the job is over.
    pub fn program(&self, job: u64) -> Option<&About> {
        let row = (job & 0xff) as usize;
        if job == 0 || row >= SERVICES + TASKS * COPIES {
            None
        } else if row < SERVICES {
            if self.services[row].job == job { Some(&self.services[row].about) } else { None }
        } else {
            let at = row - SERVICES;
            let task = &self.tasks[at / COPIES];
            if task.copies[at % COPIES].job == job { Some(&task.about) } else { None }
        }
    }

    /// Takes the next thing the kernel has to do. Call this until it is empty after
    /// every fact and every command.
    pub fn next_action(&mut self) -> Option<Action> {
        if self.loading != 0 {
            return None; // Half a system must not start, or turn off the PC.
        }
        let mut looks = ACTIONS; // More than enough, and a firm limit on the work.
        while self.queue.count > 0 && looks > 0 {
            looks -= 1;
            let action = self.queue.actions[self.queue.first as usize];
            self.queue.first = (self.queue.first + 1) % ACTIONS as u32;
            self.queue.count -= 1;
            self.changes += 1;
            if action.job == 0 || self.still_counts(&action) {
                return Some(action);
            }
        }
        None
    }

    /// Things may have changed while an order was waiting. A start that is no longer
    /// right is dropped here, so nothing starts without what it needs even if the
    /// kernel is slow.
    fn still_counts(&mut self, action: &Action) -> bool {
        if self.program(action.job).is_none() {
            return false; // It is over.
        }
        let row = (action.job & 0xff) as usize;
        let good = if action.order != Order::Start {
            true
        } else if row < SERVICES {
            self.confirm_start(row, action.restart != 0)
        } else {
            self.confirm_copy((row - SERVICES) / COPIES, (row - SERVICES) % COPIES)
        };
        if !good {
            self.settle(); // Others may have been waiting for this.
        }
        good
    }

    pub fn actions_waiting(&self) -> u32 {
        self.queue.count
    }

    // ---- Start-up and shutdown ----

    /// Starts the system. Call this once, after installing or loading everything
    /// and after the first `Fact::time`. No program from before may still run.
    pub fn begin(&mut self, how: Begin) {
        if self.begun != 0 || self.loading != 0 {
            return;
        }
        self.begun = 1;
        self.note(Level::Info, SYSTEM).add(b"The service system has started.");
        let mut look = self.installed & !self.wanted;
        while how == Begin::PowerOn && look != 0 {
            let i = take(&mut look);
            self.clear_marks(i);
            self.services[i].forget_tries();
            self.services[i].reason = Reason::NONE;
        }
        let mut at = 0;
        while at < self.graph.count as usize {
            let i = self.graph.order[at] as usize;
            at += 1;
            let start = self.services[i].start;
            let was_wanted = self.was_wanted & bit(i) != 0;
            let was_delayed = self.delayed & bit(i) != 0;
            // One that came before may have asked for it already.
            if self.installed & !self.wanted & bit(i) == 0 {
                continue;
            }
            if was_delayed || start == Start::Delayed && how == Begin::PowerOn {
                self.delayed |= bit(i);
                self.due[i] = self.clock.up_ms + self.services[i].rules.delay_ms;
            } else if start == Start::Startup && how == Begin::PowerOn
                || was_wanted && how == Begin::Resume
            {
                self.launch(i, By::Itself);
            }
        }
        self.was_wanted = 0;
        // Saved waits only make sense for what is still wanted.
        self.retry &= self.wanted;
        let mut look = self.held & !self.wanted;
        self.held &= self.wanted;
        while look != 0 {
            self.due[take(&mut look)] = 0;
        }
        if how == Begin::PowerOn {
            self.tasks_on(Kind::Startup, b"");
        }
        self.tasks_due(0);
        self.settle();
    }

    /// Stops everything in the right order. After `limit_ms`, whatever still runs
    /// is ended by force. The last action is `PowerOff` or `Reboot`.
    pub fn shut_down(&mut self, who: &Capability, reboot: bool, limit_ms: u64) -> bool {
        if !may(who, 0, Rights::RUN) {
            return false;
        }
        if self.closing == 0 {
            self.closing = 1;
            self.closing_due = self.clock.up_ms.saturating_add(limit_ms);
            self.reboot = reboot as u32;
            self.note(Level::Info, SYSTEM).add(b"Shutting down.");
            self.delayed = 0;
            let wanted = self.wanted;
            self.take_down(wanted, Reason::of(Why::Shutdown));
            self.stop_tasks();
            self.settle();
        }
        true
    }

    pub fn is_closing(&self) -> bool {
        self.closing != 0
    }

    fn close_due(&mut self) {
        if self.closing != 1 && self.closing != 2 || self.clock.up_ms < self.closing_due {
            return;
        }
        let left = self.jobs_left();
        if self.closing == 2 {
            // Even the kernel could not end them. Waiting longer helps nobody.
            if left > 0 && self.finish_closing(left) {
                let text = self.note(Level::Critical, SYSTEM);
                text.number(left as u64);
                text.add(b" programs did not end. Shutting down anyway.");
            }
            return;
        }
        let mut look = self.alive() & !self.ending;
        while look != 0 {
            self.end_now(take(&mut look));
        }
        self.end_copies();
        if self.all_ending() {
            self.closing = 2;
            self.closing_due = self.clock.up_ms + END_MS;
            if left > 0 {
                let text = self.note(Level::Warning, SYSTEM);
                text.add(b"Time is up. Ending the last ");
                text.number(left as u64);
                text.add(b" programs.");
            }
        }
    }

    /// Programs that are running, or that the kernel may still be starting.
    pub fn jobs_left(&self) -> u32 {
        self.alive().count_ones() + self.copies_alive()
    }

    fn finish_closing(&mut self, left: u32) -> bool {
        let order = if self.reboot != 0 { Order::Reboot } else { Order::PowerOff };
        let done = self.queue.push(order, 0, 0, left as u64);
        if done {
            self.closing = 3;
        }
        done
    }

    /// Turns what is wanted into actions, as far as that is possible now.
    pub(crate) fn settle(&mut self) {
        self.changes += 1;
        self.settle_services();
        self.settle_tasks();
        if (self.closing == 1 || self.closing == 2) && self.jobs_left() == 0 {
            self.finish_closing(0);
        }
    }

    /// Adds an entry to the log, for the caller to fill in. Sources up to 63 are
    /// services, then come the tasks and then the system itself.
    pub(crate) fn note(&mut self, level: Level, source: u32) -> &mut Text<160> {
        self.changes += 1;
        let mut own = Name::new();
        let name = if source < SERVICES as u32 {
            &self.services[source as usize].about.name
        } else if source < SYSTEM {
            &self.tasks[source as usize - SERVICES].about.name
        } else {
            own.set(SYSTEM_NAME);
            &own
        };
        self.log.add(level, source, name, self.clock.utc, self.clock.up_ms)
    }

    /// Writes a message from a running program to the log.
    pub fn say(&mut self, job: u64, level: Level, text: &[u8]) -> Status {
        if self.program(job).is_none() {
            return Status::StaleHandle;
        }
        let row = (job & 0xff) as usize;
        let source = if row < SERVICES { row } else { SERVICES + (row - SERVICES) / COPIES };
        self.note(level, source as u32).add_safely(text);
        Status::Ok
    }

    /// Restores the counters, which must never hand out a number twice.
    pub(crate) fn restore_counters(&mut self, last_run: u64, last_id: u64) {
        self.last_run = last_run;
        self.last_id = last_id;
    }

    pub(crate) fn counters(&self) -> [u64; 2] {
        [self.last_run, self.last_id]
    }

    pub(crate) fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }
}
