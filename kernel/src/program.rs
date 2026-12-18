//! What the kernel remembers about each program, and how programs start and end.
//!
//! There is no system call for this yet: the loader, or a service it trusts, does it.

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Rights};
use chos_abi::message::{Message, WORDS};

use crate::kernel::Kernel;
use crate::table::{Kind, LIVE, Origin, object};
use crate::task::{LEVELS, Queue};
use crate::{CHANNELS, GUESTS, LOG_LINES, Link, OWN_ROWS, PROGRAMS, ROWS, TASKS, WAITS, at, link};

/// What a program may use. Tasks and channels are set aside when it starts, so no
/// program can take another's share of those tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Limits {
    /// Handles it makes by itself. At most [`OWN_ROWS`].
    pub handles: u32,
    pub pages: u32,
    pub tasks: u32,
    pub channels: u32,
    /// Requests waiting for something. At most [`WAITS`].
    pub waits: u32,
    /// 0 (least) to 3 (most). Each step up gets twice the time when all are busy.
    pub priority: u32,
    /// Time for its tasks in each [`crate::PERIOD_US`].
    pub time_us: u64,
}

/// No program here. It must be zero, so that empty memory means no programs.
pub(crate) const NONE: u32 = 0;
pub(crate) const RUNNING: u32 = 1;
/// Ended. Its things stopped working at once and are being cleaned up.
pub(crate) const ENDING: u32 = 2;

/// A request that has been seen, and its answer once there is one.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Past {
    pub request: [u64; WORDS],
    pub code: u32,
    pub answered: u32,
    pub handle: u64,
    pub args: [u64; 3],
}

/// A request that cannot be finished yet.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Wait {
    pub request: Message,
    pub deadline: u64,
    /// When it came, and when it should be looked at again.
    pub since: u64,
    pub look_at: u64,
    /// What it waits for. Later requests for the same thing may not overtake it.
    pub object: u64,
    /// Which of the program's requests this was, counted from zero.
    pub number: u64,
    /// [`NEW`], [`ASKED`] or [`ANSWERED`].
    pub state: u32,
    /// The answer from another group.
    pub code: u32,
    pub args: [u64; 3],
    /// What was made for this request and may have to be undone: generation and row.
    pub made: u64,
}

/// Waits for something here.
pub(crate) const NEW: u32 = 0;
/// Another group has been asked, and will answer.
pub(crate) const ASKED: u32 = 1;
/// It has answered.
pub(crate) const ANSWERED: u32 = 2;

#[repr(C)]
pub(crate) struct Program {
    pub state: u32,
    pub own_rows: u32,
    /// Every row in use or waiting for clean-up, whoever made it.
    pub rows_held: u32,
    /// Rows that ran out of generation numbers.
    pub rows_retired: u32,
    /// Rows below this have been used at least once.
    pub rows_touched: u32,
    pub free_row: Link,
    /// The handle to itself, from which introductions are copied.
    pub itself: Link,
    /// How far clean-up has got in an ending program's table.
    pub swept: u32,
    pub pages_held: u32,
    pub tasks_held: u32,
    pub channels_held: u32,
    pub waiting: u32,
    /// Bit `n` is set if level `n` has a task that is ready.
    pub ready_levels: u32,
    /// The generation `itself` had.
    pub itself_generation: u32,
    /// Questions to other groups that have no answer yet. They outlive the program.
    pub asked: u32,
    /// Which due request to look at first, if there is no time for all.
    pub look_from: u32,
    /// Those that should be looked at now, one bit for each: see `look.rs`.
    pub due: u32,
    /// How many programs have had this number.
    pub starts: u32,
    /// Programs of other groups, by number, that have gifts here. Says nothing if
    /// there are no gifts from it left.
    pub guests: [u32; GUESTS],
    pub limits: Limits,
    /// Handles given to this program that it has not heard about yet.
    pub unseen: [u64; ROWS / 64],
    pub unseen_from: u64,
    /// The key of both its queues, which only it and the kernel know.
    pub key: u64,
    /// Queue positions.
    pub taken: u64,
    pub sent: u64,
    /// How many different requests have been seen, and the id of the newest.
    pub requests: u64,
    pub last_id: u64,
    /// When one of its waiting requests should be looked at again.
    pub look_at: u64,
    pub log_count: u64,
    /// Time its tasks took in this period, plus what it still owes.
    pub time_used: u64,
    /// Pieces that ran longer than they should.
    pub overruns: u64,
    pub levels: [Queue; LEVELS],
    /// How much time each level has had, with less counted for higher ones.
    pub level_time: [u64; LEVELS],
    pub level_floor: u64,
    pub waits: [Wait; WAITS],
}

impl Kernel {
    pub fn is_running(&self, program: usize) -> bool {
        self.running_programs >> program & 1 != 0
    }

    /// How many programs are running.
    pub fn running(&self) -> u32 {
        self.running_programs.count_ones()
    }

    /// Can this number be used for a new program? Not while the last one that had it is
    /// still being cleaned up.
    pub fn is_free(&self, program: usize) -> bool {
        self.programs[program].state == NONE
    }

    /// Starts a program with a new, empty queue and one handle, to itself, so that it
    /// can be introduced to others. Returns its number, or `None` if there is no room.
    ///
    /// Follow it with [`Kernel::open`], or its `Port` must be all zeros. Else it would be
    /// taken to have sent what the last program with that number left there.
    pub fn start_program(&mut self, limits: &Limits) -> Option<usize> {
        let sane = limits.handles as usize <= OWN_ROWS
            && limits.waits as usize <= WAITS
            && limits.priority < LEVELS as u32
            && limits.tasks as usize <= TASKS
            && limits.channels as usize <= CHANNELS;
        if !sane {
            return None;
        }
        let (mut tasks, mut channels) = (limits.tasks, limits.channels);
        let mut free = PROGRAMS;
        for program in 0..PROGRAMS {
            let found = &self.programs[program];
            if found.state != NONE {
                tasks += found.limits.tasks;
                channels += found.limits.channels;
            } else if free == PROGRAMS {
                free = program;
            }
        }
        if free == PROGRAMS || tasks as usize > TASKS || channels as usize > CHANNELS {
            return None;
        }

        self.program_time[free] = self.program_floor;
        let program = &mut self.programs[free];
        program.state = RUNNING;
        program.limits = *limits;
        program.starts += 1;
        program.waiting = 0;
        program.look_from = 0;
        program.due = 0;
        program.look_at = u64::MAX;
        program.key = 0;
        program.ready_levels = 0;
        program.unseen = [0; ROWS / 64];
        program.unseen_from = 0;
        program.taken = 0;
        program.sent = 0;
        program.requests = 0;
        program.last_id = 0;
        program.log_count = 0;
        program.time_used = 0;
        program.overruns = 0;
        program.levels = [Queue { first: 0, last: 0 }; LEVELS];
        program.level_time = [0; LEVELS];
        program.level_floor = 0;
        self.running_programs |= 1 << free;
        self.still_asking |= 1 << free; // It gets its first turn when it is due.
        self.set_paused(free);

        // Marked as a gift from itself, so that it shows up in the inbox. Cancelling it
        // takes it back from everyone and stops new introductions.
        let itself = Capability {
            issuer: self.issuer,
            object: object(Kind::Program, free),
            start: 0,
            length: 0,
            generation: 0,
            rights: Rights::WRITE.or(Rights::SHARE).or(Rights::REVOKE),
        };
        let origin = Origin { program: free, giver: link(free), parent: 0, label: 0 };
        match self.new_row(&origin, &itself) {
            Ok(row) => {
                self.programs[free].itself = link(row);
                self.programs[free].itself_generation = self.rows[row].cap.generation;
                Some(free)
            }
            Err(_) => {
                self.end_program(free); // Only if every row has been retired.
                None
            }
        }
    }

    /// Gives `to` a handle to the program `about`, so that it can open a channel to it
    /// or give it handles.
    pub fn introduce(&mut self, about: usize, to: usize, label: u64) -> Result<(), Status> {
        if about == to || !self.is_running(about) || !self.is_running(to) {
            return Err(Status::BadArgument);
        }
        let Program { itself: parent, itself_generation, .. } = self.programs[about];
        if !self.row_is_live(parent, itself_generation) {
            return Err(Status::StaleHandle); // It does not want to be found.
        }
        let cap = self.rows[at(parent)].cap;
        self.new_row(&Origin { program: to, giver: link(about), parent, label }, &cap)?;
        Ok(())
    }

    /// Ends a program, at any moment. Everything it had, and everything it had given
    /// away, stops working at once. Clean-up follows in small steps.
    pub fn end_program(&mut self, program: usize) {
        if !self.is_running(program) {
            return;
        }
        self.running_programs &= !(1 << program);
        self.ready_programs &= !(1 << program);
        self.waiting_programs &= !(1 << program);
        self.due_programs &= !(1 << program);
        self.ending_programs |= 1 << program;
        let ended = &mut self.programs[program];
        ended.state = ENDING;
        ended.waiting = 0;
        ended.due = 0;
        ended.swept = 0;
        self.look_at_tasks();
    }

    /// One small piece of clean-up after ended programs. Returns false if there is nothing
    /// to do until something else has been cleaned up.
    pub(crate) fn clean_program(&mut self) -> bool {
        // The lowest first. Nothing new is added to an ended program, so each of them
        // gets done. One that waits for another group does not hold up the others.
        let mut left = self.ending_programs;
        while left != 0 {
            let program = left.trailing_zeros() as usize;
            left &= left - 1;
            let ended = &mut self.programs[program];
            if ended.swept < ended.rows_touched {
                let row = program * ROWS + ended.swept as usize;
                ended.swept += 1;
                if self.rows[row].state == LIVE {
                    self.kill(row);
                }
                return true;
            }
            let empty = ended.rows_held == 0
                && ended.pages_held == 0
                && ended.tasks_held == 0
                && ended.channels_held == 0
                && ended.asked == 0;
            if empty {
                ended.state = NONE;
                self.ending_programs &= !(1 << program);
                return true;
            }
        }
        false
    }

    /// A line from a program's log, `age` 0 being the newest: when it was written, and
    /// 24 bytes of text. The program chose the text, so check it before showing it.
    pub fn log_line(&self, program: usize, age: usize) -> Option<(u64, [u64; 3])> {
        let found = &self.programs[program];
        if age >= LOG_LINES || age as u64 >= found.log_count {
            return None;
        }
        let [time, a, b, c] = self.log[program][(found.log_count as usize - 1 - age) % LOG_LINES];
        Some((time, [a, b, c]))
    }
}
