//! Long random tests: `disk-sim <kind> <seconds> [first seed] [threads]`.
//!
//! Every failure prints its seed, and the same seed fails in the same way again.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chos_disk::sim::drive::Faults;
use chos_disk::sim::run::{Plan, Tally, run};

fn plan(kind: &str, seed: u64) -> Plan {
    let plan = Plan::new(seed);
    match kind {
        // Ordinary work, with power cuts now and then.
        "work" => plan,
        // Restarted all the time, so hardly anything is in memory.
        "cold" => {
            Plan { crashes: 1500, files: 600, largest: 9_000, blocks: 16_384, ops: 4000, ..plan }
        }
        // Nodes of half the size, so that the trees are deep.
        "deep" => {
            Plan { crashes: 300, files: 700, largest: 9_000, blocks: 16_384, ops: 4000, ..plan }
        }
        // Half of the memory is lost again and again.
        "forgetful" => {
            Plan { forgetful: 400, files: 500, largest: 60_000, blocks: 16_384, ops: 4000, ..plan }
        }
        // Folders as deep as they can be, or nearly.
        "tall" => Plan { chain: 58 + seed as u32 % 7, files: 150, ops: 500, ..plan },
        // Larger files.
        "large" => Plan { largest: 250_000, blocks: 16_384, files: 30, ..plan },
        // A drive that is nearly always full.
        "full" => Plan { largest: 200_000, blocks: 2048, files: 90, heavy: true, ..plan },
        // A power cut after every single write.
        "cuts" => Plan { ops: 150, cut_every: 1, crashes: 100, files: 25, ..plan },
        // The same, on a drive that is nearly full.
        "full-cuts" => Plan {
            ops: 1500,
            cut_every: 31,
            blocks: 2048,
            largest: 250_000,
            files: 90,
            heavy: true,
            ..plan
        },
        // A drive that does everything wrong now and then.
        "faults" => Plan {
            faults: Faults {
                read_fails: 20,
                write_fails: 5,
                flush_fails: 5,
                read_flips: 20,
                write_flips: 5,
                lost_writes: 3,
                astray: 1,
            },
            snapshots: seed.is_multiple_of(2),
            ..plan
        },
        // A drive that lies about flushing. This has to fail.
        "liar" => Plan { ignores_flush: 1, crashes: 500, ..plan },
        other => panic!("no such kind of test: {other}"),
    }
}

thread_local! {
    static SEED: Cell<u64> = const { Cell::new(0) };
}

fn main() {
    // A panic ends the whole program, so this is the last chance to say which seed it was.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        eprintln!("FAILED with seed {}", SEED.get());
    }));
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|word| word == "open") {
        return open(&args[2]);
    }
    if args.get(1).is_some_and(|word| word == "bad-drives") {
        return bad_drives(&args[2], args[3].parse().unwrap());
    }
    let number = |at: usize, or: u64| args.get(at).map_or(or, |text| text.parse().unwrap());
    let kind = args.get(1).cloned().unwrap_or("work".into());
    let (seconds, first, threads) = (number(2, 5), number(3, 1), number(4, 4));
    if kind == "deep" || kind == "cold" || kind == "forgetful" {
        chos_disk::sim::make_nodes_smaller(540);
    }
    if kind == "hostile" {
        return hostile(seconds, first, threads);
    }
    if kind == "together" {
        return together(seconds, first, threads);
    }
    let next = Arc::new(AtomicU64::new(first));
    let total = Arc::new(Mutex::new((Tally::default(), 0u64)));
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut workers = Vec::new();
    for _ in 0..threads {
        let (next, total, kind) = (next.clone(), total.clone(), kind.clone());
        workers.push(std::thread::spawn(move || {
            while Instant::now() < end {
                let seed = next.fetch_add(1, Ordering::Relaxed);
                SEED.set(seed);
                // Sometimes with little memory, sometimes with more.
                let plan = plan(&kind, seed);
                let tally = if seed % 2 == 0 { run::<512>(&plan) } else { run::<2048>(&plan) };
                let mut total = total.lock().unwrap();
                total.0.add(&tally);
                total.1 += 1;
            }
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }
    let total = total.lock().unwrap();
    println!("{kind}: {} runs, {:?}", total.1, total.0);
}

/// Several programs at once. See `sim::together`.
fn together(seconds: u64, first: u64, threads: u64) {
    use chos_disk::sim::together::{Share, run};
    let next = AtomicU64::new(first);
    let total = Mutex::new(Share::default());
    let end = Instant::now() + Duration::from_secs(seconds);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while Instant::now() < end {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    SEED.set(seed);
                    let small = seed.is_multiple_of(2);
                    let run = if small { run::<512> } else { run::<2048> };
                    let share = run(seed, 10_000);
                    total.lock().unwrap().add(&share);
                }
            });
        }
    });
    println!("together: {:?}", total.lock().unwrap());
}

/// Drives with harmful contents and good checksums. See `sim::hostile`.
fn hostile(seconds: u64, first: u64, threads: u64) {
    use chos_disk::sim::Random;
    use chos_disk::sim::hostile::{Harm, Spoiler, example, visit};
    let next = AtomicU64::new(first);
    let total = Mutex::new(Harm::default());
    let end = Instant::now() + Duration::from_secs(seconds);
    // What each thread is doing, and since when. Nothing may take longer than this.
    let busy: Vec<Mutex<(u64, Instant)>> =
        (0..threads).map(|_| Mutex::new((0, Instant::now()))).collect();
    std::thread::scope(|scope| {
        for mine in &busy {
            let (next, total) = (&next, &total);
            scope.spawn(move || {
                while Instant::now() < end {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    SEED.set(seed);
                    *mine.lock().unwrap() = (seed, Instant::now());
                    let mut harm = Harm::default();
                    let drive = example::<512>(seed);
                    let mut random = Random::new(seed ^ 0x77);
                    for round in 0..40 {
                        let mut bad = drive.clone();
                        let often = [100, 1000, 10_000][round % 3];
                        Spoiler::spoil(&mut bad, &mut random, often);
                        visit::<512>(bad, &mut random, &mut harm);
                    }
                    total.lock().unwrap().add(&harm);
                }
                *mine.lock().unwrap() = (0, Instant::now());
            });
        }
        let end = end + Duration::from_secs(1);
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(200));
            for mine in &busy {
                let (seed, since) = *mine.lock().unwrap();
                if seed != 0 && since.elapsed() > Duration::from_secs(40) {
                    eprintln!("FAILED with seed {seed}: it never ends");
                    std::process::exit(1);
                }
            }
        }
    });
    println!("hostile: {:?}", total.lock().unwrap());
}

/// Writes drives for `chos-disk-gpu bad` to a folder: `bad-drives <folder> <count>`.
fn bad_drives(folder: &str, count: u64) {
    use chos_disk::sim::Random;
    use chos_disk::sim::hostile::{Spoiler, example};
    for seed in 0..count {
        let mut drive = example::<512>(seed);
        let mut random = Random::new(seed ^ 0x99);
        Spoiler::spoil(&mut drive, &mut random, [100, 1000, 10_000][seed as usize % 3]);
        let mut file = drive.blocks.to_le_bytes().to_vec();
        for (number, block) in &drive.now {
            file.extend(number.to_le_bytes());
            file.extend(block.bytes());
        }
        std::fs::write(format!("{folder}/{seed}"), file).expect("the folder");
    }
}

/// Looks at a drive that is in a file, without changing the file.
fn open(path: &str) {
    use chos_disk::sim::{Machine, drive::Drive, inspect::inspect};
    let bytes = std::fs::read(path).expect("the file");
    let mut drive = Drive::new(bytes.len() as u64 / 4096, 1);
    for (number, block) in bytes.as_chunks::<4096>().0.iter().enumerate() {
        if block.iter().any(|&byte| byte != 0) {
            drive.plant(number as u64, |to| *to.bytes_mut() = *block);
        }
    }
    match inspect(&drive) {
        Ok(found) => println!(
            "sound: save {}, {} files, {} blocks of contents, {} free",
            found.head.commit, found.head.entries, found.contents, found.head.free
        ),
        Err(why) => println!("NOT sound: {why}"),
    }
    let mut machine = Machine::<16384>::new(drive);
    machine.reopen(0);
    for _ in 0..2000 {
        machine.turn();
    }
    println!("{}", machine.disk.describe());
    machine.close();
    machine.drive.settle();
    match inspect(&machine.drive) {
        Ok(found) => println!("sound after opening and closing: save {}", found.head.commit),
        Err(why) => println!("NOT sound after opening and closing: {why}"),
    }
}
