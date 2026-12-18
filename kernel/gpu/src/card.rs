//! Keeps the kernels of all groups running on the GPU, in short runs that follow each
//! other. This is the helper: it starts the GPU and brings randomness, and decides nothing.

use std::error::Error;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chos_kernel::{Board, Fresh, Home, Kernel, Limits, PROGRAMS, Port, Post, SOURCES};
use cuda_core::{CudaContext, CudaStream, DeviceBuffer, LaunchConfig, PinnedHostBuffer};

use crate::kernels::gpu;
use crate::layout::{
    Caller, EVENTS, Event, FRESH_WORDS, MOST_TIMES, Os, RUN_NS, Room, RunEnd, SPARE_NS, STEPS,
    StepTimes,
};
use crate::orders::{MOST_ORDERS, Order, START, group_of};
use crate::serve::{BLOCK, TEAMS};

pub const ONE: LaunchConfig =
    LaunchConfig { grid_dim: (1, 1, 1), block_dim: (1, 1, 1), shared_mem_bytes: 0 };

#[derive(Clone, Copy, Debug)]
pub struct Setup {
    pub groups: usize,
    /// Pages of memory for each group.
    pub pages: usize,
    /// Room for programs on the GPU.
    pub callers: usize,
    /// Whether the GPU writes down every turn.
    pub events: bool,
}

pub struct Card {
    context: Arc<CudaContext>,
    module: gpu::LoadedModule,
    stream: Arc<CudaStream>,
    pub setup: Setup,
    /// In video memory, where they stay between runs: see [`Os`].
    kernels: DeviceBuffer<u8>,
    boards: DeviceBuffer<u8>,
    posts: DeviceBuffer<u8>,
    rooms: DeviceBuffer<u8>,
    near: DeviceBuffer<u8>,
    callers: DeviceBuffer<u8>,
    pool: DeviceBuffer<u64>,
    times: DeviceBuffer<u32>,
    /// In the PC's memory.
    far: PinnedHostBuffer<u8>,
    ends: PinnedHostBuffer<u8>,
    events: PinnedHostBuffer<u8>,
    os: PinnedHostBuffer<u8>,
    /// What the GPU should know about the programs that run on it. Written before a run.
    specs: Vec<Caller>,
    pub launched: u64,
    /// Runs in which the programs on the GPU sent nothing.
    closings: u64,
    launched_at: Instant,
    pub longest: Duration,
    /// The randomness of every run, for the processor's own kernels.
    pub given: Vec<Fresh>,
}

/// Everything there is in video memory, and the queues in the PC's memory.
pub struct Saved(Vec<Vec<u8>>);

/// A number from the processor's own source of randomness.
fn processor_random() -> Option<u64> {
    if !std::arch::is_x86_feature_detected!("rdseed") {
        return None;
    }
    let mut value = 0;
    for _ in 0..1000 {
        // SAFETY: the processor has this instruction.
        if unsafe { std::arch::x86_64::_rdseed64_step(&mut value) } == 1 {
            return Some(value);
        }
        std::hint::spin_loop();
    }
    None
}

/// New randomness from the operating system and from the processor.
pub fn fresh() -> Result<Fresh, Box<dyn Error>> {
    let mut random = [0u8; 40];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    let number = u64::from_le_bytes(random[..8].try_into()?);
    let mut fresh = Fresh { number, seeds: [[0; 8]; SOURCES] };
    for (word, from) in fresh.seeds[0].iter_mut().zip(random[8..].as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*from);
    }
    for pair in fresh.seeds[1].as_chunks_mut::<2>().0 {
        let value = processor_random().ok_or("this processor gives no random numbers")?;
        (pair[0], pair[1]) = (value as u32, (value >> 32) as u32);
    }
    Ok(fresh)
}

pub fn fresh_words(fresh: &Fresh) -> [u64; FRESH_WORDS] {
    // SAFETY: the same size, and `Fresh` has no padding.
    unsafe { std::mem::transmute(*fresh) }
}

/// `Limits` as numbers, because only those can be copied to shared memory.
pub fn limit_words(limits: &Limits) -> [u64; size_of::<Limits>() / 8] {
    // SAFETY: the same size, and `Limits` has no padding.
    unsafe { std::mem::transmute(*limits) }
}

impl Card {
    /// Starts the kernels of all groups. There are no programs yet.
    pub fn start(setup: Setup) -> Result<Self, Box<dyn Error>> {
        let Setup { groups, pages, callers, events } = setup;
        let context = CudaContext::new(0)?;
        let stream = context.default_stream();
        let module = gpu::load(&context)?;
        let video = |bytes: usize| DeviceBuffer::<u8>::zeroed(&stream, bytes.max(64));
        let pinned = |bytes: usize| PinnedHostBuffer::<u8>::zeroed(&context, bytes.max(64));
        let event_room = if events { groups * EVENTS * size_of::<Event>() } else { 0 };
        let ports = groups * PROGRAMS * size_of::<Port>();
        let mut card = Card {
            kernels: video(groups * size_of::<Home>())?,
            boards: video(groups * size_of::<Board>())?,
            posts: video(groups * groups * size_of::<Post>())?,
            rooms: video(groups * size_of::<Room>())?,
            near: video(ports)?,
            callers: video(callers * size_of::<Caller>())?,
            pool: DeviceBuffer::zeroed(&stream, groups * Kernel::pool_words(pages))?,
            times: DeviceBuffer::zeroed(&stream, MOST_TIMES)?,
            far: pinned(ports)?,
            ends: pinned(groups * size_of::<RunEnd>())?,
            events: pinned(event_room)?,
            os: pinned(size_of::<Os>())?,
            specs: vec![],
            context: context.clone(),
            module,
            stream: stream.clone(),
            setup,
            launched: 0,
            closings: 0,
            launched_at: Instant::now(),
            longest: Duration::ZERO,
            given: vec![],
        };
        let events_at = card.events.as_ptr();
        // SAFETY: nobody else uses this memory yet. It is big enough, page-aligned, and all
        // zeros, which is valid.
        let os = unsafe { &mut *card.os.as_mut_ptr().cast::<Os>() };
        os.homes = card.kernels.cu_deviceptr() as _;
        os.boards = card.boards.cu_deviceptr() as _;
        os.posts = card.posts.cu_deviceptr() as _;
        os.rooms = card.rooms.cu_deviceptr() as _;
        os.near = card.near.cu_deviceptr() as _;
        os.callers = card.callers.cu_deviceptr() as _;
        os.pool = card.pool.cu_deviceptr() as _;
        os.times = card.times.cu_deviceptr() as _;
        os.far = card.far.as_ptr().cast();
        os.ends = card.ends.as_ptr().cast();
        os.events = if events { events_at.cast() } else { std::ptr::null() };
        os.groups = groups as u64;
        let shape = LaunchConfig { grid_dim: (groups as u32, 1, 1), ..ONE };
        // SAFETY: one thread for each kernel. All memory outlives the wait below.
        unsafe { card.module.start_groups(&card.stream, shape, card.os_at(), pages as u32)? };
        card.stream.synchronize()?;
        Ok(card)
    }

    fn os_at(&self) -> *const Os {
        self.os.as_ptr().cast()
    }

    fn set_fresh(&mut self, fresh: &Fresh) {
        // SAFETY: only called while the GPU does not run.
        unsafe { (*self.os.as_mut_ptr().cast::<Os>()).fresh = *fresh };
    }

    fn set_closing(&mut self, closing: u64) {
        // SAFETY: only called while the GPU does not run.
        unsafe { (*self.os.as_mut_ptr().cast::<Os>()).closing = closing };
    }

    /// The queues of programs on the PC, by their place among all programs.
    pub fn ports(&self) -> &'static [Port] {
        let count = self.setup.groups * PROGRAMS;
        // SAFETY: only atomics are used. The memory lives as long as `self`, and the only
        // user is `Live`, which owns this card.
        unsafe { std::slice::from_raw_parts(self.far.as_ptr().cast(), count) }
    }

    pub fn ends(&self) -> &'static [RunEnd] {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts(self.ends.as_ptr().cast(), self.setup.groups) }
    }

    /// What one group has written down. Empty unless that was asked for.
    pub fn events(&self, group: usize) -> &'static [Event] {
        if !self.setup.events {
            return &[];
        }
        // SAFETY: as above.
        unsafe {
            let first = self.events.as_ptr().cast::<Event>().add(group * EVENTS);
            std::slice::from_raw_parts(first, EVENTS)
        }
    }

    /// Lets the GPU carry out some orders. Only after `stop`, or before the first run.
    /// Returns the randomness of each launch, with how many orders it was for.
    pub fn command(&mut self, orders: &mut [Order]) -> Result<Vec<(Fresh, usize)>, Box<dyn Error>> {
        let mut given = vec![];
        for orders in orders.chunks_mut(MOST_ORDERS) {
            let fresh = fresh()?;
            self.set_fresh(&fresh);
            let words = size_of::<Order>() / 8;
            let mut room = PinnedHostBuffer::<u64>::zeroed(&self.context, MOST_ORDERS * words)?;
            let at = room.as_mut_ptr().cast::<Order>();
            let start = Instant::now();
            // SAFETY: there is room for all of them, and we wait before we read.
            unsafe {
                std::ptr::copy_nonoverlapping(orders.as_ptr(), at, orders.len());
                let count = orders.len() as u64;
                self.module.command(&self.stream, ONE, self.os_at(), at, count)?;
                self.stream.synchronize()?;
                std::ptr::copy_nonoverlapping(at, orders.as_mut_ptr(), orders.len());
            }
            self.longest = self.longest.max(start.elapsed());
            given.push((fresh, orders.len()));
        }
        Ok(given)
    }

    /// Starts programs on the GPU: how many requests each keeps open, and for how long it
    /// waits each time, or zero if it asks for nothing but an answer.
    pub fn add_callers(
        &mut self,
        limits: &Limits,
        kinds: &[(u64, u64)],
    ) -> Result<(), Box<dyn Error>> {
        let start = Order { limits: *limits, ..Order::new(START, 0, 0) };
        let mut orders = vec![start; kinds.len()];
        self.command(&mut orders)?;
        for (order, &(window, waits_us)) in orders.iter().zip(kinds) {
            if order.answer == 0 {
                return Err("there is no room for another program".into());
            }
            let caller = Caller { name: order.answer, window, waits_us, ..Caller::default() };
            self.specs.push(caller);
        }
        if self.specs.len() > self.setup.callers {
            return Err("more programs than there is room for".into());
        }
        let mut all = self.specs.clone();
        all.resize(self.setup.callers, Caller::default());
        self.callers.copy_from_host(&self.stream, bytes_of(&all))?;
        Ok(())
    }

    /// How many programs on the GPU each group has.
    pub fn spread(&self) -> Vec<usize> {
        let mut spread = vec![0; self.setup.groups];
        for caller in &self.specs {
            spread[group_of(caller.name - 1)] += 1;
        }
        spread
    }

    fn launch(&mut self) -> Result<(), Box<dyn Error>> {
        let fresh = fresh()?;
        self.set_fresh(&fresh);
        self.set_stop(0);
        if self.setup.events {
            self.given.push(fresh);
        }
        // SAFETY: the GPU does not run.
        unsafe { (*self.os.as_mut_ptr().cast::<Os>()).programs = self.specs.len() as u64 };
        let groups = self.setup.groups;
        let blocks = groups + groups.div_ceil(TEAMS) + self.specs.len().div_ceil(TEAMS);
        if blocks > self.context.multiprocessor_count()? as usize {
            return Err("not all groups and programs could run at the same time".into());
        }
        let shape = LaunchConfig {
            grid_dim: (blocks as u32, 1, 1),
            block_dim: (BLOCK as u32, 1, 1),
            ..ONE
        };
        // SAFETY: blocks of the size that `serve` requires, and never two runs at
        // once. `drop` waits for the GPU before any memory is freed.
        unsafe { self.module.serve(&self.stream, shape, self.os_at())? };
        self.launched += 1;
        self.launched_at = Instant::now();
        // Windows may hold work back until it is asked about.
        self.stream.query()?;
        Ok(())
    }

    fn all_done(&self) -> bool {
        self.ends().iter().all(|end| end.runs.load(Ordering::Acquire) == self.launched)
    }

    /// After a run: is all well? And nobody should find the randomness later.
    fn check_run(&mut self) -> Result<(), Box<dyn Error>> {
        self.stream.synchronize()?;
        self.set_fresh(&Fresh { number: 0, seeds: [[0; 8]; SOURCES] });
        if !self.all_done() {
            return Err("a run on the GPU did not end properly".into());
        }
        if self.ends().iter().any(|end| end.stuck.load(Ordering::Acquire) != 0) {
            return Err("the cleaners did not finish in time".into());
        }
        if self.launched > 0 {
            self.longest = self.longest.max(self.launched_at.elapsed());
        }
        Ok(())
    }

    /// Starts the GPU half again if its time ran out. The kernels carry on where they were.
    pub fn keep_running(&mut self) -> Result<(), Box<dyn Error>> {
        if self.all_done() {
            self.check_run()?;
            self.launch()?;
        }
        Ok(())
    }

    /// Lets the GPU work for so many whole runs.
    pub fn run(&mut self, runs: u64) -> Result<(), Box<dyn Error>> {
        for _ in 0..runs {
            self.keep_running()?;
            self.check_run()?;
        }
        Ok(())
    }

    fn set_stop(&self, value: u64) {
        for end in self.ends() {
            end.stop.store(value, Ordering::Release);
        }
    }

    pub fn stop(&mut self) -> Result<(), Box<dyn Error>> {
        self.set_stop(1);
        self.check_run()
    }

    /// Copies everything. Only after `stop`.
    pub fn save(&self) -> Result<Saved, Box<dyn Error>> {
        let mut all = vec![];
        for part in
            [&self.kernels, &self.boards, &self.posts, &self.rooms, &self.near, &self.callers]
        {
            all.push(part.to_host_vec(&self.stream)?);
        }
        all.push(bytes_of(&self.pool.to_host_vec(&self.stream)?).to_vec());
        all.push(self.far.as_slice().to_vec());
        Ok(Saved(all))
    }

    /// Fills all of it with nonsense first, and then puts the copy back. Only after `stop`.
    pub fn restore(&mut self, saved: &Saved) -> Result<(), Box<dyn Error>> {
        let Card { kernels, boards, posts, rooms, near, callers, stream, .. } = self;
        for (part, copy) in [kernels, boards, posts, rooms, near, callers].into_iter().zip(&saved.0)
        {
            part.copy_from_host(stream, &vec![0xee; copy.len()])?;
            part.copy_from_host(stream, copy)?;
        }
        let pool: Vec<u64> =
            saved.0[6].as_chunks::<8>().0.iter().map(|word| u64::from_le_bytes(*word)).collect();
        self.pool.copy_from_host(&self.stream, &pool)?;
        self.far.as_mut_slice().copy_from_slice(&saved.0[7]);
        Ok(())
    }

    /// What the programs on the GPU did, in the order they were added. Only after `stop`.
    pub fn callers(&self) -> Result<Vec<Caller>, Box<dyn Error>> {
        let bytes = self.callers.to_host_vec(&self.stream)?;
        Ok(things(&bytes, self.specs.len()))
    }

    /// Checks all answers that programs on the GPU had, and counts them. First one more run
    /// answers what is still open.
    pub fn check_callers(&mut self) -> Result<u64, Box<dyn Error>> {
        self.set_closing(1);
        self.run(1)?;
        self.set_closing(0);
        self.closings += 1;
        let callers = self.callers()?;
        for caller in &callers {
            let is_silent = caller.window > 0 && caller.received == 0;
            let is_open = caller.sent != caller.received || caller.stalled != 0;
            if caller.wrong != 0 || is_open || is_silent {
                return Err(format!("wrong answers, or none: {caller:?}").into());
            }
        }
        Ok(callers.iter().map(|caller| caller.received).sum())
    }

    /// How long the requests of the first program on the GPU took, in ns.
    pub fn times(&self) -> Result<Vec<u64>, Box<dyn Error>> {
        let count = self.callers()?.first().map_or(0, |caller| caller.timed as usize);
        let times = self.times.to_host_vec(&self.stream)?;
        Ok(times[..count].iter().map(|&time| time as u64).collect())
    }

    /// The last turns of one group that answered something, and how often its fetchers
    /// looked at the far and the near queues.
    pub fn steps(&self, group: usize) -> Result<(Vec<StepTimes>, [u64; 3]), Box<dyn Error>> {
        let bytes = self.rooms.to_host_vec(&self.stream)?;
        // SAFETY: the copy is big enough, and any numbers are valid. `Room` is only looked
        // at where its alignment does not matter.
        unsafe {
            let room = bytes.as_ptr().cast::<Room>().add(group);
            let looks = std::ptr::addr_of!((*room).looks).cast::<[u64; 3]>().read_unaligned();
            let seen = std::ptr::addr_of!((*room).steps_seen).read_unaligned() as usize;
            let steps = std::ptr::addr_of!((*room).steps).cast::<StepTimes>();
            let steps = (0..seen.min(STEPS)).map(|i| steps.add(i).read_unaligned());
            Ok((steps.collect(), looks))
        }
    }

    pub fn pool_words(&self) -> Result<Vec<u64>, Box<dyn Error>> {
        Ok(self.pool.to_host_vec(&self.stream)?)
    }

    /// Copies the kernels out of video memory, without addresses. Only after `stop`.
    pub fn kernel_bytes(&self) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut bytes = self.kernels.to_host_vec(&self.stream)?;
        for home in bytes.as_chunks_mut::<{ size_of::<Home>() }>().0 {
            let kernel = Home::moving_part(home.as_mut_ptr().cast());
            // SAFETY: the memory is aligned for this, like every big allocation, and holds
            // a whole kernel.
            unsafe { Kernel::forget_tables(kernel) };
        }
        Ok(bytes)
    }

    /// How long programs on the GPU worked in all runs, in ns.
    pub fn busy_ns(&self) -> u64 {
        (self.launched - self.closings) * (RUN_NS - SPARE_NS)
    }
}

fn bytes_of<T: Copy>(things: &[T]) -> &[u8] {
    // SAFETY: only used for plain numbers without padding.
    unsafe { std::slice::from_raw_parts(things.as_ptr().cast(), size_of_val(things)) }
}

fn things<T: Copy>(bytes: &[u8], count: usize) -> Vec<T> {
    assert!(count * size_of::<T>() <= bytes.len());
    // SAFETY: only used for plain numbers, of which there are enough.
    (0..count).map(|i| unsafe { bytes.as_ptr().cast::<T>().add(i).read_unaligned() }).collect()
}

impl Drop for Card {
    fn drop(&mut self) {
        self.set_stop(1);
        if let Err(error) = self.stream.synchronize() {
            eprintln!("warning: the GPU did not finish cleanly: {error:?}");
        }
    }
}
