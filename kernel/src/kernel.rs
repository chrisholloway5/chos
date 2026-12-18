//! The kernel's state, and the step it repeats for ever.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use chos_abi::capability::Issuer;
use chos_abi::ring::sealed::{Receiver, Sealed, Sender};
use chos_abi::ring::{Ring, SLOTS};

use crate::call::reaches_others;
use crate::channel::{ALL_CHANNELS, Channel};
use crate::pages::Pages;
use crate::program::Program;
use crate::random::Run;
use crate::table::Row;
use crate::task::{ALL_TASKS, Task};
use crate::{
    BATCH, CHANNELS, CLEAN_UNITS, GROUPS, GUESTS, Link, MAX_JUMP_US, PAGE_WORDS, PERIOD_US,
    PROGRAMS, ROWS, TASKS, WAITS,
};

/// The two queues between one program and the kernel. Both start as zeros. Both sides use
/// them through [`chos_abi::ring::sealed`].
#[derive(Default)]
#[repr(C)]
pub struct Port {
    pub requests: Ring,
    pub replies: Ring,
}

/// The kernel's ends of a program's two queues. Keep them as long as the kernel runs
/// without a stop.
pub struct Ends<'a> {
    requests: Receiver<'a>,
    replies: Sender<'a>,
}

/// Everything the kernel knows. It contains only numbers, no addresses, so a byte for
/// byte copy is a working copy.
#[repr(C)]
pub struct Kernel {
    pub(crate) issuer: Issuer,
    /// Microseconds since this kernel first started. Never goes back.
    pub(crate) clock: u64,
    /// The outside clock when we last looked.
    last_now: u64,
    pub(crate) period_start: u64,

    // One bit for each program.
    pub(crate) running_programs: u32,
    pub(crate) ending_programs: u32,
    pub(crate) ready_programs: u32,
    /// Used up their time for now.
    pub(crate) paused_programs: u32,
    /// Have requests that wait for something.
    pub(crate) waiting_programs: u32,
    /// Which group of programs this kernel serves. See `group.rs` for what follows.
    pub(crate) group: u32,

    // One bit for each slot.
    pub(crate) free_tasks: u64,
    pub(crate) waiting_tasks: u64,
    pub(crate) free_channels: u64,

    /// Where to start looking for the next program to serve.
    serve_from: u32,
    pub(crate) wake_from: u32,
    clean_turn: u32,
    /// Dead rows, to be cleaned up, in the order they were cancelled. Then a program
    /// that cancels without end cannot keep the others waiting.
    pub(crate) dead: Link,
    pub(crate) dead_last: Link,
    /// The task that is running a piece now.
    pub(crate) piece: Link,
    /// The running programs, as the other groups know them.
    pub(crate) announced: u32,
    /// Rows with a parent in another group, and the one to look at next.
    pub(crate) away_first: Link,
    pub(crate) sweep_from: Link,
    /// Whose mail to read next, and the groups that have sent some.
    pub(crate) mail_from: u32,
    pub(crate) rung: [u64; GROUPS / 64],
    /// The last turn that everybody knows we have finished.
    pub(crate) passed: u64,
    /// The turn that every group must finish before lent memory is free, or zero, and
    /// how many of them have.
    pub(crate) grace: u64,
    pub(crate) grace_from: u64,

    /// Made while asking another group: see `Wait::made`.
    pub(crate) made: u64,

    /// The key of the random numbers, and when something new was last mixed into it.
    pub(crate) key: [u32; 8],
    pub(crate) seeded_at: u64,

    /// How much time each program has had, with less counted for higher priorities.
    pub(crate) program_time: [u64; PROGRAMS],
    pub(crate) program_floor: u64,
    /// How many handles `[giver][receiver]` there are. Guests come after our programs.
    pub(crate) gifts: [[u32; PROGRAMS]; PROGRAMS + GUESTS],

    pub(crate) tasks: [Task; TASKS],
    pub(crate) channels: [Channel; CHANNELS],
    pub(crate) programs: [Program; PROGRAMS],
    pub(crate) rows: [Row; PROGRAMS * ROWS],
    pub(crate) pages: Pages,
}

/// What one step did. Repeating the step needs only this, the time and the requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Served {
    /// Which program had its turn, or `PROGRAMS` if none was running.
    pub program: u32,
    /// How many of its waiting requests were looked at.
    pub polled: u32,
    /// How many new requests were taken.
    pub taken: u32,
}

/// The most replies one turn can give: to requests that waited and to new ones.
pub const MOST_REPLIES: usize = WAITS + BATCH as usize;
const _: () = assert!(MOST_REPLIES <= SLOTS);

/// What [`Kernel::answer`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Answered {
    pub polled: u32,
    pub replies: u32,
}

impl Kernel {
    /// Prepares a kernel in memory that is all zeros.
    ///
    /// `issuer` must hold a boot number this machine has not used before. `pages` is
    /// the size of the pool, whose contents must be zero as well.
    pub fn start(&mut self, issuer: Issuer, pages: usize, now_us: u64) {
        self.start_group(0, issuer, pages, now_us);
    }

    /// The same for one of many groups. Every group gets this many pages, one after the
    /// other in the same pool.
    pub fn start_group(&mut self, group: usize, issuer: Issuer, pages: usize, now_us: u64) {
        self.group = group as u32;
        self.issuer = issuer;
        self.last_now = now_us;
        self.free_tasks = ALL_TASKS;
        self.free_channels = ALL_CHANNELS;
        self.pages.start(pages);
    }

    /// Microseconds since this kernel first started.
    pub fn clock_us(&self) -> u64 {
        self.clock
    }

    /// One turn: lets time pass, answers one program, and cleans up a little.
    pub fn step(
        &mut self,
        run: &mut Run,
        ends: &mut [Ends],
        pool: &[AtomicU64],
        now_us: u64,
    ) -> Served {
        self.set_clock(now_us);
        let program = self.next_to_serve();
        let mut served = Served { program: program as u32, polled: 0, taken: 0 };
        if program < PROGRAMS {
            served = self.serve(run, &mut ends[program], program, WAITS as u32, BATCH);
        }
        self.clean(pool, CLEAN_UNITS);
        served
    }

    /// Looks at the outside clock. It may stand still, go back or jump: ours then
    /// stands still, or moves by a limited amount.
    pub fn set_clock(&mut self, now_us: u64) {
        self.clock += now_us.saturating_sub(self.last_now).min(MAX_JUMP_US);
        self.last_now = now_us;
        if self.clock - self.period_start >= PERIOD_US {
            self.next_period();
        }
    }

    pub(crate) fn deadline(&self, time_limit_us: u64) -> u64 {
        if time_limit_us == 0 { u64::MAX } else { self.clock.saturating_add(time_limit_us) }
    }

    /// Which program has its turn. `PROGRAMS` if none is running.
    pub fn next_to_serve(&mut self) -> usize {
        self.next_to_serve_of(u32::MAX)
    }

    /// Which programs there is something to do for, one bit for each, if these have asked.
    pub fn wanting(&self, asked: u32) -> u32 {
        self.running_programs & (asked | self.waiting_programs)
    }

    /// The same as `next_to_serve`, but only one of these.
    pub fn next_to_serve_of(&mut self, able: u32) -> usize {
        let program = self.likely_next(able);
        if program < PROGRAMS {
            self.serve_from = (program as u32 + 1) % PROGRAMS as u32;
        }
        program
    }

    /// Which of these programs would be next. Changes nothing.
    pub fn likely_next(&self, able: u32) -> usize {
        let able = self.running_programs & able;
        if able == 0 {
            return PROGRAMS;
        }
        let later = able & (u32::MAX << self.serve_from);
        let from = if later != 0 { later } else { able };
        from.trailing_zeros() as usize
    }

    /// Makes the kernel's ends of a program's queues, from where it had got to. Needed
    /// after the kernel was stopped, and after a program started.
    pub fn ends<'a>(&self, port: &'a Port, program: usize) -> Ends<'a> {
        Ends {
            requests: Receiver::new(&port.requests, self.programs[program].taken),
            replies: Sender::new(&port.replies, self.programs[program].sent),
        }
    }

    /// How many requests of a program were taken and how many replies sent so far.
    pub fn positions(&self, program: usize) -> (u64, u64) {
        (self.programs[program].taken, self.programs[program].sent)
    }

    /// How many requests of a program wait for something.
    pub fn waiting(&self, program: usize) -> u32 {
        self.programs[program].waiting
    }

    /// Is there nothing to do until a program asks for something?
    pub fn is_idle(&self) -> bool {
        self.waiting_programs == 0
            && self.ready_programs == 0
            && self.waiting_tasks == 0
            && self.is_clean()
    }

    /// Answers one program through its queues: looks at up to `polls` requests that are
    /// waiting, then takes up to `most` new ones.
    pub fn serve(
        &mut self,
        run: &mut Run,
        ends: &mut Ends,
        program: usize,
        polls: u32,
        most: u32,
    ) -> Served {
        let mut served = Served { program: program as u32, polled: 0, taken: 0 };
        if !self.is_running(program) {
            return served;
        }
        let Ends { requests, replies } = ends;
        let mut room = match replies.room(MOST_REPLIES) {
            Ok(room) => room,
            Err(_) => {
                self.end_program_in(run, program); // It broke its own queue.
                return served;
            }
        };
        // Make sure of room for every reply before touching a request. Then a program
        // that does not read its replies loses nothing, and holds up only itself.
        room = room.min(MOST_REPLIES);
        let polls = polls.min(self.programs[program].waiting);
        let most = (most as usize).min(room.saturating_sub(polls as usize)).min(BATCH as usize);
        let mut letters = [Sealed::EMPTY; BATCH as usize];
        while (served.taken as usize) < most {
            let Some(message) = requests.receive_alone() else { break };
            letters[served.taken as usize].message = message;
            served.taken += 1;
        }
        let mut answers = [Sealed::EMPTY; MOST_REPLIES];
        let letters = &letters[..served.taken as usize];
        let done = self.answer(run, program, polls, letters, &mut answers[..room]);
        served.polled = done.polled;
        for answer in &answers[..done.replies as usize] {
            let _ = replies.send_alone(&answer.message);
        }
        served
    }

    /// The batch entry point, without any queue. First looks at up to `polls` requests of
    /// this program that are waiting, then does the new ones. If more are waiting, the
    /// next call goes on with those. There must be room for a reply to each. The caller
    /// writes the replies to the program's queue and fills in their stamps.
    pub fn answer(
        &mut self,
        run: &mut Run,
        program: usize,
        polls: u32,
        requests: &[Sealed],
        replies: &mut [Sealed],
    ) -> Answered {
        let mut done = Answered { polled: 0, replies: 0 };
        let Program { waiting, look_from, .. } = self.programs[program];
        let mut which = if polls < waiting { look_from } else { 0 };
        while done.polled < polls.min(waiting) && (done.replies as usize) < replies.len() {
            if which >= self.programs[program].waiting {
                which = 0;
            }
            done.polled += 1;
            let reply = &mut replies[done.replies as usize].message;
            if self.poll(run, program, which as usize, reply) {
                done.replies += 1; // Those behind it have moved up.
            } else {
                which += 1;
            }
        }
        self.programs[program].look_from = which;
        let mut reaches = false;
        for request in requests {
            let Some(reply) = replies.get_mut(done.replies as usize) else { break };
            reaches |= reaches_others(request.message.code);
            if self.submit(run, program, &request.message, &mut reply.message) {
                done.replies += 1;
            }
        }
        self.programs[program].taken += requests.len() as u64;
        self.programs[program].sent += done.replies as u64;
        if reaches {
            // Whoever notices one of these calls must also see what was written before it.
            fence(Ordering::AcqRel);
        }
        done
    }

    /// Does up to `units` small pieces of clean-up. With an empty `pool`, someone else
    /// must do the zeroing: see `dirty`.
    pub fn clean(&mut self, pool: &[AtomicU64], units: u32) {
        let mut done = 0;
        while done < units && !self.is_clean() {
            done += 1;
            // Take turns, so that no kind of clean-up holds up the others.
            for _ in 0..3 {
                let job = self.clean_turn;
                self.clean_turn = (job + 1) % 3;
                if job == 0 && self.dead != 0 {
                    self.clean_row();
                    break;
                }
                if job == 1 && self.ending_programs != 0 {
                    self.clean_program();
                    break;
                }
                if job == 2 && self.pages.dirty_first != 0 && !pool.is_empty() {
                    self.clean_page(pool);
                    break;
                }
            }
        }
    }

    /// Is there nothing left to clean up?
    pub fn is_clean(&self) -> bool {
        self.dead == 0
            && self.ending_programs == 0
            && self.pages.dirty_first == 0
            && self.pages.held_first == 0
    }

    /// Words of memory a pool of this many pages needs.
    pub const fn pool_words(pages: usize) -> usize {
        pages * PAGE_WORDS
    }
}
