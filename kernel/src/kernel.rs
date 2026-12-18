//! The kernel's state, and the step it repeats for ever.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use chos_abi::capability::Issuer;
use chos_abi::ring::sealed::{Receiver, Sealed, Sender};
use chos_abi::ring::{Ring, SLOTS};

use crate::call::reaches_others;
use crate::channel::{ALL_CHANNELS, Channel};
use crate::home::{Far, Logs, Pasts, Rows};
use crate::look::WATCHED;
use crate::pages::Pages;
use crate::program::Program;
use crate::random::Run;
use crate::task::{ALL_TASKS, Task};
use crate::{
    BATCH, CHANNELS, CLEAN_UNITS, GROUPS, GUESTS, Link, MAX_JUMP_US, PAGE_WORDS, PERIOD_US,
    PROGRAMS, TASKS, WAITS,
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

/// Everything the kernel knows, together with its big tables: see [`crate::Home`].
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
    /// Have some that should be looked at now: see `look.rs`.
    pub(crate) due_programs: u32,
    /// Which group of programs this kernel serves. See `group.rs` for what follows.
    pub(crate) group: u32,
    /// The program whose old requests `mark_late` looks at next.
    pub(crate) late_from: u32,
    /// The run that ended last, or zero while one goes on.
    pub(crate) left: u64,
    /// How much was done in this period and in the one before, in us. See `place.rs`.
    pub(crate) work: u64,
    pub(crate) work_before: u64,

    // One bit for each slot.
    pub(crate) free_tasks: u64,
    pub(crate) waiting_tasks: u64,
    /// Waiting tasks that should be looked at.
    pub(crate) due_tasks: u64,
    pub(crate) free_channels: u64,
    /// Channels whose far end is in another group.
    pub(crate) far_channels: u64,
    /// When something should be looked at again although nobody told us to.
    pub(crate) look_at: u64,
    /// Which programs wait for each end of a channel and each task, one bit for each.
    pub(crate) watchers: [u32; WATCHED],

    /// Where to start looking for the next program to serve.
    serve_from: u32,
    /// Programs to serve before the others. Newcomers wait until all of these had their
    /// turn, one bit for each.
    early: u32,
    /// Programs that still asked for something after their last turn, one bit for each.
    pub(crate) still_asking: u32,
    pub(crate) wake_from: u32,
    clean_turn: u16,
    /// How many early turns there were since the last regular one.
    hurried: u16,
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
    pub(crate) pages: Pages,

    // The big tables are in this kernel's `Home`.
    pub(crate) rows: Far<Rows>,
    /// The last requests of each program, so that none is done twice.
    pub(crate) past: Far<Pasts>,
    pub(crate) log: Far<Logs>,
}

/// Early turns in a row: see [`Kernel::next_to_serve_of`].
pub(crate) const HURRIES: u16 = 3;

/// How long a busy kernel puts off looking for requests whose time has come.
pub(crate) const LATE_US: u64 = 16;

/// What one step did. Repeating the step needs only this, the time and the requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Served {
    /// Which program had its turn, or `PROGRAMS` if none was running.
    pub program: u32,
    /// How many of its waiting requests were looked at.
    pub polled: u32,
    /// How many of those got their answer.
    pub answered: u32,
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
    /// How many waiting requests were looked at, and how many of those got their answer.
    pub polled: u32,
    pub answered: u32,
    /// All replies, also to new requests.
    pub replies: u32,
    /// Not zero if another program can notice one of these requests. Then there must be a
    /// fence before anybody sees the replies.
    pub reaches: u32,
}

/// The first of these programs, one bit for each, from this one on.
pub(crate) fn first_after(programs: u32, from: u32) -> usize {
    if programs == 0 {
        return PROGRAMS;
    }
    let later = programs & (u32::MAX << from);
    if later != 0 { later } else { programs }.trailing_zeros() as usize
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
        let mut served = Served { program: program as u32, polled: 0, answered: 0, taken: 0 };
        if program < PROGRAMS {
            served = self.serve(run, &mut ends[program], program, WAITS as u32, BATCH);
        }
        self.clean(pool, CLEAN_UNITS);
        served
    }

    /// Looks at the outside clock. It may stand still, go back or jump: ours then
    /// stands still, or moves by a limited amount.
    #[inline(always)]
    pub fn set_clock(&mut self, now_us: u64) {
        let (before, period_start, look_at) = (self.last_now, self.period_start, self.look_at);
        let clock = self.clock + now_us.saturating_sub(before).min(MAX_JUMP_US);
        self.clock = clock;
        self.last_now = now_us;
        if clock - period_start >= PERIOD_US {
            self.next_period();
        }
        // While there are others to look at, these may be a little later.
        if clock >= look_at && (self.due_programs == 0 || clock - look_at >= LATE_US) {
            self.mark_late();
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
        self.running_programs & (asked | self.due_programs)
    }

    /// The same as `next_to_serve`, but only one that has asked, or has old requests to look
    /// at.
    ///
    /// They take turns. But a program that asks, and had nothing more to ask after its last
    /// turn, goes before the others, so a quiet program does not wait for seven busy ones.
    /// After at most [`HURRIES`] such early turns comes a regular one, so nobody waits for
    /// more than four times as many turns as there are programs. [`Kernel::served`] must be
    /// told about every turn.
    #[inline(always)]
    pub fn next_to_serve_of(&mut self, asked: u32) -> usize {
        let able = self.wanting(asked);
        let quiet = able & asked & !self.still_asking;
        let hurry = self.hurried < HURRIES && quiet != 0 && quiet != able;
        self.hurried = if hurry { self.hurried + 1 } else { 0 };
        if hurry {
            let early = if self.early & quiet != 0 { self.early & quiet } else { quiet };
            self.early = early & (early - 1); // Without the one that has its turn now.
            return early.trailing_zeros() as usize;
        }
        let program = first_after(able, self.serve_from);
        if program < PROGRAMS {
            self.serve_from = (program as u32 + 1) % PROGRAMS as u32;
        }
        program
    }

    /// This program had its turn. Was there still something in its queue right after it?
    #[inline(always)]
    pub fn served(&mut self, program: usize, asks_more: bool) {
        let bit = 1 << program;
        let others = self.still_asking & !bit;
        self.still_asking = others | if asks_more { bit } else { 0 };
    }

    /// Was the last turn an early one? Then it should be short.
    pub fn hurries(&self) -> bool {
        self.hurried != 0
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

    /// Is there nothing to do at this time, until a program asks for something?
    pub fn is_idle(&self, now_us: u64) -> bool {
        self.due_programs == 0
            && self.ready_programs == 0
            && self.due_tasks == 0
            && self.is_clean()
            && self.clock + now_us.saturating_sub(self.last_now) < self.look_at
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
        let mut served = Served { program: program as u32, polled: 0, answered: 0, taken: 0 };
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
        let polls = polls.min(self.programs[program].waiting).min(room as u32);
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
        if done.reaches != 0 {
            // Whoever notices one of these calls must also see what was written before it.
            fence(Ordering::AcqRel);
        }
        served.polled = done.polled;
        served.answered = done.answered;
        for answer in &answers[..done.replies as usize] {
            let _ = replies.send_alone(&answer.message);
        }
        served
    }

    /// The batch entry point, without any queue. First looks at requests of this program
    /// that are waiting, then does the new ones. If more than `polls` are waiting, it looks
    /// only at that many of those that are due, and the next call goes on with the others.
    /// There must be room for a reply to each. The caller writes the replies to the
    /// program's queue, after a fence if `reaches` says so, and fills in their stamps.
    pub fn answer(
        &mut self,
        run: &mut Run,
        program: usize,
        polls: u32,
        requests: &[Sealed],
        replies: &mut [Sealed],
    ) -> Answered {
        let mut done = Answered { polled: 0, answered: 0, replies: 0, reaches: 0 };
        if polls > 0 {
            let mut looked = done;
            self.look_again(run, program, polls, replies, &mut looked);
            done = looked;
        }
        for request in requests {
            let Some(reply) = replies.get_mut(done.replies as usize) else { break };
            done.reaches |= reaches_others(request.message.code) as u32;
            if self.submit(run, program, &request.message, &mut reply.message) {
                done.replies += 1;
            }
        }
        let taken = requests.len() as u64;
        let (work, found) = (self.work, &mut self.programs[program]);
        (found.taken, found.sent) = (found.taken + taken, found.sent + done.replies as u64);
        // Each counts for about 1 us.
        self.work = work + done.polled as u64 + taken;
        done
    }

    fn look_again(
        &mut self,
        run: &mut Run,
        program: usize,
        polls: u32,
        replies: &mut [Sealed],
        done: &mut Answered,
    ) {
        let waiting = self.programs[program].waiting;
        let all = polls >= waiting;
        let mut next = if all { 0 } else { self.programs[program].look_from };
        while done.polled < polls.min(waiting) && (done.replies as usize) < replies.len() {
            if !all {
                let due = self.programs[program].due;
                if due == 0 {
                    break;
                }
                let later = due & (u32::MAX << next);
                next = if later != 0 { later } else { due }.trailing_zeros();
            }
            done.polled += 1;
            let reply = &mut replies[done.replies as usize].message;
            if self.poll(run, program, next as usize, reply) {
                done.replies += 1; // Those behind it have moved up.
            } else {
                next += 1;
            }
        }
        done.answered = done.replies;
        self.programs[program].look_from = next;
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
