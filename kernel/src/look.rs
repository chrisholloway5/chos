//! When to look at a request that waits.
//!
//! One look costs nearly as much as a new request, and most programs wait for something
//! nearly always. So nobody looks at all of them in every turn. Whoever changes something
//! says so here, and only the requests that waited for it are looked at again.
//!
//! Two things are not announced: what happens in other groups, and the end of a time
//! limit. For these, every request has a time for its next look. That also makes sure
//! that a mistake here can only make an answer late, never lose it.

use chos_abi::call::Call;

use crate::kernel::{Kernel, first_after};
use crate::program::{ASKED, NEW};
use crate::table::{Kind, index_of, is_away, is_kind};
use crate::{CHANNELS, PROGRAMS, ROWS, TASKS};

/// If nobody will tell us, look again after an eighth of the time it has waited so far,
/// within these limits. So this adds little to any wait, and long ones cost little.
const SOONEST_US: u64 = 2;
const LATEST_US: u64 = 1000;

/// Both ends of every channel, then the tasks.
pub(crate) const WATCHED: usize = 2 * CHANNELS + TASKS;

/// The place of something of this group in `Kernel::watchers`.
fn place(object: u64) -> Option<usize> {
    if is_away(object) {
        None
    } else if is_kind(object, Kind::Channel) {
        Some(index_of(object) % (2 * CHANNELS))
    } else if is_kind(object, Kind::Task) {
        Some(2 * CHANNELS + index_of(object) % TASKS)
    } else {
        None
    }
}

impl Kernel {
    /// Which of a program's waiting requests should be looked at now, one bit for each.
    pub fn due(&self, program: usize) -> u32 {
        self.programs[program].due
    }

    pub(crate) fn mark(&mut self, program: usize, which: usize) {
        self.programs[program].due |= 1 << which;
        self.due_programs |= 1 << program;
    }

    /// Takes one request off the list, because it is looked at now.
    pub(crate) fn unmark(&mut self, program: usize, which: usize) {
        let found = &mut self.programs[program];
        found.due &= !(1 << which);
        if found.due == 0 {
            self.due_programs &= !(1 << program);
        }
    }

    /// This request goes on waiting. Decides when to look at it again.
    pub(crate) fn rest(&mut self, program: usize, which: usize) {
        let clock = self.clock;
        let found = &mut self.programs[program];
        let wait = &mut found.waits[which];
        let place = place(wait.object);
        // Somebody will tell us about things of this group, the inbox and new randomness.
        let pause = if place.is_some() || wait.request.handle == 0 {
            LATEST_US
        } else {
            ((clock - wait.since) / 8).clamp(SOONEST_US, LATEST_US)
        };
        wait.look_at = wait.deadline.min(clock + pause);
        if wait.look_at <= clock {
            self.mark(program, which); // Its time ran out while another group had it.
            return;
        }
        found.look_at = found.look_at.min(wait.look_at);
        self.look_at = self.look_at.min(wait.look_at);
        if let Some(place) = place {
            self.watchers[place] |= 1 << program;
        }
    }

    /// Something has changed about this end of a channel, or this task.
    pub(crate) fn tell(&mut self, object: u64) {
        let Some(place) = place(object) else { return };
        let mut programs = self.watchers[place];
        if programs == 0 {
            return;
        }
        // Whoever goes on waiting will be added again.
        self.watchers[place] = 0;
        while programs != 0 {
            let program = programs.trailing_zeros() as usize;
            programs &= programs - 1;
            for which in 0..self.programs[program].waiting as usize {
                if self.programs[program].waits[which].object == object {
                    self.mark(program, which);
                }
            }
        }
    }

    /// There is a new notice in the inbox of this program.
    pub(crate) fn tell_inbox(&mut self, program: usize) {
        if self.waiting_programs >> program & 1 != 0 {
            for which in 0..self.programs[program].waiting as usize {
                if self.programs[program].waits[which].request.handle == 0 {
                    self.mark(program, which);
                }
            }
        }
        self.look_at_tasks();
    }

    /// The row `id` was cancelled, which was a handle to `object`.
    pub(crate) fn tell_cancelled(&mut self, id: usize, object: u64) {
        let program = id / ROWS;
        if self.waiting_programs >> program & 1 != 0 {
            for which in 0..self.programs[program].waiting as usize {
                let handle = self.programs[program].waits[which].request.handle;
                if handle != 0 && handle as u32 as usize == id % ROWS {
                    self.mark(program, which);
                }
            }
        }
        if is_kind(object, Kind::Channel) {
            // Perhaps that closes it for the other end.
            self.tell(object);
            self.tell(object ^ 1);
        }
    }

    /// There is new randomness.
    pub(crate) fn tell_seeded(&mut self) {
        let mut programs = self.waiting_programs;
        while programs != 0 {
            let program = programs.trailing_zeros() as usize;
            programs &= programs - 1;
            for which in 0..self.programs[program].waiting as usize {
                let code = self.programs[program].waits[which].request.code;
                if code == Call::Random as u32 {
                    self.mark(program, which);
                }
            }
        }
    }

    /// The request that was at `which` has its answer and is gone. Those behind it have
    /// moved up, and the first one for the same thing may be next. But not if this one had to
    /// wait until its time was up: then there is nothing for that one either.
    pub(crate) fn moved_up(
        &mut self,
        program: usize,
        which: usize,
        code: u32,
        object: u64,
        in_vain: bool,
    ) {
        let found = &mut self.programs[program];
        let before = (1 << which) - 1;
        found.due = found.due & before | found.due >> 1 & !before;
        if found.due == 0 {
            self.due_programs &= !(1 << program);
        }
        if in_vain {
            return;
        }
        for next in which..self.programs[program].waiting as usize {
            let wait = &self.programs[program].waits[next];
            if wait.request.code == code && wait.object == object && wait.state == NEW {
                self.mark(program, next);
                return;
            }
        }
    }

    /// This task has begun to wait.
    pub(crate) fn rest_task(&mut self, index: usize) {
        self.due_tasks |= 1 << index;
        let deadline = self.tasks[index].deadline.max(self.clock);
        self.look_at = self.look_at.min(deadline).min(self.clock + LATEST_US);
    }

    /// All waiting tasks should be looked at, one after the other.
    pub(crate) fn look_at_tasks(&mut self) {
        self.due_tasks = self.waiting_tasks;
    }

    /// Finds the requests and tasks whose time for a look has come. Many may come at once,
    /// so each call looks at the requests of only one program, and the next call goes on.
    pub(crate) fn mark_late(&mut self) {
        let clock = self.clock;
        self.look_at_tasks();
        let mut next = if self.waiting_tasks != 0 { clock + LATEST_US } else { u64::MAX };
        let mut tasks = self.waiting_tasks;
        while tasks != 0 {
            let deadline = self.tasks[tasks.trailing_zeros() as usize].deadline;
            tasks &= tasks - 1;
            if deadline > clock {
                next = next.min(deadline);
            }
        }
        // Without any branch, so that a GPU asks for all of these numbers at once. Whoever
        // does not wait has nothing here that is due.
        let mut late = 0;
        for (program, found) in self.programs.iter().enumerate() {
            let is_late = found.look_at <= clock;
            late |= (is_late as u32) << program;
            next = next.min(if is_late { u64::MAX } else { found.look_at });
        }
        late &= self.waiting_programs;
        if late != 0 {
            let program = first_after(late, self.late_from);
            self.late_from = (program as u32 + 1) % PROGRAMS as u32;
            let soonest = self.mark_late_of(program);
            // If others are late as well, go on in the next turn.
            next = if late & (late - 1) != 0 { clock } else { next.min(soonest) };
        }
        self.look_at = next;
    }

    /// The same for one program. Returns when it must be looked at again.
    fn mark_late_of(&mut self, program: usize) -> u64 {
        let found = &mut self.programs[program];
        let (mut due, mut soonest) = (found.due, u64::MAX);
        for (which, wait) in found.waits.iter().enumerate() {
            let rests = which as u32 >= found.waiting || wait.state == ASKED;
            let look_at = if rests { u64::MAX } else { wait.look_at };
            let is_due = look_at <= self.clock;
            due |= (is_due as u32) << which;
            soonest = soonest.min(if is_due { u64::MAX } else { look_at });
        }
        found.due = due;
        found.look_at = soonest;
        if due != 0 {
            self.due_programs |= 1 << program;
        }
        soonest
    }
}
