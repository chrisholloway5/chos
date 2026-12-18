//! What happens to each service: starting, stopping, failing and trying again.

use chos_abi::capability::{Capability, Rights};

use crate::define::{About, Listen, RESTART_MAX, Ready, Restart, Rules, Start, write_size};
use crate::engine::{Cause, END_MS, Engine, Event, Fact, Order, may};
use crate::graph::{AFTER, NEEDS, SERVICES, Set, WANTS, bit, take};
use crate::log::Level;
use crate::text::{Name, Text, same, words};

words! {
    /// What a service is doing now.
    State {
        Stopped = b"stopped",
        /// Wanted, but something has to happen first.
        Waiting = b"waiting",
        Starting = b"starting",
        Running = b"running",
        Stopping = b"stopping",
        Failed = b"failed",
    }
}

words! {
    /// Why a service is not running.
    Why {
        NotYet = b"not-yet",
        Asked = b"asked",
        Finished = b"finished",
        Code = b"code",
        Crash = b"crash",
        Memory = b"memory",
        GpuTime = b"gpu-time",
        NotStarted = b"not-started",
        NotReady = b"not-ready",
        NoHeartbeat = b"no-heartbeat",
        NeedStopped = b"need-stopped",
        NeedFailed = b"need-failed",
        NeedMissing = b"need-missing",
        NeedDisabled = b"need-disabled",
        Conflict = b"conflict",
        Shutdown = b"shutdown",
        /// Only for tasks: it went over its time limit.
        TooLong = b"too-long",
        Disabled = b"disabled",
        /// Only for tasks: the service it is for could not start.
        NoService = b"no-service",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Reason {
    pub why: Why,
    /// The code it ended with.
    pub code: u32,
    /// The other service it is about. A name, because that one may be removed.
    pub name: Name,
}

impl Reason {
    pub const NONE: Reason = Reason::of(Why::NotYet);

    pub const fn of(why: Why) -> Reason {
        Reason { why, code: 0, name: Name::new() }
    }

    /// True if something went wrong, rather than someone deciding it.
    fn is_failure(&self) -> bool {
        matches!(
            self.why,
            Why::Code
                | Why::Crash
                | Why::Memory
                | Why::GpuTime
                | Why::NotStarted
                | Why::NotReady
                | Why::NoHeartbeat
                | Why::TooLong
        )
    }
}

#[repr(C)]
pub struct Service {
    /// For [`crate::engine::permit`]. Never used again for another service.
    pub id: u64,
    pub about: About,
    pub rules: Rules,
    /// When it starts, as last set by a person.
    pub start: Start,
    /// How often it has been started.
    pub starts: u32,
    /// The job that runs it now, or 0.
    pub job: u64,
    /// The kernel's number for its task, or 0.
    pub task: u64,
    /// Why it last stopped, or why it could not start.
    pub reason: Reason,
    /// Set while it is being ended because of a failure we noticed ourselves.
    pub(crate) trouble: Reason,
    /// When it got into its present state.
    pub since_ms: u64,
    pub since_utc: u64,
    /// When it was last restarted automatically, going round.
    pub(crate) tries: [u64; RESTART_MAX],
    /// How many automatic restarts since a person last started it.
    pub(crate) tried: u32,
    /// Failures without a good long run in between. Makes the wait grow.
    pub(crate) streak: u32,
}

impl Service {
    pub(crate) fn forget_tries(&mut self) {
        self.tried = 0;
        self.streak = 0;
    }

    /// How long to wait before the next automatic restart, or `None` if that would
    /// be one too many.
    fn next_try(&self, now: u64) -> Option<u64> {
        let rules = &self.rules;
        let doubled = rules.retry_ms.saturating_mul(1 << self.streak.min(32));
        let wait = doubled.min(rules.retry_max_ms);
        if self.tried >= rules.restarts {
            let oldest = self.tries[(self.tried - rules.restarts) as usize % RESTART_MAX];
            if oldest + rules.window_ms > now + wait {
                return None;
            }
        }
        Some(wait)
    }
}

/// Who wants something to happen.
#[derive(Clone, Copy)]
pub(crate) enum By<'a> {
    /// A person or a program, with what they are allowed to do.
    Caller(&'a Capability),
    /// A scheduled task. Never stops one service to make room for another.
    Timetable,
    /// The engine's own rules. Also never starts a failed service again.
    Itself,
}

words! {
    /// How a request went.
    Code {
        Done = b"done",
        /// It already is the way it was asked to be.
        Already = b"already",
        /// There is no such service.
        Unknown = b"unknown",
        NotAllowed = b"not-allowed",
        Disabled = b"disabled",
        NeedMissing = b"need-missing",
        NeedDisabled = b"need-disabled",
        NeedFailed = b"need-failed",
        /// It conflicts with another one that has to keep running.
        Conflict = b"conflict",
        /// Too many copies are running.
        Busy = b"busy",
        Closing = b"closing",
    }
}

/// The answer to a request. `Done` means that it was accepted, not that the
/// service has started or stopped yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub code: Code,
    /// The row of the service that is in the way, or of the one asked about.
    pub about: u32,
}

impl Answer {
    pub(crate) const fn new(code: Code, about: usize) -> Answer {
        Answer { code, about: about as u32 }
    }
}

impl Engine {
    /// Services with a program running, or one that the kernel may be starting.
    pub fn alive(&self) -> Set {
        self.starting | self.running | self.stopping
    }

    pub fn installed(&self) -> Set {
        self.installed
    }

    pub fn state(&self, i: usize) -> State {
        let bit = bit(i);
        if self.running & bit != 0 {
            State::Running
        } else if self.starting & bit != 0 {
            State::Starting
        } else if self.stopping & bit != 0 {
            State::Stopping
        } else if self.failed & bit != 0 {
            State::Failed
        } else if (self.wanted | self.delayed) & bit != 0 {
            State::Waiting
        } else {
            State::Stopped
        }
    }

    // ---- Requests ----

    /// Asks for a service to run, together with everything it needs.
    pub fn start_service(&mut self, who: &Capability, i: usize) -> Answer {
        let refused = self.check(who, i, Rights::RUN);
        if refused.code != Code::Done {
            return refused;
        }
        let answer = self.launch(i, By::Caller(who));
        self.settle();
        answer
    }

    /// Asks for a service to stop, together with everything that needs it.
    pub fn stop_service(&mut self, who: &Capability, i: usize) -> Answer {
        let refused = self.check(who, i, Rights::RUN);
        if refused.code != Code::Done {
            return refused;
        }
        let stop = bit(i) | self.graph.needed_by[i] & (self.wanted | self.alive());
        if let Some(other) = self.not_allowed(By::Caller(who), stop) {
            return Answer::new(Code::NotAllowed, other);
        }
        // If nobody wants this one, nobody wants what needs it either.
        if (self.wanted | self.delayed) & bit(i) == 0 {
            return Answer::new(Code::Already, i);
        }
        if self.delayed & bit(i) != 0 {
            self.delayed &= !bit(i);
            self.due[i] = 0;
            self.services[i].reason = Reason::of(Why::Asked);
        }
        self.take_down(bit(i), Reason::of(Why::Asked));
        self.settle();
        Answer::new(Code::Done, i)
    }

    /// Stops a service and starts it again. Whatever needs it does the same.
    pub fn restart_service(&mut self, who: &Capability, i: usize) -> Answer {
        let refused = self.check(who, i, Rights::RUN);
        if refused.code != Code::Done {
            return refused;
        }
        if self.disabled & bit(i) != 0 {
            return Answer::new(Code::Disabled, i); // It could stop, but not come back.
        }
        let needers = self.graph.needed_by[i] & self.alive();
        if let Some(other) = self.not_allowed(By::Caller(who), needers) {
            return Answer::new(Code::NotAllowed, other);
        }
        let answer = self.launch(i, By::Caller(who));
        if !matches!(answer.code, Code::Done | Code::Already) {
            return answer;
        }
        self.again |= bit(i) & (self.starting | self.running);
        self.settle();
        Answer::new(Code::Done, i)
    }

    /// Changes when a service starts. One that is running keeps running.
    pub fn change_start(&mut self, who: &Capability, i: usize, start: Start) -> Answer {
        let refused = self.check(who, i, Rights::WRITE);
        if refused.code != Code::Done {
            return refused;
        }
        if start == Start::Used && self.services[i].rules.listen == Listen::Nothing {
            return Answer::new(Code::Conflict, i);
        }
        if self.services[i].start == start {
            return Answer::new(Code::Already, i);
        }
        self.set_start(i, start);
        let by_itself = matches!(start, Start::Startup | Start::Delayed);
        if self.delayed & bit(i) != 0 && !by_itself {
            self.delayed &= !bit(i);
            self.due[i] = 0;
        }
        let text = self.note(Level::Info, i as u32);
        text.add(b"Its start was changed to ");
        text.add(start.word());
        text.push(b'.');
        self.settle();
        Answer::new(Code::Done, i)
    }

    fn check(&self, who: &Capability, i: usize, right: Rights) -> Answer {
        let code = if i >= SERVICES || self.installed & bit(i) == 0 {
            Code::Unknown
        } else if !may(who, self.services[i].id, right) {
            Code::NotAllowed
        } else {
            Code::Done
        };
        Answer::new(code, i)
    }

    /// The first service in a set that the caller may not start or stop.
    fn not_allowed(&self, by: By, set: Set) -> Option<usize> {
        let By::Caller(who) = by else { return None };
        let mut look = set;
        while look != 0 {
            let i = take(&mut look);
            if !may(who, self.services[i].id, Rights::RUN) {
                return Some(i);
            }
        }
        None
    }

    /// Marks a service and everything it needs as wanted. Refuses if that cannot
    /// work, and then changes nothing.
    pub(crate) fn launch(&mut self, i: usize, by: By) -> Answer {
        if self.is_closing() {
            return Answer::new(Code::Closing, i);
        }
        // A person may hurry along one that waits for its next try. Nothing else may,
        // or a task that starts it every minute would undo its limit on restarts.
        let up = (self.starting | self.running) & !self.again;
        let settled = if matches!(by, By::Caller(_)) { up } else { Set::MAX };
        if self.wanted & settled & bit(i) != 0 {
            return Answer::new(Code::Already, i);
        }
        let mut set = bit(i) | self.graph.all_needs[i];
        let refuse = |code, set: Set| Answer::new(code, set.trailing_zeros() as usize);
        if set & !self.installed != 0 {
            return self.refused(i, by, refuse(Code::NeedMissing, set & !self.installed));
        }
        if self.disabled & bit(i) != 0 {
            return Answer::new(Code::Disabled, i);
        }
        if set & self.disabled != 0 {
            return self.refused(i, by, refuse(Code::NeedDisabled, set & self.disabled));
        }
        let rivals = self.graph.all_rivals[i];
        if rivals & set != 0 {
            return self.refused(i, by, refuse(Code::Conflict, rivals & set));
        }
        let failed = set & self.failed;
        if matches!(by, By::Itself) && failed != 0 {
            return self.refused(i, by, refuse(Code::NeedFailed, failed));
        }
        // A timetable may try a failed service again, but not one that has used up
        // its restarts: a task that runs every second would undo that limit.
        let mut look = if matches!(by, By::Timetable) { failed } else { 0 };
        while look != 0 {
            let k = take(&mut look);
            if self.services[k].next_try(self.clock.up_ms).is_none() {
                return self.refused(i, by, Answer::new(Code::NeedFailed, k));
            }
        }
        // Rivals that nobody wants any more are only waited for.
        let in_use = rivals & self.wanted;
        if !matches!(by, By::Caller(_)) && in_use != 0 {
            return self.refused(i, by, refuse(Code::Conflict, in_use));
        }
        let mut leave = in_use;
        let mut look = in_use;
        while look != 0 {
            leave |= self.graph.needed_by[take(&mut look)] & self.wanted;
        }
        if leave & set != 0 {
            return refuse(Code::Conflict, leave & set);
        }
        if let Some(other) = self.not_allowed(by, leave) {
            return Answer::new(Code::NotAllowed, other);
        }

        // Now add what they would like to have as well, as far as that can be done
        // without getting in anyone's way. When the OS comes back from saved state,
        // only what was wanted before counts, or it would undo what people stopped.
        let off = if self.was_wanted != 0 { !self.was_wanted } else { 0 };
        let mut look = set;
        while look != 0 {
            let mut likes = self.graph.links[take(&mut look)][WANTS] & !set;
            while likes != 0 {
                let w = take(&mut likes);
                let more = (bit(w) | self.graph.all_needs[w]) & !set;
                let blocked = more & (!self.installed | self.disabled | self.failed | off);
                let others = set | more | self.wanted;
                if blocked | self.graph.all_rivals[w] & others == 0 {
                    set |= more;
                    look |= more;
                }
            }
        }

        if in_use != 0 {
            let name = self.services[i].about.name;
            self.take_down(in_use, Reason { name, ..Reason::of(Why::Conflict) });
        }
        if matches!(by, By::Caller(_)) {
            // A fresh start: no waiting, and all tries again. What it needs keeps its
            // count if it was wanted already.
            let fresh = bit(i) | set & !self.wanted;
            let mut look = fresh;
            while look != 0 {
                let k = take(&mut look);
                if self.held & bit(k) != 0 {
                    self.due[k] = 0;
                }
                self.services[k].forget_tries();
            }
            self.held &= !fresh;
            self.retry &= !fresh;
        }
        let mut look = self.delayed & set;
        while look != 0 {
            self.due[take(&mut look)] = 0;
        }
        self.failed &= !set;
        self.delayed &= !set;
        self.wanted |= set;
        Answer::new(Code::Done, i)
    }

    /// Writes down why the engine could not start something by itself. A person who
    /// asks gets the answer directly.
    fn refused(&mut self, i: usize, by: By, answer: Answer) -> Answer {
        if matches!(by, By::Caller(_)) || answer.about as usize == i {
            return answer; // A failed service already says why.
        }
        let name = self.services[answer.about as usize].about.name;
        let why = match answer.code {
            Code::NeedMissing => Why::NeedMissing,
            Code::NeedDisabled => Why::NeedDisabled,
            Code::NeedFailed => Why::NeedFailed,
            Code::Conflict => Why::Conflict,
            _ => return answer,
        };
        self.services[i].reason = Reason { name, ..Reason::of(why) };
        let text = self.note(Level::Warning, i as u32);
        text.add(match why {
            Why::NeedMissing => b"Not started. It needs a service that is not installed: ",
            Why::NeedDisabled => b"Not started. It needs a service that is disabled: ",
            Why::NeedFailed => b"Not started. It needs a service that has failed: ",
            _ => b"Not started. It conflicts with: ",
        });
        text.add(name.bytes());
        answer
    }

    /// Marks services, and everything that needs them, as no longer wanted.
    pub(crate) fn take_down(&mut self, set: Set, reason: Reason) {
        let mut look = set;
        while look != 0 {
            let i = take(&mut look);
            if self.wanted & bit(i) != 0 {
                self.services[i].reason = reason;
            }
            let name = self.services[i].about.name;
            let why = if reason.is_failure() { Why::NeedFailed } else { Why::NeedStopped };
            let mut needers = self.graph.needed_by[i] & self.wanted & !set;
            while needers != 0 {
                let k = take(&mut needers);
                self.services[k].reason = Reason { name, ..Reason::of(why) };
                self.give_up_on(k);
            }
            self.give_up_on(i);
        }
    }

    fn give_up_on(&mut self, i: usize) {
        self.wanted &= !bit(i);
        self.again &= !bit(i);
        self.retry &= !bit(i);
        if self.held & bit(i) != 0 {
            self.held &= !bit(i);
            self.due[i] = 0;
        }
        if self.alive() & bit(i) == 0 {
            self.mark_time(i);
        }
    }

    pub(crate) fn mark_time(&mut self, i: usize) {
        self.services[i].since_ms = self.clock.up_ms;
        self.services[i].since_utc = self.clock.utc;
    }

    /// Something used a port or a channel that a service listens on.
    pub(crate) fn listener_used(&mut self, fact: &Fact) {
        let mut look = self.installed & !self.wanted & !self.failed;
        while look != 0 {
            let i = take(&mut look);
            let service = &self.services[i];
            let hit = match service.rules.listen {
                Listen::Port => {
                    fact.event == Event::PortUsed && service.rules.port as u64 == fact.value
                }
                Listen::Channel => {
                    fact.event == Event::ChannelUsed && service.rules.channel == fact.name
                }
                Listen::Nothing => false,
            };
            if hit && service.start == Start::Used {
                self.launch(i, By::Itself);
                return;
            }
        }
    }

    // ---- Facts about one service ----

    pub(crate) fn service_fact(&mut self, i: usize, fact: &Fact) {
        let signals = self.services[i].rules.ready == Ready::Signal;
        match fact.event {
            Event::Started => {
                self.services[i].task = fact.value;
                if self.starting & bit(i) != 0 {
                    self.confirmed |= bit(i);
                    if !signals {
                        self.is_ready(i);
                    }
                }
            }
            // Only counts once the kernel has confirmed that it runs.
            Event::Ready if signals && self.starting & self.confirmed & bit(i) != 0 => {
                self.is_ready(i);
            }
            Event::Heartbeat if self.running & bit(i) != 0 => self.expect_heartbeat(i),
            Event::NotStarted => {
                self.gone(i, Reason { code: fact.value as u32, ..Reason::of(Why::NotStarted) });
            }
            Event::Ended => {
                let why = match fact.cause {
                    Cause::Exit if fact.value as u32 == 0 => Why::Finished,
                    Cause::Exit => Why::Code,
                    Cause::Crash => Why::Crash,
                    Cause::Memory => Why::Memory,
                    Cause::GpuTime => Why::GpuTime,
                };
                self.gone(i, Reason { code: fact.value as u32, ..Reason::of(why) });
            }
            _ => {}
        }
    }

    fn expect_heartbeat(&mut self, i: usize) {
        let every = self.services[i].rules.heartbeat_ms;
        self.due[i] = if every == 0 { 0 } else { self.clock.up_ms + every };
    }

    fn is_ready(&mut self, i: usize) {
        self.starting &= !bit(i);
        self.confirmed &= !bit(i);
        self.running |= bit(i);
        self.services[i].reason = Reason::NONE;
        self.mark_time(i);
        self.expect_heartbeat(i);
        self.note(Level::Info, i as u32).add(b"Running.");
    }

    /// The program of a service has ended, or never started.
    fn gone(&mut self, i: usize, how: Reason) {
        let it = bit(i);
        let was_asked = self.stopping & it != 0;
        let was_good = self.running & it != 0
            && self.clock.up_ms - self.services[i].since_ms >= self.services[i].rules.window_ms;
        let again = self.again & it != 0;
        let trouble = self.services[i].trouble;
        self.starting &= !it;
        self.running &= !it;
        self.stopping &= !it;
        self.confirmed &= !it;
        self.ending &= !it;
        self.again &= !it;
        self.due[i] = 0;
        self.services[i].trouble = Reason::NONE;
        self.services[i].job = 0;
        self.services[i].task = 0;
        self.mark_time(i);
        if was_good {
            self.services[i].streak = 0;
        }

        if self.wanted & it == 0 {
            self.note(Level::Info, i as u32).add(b"Stopped.");
            return;
        }
        let how = if trouble.why != Why::NotYet { trouble } else { how };
        if again || was_asked && trouble.why == Why::NotYet {
            // We stopped it to start it again, or because something it needs left.
            self.note(Level::Info, i as u32).add(b"Stopped for now. It will start again.");
            return;
        }
        let off = self.disabled & it != 0;
        let rule = if off { Restart::No } else { self.services[i].rules.restart };
        let failed = how.why != Why::Finished;
        if rule == Restart::Always || rule == Restart::OnFailure && failed {
            if let Some(wait) = self.services[i].next_try(self.clock.up_ms) {
                self.services[i].reason = how;
                self.services[i].streak += 1;
                self.held |= it;
                self.retry |= it;
                self.due[i] = self.clock.up_ms + wait;
                self.log_reason(Level::Warning, i, how);
                return;
            }
        } else if !failed {
            self.take_down(it, how);
            self.log_reason(Level::Info, i, how);
            return;
        }
        // It may have run out of restarts with nothing wrong at all.
        self.take_down(it, how);
        self.failed |= it;
        self.log_reason(Level::Error, i, how);
    }

    /// Checks a start that the kernel is about to carry out. If it should no longer
    /// happen, this forgets it and returns false.
    pub(crate) fn confirm_start(&mut self, i: usize, restart: bool) -> bool {
        if self.staying() & !self.disabled & bit(i) == 0 {
            self.stopping |= bit(i);
            self.gone(i, Reason::NONE);
            if restart {
                self.retry |= bit(i) & self.wanted; // Its next start still counts as one.
            }
            return false;
        }
        let service = &mut self.services[i];
        service.starts = service.starts.saturating_add(1);
        if restart {
            // Counted here, so that the limit holds for what the kernel really does.
            service.tries[service.tried as usize % RESTART_MAX] = self.clock.up_ms;
            service.tried += 1;
        }
        true
    }

    fn log_reason(&mut self, level: Level, i: usize, reason: Reason) {
        let mut text = Text::<160>::new();
        self.write_reason(i, &reason, &mut text);
        if self.held & bit(i) != 0 {
            text.add(b" Next try in ");
            text.rough_time(self.due[i] - self.clock.up_ms);
            text.push(b'.');
        } else if self.disabled & bit(i) != 0 {
            text.add(b" It is disabled, so it stays off.");
        } else if self.failed & bit(i) != 0 && self.services[i].rules.restart != Restart::No {
            text.add(b" It was restarted too often, so it stays off.");
        }
        self.note(level, i as u32).add(text.bytes());
    }

    // ---- Time limits ----

    pub(crate) fn services_due(&mut self) {
        let now = self.clock.up_ms;
        let mut i = 0;
        while i < SERVICES {
            if self.due[i] != 0 && self.due[i] <= now {
                self.service_due(i);
            }
            i += 1;
        }
    }

    fn service_due(&mut self, i: usize) {
        let it = bit(i);
        if self.held & it != 0 {
            self.held &= !it;
            self.due[i] = 0;
        } else if self.delayed & it != 0 {
            self.delayed &= !it;
            self.due[i] = 0;
            self.launch(i, By::Itself);
        } else if self.ending & it != 0 {
            let job = self.services[i].job;
            if self.queue.push(Order::EndNow, 0, job, 0) {
                self.due[i] = self.clock.up_ms + END_MS;
                let text = self.note(Level::Error, i as u32);
                text.add(b"The kernel has not ended it yet. Asking again.");
            }
        } else if self.stopping & it != 0 {
            if self.end_now(i) {
                let text = self.note(Level::Warning, i as u32);
                text.add(b"It did not stop in time, so it is being ended.");
            }
        } else if self.alive() & it != 0 {
            // It was too slow to start, or its heartbeat stopped.
            let why = if self.running & it != 0 { Why::NoHeartbeat } else { Why::NotReady };
            if self.end_now(i) {
                self.services[i].trouble = Reason::of(why);
            }
        } else {
            self.due[i] = 0;
        }
    }

    /// Returns false if there is no room for the order yet.
    pub(crate) fn end_now(&mut self, i: usize) -> bool {
        let done = self.queue.push(Order::EndNow, 0, self.services[i].job, 0);
        if done {
            self.is_stopping(i, END_MS);
            self.ending |= bit(i);
        }
        done
    }

    fn is_stopping(&mut self, i: usize, limit: u64) {
        self.starting &= !bit(i);
        self.confirmed &= !bit(i);
        self.running &= !bit(i);
        self.stopping |= bit(i);
        self.due[i] = self.clock.up_ms + limit;
    }

    pub(crate) fn all_ending(&self) -> bool {
        self.alive() & !self.ending == 0 && self.copies_all_ending()
    }

    // ---- Decisions ----

    /// Services that may go on running: wanted, and everything they need is there
    /// to stay as well.
    fn staying(&self) -> Set {
        let mut stay = (self.starting | self.running) & self.wanted & !self.again;
        let mut at = 0;
        // In this order, what a service needs has always been looked at before.
        while at < self.graph.count as usize {
            let i = self.graph.order[at] as usize;
            if self.graph.links[i][NEEDS] & !(stay & self.running) != 0 {
                stay &= !bit(i);
            }
            at += 1;
        }
        stay
    }

    pub(crate) fn settle_services(&mut self) {
        // One that was disabled while it ran may go on, but not start again.
        let never = self.wanted & self.disabled & !self.alive();
        if never != 0 {
            self.take_down(never, Reason::of(Why::Disabled));
        }
        let stay = self.staying();
        let mut leave = (self.starting | self.running) & !stay;
        let going = leave | self.stopping;
        while leave != 0 {
            let i = take(&mut leave);
            // Whatever came after it stops before it.
            if self.graph.followers[i] & going != 0 {
                continue;
            }
            if !self.queue.push(Order::AskStop, 0, self.services[i].job, 0) {
                return; // No room. The next fact brings us back here.
            }
            self.is_stopping(i, self.services[i].about.stop_ms);
        }
        let mut ready = self.wanted & !self.alive() & !self.held;
        while ready != 0 {
            let i = take(&mut ready);
            if self.in_the_way(i, stay) != 0 {
                continue;
            }
            let retry = self.retry & bit(i) != 0;
            let job = self.next_job(i);
            if !self.queue.push(Order::Start, retry as u32, job, 0) {
                return;
            }
            self.job_used();
            self.starting |= bit(i);
            self.retry &= !bit(i);
            let now = self.clock.up_ms;
            let service = &mut self.services[i];
            service.job = job;
            self.due[i] = now + service.rules.start_ms;
            self.mark_time(i);
        }
    }

    /// The services that `i` has to wait for before it can start.
    fn in_the_way(&self, i: usize, stay: Set) -> Set {
        let needs = self.graph.links[i][NEEDS] & !(self.running & stay);
        // Others in `after` only matter while they are on their way up or down.
        let mut busy = (self.wanted | self.alive()) & !(self.running & stay);
        busy &= self.graph.links[i][AFTER];
        // One that failed and waits for its next try is not: that can take hours.
        let mut look = busy & !self.alive();
        while look != 0 {
            let k = take(&mut look);
            if (bit(k) | self.graph.all_needs[k]) & self.held != 0 {
                busy &= !bit(k);
            }
        }
        needs | busy | self.graph.rivals[i] & self.alive()
    }

    // ---- Words for people ----

    /// Writes a sentence about what a service is doing and why.
    pub fn explain<const N: usize>(&self, i: usize, out: &mut Text<N>) {
        let service = &self.services[i];
        let left = self.due[i].saturating_sub(self.clock.up_ms);
        match self.state(i) {
            State::Running => out.add(b"Running."),
            State::Starting if self.confirmed & bit(i) != 0 => {
                out.add(b"Started. It has not said that it is ready yet.");
            }
            State::Starting => out.add(b"The kernel was asked to start it."),
            State::Stopping => {
                out.add(if self.ending & bit(i) != 0 {
                    b"The kernel was asked to end it."
                } else {
                    b"It was asked to stop."
                });
                if self.wanted & bit(i) != 0 {
                    out.add(b" It will start again.");
                }
            }
            State::Stopped => self.write_reason(i, &service.reason, out),
            State::Failed => {
                self.write_reason(i, &service.reason, out);
                if service.tried > 0 {
                    out.add(b" Gave up after ");
                    out.number(service.tried as u64);
                    out.add(b" automatic restarts.");
                }
            }
            State::Waiting if self.delayed & bit(i) != 0 => {
                out.add(b"Its start is delayed. It starts in ");
                out.rough_time(left);
                out.push(b'.');
            }
            State::Waiting if self.held & bit(i) != 0 => {
                self.write_reason(i, &service.reason, out);
                out.add(b" Next try in ");
                out.rough_time(left);
                out.push(b'.');
            }
            State::Waiting => {
                let way = self.in_the_way(i, self.staying());
                if way == 0 {
                    return out.add(b"Waiting for the kernel.");
                }
                let other = way.trailing_zeros() as usize;
                let leaving = (self.graph.rivals[i] | !self.wanted) & bit(other) != 0;
                out.add(b"Waiting for ");
                out.add(self.services[other].about.name.bytes());
                out.add(if leaving { b" to stop." } else { b" to be ready." });
            }
        }
    }

    fn write_reason<const N: usize>(&self, i: usize, reason: &Reason, out: &mut Text<N>) {
        let service = &self.services[i];
        let text: &[u8] = match reason.why {
            Why::NotYet => b"It has not been started.",
            Why::Asked => b"Someone stopped it.",
            Why::Finished => b"It finished by itself.",
            Why::Code => b"It ended with code ",
            Why::Crash => b"It crashed with code ",
            Why::Memory => b"It was ended for using more memory than its limit of ",
            Why::GpuTime => b"It was ended for using more of the GPU than its share of ",
            Why::NotStarted => b"The kernel could not start it. Code ",
            Why::NotReady => b"It was not ready within ",
            Why::NoHeartbeat => b"It gave no sign of life for ",
            Why::NeedStopped => b"It needs another service, which stopped: ",
            Why::NeedFailed => b"It needs another service, which failed: ",
            Why::NeedMissing => b"It needs a service that is not installed: ",
            Why::NeedDisabled => b"It needs a service that is disabled: ",
            Why::Conflict => b"It cannot run together with: ",
            Why::Shutdown => b"The PC is shutting down.",
            Why::TooLong => b"It ran for longer than it may.",
            Why::Disabled => b"It is disabled.",
            Why::NoService => b"Its service could not start.",
        };
        out.add(text);
        match reason.why {
            Why::NotYet | Why::Asked | Why::Finished | Why::Shutdown | Why::TooLong => return,
            Why::Disabled | Why::NoService => return,
            Why::Code | Why::Crash | Why::NotStarted => out.number(reason.code as u64),
            Why::Memory => write_size(service.about.memory_kib, out),
            Why::GpuTime => {
                out.number(service.about.gpu_percent as u64);
                out.push(b'%');
            }
            Why::NotReady => out.rough_time(service.rules.start_ms),
            Why::NoHeartbeat => out.rough_time(service.rules.heartbeat_ms),
            _ => out.add(reason.name.bytes()),
        }
        out.push(b'.');
    }

    /// Finds the service that listens on a channel, so that the kernel can connect
    /// a program to it.
    pub fn listener(&self, channel: &[u8]) -> Option<usize> {
        let mut look = self.installed;
        while look != 0 {
            let i = take(&mut look);
            let rules = &self.services[i].rules;
            if rules.listen == Listen::Channel && same(rules.channel.bytes(), channel) {
                return Some(i);
            }
        }
        None
    }
}
