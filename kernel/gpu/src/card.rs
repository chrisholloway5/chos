//! Keeps one kernel running on the GPU, in short runs that follow each other.

use std::collections::VecDeque;
use std::error::Error;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chos_kernel::{Fresh, SOURCES};
use chos_kernel::{Kernel, Limits};
use cuda_core::{CudaContext, CudaStream, DeviceBuffer, LaunchConfig, PinnedHostBuffer};

use crate::kernels::{BLOCK, CLEANERS, FRESH_WORDS, Near, Shared, gpu};

pub const ONE: LaunchConfig =
    LaunchConfig { grid_dim: (1, 1, 1), block_dim: (1, 1, 1), shared_mem_bytes: 0 };

pub struct Card {
    module: gpu::LoadedModule,
    stream: Arc<CudaStream>,
    // In video memory, where they stay between runs.
    kernel: DeviceBuffer<u8>,
    pool: DeviceBuffer<u64>,
    near: DeviceBuffer<u8>,
    shared: PinnedHostBuffer<u8>,
    pub launched: u64,
    launched_at: Instant,
    pub longest: Duration,
    /// Whether the GPU writes down every turn.
    events: bool,
    who: Who,
    /// The randomness of every run, for the processor's own kernel.
    pub given: VecDeque<Fresh>,
}

/// Who uses the kernel.
#[derive(Clone, Copy, Debug, Default)]
pub struct Who {
    /// The first programs run on the processor, the others on the GPU.
    pub on_pc: u32,
    pub on_gpu: u32,
    /// How many requests the first program on the GPU keeps open, and the others.
    pub first_window: u64,
    pub window: u64,
}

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

impl Card {
    pub fn start(limits: &Limits, pages: usize, who: Who) -> Result<Self, Box<dyn Error>> {
        let programs = who.on_pc + who.on_gpu;
        let context = CudaContext::new(0)?;
        let stream = context.default_stream();
        let module = gpu::load(&context)?;
        let shared = PinnedHostBuffer::<u8>::zeroed(&context, size_of::<Shared>())?;
        if !shared.as_ptr().cast::<Shared>().is_aligned() {
            return Err("shared memory is not aligned".into());
        }
        let card = Card {
            module,
            kernel: DeviceBuffer::zeroed(&stream, size_of::<Kernel>())?,
            pool: DeviceBuffer::zeroed(&stream, Kernel::pool_words(pages))?,
            near: DeviceBuffer::zeroed(&stream, size_of::<Near>())?,
            stream,
            shared,
            launched: 0,
            launched_at: Instant::now(),
            longest: Duration::ZERO,
            events: false,
            who,
            given: VecDeque::new(),
        };
        let limits = PinnedHostBuffer::from_slice(&context, &limit_words(limits))?;
        let kernel = card.kernel.cu_deviceptr() as *mut Kernel;
        let limits_at = limits.as_ptr().cast();
        // SAFETY: one thread and one kernel. All memory outlives the wait below.
        unsafe {
            card.module.start(&card.stream, ONE, kernel, pages as u32, 0, limits_at, programs)?
        };
        card.stream.synchronize()?;
        Ok(card)
    }

    pub fn shared(&self) -> &'static Shared {
        // SAFETY: only atomics are used. The memory lives as long as `self`, and the only
        // user is `Live`, which owns this card.
        unsafe { &*self.shared.as_ptr().cast() }
    }

    fn launch(&mut self) -> Result<(), Box<dyn Error>> {
        let kernel = self.kernel.cu_deviceptr() as *mut Kernel;
        let pool = self.pool.cu_deviceptr() as *mut AtomicU64;
        let words = self.pool.len() as u64;
        let shared_at: *const Shared = self.shared.as_ptr().cast();
        let near = self.near.cu_deviceptr() as *mut Near;
        let fresh = fresh()?;
        let (shared, who) = (self.shared(), self.who);
        for (option, value) in [
            (&shared.far, (1 << who.on_pc) - 1),
            (&shared.events_on, self.events as u64),
            (&shared.first_window, who.first_window),
            (&shared.window, who.window),
        ] {
            option.store(value, Ordering::Release);
        }
        for (to, word) in self.shared().fresh.iter().zip(fresh_words(&fresh)) {
            to.store(word, Ordering::Release);
        }
        if self.events {
            self.given.push_back(fresh);
        }
        let shape = LaunchConfig {
            grid_dim: (2 + CLEANERS + self.who.on_gpu, 1, 1),
            block_dim: (BLOCK, 1, 1),
            ..ONE
        };
        // SAFETY: blocks of the size that `serve` requires, and never two runs at
        // once. `drop` waits for the GPU before any memory is freed.
        unsafe { self.module.serve(&self.stream, shape, kernel, pool, words, shared_at, near)? };
        self.launched += 1;
        self.launched_at = Instant::now();
        // Windows may hold work back until it is asked about.
        self.stream.query()?;
        Ok(())
    }

    pub fn write_events(&mut self, events: bool) {
        self.events = events;
    }

    /// Starts the GPU half again if its time ran out. The kernel carries on where it was.
    pub fn keep_running(&mut self) -> Result<(), Box<dyn Error>> {
        if self.shared().runs.load(Ordering::Acquire) == self.launched {
            self.stream.synchronize()?;
            if self.shared().stuck.load(Ordering::Acquire) != 0 {
                return Err("the cleaners did not finish in time".into());
            }
            if self.launched > 0 {
                self.longest = self.longest.max(self.launched_at.elapsed());
            }
            self.launch()?;
        }
        Ok(())
    }

    /// Waits for the run to end by itself.
    pub fn wait(&self) -> Result<(), Box<dyn Error>> {
        Ok(self.stream.synchronize()?)
    }

    pub fn stop(&mut self) -> Result<(), Box<dyn Error>> {
        self.shared().stop.store(1, Ordering::Release);
        self.stream.synchronize()?;
        if self.shared().runs.load(Ordering::Acquire) != self.launched {
            return Err("a run on the GPU did not end properly".into());
        }
        Ok(())
    }

    /// What programs on the GPU did, and how long turns took. Only after `stop`.
    pub fn near(&self) -> Result<Box<Near>, Box<dyn Error>> {
        let mut near = Box::<Near>::new_uninit();
        // SAFETY: the size is right, and a copy fills it with numbers, which are always
        // valid.
        unsafe {
            let bytes = std::slice::from_raw_parts_mut(near.as_mut_ptr().cast(), size_of::<Near>());
            self.near.copy_to_host(&self.stream, bytes)?;
            Ok(near.assume_init())
        }
    }

    pub fn pool_words(&self) -> Result<Vec<u64>, Box<dyn Error>> {
        Ok(self.pool.to_host_vec(&self.stream)?)
    }

    /// Copies the kernel out of video memory. Only after `stop`.
    pub fn kernel_bytes(&self) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut bytes = vec![0; size_of::<Kernel>()];
        self.kernel.copy_to_host(&self.stream, &mut bytes)?;
        Ok(bytes)
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        self.shared().stop.store(1, Ordering::Release);
        if let Err(error) = self.stream.synchronize() {
            eprintln!("warning: the GPU did not finish cleanly: {error:?}");
        }
    }
}

/// `Limits` as numbers, because only those can be copied to shared memory.
pub fn limit_words(limits: &Limits) -> [u64; size_of::<Limits>() / 8] {
    // SAFETY: the same size, and `Limits` has no padding.
    unsafe { std::mem::transmute(*limits) }
}
