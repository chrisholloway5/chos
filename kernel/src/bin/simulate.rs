//! Runs the disaster simulator. The first failure prints its seed and stops.
//!
//! simulate [--seconds N] [--threads N] [--steps N] [--from SEED]
//! simulate --seed SEED [--steps N]    repeats one run exactly

use std::cell::Cell;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chos_kernel::sim::{GroupTally, Tally, run, run_groups};

thread_local! {
    static SEED: Cell<u64> = const { Cell::new(0) };
}

/// What happened in all runs: with one kernel, and with several groups.
#[derive(Default)]
struct Total(Tally, GroupTally);

/// The seed also says which of the two kinds of disaster it is.
fn run_one(seed: u64, steps: u64, total: &Mutex<Total>) -> Result<(), String> {
    if seed.is_multiple_of(2) {
        let tally = run_groups(seed, steps)?;
        total.lock().unwrap().1.add(&tally);
    } else {
        let tally = run(seed, steps)?;
        total.lock().unwrap().0.add(&tally);
    }
    Ok(())
}

fn main() -> ExitCode {
    // A panic is a failure too, and must also name its seed. It ends the program.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        println!("FAIL  seed {}: {panic}", SEED.get());
        usual(panic);
    }));
    let args: Vec<String> = std::env::args().collect();
    let option = |name: &str| -> Option<u64> {
        let at = args.iter().position(|arg| arg == name)?;
        args.get(at + 1)?.parse().ok()
    };
    let steps = option("--steps").unwrap_or(20_000);
    let total = Mutex::new(Total::default());
    if let Some(seed) = option("--seed") {
        SEED.set(seed);
        return match run_one(seed, steps, &total) {
            Ok(()) => {
                println!("seed {seed}: no problem found");
                ExitCode::SUCCESS
            }
            Err(why) => {
                println!("FAIL  {why}");
                ExitCode::FAILURE
            }
        };
    }

    let seconds = option("--seconds").unwrap_or(20);
    let threads = option("--threads").unwrap_or(6);
    let next = AtomicU64::new(option("--from").unwrap_or(1));
    let first = next.load(Ordering::Relaxed);
    let failed = AtomicBool::new(false);
    let start = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while start.elapsed() < Duration::from_secs(seconds)
                    && !failed.load(Ordering::Relaxed)
                {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    SEED.set(seed);
                    if let Err(why) = run_one(seed, steps, &total) {
                        println!("FAIL  {why}");
                        println!("      to repeat: simulate --seed {seed} --steps {steps}");
                        failed.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let Total(t, g) = total.into_inner().unwrap();
    let runs = next.into_inner() - first;
    println!("{runs} runs, {:.0} seconds", start.elapsed().as_secs_f64());
    println!("one kernel: {} steps", t.steps);
    println!(
        "{} requests, {} retries, {} messages lost, {} crashes, {} restarts from saved state",
        t.requests, t.retries, t.lost, t.crashes, t.resumes
    );
    println!("{} pieces of work, {} memory accesses tried", t.pieces, t.accesses);
    println!("replies by status, from Ok to Forgotten: {:?}", t.replies);
    println!("several groups: {} steps, {} letters between them", g.steps, g.letters);
    println!(
        "{} requests, {} done, {} refused because something was cancelled",
        g.requests, g.ok, g.stale
    );
    println!(
        "{} handles from another group, {} memory accesses tried, {} programs ended",
        g.crossed, g.accesses, g.ends
    );
    println!(
        "{} sleeping tasks woken, {} stops of one group, all groups carried on from a copy {} times",
        g.woken, g.pauses, g.resumes
    );
    if failed.into_inner() { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
