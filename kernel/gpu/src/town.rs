//! One kernel spread over many GPU blocks: every block serves its own group of programs,
//! and some of the programs deal with those of the neighbours.
//!
//! The replies to each group's own list must be the ones that a single kernel gives on
//! the processor. What crosses between groups depends on who is quicker, so the
//! travellers check that themselves: see `travel.rs`.

use std::error::Error;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chos_abi::call::Call;
use chos_abi::message::Message;
use chos_kernel::sim::{Groups, empty_groups};
use chos_kernel::{Board, Kernel, Limits, PROGRAMS, Post};
use cuda_core::{CudaContext, DeviceBuffer, LaunchConfig, PinnedHostBuffer};

use crate::card::{ONE, fresh, fresh_words, limit_words};
use crate::kernels::{Line, Station, Town, gpu, serve_station, set_up_station};
use crate::many::{LINES, List, make_list, words};

/// Enough for all lists, so that nobody runs out because of when others free things.
const PAGES: usize = 4096;
const LISTS: usize = 16;
const REPLY_WORDS: usize = size_of::<Message>() / 8;

/// Are all replies right, and did the travellers see what they had to see? Returns how
/// many answers these got, and how often a neighbour had no room.
fn check(
    made: &[List],
    stations: &[Station],
    replies: &[u64],
    rounds: u64,
) -> Result<(u64, u64), Box<dyn Error>> {
    let (mut answers, mut again) = (0, 0);
    for (group, station) in stations.iter().enumerate() {
        let (lines, expected) = &made[group % made.len()];
        let mut expected = expected.clone();
        for (line, reply) in lines.iter().zip(&mut expected) {
            // A notice tells the giver's number among all programs.
            let request = &line.request;
            let inbox = request.code == Call::ChannelReceive as u32 && request.handle == 0;
            if inbox && reply.code == 0 {
                reply.args[1] += (group * PROGRAMS) as u64;
            }
        }
        let real = &replies[group * LINES * REPLY_WORDS..][..LINES * REPLY_WORDS];
        if let Some(at) = real.iter().zip(words(&expected)).position(|(a, b)| a != b) {
            let line = at / REPLY_WORDS;
            let (request, right) = (lines[line].request, expected[line]);
            let got = &real[line * REPLY_WORDS..][..REPLY_WORDS];
            let why = format!("group {group}, line {line}: {request:?} got {got:?}, not {right:?}");
            return Err(why.into());
        }
        for traveller in &station.travellers {
            if traveller.wrong != 0 || traveller.rounds != rounds {
                return Err(format!("group {group}: {traveller:?}").into());
            }
            answers += traveller.answers;
            again += traveller.again;
        }
    }
    Ok((answers, again))
}

/// First the same on the processor, where the groups take turns on one thread.
fn on_processor(limits: &Limits, made: &[List], lines: &[Line]) -> Result<(), Box<dyn Error>> {
    const GROUPS: usize = 5;
    const ROUNDS: u64 = 50;
    let Groups { mut kernels, boards, posts } = empty_groups(GROUPS);
    let mut stations = vec![Station::default(); GROUPS];
    let mut replies = vec![0u64; GROUPS * LINES * REPLY_WORDS];
    let town = Town {
        kernels: kernels.as_mut_ptr(),
        boards: boards.as_ptr(),
        posts: posts.as_ptr(),
        stations: stations.as_mut_ptr(),
        list: lines.as_ptr(),
        replies: replies.as_mut_ptr().cast(),
        groups: GROUPS as u64,
        lines: LINES as u64,
        lists: LISTS as u64,
        rounds: ROUNDS,
        finished: AtomicU64::new(0),
    };
    for group in 0..GROUPS {
        // SAFETY: there is room for every kernel, and this is the only thread.
        unsafe { set_up_station(&mut *town.kernels.add(group), group, PAGES as u32, limits) };
    }
    let start = Instant::now();
    while town.finished.load(Ordering::Relaxed) < town.groups {
        let fresh = fresh()?;
        for group in 0..GROUPS {
            let mut turns = 0;
            let go_on = || {
                turns += 1;
                turns < 4
            };
            // SAFETY: everything in the town is alive, and this is the only thread.
            unsafe { serve_station(&town, group, &fresh, go_on) };
        }
        if start.elapsed() > Duration::from_secs(20) {
            return Err("the groups do not finish on the processor".into());
        }
    }
    let (answers, _) = check(made, &stations, &replies, ROUNDS)?;
    println!("{GROUPS} groups on one processor thread: {answers} answers to travellers, all right");
    Ok(())
}

pub fn run(limits: &Limits) -> Result<(), Box<dyn Error>> {
    // Nothing in a list may wait, because nobody looks at it again.
    let limits = Limits { pages: PAGES as u32, waits: 0, ..*limits };
    let made: Vec<_> =
        (0..LISTS as u64).map(|seed| make_list(&limits, seed, PAGES, true)).collect();
    let lines: Vec<Line> = made.iter().flat_map(|made| made.0.iter().copied()).collect();
    on_processor(&limits, &made, &lines)?;

    let context = CudaContext::new(0)?;
    let stream = context.default_stream();
    let module = gpu::load(&context)?;
    let list = DeviceBuffer::from_host(&stream, words(&lines))?;
    let limits = PinnedHostBuffer::from_slice(&context, &limit_words(&limits))?;
    for (groups, rounds) in
        [(1, 0), (1, 200), (8, 200), (64, 200), (256, 200), (1024, 0), (1024, 200)]
    {
        let room = |bytes: usize| DeviceBuffer::<u8>::zeroed(&stream, bytes);
        let kernels = room(groups * size_of::<Kernel>())?;
        let boards = room(groups * size_of::<Board>())?;
        let posts = room(groups * groups * size_of::<Post>())?;
        let stations = DeviceBuffer::<u64>::zeroed(&stream, groups * size_of::<Station>() / 8)?;
        let replies = DeviceBuffer::<u64>::zeroed(&stream, groups * LINES * REPLY_WORDS)?;
        let town = Town {
            kernels: kernels.cu_deviceptr() as *mut Kernel,
            boards: boards.cu_deviceptr() as *const Board,
            posts: posts.cu_deviceptr() as *const Post,
            stations: stations.cu_deviceptr() as *mut Station,
            list: list.cu_deviceptr() as *const Line,
            replies: replies.cu_deviceptr() as *mut Message,
            groups: groups as u64,
            lines: LINES as u64,
            lists: LISTS as u64,
            rounds,
            finished: AtomicU64::new(0),
        };
        let town = DeviceBuffer::from_host(&stream, words(std::slice::from_ref(&town)))?;
        let town_at = town.cu_deviceptr() as *const Town;
        let shape = LaunchConfig { grid_dim: (groups as u32, 1, 1), ..ONE };
        // SAFETY: there is room for every group, and the wait comes before anything is
        // freed.
        unsafe {
            module.start_town(&stream, shape, town_at, PAGES as u32, limits.as_ptr().cast())?
        };
        stream.synchronize()?;

        let (mut busy, mut longest, mut runs) = (Duration::ZERO, Duration::ZERO, 0);
        loop {
            let fresh = PinnedHostBuffer::from_slice(&context, &fresh_words(&fresh()?))?;
            let start = Instant::now();
            // SAFETY: as above.
            unsafe { module.serve_town(&stream, shape, town_at, fresh.as_ptr().cast())? };
            stream.synchronize()?;
            busy += start.elapsed();
            longest = longest.max(start.elapsed());
            runs += 1;
            // The last number in a town says how many groups have finished.
            if town.to_host_vec(&stream)?.last() == Some(&(groups as u64)) {
                break;
            }
            if runs > 100 {
                return Err("the groups do not finish".into());
            }
        }
        let stations = stations.to_host_vec(&stream)?;
        // SAFETY: a station is made of 8-byte numbers, and these came from the GPU.
        let stations = unsafe { std::slice::from_raw_parts(stations.as_ptr().cast(), groups) };
        let (answers, again) = check(&made, stations, &replies.to_host_vec(&stream)?, rounds)?;
        let turns: u64 = stations.iter().map(|station| station.turns).sum();
        let done = (groups * LINES) as u64 + answers;
        println!(
            "{groups:4} groups, {rounds:3} rounds with the neighbours: {:>11.0} requests a \
             second, {:.2} us a turn",
            done as f64 / busy.as_secs_f64(),
            busy.as_secs_f64() * 1e6 * groups as f64 / turns as f64
        );
        println!(
            "      {done} replies, all right, {answers} of them to travellers, {again} times no \
             room yet, {runs} run(s), longest {} ms",
            longest.as_millis()
        );
    }
    Ok(())
}
