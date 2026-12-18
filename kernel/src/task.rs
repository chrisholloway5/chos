//! The scheduler. It decides which task may run next, in pieces of about 20 us.
//!
//! Nothing can interrupt a piece, so a task has to stop by itself. All time is
//! charged, also when a piece ran too long. First a program is chosen and then one of
//! its tasks, so starting many tasks does not get a program more time.
//!
//! The kernel does not run code yet. It says what should run, and whoever runs it
//! reports back how long that took.

use chos_abi::call::Status;
use chos_abi::capability::Rights;

use crate::channel::Ready;
use crate::kernel::Kernel;
use crate::table::{Kind, index_of, is_away, is_kind, object};
use crate::{Link, PERIOD_US, PROGRAMS, TASKS, at, link};

pub const LEVELS: usize = 4;
/// How long a piece should take at most.
pub const PIECE_US: u64 = 20;
/// The least a piece is charged. A turn that runs an empty piece takes the GPU about
/// 2 us, so without this, tiny pieces would take the machine for nothing.
pub const LEAST_US: u64 = 5;
/// The exit code of a task that was stopped from outside, for example because the
/// memory with its code was taken away.
pub const STOPPED: u64 = u64::MAX;

pub(crate) const ALL_TASKS: u64 = u64::MAX >> (64 - TASKS);

pub(crate) const READY: u32 = 1;
pub(crate) const RUNNING: u32 = 2;
pub(crate) const WAITING: u32 = 3;
pub(crate) const ENDED: u32 = 4;

/// Tasks of one program and one level, in the order they get their turn.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Queue {
    pub first: Link,
    pub last: Link,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Task {
    /// Zero if this slot is free.
    pub state: u32,
    pub program: u32,
    pub level: u32,
    pub next: Link,
    pub prev: Link,
    /// Set while a piece runs, if the task must end after it.
    pub stop: u32,
    /// Set while a piece runs, if nobody holds the task any more.
    pub orphan: u32,
    /// The handle to the memory its code is in.
    pub code_row: Link,
    pub code_generation: u32,
    _pad: u32,
    /// Where its code starts, in bytes from the start of the pool.
    pub code: u64,
    pub argument: u64,
    pub exit_code: u64,
    pub time_used: u64,
    pub wait_handle: u64,
    pub deadline: u64,
}

/// One piece of work, to be run now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Piece {
    pub task: u32,
    pub program: u32,
    /// Where the code starts, in bytes from the start of the pool.
    pub code: u64,
    pub argument: u64,
}

/// How a piece ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// There is more to do.
    More,
    /// Finished, with this exit code.
    Done(u64),
    /// Nothing to do until this channel has a message. Zero means the inbox.
    Wait { handle: u64, time_limit_us: u64 },
}

impl Kernel {
    /// Adds a task, ready to run. `code` is the row of the memory its code is in.
    pub(crate) fn add_task(
        &mut self,
        program: usize,
        code: usize,
        position: u64,
        argument: u64,
        level: u32,
    ) -> Result<usize, Status> {
        let owner = &mut self.programs[program];
        if owner.tasks_held >= owner.limits.tasks || self.free_tasks == 0 {
            return Err(Status::NoSpace);
        }
        owner.tasks_held += 1;
        let index = self.free_tasks.trailing_zeros() as usize;
        self.free_tasks &= !(1 << index);
        self.tasks[index] = Task {
            state: READY,
            program: program as u32,
            level,
            next: 0,
            prev: 0,
            stop: 0,
            orphan: 0,
            code_row: link(code),
            code_generation: self.rows[code].cap.generation,
            _pad: 0,
            code: position,
            argument,
            exit_code: 0,
            time_used: 0,
            wait_handle: 0,
            deadline: 0,
        };
        self.queue_task(index);
        Ok(index)
    }

    /// Puts a ready task at the back of its queue.
    fn queue_task(&mut self, index: usize) {
        let task = &mut self.tasks[index];
        let (program, level) = (task.program as usize, task.level as usize);
        let owner = &mut self.programs[program];
        let last = owner.levels[level].last;
        task.state = READY;
        task.next = 0;
        task.prev = last;
        owner.levels[level].last = link(index);
        if last != 0 {
            self.tasks[at(last)].next = link(index);
        } else {
            owner.levels[level].first = link(index);
            // Time that went by with nothing to run is not saved up.
            owner.level_time[level] = owner.level_time[level].max(owner.level_floor);
            owner.ready_levels |= 1 << level;
        }
        if self.ready_programs >> program & 1 == 0 {
            self.ready_programs |= 1 << program;
            self.program_time[program] = self.program_time[program].max(self.program_floor);
        }
    }

    fn unqueue_task(&mut self, index: usize) {
        let Task { next, prev, program, level, .. } = self.tasks[index];
        let (program, level) = (program as usize, level as usize);
        let owner = &mut self.programs[program];
        if next != 0 {
            self.tasks[at(next)].prev = prev;
        } else {
            owner.levels[level].last = prev;
        }
        if prev != 0 {
            self.tasks[at(prev)].next = next;
        } else {
            owner.levels[level].first = next;
        }
        if owner.levels[level].first == 0 {
            owner.ready_levels &= !(1 << level);
            if owner.ready_levels == 0 {
                self.ready_programs &= !(1 << program);
            }
        }
    }

    /// Ends a task. If a piece of it is running now, it ends after that piece.
    pub(crate) fn end_task(&mut self, index: usize, exit_code: u64) {
        let state = self.tasks[index].state;
        if state == RUNNING {
            if self.tasks[index].stop == 0 {
                self.tasks[index].stop = 1;
                self.tasks[index].exit_code = exit_code;
            }
            return;
        }
        if state == READY {
            self.unqueue_task(index);
        } else if state == WAITING {
            self.waiting_tasks &= !(1 << index);
        } else {
            return; // It has already ended.
        }
        self.tasks[index].state = ENDED;
        self.tasks[index].exit_code = exit_code;
        self.tell(object(Kind::Task, index));
    }

    /// Frees the slot of a task that nobody can reach any more.
    pub(crate) fn free_task(&mut self, index: usize) {
        if self.tasks[index].state == RUNNING {
            self.tasks[index].orphan = 1; // After this piece.
            return;
        }
        self.end_task(index, STOPPED);
        let program = self.tasks[index].program as usize;
        self.tasks[index].state = 0;
        self.free_tasks |= 1 << index;
        self.programs[program].tasks_held -= 1;
    }

    /// Chooses the next piece to run. Follow it with `piece_done`.
    ///
    /// `None` means nothing is ready now. Ask again after the next step.
    pub fn next_piece(&mut self) -> Option<Piece> {
        if self.piece != 0 {
            return None; // One at a time.
        }
        self.wake_one();
        // Tasks whose code was taken away must not cost the others their turn. Each one
        // ends here, so this ends too.
        loop {
            let index = self.choose_task()?;
            let Task { program, code_row, code_generation, code, argument, .. } = self.tasks[index];
            if !self.row_is_live(code_row, code_generation) || !self.chain_is_live(at(code_row)) {
                self.end_task(index, STOPPED);
                continue;
            }
            self.unqueue_task(index);
            self.tasks[index].state = RUNNING;
            self.piece = link(index);
            return Some(Piece { task: index as u32, program, code, argument });
        }
    }

    /// Puts the piece from `next_piece` back, as if it had not been chosen.
    pub(crate) fn put_back(&mut self) {
        if self.piece != 0 {
            let index = at(self.piece);
            self.piece = 0;
            self.queue_task(index);
        }
    }

    /// The program that has had the least time, then its level that has, then the task
    /// at the front.
    fn choose_task(&mut self) -> Option<usize> {
        let mut others = self.ready_programs & !self.paused_programs;
        if others == 0 {
            return None;
        }
        let mut program = others.trailing_zeros() as usize;
        others &= others - 1;
        while others != 0 {
            let other = others.trailing_zeros() as usize;
            others &= others - 1;
            if self.program_time[other] < self.program_time[program] {
                program = other;
            }
        }
        self.program_floor = self.program_floor.max(self.program_time[program]);
        let owner = &mut self.programs[program];
        let mut level = owner.ready_levels.trailing_zeros() as usize;
        for other in level + 1..LEVELS {
            let ready = owner.ready_levels >> other & 1 != 0;
            if ready && owner.level_time[other] < owner.level_time[level] {
                level = other;
            }
        }
        owner.level_floor = owner.level_floor.max(owner.level_time[level]);
        Some(at(owner.levels[level].first))
    }

    /// Reports that the piece from `next_piece` has stopped, and how long it took.
    pub fn piece_done(&mut self, used_us: u64, outcome: &Outcome) {
        if self.piece == 0 {
            return;
        }
        let index = at(self.piece);
        self.piece = 0;
        let Task { program, level, stop, orphan, .. } = self.tasks[index];
        let program = program as usize;
        self.tasks[index].time_used += used_us;
        self.worked(used_us);

        let owner = &mut self.programs[program];
        owner.overruns += (used_us > PIECE_US) as u64;
        let charge = used_us.max(LEAST_US);
        owner.time_used += charge;
        let top = LEVELS as u32 - 1;
        owner.level_time[level as usize] += charge << (top - level);
        self.program_time[program] += charge << (top - owner.limits.priority);
        self.set_paused(program);

        self.tasks[index].state = WAITING;
        self.waiting_tasks |= 1 << index;
        if orphan != 0 {
            self.free_task(index);
        } else if stop != 0 {
            self.end_task(index, self.tasks[index].exit_code);
        } else if !self.is_running(program) {
            self.end_task(index, STOPPED);
        } else {
            match *outcome {
                Outcome::More => self.wake(index),
                Outcome::Done(exit_code) => self.end_task(index, exit_code),
                Outcome::Wait { handle, time_limit_us } => {
                    self.tasks[index].wait_handle = handle;
                    self.tasks[index].deadline = self.deadline(time_limit_us);
                    self.rest_task(index);
                }
            }
        }
    }

    fn wake(&mut self, index: usize) {
        self.waiting_tasks &= !(1 << index);
        self.queue_task(index);
    }

    /// The waiting task that `wake_one` looks at next.
    pub(crate) fn next_to_wake(&self) -> Option<usize> {
        let due = self.waiting_tasks & self.due_tasks;
        let later = due & (u64::MAX << self.wake_from);
        let from = if later != 0 { later } else { due };
        if from == 0 { None } else { Some(from.trailing_zeros() as usize) }
    }

    /// Looks at one waiting task that is due, a different one each time. It wakes up if
    /// there is something to read, if that can never happen, or if its time is up.
    fn wake_one(&mut self) {
        let Some(index) = self.next_to_wake() else { return };
        self.wake_from = (index as u32 + 1) % TASKS as u32;
        self.due_tasks &= !(1 << index);
        let Task { program, wait_handle, deadline, .. } = self.tasks[index];
        if !self.is_running(program as usize) {
            return; // Clean-up will end it.
        }
        let ready = self.can_wake(program as usize, wait_handle);
        if ready != Ok(Ready::NotYet) || self.clock >= deadline {
            self.wake(index);
        }
    }

    pub(crate) fn can_wake(&self, program: usize, handle: u64) -> Result<Ready, Status> {
        if handle == 0 {
            return Ok(if self.has_unseen(program) { Ready::Yes } else { Ready::NotYet });
        }
        let row = self.lookup(program, handle)?;
        let cap = &self.rows[row].cap;
        // A channel in another group cannot be watched from here, so do not sleep on it.
        let is_ours = is_kind(cap.object, Kind::Channel) && !is_away(cap.object);
        if !is_ours || !cap.rights.includes(Rights::READ) {
            return Err(Status::NotAllowed);
        }
        self.can_receive(index_of(cap.object))
    }

    /// Pauses a program that has used up its time, or lets it go on.
    pub(crate) fn set_paused(&mut self, program: usize) {
        let found = &self.programs[program];
        if found.time_used >= found.limits.time_us {
            self.paused_programs |= 1 << program;
        } else if self.paused_programs >> program & 1 != 0 {
            self.paused_programs &= !(1 << program);
            // It does not get back the turns it missed.
            self.program_time[program] = self.program_time[program].max(self.program_floor);
        }
    }

    /// Starts the next stretch of time. Whoever took too much still owes it.
    pub(crate) fn next_period(&mut self) {
        let periods = (self.clock - self.period_start) / PERIOD_US;
        self.work_before = self.work / periods;
        self.work = 0;
        self.period_start += periods * PERIOD_US;
        for program in 0..PROGRAMS {
            let found = &mut self.programs[program];
            let allowed = found.limits.time_us.saturating_mul(periods);
            found.time_used = found.time_used.saturating_sub(allowed);
            self.set_paused(program);
        }
    }
}
