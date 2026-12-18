//! Does it help to let many GPU threads serve programs at once?
//!
//! Every thread gets its own kernel with its own eight programs, so the threads never
//! touch the same memory. The requests are made beforehand by running them on the
//! processor, which also gives the right answers.

use std::error::Error;
use std::time::{Duration, Instant};

use chos_abi::call::Call;
use chos_abi::message::Message;
use chos_kernel::sim::{Chance, Client, empty_kernel, fresh};
use chos_kernel::{Home, Kernel, Limits, Port};
use cuda_core::{CudaContext, DeviceBuffer, LaunchConfig, PinnedHostBuffer};

use crate::card::{ONE, limit_words};
use crate::kernels::{Line, gpu, set_up};

const PROGRAMS: u32 = 8;
const PAGES: usize = 64;
pub const LINES: usize = 2000;
/// What to ask, and the right answers.
pub type List = (Vec<Line>, Vec<Message>);
/// Different lists. Threads beyond this many use them again.
const LISTS: usize = 64;

/// Exactly the clean-up in `replay`, or the answers would differ when memory is full. The
/// zeroing counts as done by others.
fn clean(kernel: &mut Kernel) {
    kernel.clean(&[], 2);
    if let Some((_, words)) = kernel.dirty(usize::MAX) {
        kernel.zeroed(words);
    }
}

/// Works out one list of requests and the right replies on the processor. If `tidy`, all
/// clean-up is done after each request.
pub fn make_list(limits: &Limits, seed: u64, pages: usize, tidy: bool) -> List {
    let mut chance = Chance::new(seed);
    let mut kernel = empty_kernel();
    set_up(&mut kernel, pages as u32, limits, PROGRAMS);
    let mut run = kernel.begin(&fresh(&mut chance));
    let mut clients: Vec<_> =
        (0..PROGRAMS as u64).map(|label| Client::new(&mut chance, label + 1, 10)).collect();
    let (mut lines, mut replies) = (Vec::new(), Vec::new());
    for i in 0..LINES {
        let program = chance.below(PROGRAMS as u64);
        let client = &mut clients[program as usize];
        let mut request = client.request(&mut chance);
        if request.code == Call::Random as u32 {
            // Every kernel has its own random numbers, so there is no right answer.
            request.code = Call::Nop as u32;
            client.open.last_mut().expect("the new request").code = request.code;
        }
        let line = Line { program, now_us: i as u64 * 2, request };
        let mut reply = Message::new(0, 0, [0; 3]);
        kernel.set_clock(line.now_us);
        if kernel.submit(&mut run, program as usize, &request, &mut reply) {
            client.learn(&reply);
        } else {
            reply = Message::new(request.id, u32::MAX, [0; 3]);
        }
        clean(&mut kernel);
        while tidy && !kernel.is_clean() {
            clean(&mut kernel);
        }
        lines.push(line);
        replies.push(reply);
    }
    (lines, replies)
}

/// The numbers of a list, as they lie in memory.
pub fn words<T>(list: &[T]) -> &[u64] {
    // SAFETY: only used for types made of 8-byte numbers without padding.
    unsafe { std::slice::from_raw_parts(list.as_ptr().cast(), size_of_val(list) / 8) }
}

/// The median time of each call that succeeded.
fn by_call(times: &[u32], made: &List) {
    for &call in Call::ALL {
        let mut mine: Vec<_> = (0..LINES)
            .filter(|&i| made.0[i].request.code == call as u32 && made.1[i].code == 0)
            .map(|i| times[i])
            .collect();
        mine.sort();
        if let Some(median) = mine.get(mine.len() / 2) {
            println!("      {call:?}: {:.2} us", *median as f64 / 1000.0);
        }
    }
}

pub fn run(limits: &Limits) -> Result<(), Box<dyn Error>> {
    let made: Vec<_> =
        (0..LISTS as u64).map(|seed| make_list(limits, seed, PAGES, false)).collect();
    let lines: Vec<Line> = made.iter().flat_map(|made| made.0.iter().copied()).collect();

    // The same work on one processor core, to compare with.
    let start = Instant::now();
    let mut kernel = empty_kernel();
    set_up(&mut kernel, PAGES as u32, limits, PROGRAMS);
    let mut run = kernel.begin(&fresh(&mut Chance::new(1)));
    let mut reply = Message::new(0, 0, [0; 3]);
    for line in &made[0].0 {
        kernel.set_clock(line.now_us);
        kernel.submit(&mut run, line.program as usize, &line.request, &mut reply);
        clean(&mut kernel);
    }
    let rate = LINES as f64 / start.elapsed().as_secs_f64();
    println!("one processor core: {rate:.0} requests a second");

    let context = CudaContext::new(0)?;
    let stream = context.default_stream();
    let module = gpu::load(&context)?;
    const BATCHES: u64 = 1000;
    let ports = DeviceBuffer::<u8>::zeroed(&stream, 2 * size_of::<Port>())?;
    let costs = DeviceBuffer::<u64>::zeroed(&stream, 3)?;
    // SAFETY: one thread, and the wait comes before anything is freed.
    unsafe {
        let ports = ports.cu_deviceptr() as *const Port;
        module.queue_cost(&stream, ONE, ports, BATCHES, costs.cu_deviceptr() as *mut u64)?;
    }
    stream.synchronize()?;
    let costs = costs.to_host_vec(&stream)?;
    let last = BATCHES * 8 - 1;
    if costs[2] != last * (last + 1) {
        return Err("a queue lost messages".into());
    }
    println!(
        "one message through a queue in video memory: {} ns, with sealed messages and no fence {} ns",
        costs[0], costs[1]
    );
    let list = DeviceBuffer::from_host(&stream, words(&lines))?;
    let limits = PinnedHostBuffer::from_slice(&context, &limit_words(limits))?;
    for (threads, block) in [(1, 1), (32, 1), (32, 32), (1024, 1), (1024, 32), (4096, 1)] {
        let kernels = DeviceBuffer::<u8>::zeroed(&stream, threads * size_of::<Home>())?;
        let reply_words = size_of::<Message>() / 8;
        let replies = DeviceBuffer::<u64>::zeroed(&stream, threads * LINES * reply_words)?;
        let done = DeviceBuffer::<u64>::zeroed(&stream, threads)?;
        let times = DeviceBuffer::<u32>::zeroed(&stream, threads * LINES)?;
        let shape = LaunchConfig {
            grid_dim: ((threads / block) as u32, 1, 1),
            block_dim: (block as u32, 1, 1),
            shared_mem_bytes: 0,
        };
        let kernels_at = kernels.cu_deviceptr() as *mut Home;
        // SAFETY: there is room for every thread, and the wait comes before anything is
        // freed.
        unsafe {
            let limits = limits.as_ptr().cast();
            module.start(&stream, shape, kernels_at, PAGES as u32, limits, PROGRAMS)?;
        }
        stream.synchronize()?;

        let (mut busy, mut longest, mut runs) = (Duration::ZERO, Duration::ZERO, 0);
        loop {
            let start = Instant::now();
            // SAFETY: as above.
            unsafe {
                module.replay(
                    &stream,
                    shape,
                    kernels_at,
                    list.cu_deviceptr() as *const Line,
                    LINES as u64,
                    LISTS as u64,
                    replies.cu_deviceptr() as *mut Message,
                    done.cu_deviceptr() as *mut u64,
                    times.cu_deviceptr() as *mut u32,
                )?;
            }
            stream.synchronize()?;
            busy += start.elapsed();
            longest = longest.max(start.elapsed());
            runs += 1;
            if done.to_host_vec(&stream)?.iter().all(|&done| done == LINES as u64) {
                break;
            }
            if runs > 100 {
                return Err("the GPU does not get through its lists".into());
            }
        }

        let replies = replies.to_host_vec(&stream)?;
        for (thread, real) in replies.chunks_exact(LINES * reply_words).enumerate() {
            if real != words(&made[thread % LISTS].1) {
                let expected = words(&made[thread % LISTS].1);
                let at = real.iter().zip(expected).position(|(a, b)| a != b).unwrap_or(0);
                let line = at / reply_words;
                return Err(format!("thread {thread}, request {line}: wrong reply").into());
            }
        }
        println!(
            "{threads:5} GPU threads in blocks of {block:2}: {:>11.0} requests a second, {runs} \
             run(s), longest {} ms, all {} replies right",
            (threads * LINES) as f64 / busy.as_secs_f64(),
            longest.as_millis(),
            threads * LINES
        );
        if threads == 1 {
            let times_in_order = times.to_host_vec(&stream)?;
            let mut times = times_in_order.clone();
            times.sort();
            let at = |share: usize| times[(LINES - 1) * share / 100] as f64 / 1000.0;
            println!("      the kernel's own work: median {:.2} us, 99% {:.2} us", at(50), at(99));
            by_call(&times_in_order, &made[0]);
        }
    }
    Ok(())
}
