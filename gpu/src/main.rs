//! Phase 0 test: can Rust on the GPU answer system calls through our queues?
//!
//! The GPU half takes requests from one queue and puts replies on another. The
//! processor half sends a million requests and checks every single reply.
//!
//! Windows resets a GPU that looks stuck for two seconds, so the GPU half stops
//! after a short time and the processor half starts it again where it left off.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chos_abi::call::{Call, Status};
use chos_abi::message::Message;
use chos_abi::ring::{Receiver, Ring, SLOTS, SendError, Sender};
use cuda_core::{CudaContext, CudaStream, LaunchConfig, PinnedHostBuffer};
use cuda_device::{cuda_module, kernel};

/// How long the GPU half runs before it hands the card back.
const RUN_NS: u64 = 50_000_000;
/// Mixed into replies to prove the GPU did the work.
const PROOF: u64 = 0x6368_6f73_2067_7075;

/// Memory both halves can see. All zero bytes is the correct starting state.
#[repr(C)]
pub struct Shared {
    requests: Ring,
    replies: Ring,
    /// Set by the processor to ask the GPU half to finish.
    stop: AtomicU64,
    /// The rest is written only by the GPU half, when it finishes a run.
    runs: AtomicU64,
    taken: AtomicU64,
    sent: AtomicU64,
    corrupt: AtomicU64,
}

#[cuda_module]
mod kernels {
    use super::*;

    fn answer(request: &Message) -> Message {
        let status = match Call::from_u32(request.code) {
            _ if request.flags != 0 => Status::BadArgument,
            Some(Call::Nop) => Status::Ok,
            _ => Status::Unsupported,
        };
        let [a, b, c] = request.args;
        Message::new(request.id, status as u32, [a ^ PROOF, b.wrapping_add(c), request.handle])
    }

    /// Launch with exactly one thread. `shared` must stay valid until it ends.
    #[kernel]
    pub fn serve(shared: *const Shared) {
        // SAFETY: the launcher keeps `shared` alive, and it is only ever
        // changed through atomics.
        let shared = unsafe { &*shared };
        let mut requests = Receiver::new(&shared.requests, shared.taken.load(Ordering::Relaxed));
        let mut replies = Sender::new(&shared.replies, shared.sent.load(Ordering::Relaxed));
        let start = cuda_device::debug::globaltimer();

        while cuda_device::debug::globaltimer().wrapping_sub(start) < RUN_NS {
            // Make sure the reply will fit before taking the request, so that
            // running out of time never loses one.
            match replies.room() {
                Ok(()) => {}
                Err(SendError::Full) => continue,
                Err(SendError::Corrupt) => {
                    shared.corrupt.store(1, Ordering::Relaxed);
                    break;
                }
            }
            match requests.receive() {
                Some(request) => {
                    let _ = replies.send(&answer(&request));
                }
                None => {
                    if shared.stop.load(Ordering::Relaxed) != 0 {
                        break;
                    }
                }
            }
        }

        shared.taken.store(requests.taken(), Ordering::Relaxed);
        shared.sent.store(replies.sent(), Ordering::Relaxed);
        shared.runs.store(shared.runs.load(Ordering::Relaxed) + 1, Ordering::Release);
    }
}

/// Keeps the GPU half running.
struct Gpu {
    module: kernels::LoadedModule,
    stream: Arc<CudaStream>,
    memory: PinnedHostBuffer<u8>,
    launched: u64,
}

impl Gpu {
    fn start() -> Result<Self, Box<dyn Error>> {
        let context = CudaContext::new(0)?;
        let stream = context.default_stream();
        let module = kernels::load(&context)?;
        let memory = PinnedHostBuffer::<u8>::zeroed(&context, size_of::<Shared>())?;
        if !memory.as_ptr().cast::<Shared>().is_aligned() {
            return Err("shared memory is not aligned".into());
        }
        let mut gpu = Gpu { module, stream, memory, launched: 0 };
        gpu.launch()?;
        Ok(gpu)
    }

    fn shared(&self) -> *const Shared {
        self.memory.as_ptr().cast()
    }

    fn launch(&mut self) -> Result<(), Box<dyn Error>> {
        let one_thread =
            LaunchConfig { grid_dim: (1, 1, 1), block_dim: (1, 1, 1), shared_mem_bytes: 0 };
        // SAFETY: one thread, as `serve` requires. `drop` waits for the GPU
        // before the memory is freed.
        unsafe { self.module.serve(&self.stream, one_thread, self.shared())? };
        self.launched += 1;
        // Windows may hold work back until it is asked about.
        self.stream.query()?;
        Ok(())
    }

    /// Starts the GPU half again if its time ran out.
    fn keep_running(&mut self) -> Result<(), Box<dyn Error>> {
        // SAFETY: valid for the life of `self`, and only atomics are used.
        let shared = unsafe { &*self.shared() };
        if shared.runs.load(Ordering::Acquire) == self.launched {
            if shared.corrupt.load(Ordering::Relaxed) != 0 {
                return Err("the GPU reported a corrupt queue".into());
            }
            self.stream.synchronize()?;
            self.launch()?;
        }
        Ok(())
    }

    /// Stops the GPU half and checks that it ended cleanly, having handled
    /// exactly `count` requests.
    fn finish(&mut self, count: u64) -> Result<(), Box<dyn Error>> {
        // SAFETY: as above.
        let shared = unsafe { &*self.shared() };
        shared.stop.store(1, Ordering::Release);
        self.stream.synchronize()?;
        let read = |value: &AtomicU64| value.load(Ordering::Acquire);
        let ended = [&shared.runs, &shared.corrupt, &shared.taken, &shared.sent].map(read);
        let expected = [self.launched, 0, count, count];
        if ended != expected {
            return Err(format!(
                "runs, corrupt, taken, sent: expected {expected:?}, got {ended:?}"
            )
            .into());
        }
        Ok(())
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { &*self.shared() }.stop.store(1, Ordering::Release);
        // Does nothing after `finish`. After an error, the GPU half still ends by
        // itself, so this returns quickly.
        if let Err(error) = self.stream.synchronize() {
            eprintln!("warning: the GPU did not finish cleanly: {error:?}");
        }
    }
}

fn request(id: u64) -> Message {
    // Every 1,000th request uses a call number that does not exist.
    let code = if id % 1000 == 999 { 0xbad } else { Call::Nop as u32 };
    let mut message = Message::new(id, code, [id.wrapping_mul(0x9e37_79b9_7f4a_7c15), id, !id / 2]);
    message.handle = id ^ 0x55;
    // And some set a flag, which has no meaning yet.
    message.flags = (id % 1000 == 499) as u32;
    message
}

fn check(sent: &Message, reply: &Message) -> Result<(), String> {
    let status = match sent.code {
        _ if sent.flags != 0 => Status::BadArgument,
        code if code == Call::Nop as u32 => Status::Ok,
        _ => Status::Unsupported,
    };
    let [a, b, c] = sent.args;
    let expected =
        Message::new(sent.id, status as u32, [a ^ PROOF, b.wrapping_add(c), sent.handle]);
    if *reply == expected { Ok(()) } else { Err(format!("expected {expected:?}, got {reply:?}")) }
}

/// Sends `count` requests with up to `window` unanswered at a time. Returns how
/// long each one took, if `timed`.
fn run(
    gpu: &mut Gpu,
    ends: &mut (Sender, Receiver),
    first_id: u64,
    count: u64,
    window: u64,
    timed: bool,
) -> Result<Vec<Duration>, Box<dyn Error>> {
    let (requests, replies) = ends;
    let mut times = Vec::with_capacity(if timed { count as usize } else { 0 });
    let (mut sent, mut answered) = (0, 0);
    let mut sent_at = Instant::now();
    let mut progress = Instant::now();
    while answered < count {
        while sent < count && sent - answered < window {
            sent_at = Instant::now();
            requests.send(&request(first_id + sent)).map_err(|e| format!("send: {e:?}"))?;
            sent += 1;
        }
        match replies.receive() {
            Some(reply) => {
                if timed {
                    times.push(sent_at.elapsed());
                }
                check(&request(first_id + answered), &reply)?;
                answered += 1;
                progress = Instant::now();
            }
            None => {
                gpu.keep_running()?;
                if progress.elapsed() > Duration::from_secs(5) {
                    return Err(format!("no reply for 5 seconds after {answered}").into());
                }
                std::hint::spin_loop();
            }
        }
    }
    Ok(times)
}

fn main() -> Result<(), Box<dyn Error>> {
    const COUNT: u64 = 1_000_000;
    const SINGLE: u64 = 50_000;

    let mut gpu = Gpu::start()?;
    // SAFETY: `gpu` outlives both ends, and the memory is only used atomically.
    let shared = unsafe { &*gpu.shared() };
    let mut ends = (Sender::new(&shared.requests, 0), Receiver::new(&shared.replies, 0));

    let start = Instant::now();
    run(&mut gpu, &mut ends, 0, COUNT, SLOTS as u64, false)?;
    let seconds = start.elapsed().as_secs_f64();
    println!(
        "batched: {COUNT} requests answered correctly, {:.0} a second",
        COUNT as f64 / seconds
    );

    let mut times = run(&mut gpu, &mut ends, COUNT, SINGLE, 1, true)?;
    times.sort();
    let at = |share: f64| times[(share * (SINGLE - 1) as f64) as usize].as_secs_f64() * 1e6;
    println!(
        "one at a time: median {:.2} us, 99% under {:.2} us, slowest {:.0} us",
        at(0.5),
        at(0.99),
        at(1.0)
    );

    // Only once the GPU has stopped can we be sure nothing more will arrive.
    gpu.finish(COUNT + SINGLE)?;
    if ends.1.receive().is_some() {
        return Err("the GPU sent a reply nobody asked for".into());
    }
    println!("GPU runs used: {}", gpu.launched);
    println!("PASS");
    Ok(())
}
