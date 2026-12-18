//! Runs the kernel core on the real GPU and checks it against the processor.
//!
//! chos-kernel-gpu test     a million mixed requests, every reply checked
//! chos-kernel-gpu speed    how long requests take
//! chos-kernel-gpu many     many GPU threads, each with a kernel of its own
//! chos-kernel-gpu groups   one kernel spread over many GPU blocks

mod card;
mod kernels;
mod live;
mod many;
mod town;
mod travel;
mod wide;

use std::error::Error;
use std::sync::atomic::Ordering;
use std::time::Instant;

use card::{Card, Who};
use chos_abi::call::Call;
use chos_kernel::Limits;
use kernels::{RUN_NS, SPARE_NS, STEPS, StepTimes};
use live::{Live, Work};

/// Generous, but small enough that programs run into their limits now and then.
const LIMITS: Limits = Limits {
    handles: 40,
    pages: 64,
    tasks: 6,
    channels: 6,
    waits: 8,
    priority: 1,
    time_us: 50_000,
};
/// Enough time for a task that never stops.
const SPEED_LIMITS: Limits = Limits { time_us: 1_000_000, ..LIMITS };

fn test() -> Result<(), Box<dyn Error>> {
    const COUNT: u64 = 1_000_000;
    for (programs, seed) in [(8, 1), (3, 2)] {
        let start = Instant::now();
        let who = Who { on_pc: programs, ..Who::default() };
        let card = Card::start(&LIMITS, 1024, who)?;
        let mut live = Live::new(card, &LIMITS, programs, seed, true);
        live.run(Work::Mixed, COUNT, 40)?;
        live.break_last_queue()?;
        live.run(Work::Mixed, COUNT / 5, 40)?;
        live.finish()?;
        println!(
            "      {programs} programs, {:.1} seconds in all, longest GPU run {} ms",
            start.elapsed().as_secs_f64(),
            live.card.longest.as_millis()
        );
    }
    Ok(())
}

/// Median, 99% and how many, of times in ns.
fn show(name: &str, mut times: Vec<u64>) {
    times.sort();
    let at = |share: usize| times[(times.len() - 1) * share / 100] as f64 / 1000.0;
    println!("  {name}: median {:.2} us, 99% {:.2} us, {} times", at(50), at(99), times.len());
}

/// Where the time went inside the GPU.
fn show_parts(card: &Card) -> Result<(), Box<dyn Error>> {
    let near = card.near()?;
    let steps = &near.steps[..(near.steps_seen as usize).min(STEPS)];
    if !steps.is_empty() {
        let part = |of: fn(&StepTimes) -> u32| {
            let mut times: Vec<_> = steps.iter().map(of).collect();
            times.sort();
            times[times.len() / 2]
        };
        println!(
            "      in the kernel: looking {} ns, deciding {} ns, writing {} ns, {} request(s) a \
             turn (medians of the last {} turns that answered)",
            part(|step| step.look),
            part(|step| step.decide),
            part(|step| step.write),
            part(|step| step.requests),
            steps.len()
        );
    }
    let looks = near.looks.load(Ordering::Relaxed);
    if let Some(every) = (card.launched * RUN_NS).checked_div(looks) {
        println!("      the porter looks every {every} ns");
    }
    Ok(())
}

/// Programs on the PC ask for things, one at a time and many at once.
fn speed_from_pc() -> Result<(), Box<dyn Error>> {
    for (programs, on_gpu) in [(1, 0), (8, 0), (1, 7)] {
        let who = Who { on_pc: programs, on_gpu, first_window: 8, window: 8 };
        let card = Card::start(&SPEED_LIMITS, 1024, who)?;
        let mut live = Live::new(card, &SPEED_LIMITS, programs, 3, false);
        println!("{programs} program(s) on the PC");
        if on_gpu > 0 {
            println!("  busy: {on_gpu} programs on the GPU keep 8 empty requests open each");
        } else {
            println!("  a turn with nothing to do: {} ns", live.idle_turn()?);
        }
        for (name, work) in [("empty", Work::Same(Call::Nop)), ("mixed", Work::Mixed)] {
            // One program asks, one request at a time. The others on the PC are silent.
            let times = live.one_at_a_time(work, 30_000)?;
            show(
                &format!("{name}, one at a time"),
                times.iter().map(|time| time.as_nanos() as u64).collect(),
            );
            let start = Instant::now();
            let done = live.run(work, 400_000, 48)?;
            let rate = done as f64 / start.elapsed().as_secs_f64();
            println!("  {name}, batched: {rate:.0} a second");
        }
        if on_gpu == 0 {
            // This is why the kernel charges at least `LEAST_US` for every piece.
            live.start_empty_task()?;
            println!("  a turn that runs an empty piece: {} ns", live.idle_turn()?);
        }
        live.finish()?;
        show_parts(&live.card)?;
    }
    Ok(())
}

/// One program on the PC asks, while all others wait for things that never come.
fn speed_among_waiting() -> Result<(), Box<dyn Error>> {
    for programs in [2, 8] {
        let who = Who { on_pc: programs, ..Who::default() };
        let card = Card::start(&SPEED_LIMITS, 1024, who)?;
        let mut live = Live::new(card, &SPEED_LIMITS, programs, 3, false);
        live.wait_in_vain(SPEED_LIMITS.waits)?;
        println!("{programs} program(s) on the PC, all but one with 8 requests that wait for ever");
        let times = live.one_at_a_time(Work::Same(Call::Nop), 10_000)?;
        let times = times.iter().map(|time| time.as_nanos() as u64).collect();
        show("empty, one at a time", times);
        live.finish()?;
        show_parts(&live.card)?;
    }
    Ok(())
}

/// Programs on the GPU ask for things. Every answer is checked.
fn speed_from_gpu() -> Result<(), Box<dyn Error>> {
    for (on_gpu, window) in [(1, 0), (8, 0), (8, 1), (8, 8), (16, 8), (1, 48), (8, 48)] {
        let first_window = if window == 48 { 48 } else { 1 };
        let who = Who { on_pc: 0, on_gpu, first_window, window };
        let limits = Limits { tasks: 4, channels: 4, ..SPEED_LIMITS };
        let mut card = Card::start(&limits, 1024, who)?;
        for _ in 0..10 {
            card.keep_running()?;
            card.wait()?;
        }
        let near = card.near()?;
        let callers = &near.callers[..on_gpu as usize];
        let replies: u64 = callers.iter().map(|caller| caller.received).sum();
        if callers.iter().any(|caller| caller.wrong != 0 || caller.sent != caller.received) {
            return Err(format!("wrong answers, or none: {callers:?}").into());
        }
        let rate = replies as f64 * 1e9 / (card.launched * (RUN_NS - SPARE_NS)) as f64;
        println!(
            "{on_gpu} program(s) on the GPU, the first keeps {first_window} open, others {window}"
        );
        println!("  {rate:.0} requests a second, all {replies} answers right");
        if first_window == 1 {
            let times = &near.times[0][..callers[0].timed as usize];
            show("the first", times.iter().map(|&time| time as u64).collect());
        }
        show_parts(&card)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    match std::env::args().nth(1).as_deref() {
        Some("test") => test()?,
        Some("speed") => {
            speed_from_pc()?;
            speed_among_waiting()?;
            speed_from_gpu()?;
        }
        Some("many") => many::run(&LIMITS)?,
        Some("groups") => town::run(&LIMITS)?,
        _ => return Err("say test, speed, many or groups".into()),
    }
    println!("PASS");
    Ok(())
}
