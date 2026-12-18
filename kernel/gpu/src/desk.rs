//! How requests get from the queues of the programs to the thread that decides, and its
//! replies back to them.
//!
//! The kernel of a group is one block of threads, and only one of them decides. Others do
//! nothing but look at queues: 32 at those in video memory, and twice 32 at those in the
//! PC's memory, which is far away. What they find they put on the **desk**, which lies in
//! the block's own memory. Another 32 seal the replies and write them. So the thread that
//! decides never waits for a trip.
//!
//! For every program the desk has eight places for letters. A letter for position `n` lies
//! at place `n % 8`. These rules keep it right without any lock:
//!
//! - Only the thread that decides changes `next`, the position it will take next.
//! - A letter goes on the desk only if its position is below `next + 8`. So whatever lay
//!   there before has been taken.
//! - Two may have fetched the same letter, and one of them may be very late. So each
//!   claims the place first, with a number that only goes up.
//! - `marks` is written when the letter is complete, and `there` after that. Whoever sees
//!   the mark also sees the whole letter.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use chos_abi::ring::sealed::Sealed;
use chos_kernel::{PROGRAMS, Port};
use cuda_device::{ptx_asm, warp};

use crate::wide::{Lane, Part, THREADS, whole};

/// Places for each program.
pub const PLACES: usize = 8;
/// Places for replies that have not been written yet.
pub const ANSWERS: usize = 32;
/// In `to`: another program can notice what this request did.
pub const REACHES: u64 = 1 << 32;

#[repr(C)]
pub struct Desk {
    /// Only touched by whoever has claimed the place, and by the thread that decides.
    letters: [[Sealed; PLACES]; PROGRAMS],
    /// The replies, and for each its program and its position in the queue. Filled by the
    /// thread that decides, from `made` on, and read by the writers up to it.
    pub answers: [Sealed; ANSWERS],
    pub to: [AtomicU64; ANSWERS],
    pub at: [AtomicU64; ANSWERS],
    claimed: [[AtomicU64; PLACES]; PROGRAMS],
    /// The position of the letter at each place, plus one.
    marks: [[AtomicU64; PLACES]; PROGRAMS],
    pub next: [AtomicU64; PROGRAMS],
    /// How many replies each program says it has read.
    pub read: [AtomicU64; PROGRAMS],
    /// The same, but checked. Only for the thread that decides.
    pub checked: [AtomicU64; PROGRAMS],
    /// The keys of their queues.
    pub keys: [AtomicU64; PROGRAMS],
    /// Which programs may have a letter here, one bit for each.
    pub there: AtomicU64,
    /// How many replies were made and how many written, in this run.
    pub made: AtomicU64,
    pub written: AtomicU64,
    /// Not zero as long as this run goes on.
    pub open: AtomicU64,
    /// The processor asks to finish early.
    pub stop: AtomicU64,
    /// There may be mail from other groups.
    pub mail: AtomicU64,
}

/// Numbers in a desk. The kernel that works at it comes after it.
pub const DESK_WORDS: usize = size_of::<Desk>().next_multiple_of(16) / 8;

/// For the threads of one block: what was written before this is there for whoever sees
/// what is written after it. Much quicker than a fence for the whole machine.
#[inline(always)]
pub fn settle() {
    // SAFETY: a fence only puts things in order.
    unsafe { ptx_asm!("fence.acq_rel.cta;", clobber("memory"),) };
}

#[inline(always)]
pub fn get(number: &AtomicU64) -> u64 {
    number.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn set(number: &AtomicU64, value: u64) {
    number.store(value, Ordering::Relaxed);
}

/// Gives every thread of the 32 what thread `from` has.
#[inline(always)]
pub fn same(value: u64, from: usize) -> u64 {
    warp::shuffle_u64_sync(u32::MAX, value, from as u32)
}

impl Desk {
    /// Clears the desk for a new run. `next` and the rest must be set after this, and then
    /// `open`.
    pub fn clear(&self) {
        for program in 0..PROGRAMS {
            for place in 0..PLACES {
                set(&self.claimed[program][place], 0);
                set(&self.marks[program][place], 0);
            }
        }
        for number in [&self.stop, &self.there, &self.made, &self.written] {
            set(number, 0);
        }
        set(&self.mail, 1);
    }

    /// Is there a letter for this position?
    #[inline(always)]
    pub fn has(&self, program: usize, position: u64) -> bool {
        get(&self.marks[program % PROGRAMS][position as usize % PLACES]) == position + 1
    }

    /// The letters from `next` on, at most `most`, that lie side by side.
    ///
    /// # Safety
    ///
    /// Only for the thread that decides. It must be done with them before it calls `took`.
    #[inline(always)]
    pub unsafe fn letters(&self, program: usize, next: u64, most: usize) -> &[Sealed] {
        let first = next as usize % PLACES;
        let mut count = 0;
        while count < most && first + count < PLACES && self.has(program, next + count as u64) {
            count += 1;
        }
        settle();
        // SAFETY: nobody writes at these places before `next` has moved on.
        unsafe {
            let first = (&raw const self.letters[program]).cast::<Sealed>().add(first);
            core::slice::from_raw_parts(first, count)
        }
    }

    /// The thread that decides is done with everything before `next`, which must have been
    /// followed by `settle`. Answers whether the next letter is already here.
    #[inline(always)]
    pub fn took(&self, program: usize, next: u64) -> bool {
        set(&self.next[program], next);
        let has_more = self.has(program, next);
        if !has_more {
            self.there.fetch_and(!(1 << program), Ordering::Relaxed);
            // Perhaps one came just now, and what we removed was the note about it.
            settle();
            if self.has(program, next) {
                self.there.fetch_or(1 << program, Ordering::Relaxed);
            }
        }
        has_more
    }

    /// Puts one whole letter on the desk, unless somebody else has. All 32 threads call this
    /// together, each with its part. Returns whether this thread must mark the place.
    #[inline(always)]
    fn put(&self, lane: &Lane, program: usize, position: u64, part: Part, good: bool) -> bool {
        let place = position as usize % PLACES;
        let mut mine = false;
        if good && lane.is_first() {
            let claimed = &self.claimed[program % PROGRAMS][place];
            let before = get(claimed);
            mine = before <= position
                && claimed
                    .compare_exchange(before, position + 1, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok();
        }
        if same(mine as u64, lane.first()) != 0 {
            let letter = (&raw const self.letters[program % PROGRAMS][place]).cast::<u64>();
            // SAFETY: the place is ours, and each thread has its own quarter.
            unsafe { lane.quarter_of(letter.cast_mut()).write_volatile(part) };
        }
        mine
    }
}

/// 32 threads that look at the queues of `programs` until the desk is closed. Each look
/// brings the next request of every program, and eight of the program that sent something
/// last. `rest` is called in every look by one thread. For each program, only one such group
/// of threads may have `tells_reads`: what a program has read must never seem to go back.
///
/// # Safety
///
/// `ports` must be [`PROGRAMS`] ports that stay alive.
#[inline(always)]
pub unsafe fn fetch(
    desk: &Desk,
    ports: *const Port,
    programs: u32,
    thread: usize,
    tells_reads: bool,
    mut rest: impl FnMut(),
) -> u64 {
    // SAFETY: the caller promises this. They are only used through atomics.
    let ports = unsafe { &*ports.cast::<[Port; PROGRAMS]>() };
    let lane = Lane::new(thread);
    let own = thread % PROGRAMS;
    let wants = |program: usize| programs >> program & 1 != 0;
    let (low, high) = (lane.message, lane.message + 8);
    let keys = get(&desk.keys[own]);
    let (key_low, key_high) = (same(keys, low), same(keys, high));
    // The program that sent something last, if any.
    let mut busy = PROGRAMS;
    let mut looks = 0u64;
    let mut missing = 0;
    while same(get(&desk.open), 0) != 0 {
        if thread == 0 {
            rest();
        }
        if programs == 0 {
            continue;
        }
        // The first 16 threads know which letter of each program is missing, and the other 16
        // up to where there is room for it.
        let next = get(&desk.next[own]);
        if missing < next {
            missing = next;
        }
        while missing < next + PLACES as u64 && desk.has(own, missing) {
            missing += 1;
        }
        let known = if thread < PROGRAMS { missing } else { next + PLACES as u64 };
        let favourite = busy % PROGRAMS;
        let (at_low, at_high) = (same(known, low), same(known, high));
        let at_first = same(known, favourite) + lane.message as u64;
        let room = |program: usize, position: u64| position < same(known, PROGRAMS + program);
        let is_busy = busy < PROGRAMS;
        let look_many = room(favourite, at_first) & is_busy;
        let look_low = room(low, at_low) & wants(low) & (low != busy);
        let look_high = room(high, at_high) & wants(high) & (high != busy);
        // Ask for everything at once, and only then wait for it. Every place that is read
        // makes the trip longer, so read only what may matter.
        let tells = tells_reads && thread < PROGRAMS && wants(own);
        let tells = tells && (is_busy || looks.is_multiple_of(8));
        let mut has_read = 0;
        if tells {
            has_read = get(ports[own].replies.taken_word());
        }
        looks += 1;
        let (mut many, mut one, mut other) = (Part(0, 0), Part(0, 0), Part(0, 0));
        if look_many {
            many = lane.read(&ports[favourite].requests, at_first);
        }
        if look_low {
            one = lane.read(&ports[low].requests, at_low);
        }
        if look_high {
            other = lane.read(&ports[high].requests, at_high);
        }
        if tells {
            set(&desk.read[own], has_read);
        }
        let good_low = lane.fits(key_low, at_low, one) & look_low;
        let good_high = lane.fits(key_high, at_high, other) & look_high;
        let mut found = whole(good_low) | whole(good_high) << 8;
        let mut good_many = false;
        if is_busy {
            good_many = lane.fits(same(keys, favourite), at_first, many) & look_many;
            found |= if whole(good_many) != 0 { 1 << favourite } else { 0 };
        }
        if found != 0 {
            let mark_many = is_busy && desk.put(&lane, favourite, at_first, many, good_many);
            let mark_low = desk.put(&lane, low, at_low, one, good_low);
            let mark_high = desk.put(&lane, high, at_high, other, good_high);
            settle();
            warp::sync_mask(u32::MAX);
            let mark = |yes: bool, program: usize, position: u64| {
                if yes {
                    set(&desk.marks[program][position as usize % PLACES], position + 1);
                }
            };
            mark(mark_many, favourite, at_first);
            mark(mark_low, low, at_low);
            mark(mark_high, high, at_high);
            settle();
            warp::sync_mask(u32::MAX);
            // Only who put it there says so. Somebody else may be late, and the letter taken:
            // then the program would seem to ask for more.
            let tell = |yes: bool, program: usize| if yes { 1 << program } else { 0u64 };
            let mine = tell(mark_many, favourite) | tell(mark_low, low) | tell(mark_high, high);
            if mine != 0 {
                desk.there.fetch_or(mine, Ordering::Relaxed);
            }
        }
        // Whoever comes next in the row has the next turn.
        let later = if is_busy { found & (u32::MAX << busy << 1) } else { 0 };
        busy = if later != 0 { later } else { found | 1 << PROGRAMS }.trailing_zeros() as usize;
    }
    looks
}

/// 32 threads that seal the replies and write them into the queues, up to eight at once,
/// until the desk is closed. `port` says where the queues of a program are. Returns how
/// often they wrote.
///
/// # Safety
///
/// Only for 32 threads of one block.
#[inline(always)]
pub unsafe fn write<'a>(desk: *const Desk, thread: usize, port: impl Fn(usize) -> &'a Port) -> u64 {
    let lane = Lane::new(thread);
    // SAFETY: the rest of the desk is shared as said above.
    let (desk, answers) = unsafe { (&*desk, (&raw const (*desk).answers).cast::<Sealed>()) };
    let (mut done, mut times) = (0, 0);
    loop {
        // In this order: nothing is made after the desk was closed.
        let is_open = same(get(&desk.open), 0) != 0;
        settle();
        let made = same(get(&desk.made), 0);
        if made == done {
            if is_open {
                continue;
            }
            return times;
        }
        settle();
        times += 1;
        let count = (made - done).min(8);
        let place = (done as usize + lane.message) % ANSWERS;
        let is_mine = (lane.message as u64) < count;
        let (to, at) = (get(&desk.to[place]), get(&desk.at[place]));
        let program = to as usize % PROGRAMS;
        let key = get(&desk.keys[program]);
        // SAFETY: nobody changes these before `written` says so.
        let part = unsafe { lane.quarter_of(answers.add(place).cast_mut().cast()).read_volatile() };
        let part = lane.seal(key, at, part);
        if warp::ballot_sync(u32::MAX, is_mine && to & REACHES != 0) != 0 {
            // Whoever notices one of these calls must also see what was written before it.
            fence(Ordering::AcqRel);
        }
        if is_mine {
            lane.write(&port(program).replies, at, part);
        }
        done += count;
        settle();
        warp::sync_mask(u32::MAX);
        if thread == 0 {
            set(&desk.written, done);
        }
    }
}

const _: () = assert!(THREADS == 2 * PROGRAMS && ANSWERS.is_multiple_of(PLACES));
