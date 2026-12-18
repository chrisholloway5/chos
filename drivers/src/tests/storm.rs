//! A million random events, checked by a second set of books that is kept apart
//! from the engine.

use super::*;
use crate::device::Why;
use crate::range::Range;
use crate::run::Grant;
use crate::sample::{GOOD, PACKAGES, maker_of};
use crate::storm::{Storm, Watch};
use std::collections::HashMap;

/// What one driver run was given.
struct Held {
    digest: [u8; 32],
    file_is_right: bool,
    ranges: Vec<Range>,
    interrupts: std::ops::Range<u32>,
    usb: Option<(u64, u8)>,
}

struct Books<'a> {
    kit: &'a Kit,
    approved: [bool; PACKAGES],
    trusted: [bool; 2],
    held: HashMap<u64, Held>,
    /// Numbers of every run so far, to see that none comes back.
    last_run: u64,
    counts: HashMap<&'static str, u64>,
    /// How often each reason for having no driver was seen.
    reasons: [u64; REASONS],
}

const REASONS: usize = Why::GaveUp as usize + 1;

impl Books<'_> {
    fn count(&mut self, what: &'static str) {
        *self.counts.entry(what).or_default() += 1;
    }

    /// A good package, signed by a maker who is still trusted, and approved now.
    fn may_run(&self, digest: &[u8; 32]) -> bool {
        let found = self.kit.packages[..GOOD].iter().position(|p| p.digest == *digest);
        found.is_some_and(|i| self.approved[i] && self.trusted[maker_of(i / 3)])
    }
}

impl Watch for Books<'_> {
    fn asked(&mut self, state: &Drivers, step: &Step) {
        match *step {
            Step::Load { run, .. } => {
                let device = &state.devices()[run.device as usize];
                assert!(self.may_run(&device.digest), "loads a driver that is not allowed");
                assert!(run.number > self.last_run, "a run number is used twice");
                self.last_run = run.number;
                assert_eq!(state.grant(run, 0), None, "rights before the file was checked");
                let held = Held {
                    digest: device.digest,
                    file_is_right: false,
                    ranges: vec![],
                    interrupts: 0..0,
                    usb: None,
                };
                self.held.insert(run.number, held);
                self.count("loads");
            }
            Step::Start { run } => {
                let mut held = self.held.remove(&run.number).expect("starts what was not loaded");
                assert!(held.file_is_right, "starts an altered driver");
                assert!(self.may_run(&held.digest), "starts a driver that is not allowed");
                let device = &state.devices()[run.device as usize];
                for grant in (0..).map_while(|n| state.grant(run, n)) {
                    match grant {
                        Grant::Window { window, range } => {
                            assert_eq!(range, device.hardware.windows[window as usize]);
                            held.ranges.push(range);
                        }
                        Grant::Shared { range } => {
                            assert!(self.kit.setup.dma.contains(range));
                            held.ranges.push(range);
                        }
                        Grant::Interrupts { first, count } => {
                            held.interrupts = first..first + count
                        }
                        Grant::Usb { device, part, .. } => {
                            let whole = &state.devices()[device as usize];
                            held.usb =
                                Some(((whole.generation as u64) << 32 | device as u64, part));
                        }
                    }
                }
                for range in &held.ranges {
                    for kept in &self.kit.setup.kept {
                        assert!(!range.shares_page(*kept), "a driver got memory of chos");
                    }
                }
                for other in self.held.values() {
                    for a in &held.ranges {
                        for b in &other.ranges {
                            assert!(!a.shares_page(*b), "two drivers share memory");
                        }
                    }
                    let (a, b) = (&held.interrupts, &other.interrupts);
                    assert!(a.start >= b.end || b.start >= a.end || a.is_empty() || b.is_empty());
                    assert!(held.usb.is_none() || held.usb != other.usb, "two drivers, one part");
                }
                if held.usb.is_some() {
                    self.count("USB starts");
                }
                self.held.insert(run.number, held);
                self.count("starts");
            }
            Step::Stop { run, force } => {
                assert!(self.held.contains_key(&run.number), "stops what is not running");
                self.count(if force { "stops by force" } else { "stops" });
            }
            // Everything was looked at, so nothing may still run that should not.
            Step::Idle => {
                for device in state.devices().iter().filter(|d| d.stage.has_started()) {
                    assert!(self.may_run(&device.digest), "still runs, but is not allowed");
                    assert!(device.off == 0, "still runs, but is turned off");
                    let tied = |other: &&crate::device::Device| {
                        other.blocked == Why::OwnedByChos
                            && other.protection.is_shared_with(device.protection)
                    };
                    assert!(state.devices().iter().find(tied).is_none(), "tied to chos's card");
                    let limited = !device.is_pci() || !device.protection.is_none();
                    assert!(limited || device.accepted != 0, "nobody allowed this");
                }
                self.count("quiet moments");
            }
            Step::Again => {}
        }
    }

    fn loaded(&mut self, run: Run, right_file: bool) {
        self.held.get_mut(&run.number).unwrap().file_is_right = right_file;
        if !right_file {
            self.count("altered files");
        }
    }

    fn ended(&mut self, run: Run) {
        self.held.remove(&run.number).expect("ended twice");
    }

    fn approved(&mut self, package: usize, yes: bool) {
        self.approved[package] = yes;
    }

    fn trusted(&mut self, maker: usize, yes: bool) {
        self.trusted[maker] = yes;
    }

    fn installed(&mut self, package: usize) {
        assert!(package < GOOD, "bad package {package} was installed");
        assert!(self.may_run(&self.kit.packages[package].digest));
        self.count("installs");
    }
}

/// Truths that hold after every single event.
fn check(state: &Drivers, books: &mut Books, proven: &mut HashMap<[u8; 32], bool>) {
    let mut active = 0;
    for (row, device) in state.devices.iter().enumerate() {
        if device.stage == Stage::Resting {
            assert!(device.dma.is_empty() && device.windows == 0);
            assert!(device.present != 0 || !device.in_use(), "row {row} is never freed");
            books.reasons[device.why as usize] += device.in_use() as u64;
        } else {
            active += 1;
            assert!(device.in_use());
            assert!(device.blocked == Why::Nothing || device.present == 0);
        }
        if device.stage.is_out() {
            assert!(books.held.contains_key(&device.run), "nobody knows this run");
        }
    }
    assert!(active >= books.held.len(), "a run was forgotten");
    for driver in state.drivers.iter().filter(|driver| driver.in_use()) {
        // There is a way back: a version that has not proved itself never pushes
        // out one that has. Unless that one may not run any more.
        let previous = &driver.previous;
        if previous.proven != 0 && !state.is_allowed(previous) {
            proven.remove(&driver.name);
        } else if driver.current.proven == 0 && previous.used != 0 {
            if previous.proven != 0 {
                proven.insert(driver.name, true);
            } else {
                assert!(!proven.contains_key(&driver.name), "the last good version is gone");
            }
        } else {
            // Went back, was removed, or proved itself.
            proven.remove(&driver.name);
        }
        if driver.went_back != 0 && driver.bad != [0; 32] {
            assert_ne!(driver.bad, driver.current.digest, "uses what it went back from");
            books.counts.insert("went back", 1);
        }
        if driver.current.proven != 0 {
            books.counts.insert("proven", 1);
        }
    }
    // Drivers that were removed are not remembered.
    proven.retain(|name, _| state.drivers.iter().any(|d| d.in_use() && d.name == *name));
}

fn run_storm(
    seed: u64,
    events: u32,
    kit: &Kit,
    totals: &mut HashMap<&'static str, u64>,
) -> [u64; REASONS] {
    let mut state = empty();
    let mut storm = Storm::new(seed);
    let mut books = Books {
        kit,
        approved: [false; PACKAGES],
        trusted: [false; 2],
        held: HashMap::new(),
        last_run: 0,
        counts: HashMap::new(),
        reasons: [0; REASONS],
    };
    let mut proven = HashMap::new();
    storm.begin(&mut state, kit, &mut books);
    for _ in 0..events {
        storm.go(&mut state, kit, &mut books);
        check(&state, &mut books, &mut proven);
    }
    for (what, count) in books.counts {
        *totals.entry(what).or_default() += count;
    }
    books.reasons
}

#[test]
fn a_million_random_events_break_no_rule() {
    const STORMS: u64 = 200;
    const EVENTS: u32 = 5_000;
    let kit = Kit::new();
    let workers = 16;
    let (totals, reasons) = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..workers)
            .map(|worker| {
                let kit = &kit;
                scope.spawn(move || {
                    let mut totals = HashMap::new();
                    let mut reasons = [0; REASONS];
                    for seed in (worker..STORMS).step_by(workers as usize) {
                        let seen = run_storm(seed, EVENTS, kit, &mut totals);
                        reasons = std::array::from_fn(|i| reasons[i] + seen[i]);
                    }
                    (totals, reasons)
                })
            })
            .collect();
        let mut all: HashMap<&str, u64> = HashMap::new();
        let mut reasons = [0; REASONS];
        for thread in threads {
            let (totals, seen) = thread.join().unwrap();
            reasons = std::array::from_fn(|i| reasons[i] + seen[i]);
            for (what, count) in totals {
                *all.entry(what).or_default() += count;
            }
        }
        (all, reasons)
    });
    println!("reasons: {reasons:?}");
    assert!(reasons.iter().all(|count| *count > 0), "a reason that never came up");
    println!("{} events: {totals:?}", STORMS * EVENTS as u64);
    // Everything interesting must have happened often, or this tests nothing.
    let enough = [
        ("quiet moments", 10_000),
        ("loads", 10_000),
        ("starts", 10_000),
        ("USB starts", 1_000),
        ("stops", 1_000),
        ("stops by force", 1_000),
        ("altered files", 500),
        ("installs", 1_000),
        ("went back", 50),
        ("proven", 50),
    ];
    for (what, least) in enough {
        assert!(totals.get(what).is_some_and(|count| *count >= least), "too few: {what}");
    }
}

#[test]
fn the_same_storm_always_ends_the_same() {
    let kit = Kit::new();
    let run = |seed| {
        let mut state = empty();
        let mut storm = Storm::new(seed);
        storm.begin(&mut state, &kit, &mut crate::storm::Nobody);
        for _ in 0..3000 {
            storm.go(&mut state, &kit, &mut crate::storm::Nobody);
        }
        state
    };
    let first = run(4);
    assert!(*first == *run(4));
    assert!(*first != *run(5));
    assert!(first.devices.iter().filter(|d| d.in_use()).count() > 20);
}
