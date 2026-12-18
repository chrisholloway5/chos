//! Runs the kernel core on the real GPU and checks it against the processor.
//!
//! chos-kernel-gpu test     a million mixed requests, every reply checked, also in groups
//! chos-kernel-gpu speed    how long requests take, alone and beside other programs
//! chos-kernel-gpu crowd    the same for more programs and groups, or for so many:
//!                          crowd <groups> <programs>
//! chos-kernel-gpu many     many GPU threads, each with a kernel of its own
//! chos-kernel-gpu groups   one kernel spread over many GPU blocks

mod caller;
mod card;
mod cross;
mod crowd;
mod desk;
mod kernels;
mod layout;
mod live;
mod many;
mod orders;
mod serve;
mod town;
mod travel;
mod wide;

use std::error::Error;
use std::time::Instant;

use card::{Card, DATED, Setup};
use chos_abi::call::Call;
use chos_kernel::Limits;
use layout::{Habit, RUN_NS, StepTimes};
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

/// The processor repeats everything. Nothing crosses between the groups here, because then
/// it would depend on who is quicker.
fn test_against_twin() -> Result<(), Box<dyn Error>> {
    const COUNT: u64 = 1_000_000;
    for (programs, groups, seed) in [(8, 1, 1), (3, 1, 2), (8, 4, 3)] {
        let start = Instant::now();
        let setup = Setup { groups, pages: 1024, callers: 0, events: true };
        let mut live = Live::new(Card::start(setup)?, seed);
        live.add(&LIMITS, programs)?;
        live.introduce(false)?;
        live.run(Work::Mixed, COUNT, 40)?;
        live.break_last_queue()?;
        live.run(Work::Mixed, COUNT / 5, 40)?;
        let spread = live.spread();
        if groups > 1 {
            live.end_all()?;
            // Their places are free again, and the new ones have other names.
            live.add(&LIMITS, programs)?;
            live.introduce(false)?;
            live.run(Work::Mixed, COUNT / 5, 40)?;
        }
        live.finish()?;
        println!(
            "      programs in each group: {spread:?}, {:.1} seconds in all, longest GPU run {} ms",
            start.elapsed().as_secs_f64(),
            live.card.longest.as_millis()
        );
    }
    Ok(())
}

/// All groups are copied between two runs, while programs on the GPU have work open. Then
/// they go on, everything is overwritten, and they carry on from the copy.
fn test_copy() -> Result<(), Box<dyn Error>> {
    let limits = Limits { tasks: 4, channels: 4, ..LIMITS };
    let mut card = Card::start(Setup { groups: 8, pages: 64, callers: 32, events: false })?;
    let habit = |i: u64| match i % 4 {
        3 => Habit::waits(8, 500),
        2 => Habit::takes_memory(4),
        i => Habit::asks(i + 1),
    };
    card.add_callers(&limits, &(0..32).map(habit).collect::<Vec<_>>())?;
    if card.save().is_ok() {
        return Err("a copy was made although orders had changed single groups".into());
    }
    card.run(2)?;
    let older = card.save()?;
    card.run(1)?;
    let saved = card.save()?;
    for part in 0..DATED {
        if card.restore(&saved.mixed(&older, part, 3, 8)).is_ok() {
            return Err(format!("a mixture of two copies was accepted: part {part}").into());
        }
    }
    let before = card.check_callers()?;
    card.run(3)?;
    let lost = card.check_callers()? - before;
    card.restore(&saved)?;
    card.run(3)?;
    let after = card.check_callers()? - before;
    println!(
        "8 groups with 32 programs were copied after {before} requests, went on for {lost}, and \
         carried on from the copy for {after}, with every answer right"
    );
    Ok(())
}

fn test() -> Result<(), Box<dyn Error>> {
    test_against_twin()?;
    test_copy()?;
    cross::run(&Limits { tasks: 4, channels: 4, ..LIMITS })
}

/// Median, 99% and how many, of times in ns.
fn show(name: &str, mut times: Vec<u64>) {
    times.sort();
    let at = |share: usize| times[(times.len() - 1) * share / 100] as f64 / 1000.0;
    // The longest had to wait for the next run of the GPU, or for something else on the PC.
    println!(
        "  {name}: median {:.2} us, 99% {:.2} us, longest {:.0} us, {} times",
        at(50),
        at(99),
        at(100),
        times.len()
    );
}

pub fn middle<T>(of: &[T], part: impl Fn(&T) -> u32) -> u32 {
    let mut all: Vec<_> = of.iter().map(part).collect();
    all.sort();
    all.get(all.len() / 2).copied().unwrap_or(0)
}

/// Where the time went inside the first group.
fn show_parts(card: &Card) -> Result<(), Box<dyn Error>> {
    let (steps, [far, near, writes]) = card.steps(0)?;
    println!(
        "      in the kernel: {} ns until the replies are ready, {} request(s) a turn (medians \
         of the last {} turns that took any)",
        middle(&steps, |step: &StepTimes| step.decide),
        middle(&steps, |step| step.requests),
        steps.len()
    );
    let every = |looks: u64| card.launched * RUN_NS / looks.max(1);
    println!(
        "      queues looked at: on the PC every {} ns, on the GPU {} ns; {writes} times replies \
         were written",
        every(far),
        every(near)
    );
    Ok(())
}

/// One program on the PC, and as many silent ones that all know each other.
fn on_pc(groups: usize, programs: usize) -> Result<Live, Box<dyn Error>> {
    let setup = Setup { groups, pages: 1024, callers: 8, events: false };
    let mut live = Live::new(Card::start(setup)?, 3);
    live.add(&SPEED_LIMITS, programs)?;
    live.introduce(true)?;
    Ok(live)
}

/// Programs on the PC ask for things, one at a time and many at once.
fn speed_from_pc() -> Result<(), Box<dyn Error>> {
    for (programs, on_gpu) in [(1, 0), (8, 0), (1, 7)] {
        let mut live = on_pc(1, programs)?;
        live.card.add_callers(&SPEED_LIMITS, &vec![Habit::asks(8); on_gpu])?;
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
            live.start_task(0, 0)?;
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
        let mut live = on_pc(1, programs)?;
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

/// One program on the PC asks while a task of another one runs. The thread that decides runs
/// the pretend pieces itself, so a request may have to wait for the end of one.
fn speed_beside_task() -> Result<(), Box<dyn Error>> {
    for piece_us in [0, 7] {
        let mut live = on_pc(1, 2)?;
        live.start_task(1, piece_us)?;
        println!(
            "2 programs on the PC, one with a task that always runs, in pieces of {piece_us} us"
        );
        let times = live.one_at_a_time(Work::Same(Call::Nop), 10_000)?;
        show("empty, one at a time", times.iter().map(|time| time.as_nanos() as u64).collect());
        live.finish()?;
    }
    Ok(())
}

/// Programs on the GPU ask for as much as they can.
fn speed_from_gpu() -> Result<(), Box<dyn Error>> {
    let limits = Limits { tasks: 4, channels: 4, ..SPEED_LIMITS };
    for (programs, groups, window) in [(1, 1, 48), (8, 1, 48), (16, 1, 48), (64, 64, 48)] {
        let setup = Setup { groups, pages: 64, callers: programs, events: false };
        let mut card = Card::start(setup)?;
        card.add_callers(&limits, &vec![Habit::asks(window); programs])?;
        card.run(6)?;
        let replies = card.check_callers()?;
        println!(
            "{programs} program(s) on the GPU, {groups} group(s), {window} requests open each: \
             {:.0} requests a second, all {replies} answers right",
            replies as f64 * 1e9 / card.busy_ns() as f64
        );
        show_parts(&card)?;
    }
    Ok(())
}

/// A number on the command line, if it is there.
fn number(place: usize) -> Result<Option<usize>, Box<dyn Error>> {
    Ok(std::env::args().nth(place).map(|text| text.parse()).transpose()?)
}

fn main() -> Result<(), Box<dyn Error>> {
    match std::env::args().nth(1).as_deref() {
        Some("test") => test()?,
        Some("speed") => {
            speed_from_pc()?;
            speed_among_waiting()?;
            speed_beside_task()?;
            speed_from_gpu()?;
            crowd::run(&SPEED_LIMITS, &[1, 8], &[8])?;
        }
        Some("crowd") => match (number(2)?, number(3)?) {
            (Some(groups), Some(programs)) => crowd::run(&SPEED_LIMITS, &[groups], &[programs])?,
            _ => crowd::run(&SPEED_LIMITS, &[1, 4, 16, 64, 128], &[8, 16, 64, 128])?,
        },
        Some("many") => many::run(&LIMITS)?,
        Some("groups") => town::run(&LIMITS)?,
        _ => return Err("say test, speed, crowd, many or groups".into()),
    }
    println!("PASS");
    Ok(())
}
