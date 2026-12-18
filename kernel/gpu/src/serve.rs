//! The kernel of one group, on one block of the GPU.
//!
//! One thread decides, and the others bring it requests and take away its replies: see
//! `desk.rs`. While it runs, the part of its state that changes all the time is in the
//! block's own memory: see `home.rs` of the kernel. Threads of another block zero memory.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use chos_abi::ring::SLOTS;
use chos_abi::ring::sealed::{Sealed, check_taken};
use chos_kernel::{
    BATCH, Board, CLEAN_UNITS, Fresh, Home, Kernel, Outcome, PROGRAMS, Port, Run, World, has_news,
};
use cuda_device::debug::globaltimer;
use cuda_device::thread;

use crate::desk::{ANSWERS, DESK_WORDS, Desk, REACHES, fetch, get, set, settle, write};
use crate::layout::{
    ASKS_MORE, BEGAN, ENDED, EVENTS, Event, GRAIN, Job, MORE, Os, RUN_NS, Room, RunEnd, SPARE_NS,
    STEPS, StepTimes,
};
use crate::wide::THREADS;

/// Threads in every block: 32 of which one decides, 32 that write replies, 32 that fetch
/// from video memory, and twice 32 that fetch from the PC's memory.
pub const BLOCK: usize = TEAMS * THREADS;
/// So many groups share a block of cleaners, and so many programs on the GPU share a block.
/// A block with a kernel needs a whole processor of the GPU for its memory, and a block that
/// finds no place would only start when the others are done.
pub const TEAMS: usize = 5;
/// Numbers in the block's own memory: the desk, and then the kernel.
pub const OWN_WORDS: usize = DESK_WORDS + size_of::<Kernel>() / 8;
const _: () = assert!(size_of::<Kernel>().is_multiple_of(8));
/// How many waiting requests of one program are looked at in one turn. Each look takes
/// about 1 us, and that holds up whoever asks for something new.
const LOOKS: u32 = 2;
/// How often a group looks after its part of the whole although nobody sent any mail, in
/// ns, and the same while its memory waits for other groups.
const NOW_AND_THEN: u64 = 20_000;
const SOON: u64 = 2_000;
/// How often somebody looks whether to stop. It is a trip to the PC's memory.
const ASK_STOP: u64 = 20_000;
/// The kernel's other work is done after this many programs at the latest.
const MOST_IN_A_ROW: u32 = 8;
/// The most the cleaners get at once: 1 MB.
const JOB_WORDS: usize = 1 << 17;

/// The number of a pretend task that never ends, and whose pieces do nothing. Up to seven
/// more: each piece takes that many us.
pub const FOR_EVER: u64 = 1 << 63;

/// How a pretend task ends a piece, from the number it was started with. Both halves
/// must agree on this.
pub fn outcome(argument: u64, used_us: u64) -> Outcome {
    let is_endless = argument >> 3 == FOR_EVER >> 3;
    if !is_endless && (argument ^ used_us).is_multiple_of(8) {
        Outcome::Done(argument >> 32)
    } else {
        Outcome::More
    }
}

/// Zeroes one share of each job, until the time is up. 32 threads do this for each group.
pub fn sweep(job: &Job, pool: *mut u128, mine: usize) {
    let start = globaltimer();
    let mut seen = job.settled.load(Ordering::Acquire);
    while globaltimer().wrapping_sub(start) < RUN_NS + SPARE_NS {
        if get(&job.number) == seen {
            if globaltimer().wrapping_sub(start) >= RUN_NS {
                break;
            }
            continue;
        }
        fence(Ordering::Acquire);
        seen += 1;
        let first = get(&job.first) as usize / 2;
        let pairs = get(&job.words) as usize / 2;
        let mut i = mine;
        while i < pairs {
            // SAFETY: the kernel gives only memory inside the pool that nobody can reach
            // any more, and each cleaner has its own share of it.
            unsafe { pool.add(first + i).write(0) };
            i += THREADS;
        }
        job.finished.fetch_add(1, Ordering::AcqRel);
    }
}

/// What every thread of a group can see. `Os` lies in the PC's memory, and every look at it
/// is a trip of a microsecond, so each thread keeps what it needs.
pub struct Group<'a> {
    group: usize,
    world: World<'a>,
    fresh: &'a Fresh,
    /// The queues of this group's programs on the GPU and on the PC.
    near_ports: *const Port,
    far_ports: *const Port,
    /// This group's, or null.
    events: *const Event,
    pool: *mut AtomicU64,
    room: *mut Room,
    home: *mut Home,
    end: &'a RunEnd,
    /// The programs on the PC, one bit for each.
    far: u32,
    near: u32,
}

impl<'a> Group<'a> {
    /// # Safety
    ///
    /// Everything in `os` must stay alive, and `group` must be one of its groups.
    pub unsafe fn new(os: &'a Os, group: usize) -> Self {
        let groups = os.groups as usize;
        // SAFETY: the caller promises this. All of it is only used through atomics.
        unsafe {
            let posts = core::slice::from_raw_parts(os.posts, groups * groups);
            let boards = core::slice::from_raw_parts(os.boards, groups);
            let room = os.rooms.add(group);
            let events = os.events;
            Group {
                group,
                world: World { boards, outgoing: posts, incoming: posts },
                fresh: &os.fresh,
                near_ports: os.near.add(group * PROGRAMS),
                far_ports: os.far.add(group * PROGRAMS),
                events: if events.is_null() { events } else { events.add(group * EVENTS) },
                pool: os.pool,
                room,
                home: os.homes.add(group),
                end: &*os.ends.add(group),
                far: get(&(*room).far) as u32,
                near: get(&(*room).near) as u32,
            }
        }
    }

    fn port(&self, program: usize) -> &'a Port {
        let ports = if self.far >> program & 1 != 0 { self.far_ports } else { self.near_ports };
        // SAFETY: there are so many ports for each group.
        unsafe { &*ports.add(program) }
    }

    fn job(&self) -> &'a Job {
        // SAFETY: the room stays alive. Only `steps` is ever changed without atomics.
        unsafe { &(*self.room).job }
    }

    /// Counts how often the fetchers looked at far queues (0) and at near ones (1), and how
    /// often replies were written (2).
    fn count(&self, which: usize, looks: u64) {
        // SAFETY: as above.
        let sum = unsafe { &(*self.room).looks[which] };
        set(sum, get(sum) + looks);
    }

    /// Serves the group until this run is over. All threads of the block call this together.
    ///
    /// # Safety
    ///
    /// Nobody else may use this group's kernel, and `own` must be [`OWN_WORDS`] numbers that
    /// only this block uses.
    #[inline(always)]
    pub unsafe fn serve(&self, own: *mut u64, thread: usize) {
        let desk = own.cast::<Desk>();
        // SAFETY: the kernel has its own part after the desk. It is copied while nobody uses
        // it, each number by one thread.
        let kernel = unsafe {
            let kernel = own.add(DESK_WORDS).cast::<Kernel>();
            copy(Home::moving_part(self.home), kernel, thread);
            thread::sync_threads();
            if thread == 0 {
                (*kernel).find_tables(self.home);
                self.open(&*desk, &*kernel);
            }
            thread::sync_threads();
            kernel
        };
        // SAFETY: the desk is shared as `desk.rs` says, and one thread uses the kernel.
        unsafe {
            match thread / THREADS {
                0 if thread == 0 => self.decide(desk, &mut *kernel),
                0 => {}
                1 => {
                    let times = write(desk, thread - THREADS, |program| self.port(program));
                    if thread == THREADS {
                        self.count(2, times);
                    }
                }
                2 => self.fetch_near(&*desk, thread % THREADS),
                which => self.fetch_far(&*desk, thread % THREADS, which == 3),
            }
            thread::sync_threads();
            if thread == 0 {
                Kernel::forget_tables(kernel);
            }
            thread::sync_threads();
            copy(kernel, Home::moving_part(self.home), thread);
            thread::sync_threads();
        }
        if thread == 0 {
            // Only now is everything where the next run, or a copy, will look for it.
            self.end.runs.store(get(&self.end.runs) + 1, Ordering::Release);
        }
    }

    /// Prepares the desk for a run. Only for one thread, while the others wait.
    fn open(&self, desk: &Desk, kernel: &Kernel) {
        desk.clear();
        for program in 0..PROGRAMS {
            let (taken, sent) = kernel.positions(program);
            set(&desk.next[program], taken);
            set(&desk.keys[program], kernel.key_of(program));
            // As if it had read nothing, until somebody has looked.
            set(&desk.read[program], sent.saturating_sub(SLOTS as u64));
            set(&desk.checked[program], sent.saturating_sub(SLOTS as u64));
        }
        set(&desk.open, 1);
    }

    /// 32 threads that fetch requests from video memory, and look for mail.
    #[inline(always)]
    fn fetch_near(&self, desk: &Desk, thread: usize) {
        let boards: &[Board] = self.world.boards;
        let mut epoch = 0;
        // SAFETY: there are so many ports for each group.
        let looks = unsafe {
            fetch(desk, self.near_ports, self.near, thread, true, || {
                if has_news(boards, self.group, &mut epoch) {
                    set(&desk.mail, 1);
                }
            })
        };
        if thread == 0 {
            self.count(1, looks);
        }
    }

    /// 32 threads that fetch requests from the PC's memory, and look whether to stop.
    #[inline(always)]
    fn fetch_far(&self, desk: &Desk, thread: usize, is_first: bool) {
        let mut asked = globaltimer();
        // SAFETY: as above.
        let looks = unsafe {
            fetch(desk, self.far_ports, self.far, thread, is_first, || {
                let now = globaltimer();
                if is_first && now.wrapping_sub(asked) > ASK_STOP {
                    asked = now;
                    set(&desk.stop, get(&self.end.stop));
                }
            })
        };
        if thread == 0 && is_first {
            self.count(0, looks);
        }
    }

    /// The thread that decides, until the run is over.
    ///
    /// # Safety
    ///
    /// Only for one thread, and only it may use the desk as the one that decides.
    #[inline(always)]
    unsafe fn decide(&self, desk: *mut Desk, kernel: &mut Kernel) {
        // SAFETY: the answers are used in turns, as `desk.rs` says.
        let (desk, answers) = unsafe { (&*desk, (&raw mut (*desk).answers).cast::<Sealed>()) };
        let mut run = kernel.begin_in(self.world, self.fresh);
        let mut chief = Chief::new(self, desk, answers, kernel);
        // SAFETY: the caller promises this.
        while unsafe { chief.turn(&mut run) } {}
        chief.finish(&run);
    }
}

/// Copies a kernel, each thread of the block its share. The others must do the same.
///
/// # Safety
///
/// Both must be good for a kernel, and nobody else may use `to`.
#[inline(always)]
unsafe fn copy(from: *const Kernel, to: *mut Kernel, thread: usize) {
    let mut i = thread;
    while i < size_of::<Kernel>() / 8 {
        // SAFETY: the caller promises this, and a kernel is made of such numbers.
        unsafe { to.cast::<u64>().add(i).write(from.cast::<u64>().add(i).read()) };
        i += BLOCK;
    }
}

/// The one thread that uses the kernel. Everything here is inlined, so that its numbers stay
/// in the thread's registers.
struct Chief<'a> {
    desk: &'a Desk,
    answers: *mut Sealed,
    kernel: &'a mut Kernel,
    // From the group.
    events: *const Event,
    end: &'a RunEnd,
    room: *mut Room,
    job: &'a Job,
    pool: *mut AtomicU64,
    far: u32,
    near_ports: *const Port,
    far_ports: *const Port,
    start: u64,
    now: u64,
    turns: u64,
    /// Events written down, and how many of them the processor has read.
    events_written: u64,
    events_read: u64,
    /// Replies made in this run, and how many of them are written, as far as we know.
    made: u64,
    written: u64,
    /// The next reply must wait for a fence.
    reaches: u32,
    /// Programs served since the last clean-up.
    in_a_row: u32,
    /// The last job of the cleaners, and how many words they are busy with.
    job_number: u64,
    cleaning: usize,
    last_turn: u64,
    looked_after: u64,
}

impl<'a> Chief<'a> {
    #[inline(always)]
    fn new(
        group: &Group<'a>,
        desk: &'a Desk,
        answers: *mut Sealed,
        kernel: &'a mut Kernel,
    ) -> Self {
        let start = globaltimer();
        let mut chief = Chief {
            desk,
            answers,
            kernel,
            events: group.events,
            end: group.end,
            room: group.room,
            job: group.job(),
            pool: group.pool,
            far: group.far,
            near_ports: group.near_ports,
            far_ports: group.far_ports,
            start,
            now: start,
            turns: 0,
            events_written: get(&group.end.written),
            events_read: get(&group.end.read),
            made: 0,
            written: 0,
            reaches: 0,
            in_a_row: 0,
            job_number: get(&group.job().settled),
            cleaning: 0,
            last_turn: 0,
            looked_after: 0,
        };
        chief.write_event(BEGAN, 0, 0);
        chief
    }

    #[inline(always)]
    fn write_event(&mut self, event: u64, used_us: u64, asked: u32) {
        if self.events.is_null() {
            return;
        }
        // SAFETY: there are so many events for each group.
        let place = unsafe { &*self.events.add(self.events_written as usize % EVENTS) };
        place.write(self.events_written, [self.now / 1000, event, used_us, asked as u64]);
        self.events_written += 1;
    }

    /// Is there room to write down one more turn?
    #[inline(always)]
    fn has_event_room(&mut self) -> bool {
        if self.events.is_null() || self.events_written - self.events_read < EVENTS as u64 - 8 {
            return true;
        }
        self.events_read = get(&self.end.read);
        false
    }

    /// Mail, and whatever else the groups owe each other.
    #[inline(always)]
    fn look_after(&mut self, run: &Run) {
        let pause = if self.kernel.waits_for_others() { SOON } else { NOW_AND_THEN };
        if get(&self.desk.mail) != 0 || self.now.wrapping_sub(self.looked_after) > pause {
            set(&self.desk.mail, 0);
            settle();
            self.looked_after = self.now;
            self.kernel.look_after(run);
            if self.kernel.has_mail() {
                set(&self.desk.mail, 1);
            }
        }
    }

    /// Serves one program, or finds that there is nothing to do. Returns false when this run
    /// is over.
    ///
    /// # Safety
    ///
    /// Only for the thread that decides.
    #[inline(always)]
    unsafe fn turn(&mut self, run: &mut Run) -> bool {
        self.now = globaltimer();
        self.turns += 1;
        if self.now.wrapping_sub(self.start) >= RUN_NS || get(&self.desk.stop) != 0 {
            return false;
        }
        if !self.has_event_room() {
            return true;
        }
        self.look_after(run);
        let zeroed = self.cleaning > 0 && get(&self.job.finished) == THREADS as u64;
        let now_us = self.now / 1000;
        let there = get(&self.desk.there) as u32;
        // With nothing to do, only let the clock move now and then.
        let has_work = self.kernel.wanting(there) != 0
            || zeroed
            || !self.kernel.is_idle(now_us)
            || self.now.wrapping_sub(self.last_turn) > 1_000_000;
        if !has_work {
            return true;
        }
        if self.made - self.written > ANSWERS as u64 / 2 {
            self.written = get(&self.desk.written);
            settle();
            if self.made - self.written == ANSWERS as u64 {
                return true; // The writers are busy.
            }
        }
        self.last_turn = self.now;
        let mut event = 0;
        if zeroed {
            fence(Ordering::Acquire);
            self.kernel.zeroed(self.cleaning);
            event = ((self.cleaning / GRAIN) as u64) << 49;
            self.cleaning = 0;
        }
        self.kernel.set_clock(now_us);
        let able = self.kernel.wanting(there);
        let program = self.kernel.next_to_serve_of(there);
        event |= program as u64;
        if program < PROGRAMS {
            let others = able & !(1 << program);
            // SAFETY: the caller promises this.
            event |= unsafe { self.serve(run, program, others == 0) };
            self.in_a_row += 1;
            // Somebody may have come meanwhile, who should not wait for a clean-up as well.
            let others = self.kernel.wanting(get(&self.desk.there) as u32) & !(1 << program);
            if others != 0 && self.in_a_row < MOST_IN_A_ROW {
                self.write_event(event | MORE, 0, there);
                return true;
            }
        }
        self.in_a_row = 0;
        let (ran, used_us) = self.other_work(run);
        self.write_event(event | ran, used_us, there);
        true
    }

    /// Answers one program. Returns what to write down about it.
    ///
    /// # Safety
    ///
    /// As for `turn`.
    #[inline(always)]
    unsafe fn serve(&mut self, run: &mut Run, program: usize, others_rest: bool) -> u64 {
        let desk = self.desk;
        let (taken, sent) = self.kernel.positions(program);
        let first = self.made as usize % ANSWERS;
        // Replies lie side by side.
        let most = (ANSWERS as u64 - (self.made - self.written)) as usize;
        let most = most.min(ANSWERS - first);
        let mut is_broken = false;
        let mut read = get(&desk.checked[program]);
        if sent - read > (SLOTS - ANSWERS) as u64 {
            match check_taken(get(&desk.read[program]), read, sent) {
                Ok(now) => {
                    read = now;
                    set(&desk.checked[program], now);
                }
                Err(_) => is_broken = true,
            }
        }
        let room = if is_broken { 0 } else { (SLOTS - (sent - read) as usize).min(most) };
        // Only a program that is alone in its group gets more than one at a time: each can
        // take 3 us, and somebody else may ask for something right after it began. An early
        // turn leaves old requests for a regular one.
        let share = if self.kernel.running() == 1 { BATCH as usize } else { 1 };
        let looks = if self.kernel.hurries() {
            0
        } else if others_rest {
            LOOKS
        } else {
            1
        };
        let polls = self.kernel.due(program).count_ones().min(looks).min(room as u32);
        // SAFETY: this is the thread that decides, and `next` changes only below.
        let letters = unsafe { desk.letters(program, taken, share.min(room - polls as usize)) };
        // SAFETY: there is room, and the writers look only below `made`.
        let replies = unsafe { core::slice::from_raw_parts_mut(self.answers.add(first), room) };
        let done = self.kernel.answer(run, program, polls, letters, replies);
        let mut event = (done.polled as u64) << 16;
        self.reaches |= done.reaches;
        for i in 0..done.replies as usize {
            // If it only has an answer later, the next one that anybody gets must wait.
            let reaches = if self.reaches != 0 { REACHES } else { 0 };
            self.reaches = 0;
            set(&desk.to[first + i], program as u64 | reaches);
            set(&desk.at[first + i], sent + i as u64);
        }
        let count = letters.len() as u64;
        event |= count << 32;
        settle();
        if done.replies > 0 {
            self.made += done.replies as u64;
            set(&desk.made, self.made);
        }
        let asks_more = desk.took(program, taken + count);
        self.kernel.served(program, asks_more);
        event |= if asks_more { ASKS_MORE } else { 0 };
        if count > 0 {
            let is_far = self.far >> program & 1 != 0;
            let ports = if is_far { self.far_ports } else { self.near_ports };
            // SAFETY: there are so many ports for each group.
            set(unsafe { (*ports.add(program)).requests.taken_word() }, taken + count);
            self.note(count as u32);
        }
        if is_broken {
            self.kernel.end_program_in(run, program); // It broke its own queue.
            event |= ENDED;
        }
        event
    }

    /// Writes down how long this turn took.
    #[inline(always)]
    fn note(&mut self, requests: u32) {
        let decide = globaltimer().wrapping_sub(self.now) as u32;
        // SAFETY: only this thread uses this part of the room.
        unsafe {
            let seen = (*self.room).steps_seen;
            (*self.room).steps[seen as usize % STEPS] = StepTimes { decide, requests };
            (*self.room).steps_seen = seen + 1;
        }
    }

    /// Clean-up, and one piece of a task. Returns the bit for that piece and how long it took.
    #[inline(always)]
    fn other_work(&mut self, run: &Run) -> (u64, u64) {
        self.kernel.clean_in(run, CLEAN_UNITS);
        if self.cleaning == 0
            && self.now.wrapping_sub(self.start) < RUN_NS - SPARE_NS
            && let Some((first, words)) = self.kernel.dirty(JOB_WORDS)
        {
            set(&self.job.first, first as u64);
            set(&self.job.words, words as u64);
            set(&self.job.finished, 0);
            self.job_number += 1;
            self.job.number.store(self.job_number, Ordering::Release);
            self.cleaning = words;
        }
        let Some(piece) = self.kernel.next_piece_in(run) else { return (0, 0) };
        let began = globaltimer();
        let length = piece.argument % 8 * 1000;
        while globaltimer().wrapping_sub(began) < length {}
        let used_us = globaltimer().wrapping_sub(began).div_ceil(1000);
        // Leave something behind, so that zeroing has something to do.
        // SAFETY: the kernel has checked that this is the program's own memory.
        let word = unsafe { &*self.pool.add(piece.code as usize / 8) };
        set(word, piece.argument | 1);
        self.kernel.piece_done(used_us, &outcome(piece.argument, used_us));
        (1 << 48, used_us)
    }

    #[inline(always)]
    fn finish(&mut self, run: &Run) {
        // The writers finish what was made, and then all others stop as well.
        settle();
        set(&self.desk.open, 0);
        // Let the cleaners finish. The next turn will tell the kernel.
        while self.cleaning > 0 && self.job.finished.load(Ordering::Acquire) != THREADS as u64 {
            if globaltimer().wrapping_sub(self.start) > RUN_NS + SPARE_NS {
                set(&self.end.stuck, 1);
                break;
            }
        }
        if self.cleaning > 0 {
            // They will be told again, which does no harm.
            set(&self.job.words, 0);
        }
        self.job.settled.store(self.job_number, Ordering::Release);
        self.kernel.leave(run);
        set(&self.end.written, self.events_written);
        set(&self.end.steps, get(&self.end.steps) + self.turns);
    }
}
