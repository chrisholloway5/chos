//! What lies where, in video memory and in the PC's memory. All zero bytes is the correct
//! start for all of it.

use core::sync::atomic::{AtomicU64, Ordering};

use chos_kernel::{Board, Fresh, Home, Port, Post, SOURCES};

/// How long one start of the GPU may serve.
pub const RUN_NS: u64 = 50_000_000;
/// No new jobs for the cleaners this long before the end, and the longest anyone waits
/// for them after it.
pub const SPARE_NS: u64 = 5_000_000;

/// Where everything is, and how much of it. The processor fills this in, in its own
/// memory, and the GPU reads it when a run starts.
#[repr(C)]
pub struct Os {
    // In video memory, one for each group.
    pub homes: *mut Home,
    pub boards: *const Board,
    /// The letters from group `a` to group `b` are at `a * groups + b`.
    pub posts: *const Post,
    pub rooms: *mut Room,
    /// The queues of programs on the GPU, `PROGRAMS` for each group.
    pub near: *const Port,
    /// The same for programs on the PC, in the PC's memory.
    pub far: *const Port,
    pub pool: *mut AtomicU64,
    /// Programs on the GPU.
    pub callers: *mut Caller,
    /// [`MOST_TIMES`] for the first caller: how long each of its requests took, in ns.
    pub times: *mut u32,
    /// In the PC's memory: one for each group, and [`EVENTS`] for each group or none.
    pub ends: *const RunEnd,
    pub events: *const Event,
    pub groups: u64,
    /// How many programs run on the GPU.
    pub programs: u64,
    /// Not zero if those programs send nothing new in this run.
    pub closing: u64,
    /// New randomness for each run. The processor removes it when the run is over.
    pub fresh: Fresh,
}

/// Numbers in a [`Fresh`].
pub const FRESH_WORDS: usize = size_of::<Fresh>() / 8;
const _: () = assert!(FRESH_WORDS == 1 + SOURCES * 4);

/// What a group and the processor tell each other, in the PC's memory.
#[repr(C, align(64))]
pub struct RunEnd {
    /// Runs that this group has finished.
    pub runs: AtomicU64,
    /// How many events there are.
    pub written: AtomicU64,
    /// How many turns the kernel had.
    pub steps: AtomicU64,
    /// The cleaners did not finish in time.
    pub stuck: AtomicU64,
    /// Written by the processor: how many events it has read.
    pub read: AtomicU64,
    /// The same: it asks the group to finish. Each group has its own, because the GPU reads
    /// one place in the PC's memory only once in a microsecond, and 64 groups would queue.
    pub stop: AtomicU64,
    _pad: [u64; 2],
}

/// Events each group can write down before the processor has read them.
pub const EVENTS: usize = 1 << 16;
/// Added to the program in [`Event::served`] if it had broken its queue and was ended.
pub const ENDED: u64 = 1 << 15;
/// Also added if there was more in its queue after this turn.
pub const ASKS_MORE: u64 = 1 << 14;
/// More programs were served in the same turn.
pub const MORE: u64 = 1 << 47;
/// Instead of all the others: a run of the GPU began, with new randomness.
pub const BEGAN: u64 = u64::MAX;
/// Memory to be zeroed is counted in so many words.
pub const GRAIN: usize = 64;

/// How a kernel served one program. The processor repeats it with its own copy.
#[repr(C)]
pub struct Event {
    /// Position in the list, plus one. Written last.
    stamp: AtomicU64,
    now_us: AtomicU64,
    /// Program, polled, taken: 16 bits each, with the bits above. Then one bit for
    /// whether a piece ran, and how much memory was found to be zeroed before this turn,
    /// in [`GRAIN`]s.
    served: AtomicU64,
    /// How long the piece took.
    used_us: AtomicU64,
    /// Which programs had asked for something, one bit for each.
    asked: AtomicU64,
    _pad: [u64; 3],
}

impl Event {
    /// The processor's way to read an event. `None` if it is not there yet.
    pub fn read(&self, position: u64) -> Option<[u64; 4]> {
        if self.stamp.load(Ordering::Acquire) != position + 1 {
            return None;
        }
        let read = |value: &AtomicU64| value.load(Ordering::Relaxed);
        Some([read(&self.now_us), read(&self.served), read(&self.used_us), read(&self.asked)])
    }

    pub fn write(&self, position: u64, [now_us, served, used_us, asked]: [u64; 4]) {
        self.now_us.store(now_us, Ordering::Relaxed);
        self.served.store(served, Ordering::Relaxed);
        self.used_us.store(used_us, Ordering::Relaxed);
        self.asked.store(asked, Ordering::Relaxed);
        self.stamp.store(position + 1, Ordering::Release);
    }
}

/// What lies next to each kernel, in video memory.
#[repr(C)]
pub struct Room {
    /// Which programs of the group run on the PC and which on the GPU, one bit for each.
    pub far: AtomicU64,
    pub near: AtomicU64,
    /// How often the fetchers of far and of near queues looked, and how often the writers
    /// wrote.
    pub looks: [AtomicU64; 3],
    _pad: [u64; 3],
    pub job: Job,
    pub steps_seen: u64,
    pub steps: [StepTimes; STEPS],
}

/// One turn that took new requests.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct StepTimes {
    /// From seeing them until the replies were ready to be written, in ns.
    pub decide: u32,
    /// How many new requests were done.
    pub requests: u32,
}
/// The last turns are kept.
pub const STEPS: usize = 4096;

/// What a kernel asks of its cleaners.
#[repr(C, align(64))]
pub struct Job {
    /// Goes up with every job. Written last.
    pub number: AtomicU64,
    pub first: AtomicU64,
    pub words: AtomicU64,
    /// How many cleaners have finished this job.
    pub finished: AtomicU64,
    /// `number` when the last run ended, when all jobs were done.
    pub settled: AtomicU64,
}

/// What a program on the GPU does all the time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Habit {
    /// How many requests it keeps open, at most 64.
    pub window: u64,
    /// If not zero, it only waits, for this many us each time, for what never comes.
    pub waits_us: u64,
    /// If not zero, it takes one page of memory and gives it back, again and again. Then it
    /// keeps at most [`MOST_HELD`] requests open.
    pub takes_memory: u64,
}

impl Habit {
    /// Asks for nothing but an answer.
    pub const fn asks(window: u64) -> Self {
        Habit { window, waits_us: 0, takes_memory: 0 }
    }

    pub const fn waits(window: u64, waits_us: u64) -> Self {
        Habit { window, waits_us, takes_memory: 0 }
    }

    pub const fn takes_memory(window: u64) -> Self {
        Habit { window, waits_us: 0, takes_memory: 1 }
    }
}

/// Handles to memory that such a program has at one time.
pub const MOST_HELD: usize = 8;

/// A program on the GPU that asks the kernel for things, and how far it got.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Caller {
    /// Its name plus one, or zero if there is none.
    pub name: u64,
    pub habit: Habit,
    pub sent: u64,
    pub received: u64,
    pub wrong: u64,
    /// How many times were written down.
    pub timed: u64,
    /// One bit for each request that is open, by the end of its number.
    pub open: u64,
    /// Runs at whose end it had waited far too long for something.
    pub stalled: u64,
    /// One bit for each request that gives memory back, like `open`.
    pub gives_back: u64,
    /// The memory it has, and how many handles those are.
    pub held: [u64; MOST_HELD],
    pub holds: u64,
}
/// How many times a program on the GPU can write down.
pub const MOST_TIMES: usize = 1 << 17;
