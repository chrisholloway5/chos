//! Scheduled tasks: what Windows does with Task Scheduler and Linux with cron and
//! timers.
//!
//! Timetables go by the clock on the wall. A task remembers the local time of its
//! next run, and is due once the clock shows that time or a later one. So when the
//! clock goes forward in spring, a run in the hour that is left out happens right
//! after it, and when the clock goes back in autumn, nothing runs twice.

use chos_abi::capability::{Capability, Rights};

use crate::clock::{Kind, LAST, NEVER, write_minute};
use crate::define::{About, Fault, Missed, Overlap, Plan, Problem};
use crate::engine::{Cause, END_MS, Engine, Event, Fact, Order, may};
use crate::graph::SERVICES;
use crate::log::{Level, SYSTEM};
use crate::service::{Answer, By, Code, Reason, Why};
use crate::text::{SECOND, Text, same, words};

pub const TASKS: usize = 32;
/// How many copies of one task can run at the same time, if its file allows that.
pub const COPIES: usize = 4;

/// A run that is at most this many seconds late still counts as on time.
const LATE: i64 = 300;
/// If the clock goes back further than this many seconds, timetables start afresh.
/// With less, they wait until the clock has caught up, so that nothing runs twice.
const FAR_BACK: i64 = 3 * 3600;
/// How long the kernel may take to start a task.
const START_MS: u64 = 30 * SECOND;

words! {
    /// What one copy of a task is doing.
    Phase {
        Free = b"free",
        Starting = b"starting",
        Running = b"running",
        Stopping = b"stopping",
        Ending = b"ending",
    }
}

/// One running copy of a task.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Run {
    /// The job that runs it, or 0.
    pub job: u64,
    /// The kernel's number for it, or 0.
    pub task: u64,
    due: u64,
    pub phase: Phase,
    /// Why we want it to stop. `NotYet` if it may go on.
    stop: Why,
}

#[repr(C)]
pub struct Task {
    /// For [`crate::engine::permit`]. Never used again for another task.
    pub id: u64,
    pub about: About,
    pub plan: Plan,
    /// The local time of the next run, [`NEVER`], or 0 if not worked out yet.
    pub next: i64,
    /// The same for `every`, on the engine's own clock.
    pub next_ms: u64,
    /// When it last ran, or 0.
    pub last_utc: u64,
    /// How its last run ended.
    pub last: Reason,
    pub runs: u32,
    pub enabled: u32,
    /// 1 if a run is due and waits for its turn.
    pub(crate) pending: u32,
    unused: u32,
    pub copies: [Run; COPIES],
}

impl Task {
    pub fn copies_running(&self) -> u32 {
        let mut count = 0;
        let mut c = 0;
        while c < COPIES {
            count += (self.copies[c].job != 0) as u32;
            c += 1;
        }
        count
    }
}

fn source(t: usize) -> u32 {
    (SERVICES + t) as u32
}

impl Engine {
    // ---- Requests ----

    pub(crate) fn install_task(&mut self, fault: &mut Fault) -> bool {
        let name = self.draft.about.name;
        let t = match self.find_task(name.bytes()) {
            Some(t) if self.tasks[t].copies_running() > 0 => {
                return fault.set(0, Problem::InUse, name.bytes());
            }
            Some(t) => {
                // It is off once it has run. A new date means that it should run again.
                let old = self.tasks[t].plan.when;
                if old.kind == Kind::Once && old != self.draft.plan.when {
                    self.tasks[t].enabled = 1;
                }
                t
            }
            None if self.tasks_used == u32::MAX => return fault.set(0, Problem::Full, b""),
            None => {
                let t = (!self.tasks_used).trailing_zeros() as usize;
                self.tasks_used |= 1 << t;
                self.tasks[t].id = self.next_id();
                self.tasks[t].last = Reason::NONE;
                self.tasks[t].last_utc = 0;
                self.tasks[t].runs = 0;
                self.tasks[t].enabled = 1;
                t
            }
        };
        let task = &mut self.tasks[t];
        task.about = self.draft.about;
        task.plan = self.draft.plan;
        task.next = 0;
        task.next_ms = 0;
        task.pending = 0;
        true
    }

    pub fn remove_task(&mut self, who: &Capability, t: usize) -> Answer {
        if !self.has_task(t) {
            return Answer::new(Code::Unknown, t);
        }
        if !may(who, 0, Rights::WRITE) {
            return Answer::new(Code::NotAllowed, t);
        }
        if self.tasks[t].copies_running() > 0 {
            return Answer::new(Code::Busy, t);
        }
        self.note(Level::Info, source(t)).add(b"Removed.");
        self.tasks_used &= !(1 << t);
        self.tasks_busy &= !(1 << t);
        Answer::new(Code::Done, t)
    }

    pub fn has_task(&self, t: usize) -> bool {
        t < TASKS && self.tasks_used >> t & 1 != 0
    }

    fn check_task(&self, who: &Capability, t: usize, right: Rights) -> Answer {
        let code = if !self.has_task(t) {
            Code::Unknown
        } else if !may(who, self.tasks[t].id, right) {
            Code::NotAllowed
        } else {
            Code::Done
        };
        Answer::new(code, t)
    }

    /// Runs a task now, whatever its timetable says.
    pub fn run_task(&mut self, who: &Capability, t: usize) -> Answer {
        let refused = self.check_task(who, t, Rights::RUN);
        if refused.code != Code::Done {
            return refused;
        }
        if self.is_closing() {
            return Answer::new(Code::Closing, t);
        }
        let code = self.run_once(t);
        self.settle();
        Answer::new(code, t)
    }

    /// Asks every running copy of a task to stop.
    pub fn end_task(&mut self, who: &Capability, t: usize) -> Answer {
        let refused = self.check_task(who, t, Rights::RUN);
        if refused.code != Code::Done {
            return refused;
        }
        let running = self.tasks[t].copies_running() > 0;
        self.tasks[t].pending = 0;
        self.stop_copies(t, Why::Asked);
        self.settle();
        Answer::new(if running { Code::Done } else { Code::Already }, t)
    }

    /// Turns the timetable of a task on or off. A copy that runs may finish.
    pub fn enable_task(&mut self, who: &Capability, t: usize, on: bool) -> Answer {
        let refused = self.check_task(who, t, Rights::WRITE);
        if refused.code != Code::Done {
            return refused;
        }
        if self.tasks[t].enabled == on as u32 {
            return Answer::new(Code::Already, t);
        }
        let task = &mut self.tasks[t];
        task.enabled = on as u32;
        // Runs from while it was off were not missed, so work the next one out again.
        task.next = 0;
        task.next_ms = 0;
        task.pending = 0;
        let text: &[u8] = if on { b"Turned on." } else { b"Turned off." };
        self.note(Level::Info, source(t)).add(text);
        Answer::new(Code::Done, t)
    }

    /// Writes a task as a file again. Reading that gives the same task.
    pub fn write_task<const N: usize>(&self, t: usize, out: &mut Text<N>) {
        let task = &self.tasks[t];
        out.add(b"[task]\n");
        task.about.write(task.plan.service.is_empty(), out);
        task.plan.write(out);
    }

    // ---- Time ----

    /// Takes over the time of day. Returns how many seconds the local clock just
    /// skipped because of summer time or a new time zone.
    pub(crate) fn set_clock(&mut self, fact: &Fact, passed_ms: u64) -> i64 {
        if fact.utc == 0 {
            // The kernel does not know the time, so keep what we had. After a restart
            // that is worth nothing: nobody knows how long the PC was off.
            if self.begun == 0 {
                self.clock.utc = 0;
            }
            return 0;
        }
        let old = self.clock;
        self.clock.utc = fact.utc.min(LAST as u64);
        self.clock.zone = fact.zone.clamp(-900, 900);
        if old.utc == 0 {
            return 0;
        }
        let moved = self.clock.utc as i64 - old.utc as i64 - (passed_ms / 1000) as i64;
        if moved.abs() > 60 && self.begun != 0 {
            let text = self.note(Level::Warning, SYSTEM);
            text.add(if moved > 0 {
                b"The clock was moved forward by "
            } else {
                b"The clock was moved back by "
            });
            text.rough_time(moved.unsigned_abs() * SECOND);
            text.push(b'.');
        }
        if moved < -FAR_BACK {
            let mut t = 0;
            while t < TASKS {
                self.tasks[t].next = 0;
                t += 1;
            }
        }
        (self.clock.zone - old.zone).max(0) as i64 * 60
    }

    /// Runs what is due, and keeps to the time limits of what is running.
    pub(crate) fn tasks_due(&mut self, shift: i64) {
        if self.begun == 0 {
            return;
        }
        let mut t = 0;
        while t < TASKS {
            if self.tasks_busy >> t & 1 != 0 {
                self.copies_due(t);
            }
            let ready = self.has_task(t) && self.tasks[t].enabled != 0 && !self.is_closing();
            if ready && self.tasks[t].plan.when.kind == Kind::Every {
                self.every_due(t);
            } else if ready && self.tasks[t].plan.when.uses_clock() && self.clock.utc != 0 {
                self.clock_due(t, shift);
            }
            t += 1;
        }
    }

    /// `every` uses the engine's own clock, so a change of the time of day does
    /// not matter to it.
    fn every_due(&mut self, t: usize) {
        let now = self.clock.up_ms;
        let task = &mut self.tasks[t];
        let every = task.plan.when.every_ms;
        if task.next_ms == 0 {
            task.next_ms = now + every;
        } else if now >= task.next_ms {
            // After a long gap it runs once, and then keeps its old rhythm.
            task.next_ms = now + every - (now - task.next_ms) % every;
            self.run_on_time(t);
        }
    }

    fn clock_due(&mut self, t: usize, shift: i64) {
        let local = self.clock.local();
        let task = &mut self.tasks[t];
        if task.next == 0 {
            task.next = task.plan.when.next(local);
            if task.next == NEVER {
                let text = self.note(Level::Warning, source(t));
                text.add(b"Its time has already passed, so it will not run.");
            }
            return;
        }
        if local < task.next {
            return;
        }
        let due = task.next;
        task.next = task.plan.when.next(local);
        if task.plan.when.kind == Kind::Once {
            task.enabled = 0; // Done, even if the clock is moved back later.
        }
        if local - due <= LATE + shift || task.plan.missed == Missed::Run {
            self.run_on_time(t);
        } else {
            let text = self.note(Level::Warning, source(t));
            text.add(b"Missed its run of ");
            write_minute(due, text);
            text.add(b", because the PC was off or the clock was moved.");
        }
    }

    /// Runs every task that waits for this kind of moment.
    pub(crate) fn tasks_on(&mut self, kind: Kind, event: &[u8]) {
        let mut t = 0;
        while t < TASKS {
            let plan = &self.tasks[t].plan;
            let hit = plan.when.kind == kind && same(plan.event.bytes(), event);
            let on = self.has_task(t) && self.tasks[t].enabled != 0;
            if hit && on && self.begun != 0 && !self.is_closing() {
                self.run_on_time(t);
            }
            t += 1;
        }
    }

    fn run_on_time(&mut self, t: usize) {
        if self.run_once(t) == Code::Busy {
            let text = self.note(Level::Warning, source(t));
            text.add(b"Left out a run, because the last one has not ended.");
        }
    }

    /// Gets one run going, or lets it wait for its turn.
    fn run_once(&mut self, t: usize) -> Code {
        let task = &mut self.tasks[t];
        if !task.plan.service.is_empty() {
            return self.run_service(t);
        }
        let running = task.copies_running() as usize;
        let fits = match task.plan.overlap {
            Overlap::No => running == 0,
            Overlap::Wait => true,
            Overlap::Yes => running < COPIES,
        };
        if !fits {
            return Code::Busy;
        }
        // Two runs that both wait become one.
        task.pending = 1;
        self.tasks_busy |= 1 << t;
        Code::Done
    }

    fn run_service(&mut self, t: usize) -> Code {
        let service = self.tasks[t].plan.service;
        let answer = match self.find_service(service.bytes()) {
            Some(i) => self.launch(i, By::Timetable),
            None => Answer::new(Code::Unknown, 0),
        };
        let task = &mut self.tasks[t];
        let (level, text): (_, &[u8]) = match answer.code {
            Code::Done | Code::Already => {
                task.last_utc = self.clock.utc;
                task.last = Reason::of(Why::Finished);
                task.runs = task.runs.saturating_add(1);
                let new = answer.code == Code::Done;
                (
                    Level::Info,
                    if new {
                        b"Asked for a service to start: "
                    } else {
                        b"This service was asked to run already: "
                    },
                )
            }
            Code::Unknown => (Level::Error, b"This service is not installed: "),
            _ => (Level::Error, b"This service cannot start now: "),
        };
        if level == Level::Error {
            task.last = Reason::of(Why::NoService);
        }
        let note = self.note(level, source(t));
        note.add(text);
        note.add(service.bytes());
        answer.code
    }

    // ---- Running copies ----

    pub(crate) fn settle_tasks(&mut self) {
        let mut look = self.tasks_busy;
        while look != 0 {
            let t = look.trailing_zeros() as usize;
            look &= look - 1;
            self.ask_copies(t);
            let running = self.tasks[t].copies_running() as usize;
            let allowed = if self.tasks[t].plan.overlap == Overlap::Yes { COPIES } else { 1 };
            if self.tasks[t].pending != 0 && running < allowed {
                self.start_copy(t);
            } else if self.tasks[t].pending == 0 && running == 0 {
                self.tasks_busy &= !(1 << t);
            }
        }
    }

    fn start_copy(&mut self, t: usize) {
        let mut c = 0;
        while self.tasks[t].copies[c].job != 0 {
            c += 1;
        }
        let job = self.next_job(SERVICES + t * COPIES + c);
        if !self.queue.push(Order::Start, 0, job, 0) {
            return; // No room. It stays pending.
        }
        self.job_used();
        let task = &mut self.tasks[t];
        task.pending = 0;
        task.last_utc = self.clock.utc;
        task.runs = task.runs.saturating_add(1);
        let due = self.clock.up_ms + START_MS;
        task.copies[c] = Run { job, task: 0, due, phase: Phase::Starting, stop: Why::NotYet };
    }

    /// Asks the copies that have to stop, as far as there is room for the orders.
    fn ask_copies(&mut self, t: usize) {
        let task = &mut self.tasks[t];
        let mut c = 0;
        while c < COPIES {
            let run = &mut task.copies[c];
            if run.stop != Why::NotYet
                && matches!(run.phase, Phase::Starting | Phase::Running)
                && self.queue.push(Order::AskStop, 0, run.job, 0)
            {
                run.phase = Phase::Stopping;
                run.due = self.clock.up_ms + task.about.stop_ms;
            }
            c += 1;
        }
    }

    fn stop_copies(&mut self, t: usize, why: Why) {
        let mut c = 0;
        while c < COPIES {
            let run = &mut self.tasks[t].copies[c];
            if run.job != 0 && run.stop == Why::NotYet {
                run.stop = why;
            }
            c += 1;
        }
    }

    pub(crate) fn stop_tasks(&mut self) {
        let mut t = 0;
        while t < TASKS {
            self.tasks[t].pending = 0;
            self.stop_copies(t, Why::Shutdown);
            t += 1;
        }
    }

    fn copies_due(&mut self, t: usize) {
        let now = self.clock.up_ms;
        let mut c = 0;
        while c < COPIES {
            let run = &mut self.tasks[t].copies[c];
            if run.job != 0 && run.due != 0 && run.due <= now {
                if run.phase == Phase::Running {
                    if run.stop == Why::NotYet {
                        run.stop = Why::TooLong; // `settle` asks it to stop.
                    }
                } else if self.queue.push(Order::EndNow, 0, run.job, 0) {
                    if run.phase == Phase::Starting {
                        run.stop = Why::NotReady;
                    }
                    run.phase = Phase::Ending;
                    run.due = now + END_MS;
                }
            }
            c += 1;
        }
    }

    /// Ends every copy by force, for a shutdown that takes too long.
    pub(crate) fn end_copies(&mut self) {
        let mut at = 0;
        while at < TASKS * COPIES {
            let run = &mut self.tasks[at / COPIES].copies[at % COPIES];
            if run.job != 0
                && run.phase != Phase::Ending
                && self.queue.push(Order::EndNow, 0, run.job, 0)
            {
                run.phase = Phase::Ending;
                run.due = self.clock.up_ms + END_MS;
            }
            at += 1;
        }
    }

    pub(crate) fn copies_all_ending(&self) -> bool {
        let mut at = 0;
        while at < TASKS * COPIES {
            let run = &self.tasks[at / COPIES].copies[at % COPIES];
            if run.job != 0 && run.phase != Phase::Ending {
                return false;
            }
            at += 1;
        }
        true
    }

    pub(crate) fn copies_alive(&self) -> u32 {
        let mut count = 0;
        let mut t = 0;
        while t < TASKS {
            count += self.tasks[t].copies_running();
            t += 1;
        }
        count
    }

    pub(crate) fn copy_fact(&mut self, t: usize, c: usize, fact: &Fact) {
        let now = self.clock.up_ms;
        let task = &mut self.tasks[t];
        let run = &mut task.copies[c];
        let why = match fact.event {
            Event::Started => {
                run.task = fact.value;
                if run.phase == Phase::Starting {
                    run.phase = Phase::Running;
                    run.due = if task.plan.time_ms == 0 { 0 } else { now + task.plan.time_ms };
                }
                return;
            }
            Event::NotStarted => Why::NotStarted,
            Event::Ended => match fact.cause {
                Cause::Exit if fact.value as u32 == 0 => Why::Finished,
                Cause::Exit => Why::Code,
                Cause::Crash => Why::Crash,
                Cause::Memory => Why::Memory,
                Cause::GpuTime => Why::GpuTime,
            },
            _ => return, // Tasks are never asked whether they are ready.
        };
        self.copy_ended(t, c, Reason { code: fact.value as u32, ..Reason::of(why) });
    }

    /// The same as `confirm_start`, for a copy of a task.
    pub(crate) fn confirm_copy(&mut self, t: usize, c: usize) -> bool {
        let good = self.tasks[t].copies[c].stop == Why::NotYet;
        if !good {
            self.copy_ended(t, c, Reason::NONE);
        }
        good
    }

    fn copy_ended(&mut self, t: usize, c: usize, how: Reason) {
        let task = &mut self.tasks[t];
        let run = &mut task.copies[c];
        let why = if run.stop == Why::NotYet { how.why } else { run.stop };
        *run = Run { job: 0, task: 0, due: 0, phase: Phase::Free, stop: Why::NotYet };
        task.last = Reason { why, ..how };
        let last = task.last;
        let good = matches!(why, Why::Finished | Why::Asked | Why::Shutdown);
        let mut text = Text::<160>::new();
        write_result(&last, &mut text);
        self.note(if good { Level::Info } else { Level::Error }, source(t)).add(text.bytes());
    }
}

/// Writes how a run ended.
pub fn write_result<const N: usize>(last: &Reason, out: &mut Text<N>) {
    let text: &[u8] = match last.why {
        Why::Finished => b"Finished.",
        Why::Code => b"Ended with code ",
        Why::Crash => b"Crashed with code ",
        Why::Memory => b"Ended for using too much memory.",
        Why::GpuTime => b"Ended for using too much of the GPU.",
        Why::NotStarted => b"The kernel could not start it. Code ",
        Why::NotReady => b"The kernel took too long to start it.",
        Why::TooLong => b"Ended for running longer than its time limit.",
        Why::Asked => b"Stopped because someone asked.",
        Why::Shutdown => b"Stopped because the PC was shutting down.",
        Why::NoService => b"Its service could not start.",
        _ => b"It has not run yet.",
    };
    out.add(text);
    if matches!(last.why, Why::Code | Why::Crash | Why::NotStarted) {
        out.number(last.code as u64);
        out.push(b'.');
    }
}
