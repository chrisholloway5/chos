//! How long does one program wait while many others are there? End to end, through the real
//! queues, with every reply checked.

use std::error::Error;

use chos_abi::call::Call;
use chos_kernel::Limits;

use crate::card::{Card, Setup};
use crate::layout::{Habit, StepTimes};
use crate::live::{Live, Work};
use crate::middle;

/// What all the others do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Others {
    /// Nothing at all.
    Silent,
    /// Each has 8 requests that wait for something that never comes, for 1 ms each.
    Waiting,
    /// Each keeps 8 empty requests open.
    Busy,
    /// Each asks one thing at a time, without a pause, just like the one we look at. So the
    /// kernel has no reason to prefer anybody.
    Alike,
    /// Each keeps 8 requests open that take a page of memory or give one back.
    Memory,
}

impl Others {
    const ALL: [Others; 5] =
        [Others::Silent, Others::Waiting, Others::Busy, Others::Alike, Others::Memory];

    fn habit(self) -> Habit {
        match self {
            Others::Silent => Habit::asks(0),
            Others::Waiting => Habit::waits(8, 1000),
            Others::Busy => Habit::asks(8),
            Others::Alike => Habit::asks(1),
            Others::Memory => Habit::takes_memory(8),
        }
    }
}

/// Median and 99% of some times in ns, and how many there were.
pub struct Times {
    pub median: f64,
    pub most: f64,
    pub count: usize,
}

impl Times {
    pub fn of(mut times: Vec<u64>) -> Self {
        times.sort();
        let at = |share: usize| times[(times.len() - 1) * share / 100] as f64 / 1000.0;
        Times { median: at(50), most: at(99), count: times.len() }
    }
}

pub struct Found {
    /// One program on the PC that asks one thing at a time, and one on the GPU.
    pub pc: Times,
    pub gpu: Times,
    /// Requests of the others, a second.
    pub rate: f64,
    pub decide: u32,
    /// How often the far queues of the first group are looked at, in ns.
    pub far_look: u64,
}

/// One of `programs` programs asks, and the others do what `others` says. First the one
/// that asks is on the PC, then on the GPU.
pub fn measure(
    limits: &Limits,
    groups: usize,
    programs: usize,
    others: Others,
    count: u64,
) -> Result<Found, Box<dyn Error>> {
    let setup = Setup { groups, pages: 64, callers: programs, events: false };
    let mut live = Live::new(Card::start(setup)?, 7);
    live.add(limits, 1)?;
    live.card.add_callers(limits, &vec![others.habit(); programs - 1])?;
    let spread = live.card.spread();
    if spread.iter().max() > Some(&(programs.div_ceil(groups))) {
        return Err(format!("badly spread: {spread:?}").into());
    }
    live.one_at_a_time(Work::Same(Call::Nop), count / 10)?;
    let times = live.one_at_a_time(Work::Same(Call::Nop), count)?;
    let pc = Times::of(times.iter().map(|time| time.as_nanos() as u64).collect());
    live.finish()?;
    let answers = live.card.check_callers()?;
    let rate = answers as f64 * 1e9 / live.card.busy_ns() as f64;
    let (steps, looks) = live.card.steps(0)?;
    let far_look = live.card.launched * crate::layout::RUN_NS / looks[0].max(1);
    let decide = middle(&steps, |step: &StepTimes| step.decide);
    drop(live);

    let mut card = Card::start(setup)?;
    let mut habits = vec![others.habit(); programs];
    habits[0] = Habit::asks(1);
    card.add_callers(limits, &habits)?;
    card.run(4)?;
    card.check_callers()?;
    Ok(Found { pc, gpu: Times::of(card.times()?), rate, decide, far_look })
}

pub fn run(limits: &Limits, groups: &[usize], crowds: &[usize]) -> Result<(), Box<dyn Error>> {
    // Every program must find a place, also if there is only one group.
    let limits = Limits { tasks: 4, channels: 4, ..*limits };
    println!("one program asks for nothing but an answer, one request at a time; times in us");
    println!(
        "groups programs others    on the PC: median  99%   on the GPU: median  99%   requests/s of the others, deciding ns, far look ns"
    );
    for &programs in crowds {
        for &groups in groups {
            if programs > groups * 16 {
                continue;
            }
            for others in Others::ALL {
                let Found { pc, gpu, rate, decide, far_look } =
                    measure(&limits, groups, programs, others, 20_000)?;
                println!(
                    "{groups:6} {programs:8} {:8} {:17.2} {:6.2} {:20.2} {:6.2} {rate:14.0} {decide:8} {far_look:8}   ({} and {} times)",
                    format!("{others:?}"),
                    pc.median,
                    pc.most,
                    gpu.median,
                    gpu.most,
                    pc.count,
                    gpu.count
                );
            }
        }
    }
    Ok(())
}
