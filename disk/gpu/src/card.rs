//! Keeps the file system running on the GPU, one turn after the other.

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chos_disk::{Block, OUTBOX, PARTS};
use cuda_core::{CudaContext, CudaStream, DeviceBuffer, LaunchConfig, PinnedHostBuffer};

use crate::kernels::{Mail, gpu};
use crate::player::{Files, Player, kind};

const ONE: LaunchConfig =
    LaunchConfig { grid_dim: (1, 1, 1), block_dim: (1, 1, 1), shared_mem_bytes: 0 };
/// Threads in a group.
const GROUP: u32 = 256;

pub struct Card {
    module: gpu::LoadedModule,
    stream: Arc<CudaStream>,
    disk: DeviceBuffer<u64>,
    player: DeviceBuffer<u64>,
    wrong: DeviceBuffer<u32>,
    answers: DeviceBuffer<u64>,
    mail: PinnedHostBuffer<u64>,
    data: PinnedHostBuffer<u64>,
    pub turns: u64,
    pub longest: Duration,
    pub busy: Duration,
    /// The part of it in which only one thread works.
    pub deciding: Duration,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

/// Enough groups for so many threads.
fn many(threads: u32) -> LaunchConfig {
    LaunchConfig {
        grid_dim: (threads.div_ceil(GROUP).max(1), 1, 1),
        block_dim: (GROUP, 1, 1),
        ..ONE
    }
}

impl Card {
    pub fn new() -> Result<Self, Box<dyn Error>> {
        let context = CudaContext::new(0)?;
        let stream = context.default_stream();
        let module = gpu::load(&context)?;
        Ok(Card {
            module,
            disk: DeviceBuffer::zeroed(&stream, size_of::<Files>() / 8)?,
            player: DeviceBuffer::zeroed(&stream, size_of::<Player>() / 8)?,
            wrong: DeviceBuffer::zeroed(&stream, 1 << 18)?,
            answers: DeviceBuffer::zeroed(&stream, OUTBOX)?,
            mail: PinnedHostBuffer::zeroed(&context, size_of::<Mail>() / 8)?,
            data: PinnedHostBuffer::zeroed(&context, OUTBOX * size_of::<Block>() / 8)?,
            stream,
            turns: 0,
            longest: Duration::ZERO,
            busy: Duration::ZERO,
            deciding: Duration::ZERO,
        })
    }

    /// Only between turns, when the GPU is done with it.
    pub fn mail(&mut self) -> &mut Mail {
        // SAFETY: the size is right, and it is made of plain numbers. The GPU only uses it
        // during a turn, and every turn waits until the GPU is done.
        unsafe { &mut *self.mail.as_mut_ptr().cast() }
    }

    pub fn data(&mut self) -> &mut [Block] {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts_mut(self.data.as_mut_ptr().cast(), OUTBOX) }
    }

    /// Both at the same time.
    pub fn mail_and_data(&mut self) -> (&mut Mail, &mut [Block]) {
        // SAFETY: as above, and they are two different buffers.
        unsafe {
            (
                &mut *self.mail.as_mut_ptr().cast(),
                std::slice::from_raw_parts_mut(self.data.as_mut_ptr().cast(), OUTBOX),
            )
        }
    }

    fn files(&self) -> *mut Files {
        self.disk.cu_deviceptr() as *mut Files
    }

    pub fn start(
        &mut self,
        blocks: u64,
        random: [u32; 4],
        make: bool,
    ) -> Result<(), Box<dyn Error>> {
        self.mail().now = now();
        self.data()[0].words[..4].copy_from_slice(&random);
        let (disk, mail) = (self.files(), self.mail.as_mut_ptr().cast());
        let words = self.data.as_mut_ptr().cast();
        // SAFETY: all memory is large enough and outlives the wait.
        unsafe { self.module.start(&self.stream, ONE, disk, mail, blocks, words, make as u32)? };
        self.stream.synchronize()?;
        Ok(())
    }

    /// Gives the player something to do.
    pub fn play(&mut self, player: &Player) -> Result<(), Box<dyn Error>> {
        // SAFETY: the same size, and plain numbers.
        let words = unsafe {
            std::slice::from_raw_parts(
                (player as *const Player).cast::<u64>(),
                size_of::<Player>() / 8,
            )
        };
        self.player = DeviceBuffer::from_host(&self.stream, words)?;
        let mail = self.mail();
        (mail.done, mail.safe, mail.mark, mail.wish, mail.closed) = (0, 0, 0, 0, 0);
        mail.marks = [[0; 2]; 64];
        Ok(())
    }

    /// How far the player is.
    pub fn player(&self) -> Result<Box<Player>, Box<dyn Error>> {
        let words = self.player.to_host_vec(&self.stream)?;
        let mut player = crate::same::zeroed::<Player>();
        // SAFETY: the same size, and plain numbers.
        unsafe { (&raw mut *player).cast::<u64>().copy_from(words.as_ptr(), words.len()) };
        Ok(player)
    }

    /// One turn. The data of the last reads is already in `data`.
    pub fn turn(&mut self, what: u32) -> Result<(), Box<dyn Error>> {
        let started = Instant::now();
        let (disk, player) = (self.files(), self.player.cu_deviceptr() as *mut Player);
        let mail: *mut Mail = self.mail.as_mut_ptr().cast();
        let data: *mut Block = self.data.as_mut_ptr().cast();
        let answers = self.answers.cu_deviceptr();
        let reads = self.mail().request_count;
        // SAFETY: all memory is large enough and outlives the waits. The starts follow each
        // other, so no two use the same memory at once.
        unsafe {
            if reads > 0 {
                let to = answers as *mut [u32; 2];
                let shape = many(64 * reads);
                self.module.carry(&self.stream, shape, disk, mail, data, to, reads, 0)?;
            }
            self.module.decide(&self.stream, ONE, disk, player, mail, answers as *const _)?;
            self.stream.synchronize()?;
            self.deciding += started.elapsed();
            let (hashes, writes, jobs) = {
                let mail = self.mail();
                (mail.hash_count, mail.request_count, mail.job_count)
            };
            if hashes > 0 {
                self.module.hash(&self.stream, many(PARTS as u32 * hashes), disk, hashes)?;
            }
            if writes > 0 {
                let to = answers as *mut [u32; 2];
                let shape = many(64 * writes);
                self.module.carry(&self.stream, shape, disk, mail, data, to, writes, 1)?;
            }
            if jobs > 0 {
                let (wrong, fill) = (self.wrong.cu_deviceptr() as *mut u32, what == kind::WRITE);
                let shape = many(64 * jobs);
                self.module.bulk(&self.stream, shape, disk, player, wrong, jobs, fill as u32)?;
            }
            self.stream.synchronize()?;
            if jobs > 0 && what == kind::READ {
                let bad = self.wrong.to_host_vec(&self.stream)?;
                let bad: u64 = bad[..64 * jobs as usize].iter().map(|&bad| bad as u64).sum();
                self.mail().wrong += bad;
            }
        }
        let took = started.elapsed();
        (self.turns, self.busy) = (self.turns + 1, self.busy + took);
        self.longest = self.longest.max(took);
        Ok(())
    }
}
