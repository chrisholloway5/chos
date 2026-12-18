//! The entry points of the GPU. Every one ends by itself within 50 ms or so, because
//! Windows resets a GPU that looks stuck for two seconds.

use core::sync::atomic::{AtomicU64, Ordering};

use chos_abi::capability::Issuer;
use chos_abi::message::Message;
use chos_abi::ring::sealed::{Receiver, Sender};
use chos_abi::ring::{self as plain};
use chos_kernel::{
    Board, Fresh, Home, Homes, Kernel, Limits, PROGRAMS, Port, Post, SOURCES, WAITS, World,
};
use cuda_device::debug::globaltimer;
use cuda_device::{SharedArray, cuda_module, kernel, thread};

use crate::caller::call;
use crate::layout::{Os, RUN_NS};
use crate::orders::{MOST_ORDERS, Order, START, carry_out, group_of, program_of};
use crate::serve::{Group, OWN_WORDS, TEAMS, sweep};
use crate::travel::{self, Traveller};
use crate::wide::THREADS;

/// One request of a list made beforehand: who asks, when, and what.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Line {
    pub program: u64,
    pub now_us: u64,
    pub request: Message,
}

/// Prepares one kernel and starts programs that all know each other.
pub fn set_up(kernel: &mut Kernel, pages: u32, limits: &Limits, programs: u32) {
    set_up_group(kernel, 0, pages, limits, programs);
}

/// The same for one of many groups.
fn set_up_group(kernel: &mut Kernel, group: usize, pages: u32, limits: &Limits, programs: u32) {
    kernel.start_group(group, Issuer { machine: 0, boot: 1 }, pages as usize, 0);
    for _ in 0..programs {
        let _ = kernel.start_program(limits);
    }
    for about in 0..programs as usize {
        for to in 0..programs as usize {
            let _ = kernel.introduce(about, to, about as u64);
        }
    }
}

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
    pub homes: *mut Home,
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
    set_up_group(kernel, group, pages, limits, travel::FIRST as u32);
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
        (world, Home::open(town.homes.add(group)), &mut *town.stations.add(group))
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

    /// The same randomness with another number, because no two may be the same.
    fn numbered(fresh: &Fresh, i: usize) -> Fresh {
        Fresh { number: fresh.number.wrapping_add(i as u64), ..*fresh }
    }

    /// Launch with one thread for each kernel. They lie one after the other in memory
    /// that is all zeros.
    #[kernel]
    pub fn start(homes: *mut Home, pages: u32, limits: *const Limits, programs: u32) {
        let mine = thread::index_1d().get();
        // SAFETY: every thread has a kernel of its own, and the launcher keeps all
        // this memory alive.
        let (kernel, limits) = unsafe { (Home::open(homes.add(mine)), &*limits) };
        set_up(kernel, pages, limits, programs);
    }

    /// Starts all groups of a town. Launch with one thread for each.
    #[kernel]
    pub fn start_town(town: *const Town, pages: u32, limits: *const Limits) {
        let group = thread::index_1d().get();
        // SAFETY: as in `start`.
        unsafe { set_up_station(Home::open((*town).homes.add(group)), group, pages, &*limits) };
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

    /// Prepares the kernels of all groups. Launch with one thread for each.
    #[kernel]
    pub fn start_groups(os: *const Os, pages: u32) {
        let group = thread::index_1d().get();
        // SAFETY: as in `start`.
        let kernel = unsafe { Home::open((*os).homes.add(group)) };
        kernel.start_group(group, Issuer { machine: 0, boot: 1 }, pages as usize, 0);
    }

    /// Carries out at most [`MOST_ORDERS`] orders. Launch with one thread, between two runs.
    #[kernel]
    pub fn command(os: *const Os, orders: *mut Order, count: u64) {
        // SAFETY: nobody else runs now, so all of this belongs to this thread.
        let (os, mut kernels, world) = unsafe {
            let os = &*os;
            let groups = os.groups as usize;
            let posts = core::slice::from_raw_parts(os.posts, groups * groups);
            let boards = core::slice::from_raw_parts(os.boards, groups);
            let world = World { boards, outgoing: posts, incoming: posts };
            (os, Homes::new(os.homes, groups), world)
        };
        for i in 0..(count as usize).min(MOST_ORDERS) {
            // SAFETY: the launcher has written this many.
            let order = unsafe { &mut *orders.add(i) };
            carry_out(&mut kernels, world, &numbered(&os.fresh, i), order, |place, is_far| {
                if is_far { os.far.wrapping_add(place) } else { os.near.wrapping_add(place) }
            });
            if order.kind == START && order.answer != 0 {
                let name = order.answer - 1;
                // SAFETY: the name came from the kernel, so there is such a group.
                let room = unsafe { &*os.rooms.add(group_of(name)) };
                let bit = 1 << program_of(name);
                let put = |mask: &AtomicU64, is_in: bool| {
                    let others = mask.load(Ordering::Relaxed) & !bit;
                    mask.store(others | if is_in { bit } else { 0 }, Ordering::Relaxed);
                };
                put(&room.far, order.about != 0);
                put(&room.near, order.about == 0);
            }
        }
    }

    /// Serves the queues of all groups for a while. Launch with blocks of `BLOCK` threads:
    /// first one for each group that is its kernel, then one for every [`TEAMS`] groups that
    /// zeroes memory, then one for every [`TEAMS`] programs on the GPU.
    #[kernel]
    pub fn serve(os: *const Os) {
        static mut OWN: SharedArray<u64, OWN_WORDS, 16> = SharedArray::UNINIT;
        let block = thread::blockIdx_x() as usize;
        let thread = thread::threadIdx_x() as usize;
        // SAFETY: the launcher keeps everything alive.
        let os = unsafe { &*os };
        let groups = os.groups as usize;
        let cleaners = groups.div_ceil(TEAMS);
        let team = thread / THREADS;
        if block >= groups + cleaners {
            let caller = (block - groups - cleaners) * TEAMS + team;
            if thread.is_multiple_of(THREADS) && caller < os.programs as usize {
                // SAFETY: each caller has its own record.
                let me = unsafe { &mut *os.callers.add(caller) };
                if me.name != 0 {
                    let place = (me.name - 1) as u32 as usize;
                    let times = if caller == 0 { os.times } else { core::ptr::null_mut() };
                    // SAFETY: the name came from the kernel, so there is such a place.
                    let (port, end) =
                        unsafe { (&*os.near.add(place), &*os.ends.add(place / PROGRAMS)) };
                    call(port, me, times, end, os.closing != 0);
                }
            }
            return;
        }
        if block >= groups {
            let group = (block - groups) * TEAMS + team;
            if group < groups {
                // SAFETY: there is a room for each group.
                let room = unsafe { &*os.rooms.add(group) };
                sweep(&room.job, os.pool.cast(), thread % THREADS);
            }
            return;
        }
        // SAFETY: this block is the kernel of this group, and there is no other.
        unsafe { Group::new(os, block).serve((&raw mut OWN).cast(), thread) };
    }

    /// What does one message through the plain queue in video memory cost? One thread sends
    /// and receives eight at a time. Answers the time in ns, and a sum to check.
    #[kernel]
    pub fn queue_cost(ports: *const Port, batches: u64, times: *mut u64) {
        // SAFETY: launched with one thread, which uses this memory alone.
        let (ports, times) =
            unsafe { (&*ports.cast::<[Port; 2]>(), core::slice::from_raw_parts_mut(times, 3)) };
        let mut sum = 0u64;
        {
            let mut sender = plain::Sender::new(&ports[0].requests, 0);
            let mut receiver = plain::Receiver::new(&ports[0].requests, 0);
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
        let mut sender = Sender::new(&ports[1].requests, 0);
        let mut receiver = Receiver::new(&ports[1].requests, 0);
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
        homes: *mut Home,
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
        let (kernel, done) = unsafe { (Home::open(homes.add(mine)), &mut *done.add(mine)) };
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
