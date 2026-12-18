//! The half that runs on the GPU. Every entry point ends by itself within 50 ms or so,
//! because Windows resets a GPU that looks stuck for two seconds.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use chos_abi::call::{Call, Status};
use chos_abi::capability::Issuer;
use chos_abi::message::Message;
use chos_abi::ring::sealed::{Receiver, Sealed, Sender, check_taken, stamp};
use chos_abi::ring::{self as plain, Ring, SLOTS};
use chos_kernel::{
    BATCH, Board, CLEAN_UNITS, Fresh, Kernel, Limits, Outcome, PROGRAMS, Port, Post, SOURCES,
    WAITS, World,
};
use cuda_device::debug::globaltimer;
use cuda_device::{SharedArray, cuda_module, kernel, thread, warp};

use crate::travel::{self, Traveller};
use crate::wide::{Lane, Part, whole};

/// How long one start of the GPU may serve.
pub const RUN_NS: u64 = 50_000_000;
/// No new jobs for the cleaners this long before the end, and the longest anyone waits
/// for them after it.
pub const SPARE_NS: u64 = 5_000_000;
/// Events the GPU can write down before the processor has read them.
pub const EVENTS: usize = 1 << 16;

/// In [`Event::served`].
pub const ENDED: u64 = 1 << 15;
/// More programs were served in the same turn.
pub const MORE: u64 = 1 << 47;
/// Instead of all the others: a run of the GPU began, with new randomness.
pub const BEGAN: u64 = u64::MAX;

/// How the kernel served one program. The processor repeats it with its own copy.
#[repr(C)]
pub struct Event {
    /// Position in the list, plus one. Written last.
    stamp: AtomicU64,
    pub now_us: AtomicU64,
    /// Program, polled, taken: 16 bits each, with [`ENDED`] added if the program broke
    /// its queue and was ended, and [`MORE`] if the turn goes on. Then one bit for
    /// whether a piece ran, and how much memory was found to be zeroed before this turn,
    /// in [`GRAIN`]s.
    pub served: AtomicU64,
    /// How long the piece took.
    pub used_us: AtomicU64,
    /// Which programs could have been served, one bit for each.
    pub asked: AtomicU64,
    _pad: [u64; 3],
}

/// Numbers in a [`Fresh`].
pub const FRESH_WORDS: usize = size_of::<Fresh>() / 8;
const _: () = assert!(FRESH_WORDS == 1 + SOURCES * 4);

/// Memory both halves can see. All zero bytes is the correct starting state.
#[repr(C)]
pub struct Shared {
    pub ports: [Port; PROGRAMS],
    /// Set by the processor to ask the GPU to finish.
    pub stop: AtomicU64,
    /// Written by the processor: how many events it has read.
    pub read: AtomicU64,
    /// Which programs run on the PC, one bit for each. The others run on the GPU.
    pub far: AtomicU64,
    /// Not zero if every turn must be written down, so that it can be repeated.
    pub events_on: AtomicU64,
    /// How many requests the first program on the GPU keeps open, and the others.
    pub first_window: AtomicU64,
    pub window: AtomicU64,
    /// New randomness for each run, written by the processor before it.
    pub fresh: [AtomicU64; FRESH_WORDS],
    /// The rest is written by the GPU, when a run ends. `steps` counts the kernel's turns.
    pub runs: AtomicU64,
    pub written: AtomicU64,
    pub steps: AtomicU64,
    /// The cleaners did not finish in time.
    pub stuck: AtomicU64,
    pub events: [Event; EVENTS],
}

impl Shared {
    /// The processor's way to read an event. `None` if it is not there yet.
    pub fn event(&self, position: u64) -> Option<[u64; 4]> {
        let event = &self.events[position as usize % EVENTS];
        if event.stamp.load(Ordering::Acquire) != position + 1 {
            return None;
        }
        let read = |value: &AtomicU64| value.load(Ordering::Relaxed);
        Some([read(&event.now_us), read(&event.served), read(&event.used_us), read(&event.asked)])
    }

    /// What the processor wrote for this run. Nobody else should find it there later.
    fn fresh(&self) -> Fresh {
        let mut fresh = Fresh { number: self.fresh[0].load(Ordering::Relaxed), seeds: [[0; 8]; 3] };
        for (i, seeds) in self.fresh[1..].iter().enumerate() {
            let word = seeds.load(Ordering::Relaxed);
            seeds.store(0, Ordering::Relaxed);
            let seed = &mut fresh.seeds[i / 4];
            seed[i % 4 * 2] = word as u32;
            seed[i % 4 * 2 + 1] = (word >> 32) as u32;
        }
        fresh
    }
}

/// What lies in video memory next to the kernel.
#[repr(C)]
pub struct Near {
    /// The queues that the kernel reads. A porter fills them for programs on the PC, and
    /// programs on the GPU do it themselves.
    pub ports: [Port; PROGRAMS],
    /// How many requests the porter has carried for each program.
    carried: [AtomicU64; PROGRAMS],
    /// The porter's copy of [`Shared::stop`].
    stop: AtomicU64,
    /// How often the porter has looked.
    pub looks: AtomicU64,
    _pad: [u64; 6],
    pub callers: [Caller; PROGRAMS],
    job: Job,
    pub steps_seen: u64,
    pub steps: [StepTimes; STEPS],
    /// How long each request of a program on the GPU took, in ns.
    pub times: [[u32; MOST_TIMES]; PROGRAMS],
}

/// A program on the GPU that asks the kernel for things, and how far it got.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Caller {
    pub sent: u64,
    pub received: u64,
    pub wrong: u64,
    /// How many times were written down.
    pub timed: u64,
}

/// How long the parts of one turn that did something took, in ns.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct StepTimes {
    pub look: u32,
    pub decide: u32,
    pub write: u32,
    /// How many new requests were done.
    pub requests: u32,
}
/// The last turns are kept.
pub const STEPS: usize = 4096;
/// How many times each program on the GPU can write down.
pub const MOST_TIMES: usize = 1 << 17;

/// Blocks of threads that zero memory, and threads in every block.
pub const CLEANERS: u32 = 4;
pub const BLOCK: u32 = 32;
const SWEEPERS: usize = (CLEANERS * BLOCK) as usize;
/// The most the cleaners get at once: 1 MB.
const JOB_WORDS: usize = 1 << 17;
pub const GRAIN: usize = 64;

/// What the kernel asks of the cleaners.
#[repr(C, align(64))]
struct Job {
    /// Goes up with every job. Written last.
    number: AtomicU64,
    first: AtomicU64,
    words: AtomicU64,
    /// How many cleaners have finished this job.
    finished: AtomicU64,
    /// `number` when the last run ended, when all jobs were done.
    settled: AtomicU64,
}

/// Zeroes one share of each job, until the time is up.
fn sweep(job: &Job, pool: *mut u128, mine: usize) {
    let start = globaltimer();
    let mut seen = job.settled.load(Ordering::Acquire);
    while globaltimer().wrapping_sub(start) < RUN_NS + SPARE_NS {
        if job.number.load(Ordering::Relaxed) == seen {
            if globaltimer().wrapping_sub(start) >= RUN_NS {
                break;
            }
            continue;
        }
        fence(Ordering::Acquire);
        seen += 1;
        let first = job.first.load(Ordering::Relaxed) as usize / 2;
        let pairs = job.words.load(Ordering::Relaxed) as usize / 2;
        let mut i = mine;
        while i < pairs {
            // SAFETY: the kernel gives only memory inside the pool that nobody can reach
            // any more, and each cleaner has its own share of it.
            unsafe { pool.add(first + i).write(0) };
            i += SWEEPERS;
        }
        job.finished.fetch_add(1, Ordering::AcqRel);
    }
}

/// One request of a list made beforehand: who asks, when, and what.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Line {
    pub program: u64,
    pub now_us: u64,
    pub request: Message,
}

/// The number of a pretend task whose pieces do nothing, and that never ends.
pub const FOR_EVER: u64 = 1 << 63;

/// How a pretend task ends a piece, from the number it was started with. Both halves
/// must agree on this.
pub fn outcome(argument: u64, used_us: u64) -> Outcome {
    if argument != FOR_EVER && (argument ^ used_us).is_multiple_of(8) {
        Outcome::Done(argument >> 32)
    } else {
        Outcome::More
    }
}

/// Prepares a kernel and starts programs that all know each other.
pub fn set_up(kernel: &mut Kernel, pages: u32, now_us: u64, limits: &Limits, programs: u32) {
    set_up_group(kernel, 0, pages, now_us, limits, programs);
}

/// The same for one of many groups.
fn set_up_group(
    kernel: &mut Kernel,
    group: usize,
    pages: u32,
    now_us: u64,
    limits: &Limits,
    programs: u32,
) {
    kernel.start_group(group, Issuer { machine: 0, boot: 1 }, pages as usize, now_us);
    for _ in 0..programs {
        let _ = kernel.start_program(limits);
    }
    for about in 0..programs as usize {
        for to in 0..programs as usize {
            let _ = kernel.introduce(about, to, about as u64);
        }
    }
}

/// Gives every thread of the 32 what thread `from` has.
fn same(value: u64, from: usize) -> u64 {
    warp::shuffle_u64_sync(u32::MAX, value, from as u32)
}

/// The porter: 32 threads that fetch requests from the PC's memory, which is far away,
/// for every program in `far`, and put them in the queues in video memory. Then the
/// kernel never has to wait for a trip. Replies go straight from the kernel to the PC.
///
/// Each look brings the next request of every program, and eight of the program that
/// sent something last.
fn carry(shared: &Shared, near: &Near, far: u32, thread: usize) {
    static mut CARRIED: SharedArray<u64, PROGRAMS> = SharedArray::UNINIT;
    // SAFETY: while others read it, each program's number is changed by one thread only,
    // and the threads wait for each other in between.
    let carried = (&raw mut CARRIED).cast::<u64>();
    let lane = Lane::new(thread);
    let mine = thread < PROGRAMS;
    let own = thread % PROGRAMS;
    // SAFETY: `own` is below the length.
    let mine_carried = unsafe { &mut *carried.add(own) };
    if mine {
        *mine_carried = near.carried[own].load(Ordering::Relaxed);
    }
    thread::sync_threads();
    let get = |program: usize| {
        // SAFETY: all callers stay below `PROGRAMS`.
        unsafe { carried.add(program).read() }
    };
    let start = globaltimer();
    // The program that sent something last, if any.
    let mut busy = PROGRAMS;
    let mut looks = 0u64;
    let mut far_value = 0;
    while same(globaltimer().wrapping_sub(start), 0) < RUN_NS {
        let wants = |program: usize| far >> program & 1 != 0;
        let (low, high) = (lane.message, lane.message + 8);
        let (at_low, at_high) = (get(low), get(high));
        let first = if busy < PROGRAMS { get(busy) } else { 0 };
        let at_first = first + lane.message as u64;
        // Every place that is read makes the trip longer, so read only what may matter.
        let (mut many, mut one, mut other) = (Part(0, 0), Part(0, 0), Part(0, 0));
        if busy < PROGRAMS {
            many = lane.read(&shared.ports[busy].requests, at_first);
        }
        if wants(low) && low != busy {
            one = lane.read(&shared.ports[low].requests, at_low);
        }
        if wants(high) && high != busy {
            other = lane.read(&shared.ports[high].requests, at_high);
        }
        let look_at_rest = busy < PROGRAMS || looks.is_multiple_of(8);
        if look_at_rest {
            if mine && wants(own) {
                far_value = shared.ports[own].replies.taken_word().load(Ordering::Relaxed);
            } else if thread == PROGRAMS {
                far_value = shared.stop.load(Ordering::Relaxed);
            }
        }
        let free = near.ports[own].requests.taken_word().load(Ordering::Relaxed) + SLOTS as u64;

        // How many of the eight are there, and fit in the queue?
        let there = whole(lane.fits(at_first, many)).trailing_ones() as u64;
        let there = if busy < PROGRAMS { there.min(same(free, busy) - first) } else { 0 };
        if (lane.message as u64) < there {
            lane.write(&near.ports[busy].requests, at_first, many);
        }
        let carry_one = |program: usize, position: u64, part: Part| {
            let room = position < warp::shuffle_u64_sync(u32::MAX, free, program as u32);
            let good = lane.fits(position, part) && room;
            if good {
                lane.write(&near.ports[program].requests, position, part);
            }
            whole(good)
        };
        let moved = carry_one(low, at_low, one) | carry_one(high, at_high, other) << 8;

        if mine && wants(own) {
            let count = if own == busy { there } else { (moved >> own & 1) as u64 };
            if count > 0 {
                *mine_carried += count;
                shared.ports[own].requests.taken_word().store(*mine_carried, Ordering::Relaxed);
            }
            if look_at_rest {
                near.ports[own].replies.taken_word().store(far_value, Ordering::Relaxed);
            }
        } else if thread == PROGRAMS && far_value != 0 {
            near.stop.store(far_value, Ordering::Relaxed);
        }
        // Whoever comes next in the row has the next turn.
        let moved = moved | if there > 0 { 1 << busy } else { 0 };
        let later = if busy < PROGRAMS { moved & (u32::MAX << busy << 1) } else { 0 };
        busy = if later != 0 { later } else { moved | 1 << PROGRAMS }.trailing_zeros() as usize;
        looks += 1;
        thread::sync_threads();
    }
    if thread == 0 {
        near.looks.store(near.looks.load(Ordering::Relaxed) + looks, Ordering::Relaxed);
    }
    if mine {
        near.carried[own].store(*mine_carried, Ordering::Relaxed);
    }
}

/// A program on the GPU. It keeps up to `window` empty requests open and checks every
/// answer. With one at a time, it writes down how long each took.
fn call(port: &Port, me: &mut Caller, window: u64, times: &mut [u32; MOST_TIMES]) {
    let start = globaltimer();
    let mut requests = Sender::new(&port.requests, me.sent);
    let mut replies = Receiver::new(&port.replies, me.received);
    let mut asked_at = start;
    loop {
        let now = globaltimer();
        let late = now.wrapping_sub(start) > RUN_NS - SPARE_NS;
        if late && me.sent == me.received {
            return; // With nothing open, so that no time includes a pause.
        }
        if now.wrapping_sub(start) > RUN_NS {
            return;
        }
        if !late && me.sent - me.received < window {
            let number = me.sent;
            let request = Message::new(number + 1, Call::Nop as u32, [number, !number, 7]);
            asked_at = globaltimer();
            if requests.send_alone(&request).is_ok() {
                me.sent += 1;
            }
        }
        if let Some(reply) = replies.receive_alone() {
            let took = globaltimer().wrapping_sub(asked_at);
            let number = me.received;
            let right = reply.id == number + 1
                && reply.code == Status::Ok as u32
                && reply.args[0] == number
                && reply.args[1] == !number
                && reply.args[2] == 7;
            me.wrong += !right as u64;
            me.received += 1;
            if window == 1 && me.timed < MOST_TIMES as u64 {
                times[me.timed as usize] = took as u32;
                me.timed += 1;
            }
        }
    }
}

/// How many waiting requests of one program are looked at in one turn. Each look takes
/// about 1 us, and most programs wait for something nearly always, so looking at all of
/// them every time would hold up whoever asks for something new.
const LOOKS: u32 = 2;

/// The most replies one turn can give, to all programs together.
const ANSWERS: usize = BLOCK as usize;

/// What the kernel's 32 threads tell each other, in the block's own memory.
#[repr(C)]
struct Desk {
    /// What the last look found: eight requests of the favourite, then one of each.
    seen: [Sealed; BATCH as usize + PROGRAMS],
    /// The replies, and for each its program and its place in the queue.
    answers: [Sealed; ANSWERS],
    to: [u64; ANSWERS],
    at: [u64; ANSWERS],
    /// Where the next request of each program will be.
    next: [u64; PROGRAMS],
    // From the thread that decides: which program to look at most, how many replies
    // there are, and whether to go on.
    favourite: u64,
    replies: u64,
    more: u64,
}
const DESK_WORDS: usize = size_of::<Desk>() / 8;

/// How far one group of many has got.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Station {
    /// Lines of its list that are done.
    pub lines: u64,
    pub turns: u64,
    introduced: u64,
    finished: u64,
    pub travellers: [Traveller; 2],
}

/// Many groups that work as one kernel, and what they have to do. The launcher makes
/// room for all of it. The letters from group `a` to group `b` are at `a * groups + b`.
#[repr(C)]
pub struct Town {
    pub kernels: *mut Kernel,
    pub boards: *const Board,
    pub posts: *const Post,
    pub stations: *mut Station,
    pub list: *const Line,
    pub replies: *mut Message,
    pub groups: u64,
    /// Lines of work for each group, how many different lists there are, and how often
    /// the travellers go round.
    pub lines: u64,
    pub lists: u64,
    pub rounds: u64,
    /// Groups that have done all of it.
    pub finished: AtomicU64,
}

/// Starts one group with eight programs that know each other, and two travellers.
pub fn set_up_station(kernel: &mut Kernel, group: usize, pages: u32, limits: &Limits) {
    set_up_group(kernel, group, pages, 0, limits, travel::FIRST as u32);
    let limits = Limits { tasks: 0, channels: 2, waits: WAITS as u32, ..*limits };
    let _ = kernel.start_program(&limits);
    let _ = kernel.start_program(&limits);
}

/// Serves one group until all groups are done, or `go_on` says no.
///
/// # Safety
///
/// Everything in the town must be alive, and no other thread may serve this group.
pub unsafe fn serve_station(
    town: &Town,
    group: usize,
    fresh: &Fresh,
    mut go_on: impl FnMut() -> bool,
) {
    let groups = town.groups as usize;
    // SAFETY: the caller promises this. Boards and posts are only changed through atomics,
    // and the rest belongs to one group each.
    let (world, kernel, station) = unsafe {
        let posts = core::slice::from_raw_parts(town.posts, groups * groups);
        let boards = core::slice::from_raw_parts(town.boards, groups);
        let world = World { boards, outgoing: posts, incoming: posts };
        (world, &mut *town.kernels.add(group), &mut *town.stations.add(group))
    };
    let mut run = kernel.begin_in(world, fresh);
    while town.finished.load(Ordering::Relaxed) < town.groups && go_on() {
        if station.introduced == 0 {
            station.introduced = travel::introduce(kernel, &run, group, groups) as u64;
        }
        let mut line = None;
        if station.lines < town.lines {
            let from = group as u64 % town.lists * town.lines + station.lines;
            let to = group as u64 * town.lines + station.lines;
            // SAFETY: as above; there is room for this many lines and replies.
            line = unsafe {
                Some((&*town.list.add(from as usize), &mut *town.replies.add(to as usize)))
            };
            station.lines += 1;
        }
        travel::turn(kernel, &mut run, line, &mut station.travellers, town.rounds);
        station.turns += 1;
        let [first, second] = &station.travellers;
        let is_done = station.lines == town.lines
            && first.rounds == town.rounds
            && second.rounds == town.rounds;
        if station.finished == 0 && is_done {
            station.finished = 1;
            town.finished.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cuda_module]
pub mod gpu {
    use super::*;

    /// Launch with one thread for each kernel. They lie one after the other in memory
    /// that is all zeros.
    #[kernel]
    pub fn start(
        kernels: *mut Kernel,
        pages: u32,
        now_us: u64,
        limits: *const Limits,
        programs: u32,
    ) {
        let mine = thread::index_1d().get();
        // SAFETY: every thread has a kernel of its own, and the launcher keeps all
        // this memory alive.
        let (kernel, limits) = unsafe { (&mut *kernels.add(mine), &*limits) };
        set_up(kernel, pages, now_us, limits, programs);
    }

    /// Starts all groups of a town. Launch with one thread for each.
    #[kernel]
    pub fn start_town(town: *const Town, pages: u32, limits: *const Limits) {
        let group = thread::index_1d().get();
        // SAFETY: as in `start`.
        unsafe { set_up_station(&mut *(*town).kernels.add(group), group, pages, &*limits) };
    }

    /// Serves all groups of a town for a while, each on a block of its own.
    #[kernel]
    pub fn serve_town(town: *const Town, fresh: *const Fresh) {
        let group = thread::index_1d().get();
        let start = globaltimer();
        let go_on = || globaltimer().wrapping_sub(start) < RUN_NS;
        // SAFETY: the launcher made room for everything, for as many groups as there are
        // threads.
        unsafe { serve_station(&*town, group, &*fresh, go_on) };
    }

    /// Serves the queues for a while. Launch with blocks of [`BLOCK`] threads.
    ///
    /// - The first block is the kernel. Its threads look at all queues together and write
    ///   all replies together, and one of them decides.
    /// - The next [`CLEANERS`] blocks zero memory.
    /// - Then comes the porter, for the programs on the PC.
    /// - Any others are programs on the GPU, the first one for the first program that is
    ///   not in `far`.
    #[kernel]
    pub fn serve(
        kernel: *mut Kernel,
        pool: *mut AtomicU64,
        words: u64,
        shared: *const Shared,
        near: *mut Near,
    ) {
        static mut DESK: SharedArray<u64, DESK_WORDS, 16> = SharedArray::UNINIT;
        let block = thread::blockIdx_x() as usize;
        let thread = thread::threadIdx_x() as usize;
        // SAFETY: the launcher keeps everything alive. What several blocks use is only
        // changed through atomics, and the rest belongs to one block each.
        let (shared, near_shared) = unsafe { (&*shared, &*near) };
        let job = &near_shared.job;
        let option = |option: &AtomicU64| option.load(Ordering::Relaxed);
        if block > 0 && block <= CLEANERS as usize {
            sweep(job, pool.cast(), (block - 1) * BLOCK as usize + thread);
            return;
        }
        let far = option(&shared.far) as u32;
        if block == 1 + CLEANERS as usize {
            if far != 0 {
                carry(shared, near_shared, far, thread);
            }
            return;
        }
        if block > 0 {
            let caller = block - 2 - CLEANERS as usize;
            let program = caller + far.trailing_ones() as usize;
            let window = if caller == 0 { &shared.first_window } else { &shared.window };
            if thread == 0 {
                // SAFETY: each caller has its own record and its own list of times.
                unsafe {
                    let times = &mut (*near).times[caller];
                    let me = &mut (*near).callers[program];
                    call(&near_shared.ports[program], me, option(window), times);
                }
            }
            return;
        }

        let events = option(&shared.events_on);
        let lane = Lane::new(thread);
        let desk = (&raw mut DESK).cast::<Desk>();
        let replies_to = |program: usize| -> *const Ring {
            let ports = if far >> program & 1 != 0 { &shared.ports } else { &near_shared.ports };
            &ports[program].replies
        };

        // Only thread 0 uses the kernel and these.
        // SAFETY: as above.
        let kernel = unsafe { &mut *kernel };
        let pool = unsafe { core::slice::from_raw_parts(pool, words as usize) };
        let start = globaltimer();
        let mut written = shared.written.load(Ordering::Relaxed);
        let mut read_events = shared.read.load(Ordering::Relaxed);
        let mut reads = [0u64; PROGRAMS];
        let mut turns = 0u64;
        let mut number = job.settled.load(Ordering::Relaxed);
        let mut cleaning = 0; // Words the cleaners are busy with.
        let mut look_from = 0; // The program whose waiting requests are next.
        let mut last_turn = 0;
        let write_event =
            |written: &mut u64, now_us: u64, served: u64, used_us: u64, asked: u32| {
                if events != 0 {
                    let event = &shared.events[*written as usize % EVENTS];
                    event.now_us.store(now_us, Ordering::Relaxed);
                    event.served.store(served, Ordering::Relaxed);
                    event.used_us.store(used_us, Ordering::Relaxed);
                    event.asked.store(asked as u64, Ordering::Relaxed);
                    *written += 1;
                    event.stamp.store(*written, Ordering::Release);
                }
            };
        // SAFETY: the other threads wait until this is done.
        let mut run = unsafe {
            if thread == 0 {
                for (program, read) in reads.iter_mut().enumerate() {
                    let (taken, sent) = kernel.positions(program);
                    (*desk).next[program] = taken;
                    *read = sent.saturating_sub(SLOTS as u64);
                }
                (*desk).favourite = 0;
                (*desk).more = 1;
                write_event(&mut written, start / 1000, BEGAN, 0, 0);
                Some(kernel.begin(&shared.fresh()))
            } else {
                None
            }
        };
        loop {
            thread::sync_threads();
            let looked_at = globaltimer();
            // SAFETY: nobody changes the desk now, except each thread its own part.
            let (favourite, good) = unsafe {
                if (*desk).more == 0 {
                    break;
                }
                let favourite = (*desk).favourite as usize;
                let look = |program: usize, position: u64, place: usize| {
                    let part = lane.read(&near_shared.ports[program].requests, position);
                    let to = &raw mut (*desk).seen[place + lane.message];
                    (lane.quarter_of(to.cast()), part)
                };
                let (low, high) = (lane.message, lane.message + 8);
                let at_first = (*desk).next[favourite] + lane.message as u64;
                let (at_low, at_high) = ((*desk).next[low], (*desk).next[high]);
                // All trips are under way before anyone waits for the first.
                let (to_many, many) = look(favourite, at_first, 0);
                let (to_one, one) = look(low, at_low, 8);
                let (to_other, other) = look(high, at_high, 16);
                to_many.write(many);
                to_one.write(one);
                to_other.write(other);
                let good = whole(lane.fits(at_first, many))
                    | whole(lane.fits(at_low, one)) << 8
                    | whole(lane.fits(at_high, other)) << 16;
                (favourite, good)
            };
            thread::sync_threads();

            let mut turn = 0;
            let mut able = 0;
            let mut done_now = 0;
            let (mut now, mut decided_at) = (0, 0);
            let mut acted = false;
            if let Some(run) = &mut run {
                // SAFETY: the others wait, so thread 0 has the desk for itself.
                let desk = unsafe { &mut *desk };
                desk.replies = 0;
                now = globaltimer();
                turns += 1;
                let stop =
                    turns.is_multiple_of(32) && near_shared.stop.load(Ordering::Relaxed) != 0;
                if now.wrapping_sub(start) >= RUN_NS || stop {
                    desk.more = 0;
                }
                let full = events != 0 && written - read_events >= EVENTS as u64 - 64;
                if full {
                    read_events = shared.read.load(Ordering::Relaxed);
                }
                let zeroed =
                    cleaning > 0 && job.finished.load(Ordering::Relaxed) == SWEEPERS as u64;
                let asked = kernel.wanting(good >> 8) & good >> 8;
                // The programs take turns to have their waiting requests looked at.
                let waiting = kernel.wanting(0);
                let later = waiting & u32::MAX << look_from;
                let from = if later != 0 { later } else { waiting };
                let look_at = from.trailing_zeros() as usize; // Or 32.
                able = asked | (if waiting != 0 { 1 << look_at } else { 0 });
                // With nothing to do, only let the clock move now and then.
                acted = desk.more != 0
                    && !full
                    && (able != 0
                        || zeroed
                        || !kernel.is_idle()
                        || now.wrapping_sub(last_turn) > 1_000_000);
                if acted {
                    last_turn = now;
                    if zeroed {
                        fence(Ordering::Acquire);
                        kernel.zeroed(cleaning);
                        turn = ((cleaning / GRAIN) as u64) << 49;
                        cleaning = 0;
                    }
                    kernel.set_clock(now / 1000);
                }
                // Serve every program that wants something, each once. The favourite gets
                // what the others leave, so one request never waits for a long queue of
                // somebody else.
                let mut used = 0;
                loop {
                    if !acted {
                        break;
                    }
                    let program = kernel.next_to_serve_of(able);
                    turn |= program as u64;
                    if program == PROGRAMS {
                        break;
                    }
                    let others = able & !(1 << program);
                    let (_, sent) = kernel.positions(program);
                    let mut broken = false;
                    if sent - reads[program] > (SLOTS - ANSWERS) as u64 {
                        let read = near_shared.ports[program].replies.taken_word();
                        match check_taken(read.load(Ordering::Relaxed), reads[program], sent) {
                            Ok(read) => reads[program] = read,
                            Err(_) => broken = true,
                        }
                    }
                    let room = SLOTS - (sent - reads[program]) as usize;
                    let room = if broken { 0 } else { room.min(ANSWERS - used) };
                    let (from, there) = if program == favourite {
                        let others = (others & asked).count_ones();
                        let share = (BATCH - done_now).saturating_sub(others).max(1);
                        (0, (good & 0xff).trailing_ones().min(share) as usize)
                    } else {
                        (8 + program, (good >> 8 >> program & 1) as usize)
                    };
                    let mut polls = 0;
                    if program == look_at {
                        polls = LOOKS;
                        look_from = (program as u32 + 1) % PROGRAMS as u32;
                    }
                    let polls = polls.min(kernel.waiting(program)).min(room as u32);
                    let count = there.min(room - polls as usize);
                    let done = kernel.answer(
                        run,
                        program,
                        polls,
                        &desk.seen[from..from + count],
                        &mut desk.answers[used..used + room],
                    );
                    if broken {
                        kernel.end_program(program); // It broke its own queue.
                        turn |= ENDED;
                    }
                    for i in 0..done.replies as usize {
                        desk.to[used + i] = program as u64;
                        desk.at[used + i] = sent + i as u64;
                    }
                    used += done.replies as usize;
                    done_now += count as u32;
                    turn |= (done.polled as u64) << 16 | (count as u64) << 32;
                    if count > 0 {
                        desk.next[program] += count as u64;
                        let taken = near_shared.ports[program].requests.taken_word();
                        taken.store(desk.next[program], Ordering::Relaxed);
                    }
                    if others == 0 || done_now >= BATCH || used == ANSWERS {
                        break;
                    }
                    write_event(&mut written, now / 1000, turn | MORE, 0, able);
                    able = others;
                    turn = 0;
                }
                desk.replies = used as u64;
                // Only whoever asks for things can have many to bring at once.
                let next = kernel.likely_next(asked);
                if next < PROGRAMS {
                    desk.favourite = next as u64;
                }
                decided_at = globaltimer();
            }

            // Together again: seal the replies, then write them.
            thread::sync_threads();
            // SAFETY: each thread changes only its own reply, and they wait before reading.
            unsafe {
                let replies = (*desk).replies as usize;
                if replies > 0 {
                    if thread < replies {
                        let answer = &mut (*desk).answers[thread];
                        answer.stamp = stamp((*desk).at[thread], &answer.message.to_words());
                    }
                    thread::sync_threads();
                    let mut which = lane.message;
                    while which - lane.message < replies {
                        if which < replies {
                            let from = &raw mut (*desk).answers[which];
                            let part = lane.quarter_of(from.cast()).read();
                            let to = replies_to((*desk).to[which] as usize);
                            lane.write(to, (*desk).at[which], part);
                        }
                        which += 8;
                    }
                }
            }

            if thread > 0 || !acted {
                continue;
            }
            if done_now > 0 {
                // SAFETY: only this thread uses this part.
                unsafe {
                    let seen = &raw mut (*near).steps_seen;
                    (*near).steps[*seen as usize % STEPS] = StepTimes {
                        look: now.wrapping_sub(looked_at) as u32,
                        decide: decided_at.wrapping_sub(now) as u32,
                        write: globaltimer().wrapping_sub(decided_at) as u32,
                        requests: done_now,
                    };
                    *seen += 1;
                }
            }
            // The programs have their replies. Now the rest of the kernel's work.
            kernel.clean(&[], CLEAN_UNITS);
            if cleaning == 0
                && now.wrapping_sub(start) < RUN_NS - SPARE_NS
                && let Some((first, words)) = kernel.dirty(JOB_WORDS)
            {
                job.first.store(first as u64, Ordering::Relaxed);
                job.words.store(words as u64, Ordering::Relaxed);
                job.finished.store(0, Ordering::Relaxed);
                number += 1;
                job.number.store(number, Ordering::Release);
                cleaning = words;
            }
            let mut used_us = 0;
            if let Some(piece) = kernel.next_piece() {
                let began = globaltimer();
                let length = piece.argument % 8 * 1000;
                while globaltimer().wrapping_sub(began) < length {}
                used_us = globaltimer().wrapping_sub(began).div_ceil(1000);
                // Leave something behind, so that zeroing has something to do.
                pool[piece.code as usize / 8].store(piece.argument | 1, Ordering::Relaxed);
                kernel.piece_done(used_us, &outcome(piece.argument, used_us));
                turn |= 1 << 48;
            }
            write_event(&mut written, now / 1000, turn, used_us, able);
        }
        if thread > 0 {
            return;
        }
        // Let the cleaners finish. The next turn will tell the kernel.
        while cleaning > 0 && job.finished.load(Ordering::Acquire) != SWEEPERS as u64 {
            if globaltimer().wrapping_sub(start) > RUN_NS + SPARE_NS {
                shared.stuck.store(1, Ordering::Relaxed);
                break;
            }
        }
        if cleaning > 0 {
            // They will be told again, which does no harm.
            job.words.store(0, Ordering::Relaxed);
        }
        job.settled.store(number, Ordering::Release);
        shared.written.store(written, Ordering::Relaxed);
        shared.steps.store(shared.steps.load(Ordering::Relaxed) + turns, Ordering::Relaxed);
        shared.runs.store(shared.runs.load(Ordering::Relaxed) + 1, Ordering::Release);
    }

    /// What does one message through the plain queue in video memory cost? One thread sends
    /// and receives eight at a time. Answers the time in ns, and a sum to check.
    #[kernel]
    pub fn queue_cost(near: *mut Near, batches: u64, times: *mut u64) {
        // SAFETY: launched with one thread, which uses this memory alone.
        let (near, times) = unsafe { (&*near, core::slice::from_raw_parts_mut(times, 3)) };
        let mut sum = 0u64;
        {
            let mut sender = plain::Sender::new(&near.ports[0].requests, 0);
            let mut receiver = plain::Receiver::new(&near.ports[0].requests, 0);
            let start = globaltimer();
            for batch in 0..batches {
                for i in 0..8 {
                    let _ = sender.send(&Message::new(batch * 8 + i, 0, [i; 3]));
                }
                while let Some(message) = receiver.receive() {
                    sum = sum.wrapping_add(message.id);
                }
            }
            times[0] = globaltimer().wrapping_sub(start) / (batches * 8);
        }
        let mut sender = Sender::new(&near.ports[1].requests, 0);
        let mut receiver = Receiver::new(&near.ports[1].requests, 0);
        let start = globaltimer();
        for batch in 0..batches {
            for i in 0..8 {
                let _ = sender.send_alone(&Message::new(batch * 8 + i, 0, [i; 3]));
            }
            while let Some(message) = receiver.receive_alone() {
                sum = sum.wrapping_add(message.id);
            }
        }
        times[1] = globaltimer().wrapping_sub(start) / (batches * 8);
        times[2] = sum;
    }

    /// Works through lists made beforehand, one thread for each kernel. Every thread
    /// has `lines` lines, and carries on from `done`.
    #[kernel]
    pub fn replay(
        kernels: *mut Kernel,
        list: *const Line,
        lines: u64,
        lists: u64,
        replies: *mut Message,
        done: *mut u64,
        times: *mut u32,
    ) {
        let mine = thread::index_1d().get();
        // SAFETY: the launcher made room for every thread, and each uses only its own
        // part.
        let (kernel, done) = unsafe { (&mut *kernels.add(mine), &mut *done.add(mine)) };
        let start = globaltimer();
        let mut next = *done;
        // These lists ask for no random numbers, because the processor could not know them.
        let mut run = kernel.begin(&Fresh { number: start, seeds: [[0; 8]; SOURCES] });
        while next < lines && globaltimer().wrapping_sub(start) < RUN_NS {
            // SAFETY: as above; `next` is below `lines`.
            let (line, reply) = unsafe {
                let from = (mine as u64 % lists * lines + next) as usize;
                (&*list.add(from), &mut *replies.add((mine as u64 * lines + next) as usize))
            };
            let began = globaltimer();
            kernel.set_clock(line.now_us);
            if !kernel.submit(&mut run, line.program as usize, &line.request, reply) {
                *reply = Message::new(line.request.id, u32::MAX, [0; 3]);
            }
            kernel.clean(&[], 2);
            // As if cleaners had done the zeroing. Nothing here uses the memory.
            if let Some((_, words)) = kernel.dirty(usize::MAX) {
                kernel.zeroed(words);
            }
            let took = globaltimer().wrapping_sub(began) as u32;
            // SAFETY: as above.
            unsafe { *times.add((mine as u64 * lines + next) as usize) = took };
            next += 1;
        }
        *done = next;
    }
}
