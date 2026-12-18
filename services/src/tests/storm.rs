//! A million random events, checked by the pretend kernel and by looking at the
//! engine itself.

use super::saving::{after_restart, load, save};
use super::sim::{ADMIN, Sim};
use crate::define::Start;
use crate::engine::{ACTIONS, Begin, Cause, Engine, Fact};
use crate::graph::SERVICES;
use crate::log::tests::check as check_log;
use crate::service::State;
use crate::task::TASKS;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % limit
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn pick<'a>(&mut self, words: &[&'a str]) -> &'a str {
        words[self.below(words.len() as u64) as usize]
    }
}

fn random_service(random: &mut Random, i: u64, count: u64) -> String {
    let mut file = format!("s{i}");
    // Mostly names that come earlier, so that most files do not make a loop.
    let mut list = |random: &mut Random, key: &str, odds: u64| {
        let mut names = vec![];
        for _ in 0..3 {
            if random.one_in(odds) {
                let limit = if random.one_in(20) { count } else { i + 1 };
                names.push(random.below(limit));
            }
        }
        names.retain(|&n| n != i);
        names.sort();
        names.dedup();
        if !names.is_empty() {
            let names: Vec<_> = names.iter().map(|n| format!("s{n}")).collect();
            file += &format!("; {key} = {}", names.join(", "));
        }
    };
    list(random, "needs", 3);
    list(random, "wants", 6);
    list(random, "after", 4);
    list(random, "conflicts", 15);
    file += &format!(
        "; start = {}",
        random.pick(&["startup", "startup", "delayed 20s", "demand", "disabled"])
    );
    file += &format!("; ready = {}", random.pick(&["started", "signal"]));
    file += &format!("; restart = {}", random.pick(&["no", "on-failure", "always"]));
    file += &format!("; restart-delay = {}", random.pick(&["100ms", "1s to 10s", "5s"]));
    file += &format!("; restart-limit = {} in 1m", 1 + random.below(6));
    file += "; start-limit = 10s; stop-limit = 5s";
    if random.one_in(3) {
        file += "; heartbeat = 10s";
    }
    file
}

fn random_task(random: &mut Random, i: u64) -> String {
    let when = random.pick(&["every 10s", "every 1m", "daily 12:10", "startup", "event bang"]);
    let what = if random.one_in(4) {
        "service = s1".to_string()
    } else {
        let overlap = random.pick(&["no", "wait", "yes"]);
        format!("program = /t\naccount = a\noverlap = {overlap}\ntime-limit = 30s\nstop-limit = 5s")
    };
    let missed = random.pick(&["run", "skip"]);
    format!("[task]\nname = t{i}\nwhen = {when}\nmissed = {missed}\n{what}\n")
}

/// Everything that must be true between any two events.
fn check(sim: &Sim) {
    let e: &Engine = &sim.engine;
    assert!(e.actions_waiting() as usize <= ACTIONS);
    assert_eq!(e.starting & e.running | e.starting & e.stopping | e.running & e.stopping, 0);
    assert_eq!(e.ending & !e.stopping, 0);
    assert_eq!(e.confirmed & !e.starting, 0);
    assert_eq!(e.again & !e.alive(), 0);
    assert_eq!(e.held & (e.alive() | !e.wanted), 0);
    assert_eq!(e.retry & !e.wanted, 0);
    assert_eq!(e.failed & e.wanted, 0);
    assert_eq!((e.wanted | e.alive() | e.failed | e.delayed) & !e.installed, 0);
    assert_eq!(e.installed & !e.used, 0);
    for i in 0..SERVICES {
        let service = &e.services[i];
        let alive = e.alive() >> i & 1 != 0;
        assert_eq!(service.job != 0, alive, "a job without a program, or the reverse");
        if e.wanted >> i & 1 != 0 {
            let needs = e.graph.all_needs[i];
            assert_eq!(needs & !e.wanted, 0, "wanted without what it needs");
            assert_eq!(e.graph.all_rivals[i] & e.wanted, 0, "two rivals are both wanted");
        }
        let limited = e.alive() & !e.running | e.held | e.delayed;
        assert!(limited >> i & 1 == 0 || e.due[i] != 0, "it could wait for ever");
        if e.running >> i & 1 != 0 {
            let name = format!("{:?}", service.about.name);
            let job = sim.jobs.iter().find(|j| j.job == service.job);
            assert!(job.is_some_and(|j| j.confirmed), "{name} is called running too early");
        }
    }
    for t in 0..TASKS {
        let copies = e.tasks[t].copies_running();
        let allowed = if e.tasks[t].plan.overlap == crate::define::Overlap::Yes { 4 } else { 1 };
        assert!(copies <= allowed);
        assert!(copies == 0 || e.tasks_busy >> t & 1 != 0);
    }
}

fn storm(seed: u64, events: u64) -> Sim {
    let mut random = Random(seed);
    let random = &mut random;
    let services = [8, 20, 64][random.below(3) as usize];
    let mut sim = Sim::new();
    for i in 0..services {
        // A few are refused, because they would make a loop.
        let _ = sim.install(&Sim::file(&random_service(random, i, services)));
    }
    for i in 0..8 {
        sim.install(&random_task(random, i)).unwrap();
    }
    sim.engine.begin(Begin::PowerOn);
    // Some kernels carry out orders at once, and others take their time.
    let slow = 1 + random.below(4) * 3;
    // Some programs crash all the time, others hardly ever.
    let shaky = 2 + random.below(3) * 30;

    for event in 0..events {
        let row = random.below(services) as usize;
        match random.below(24) {
            0..6 => {
                let ms = [10, 100, 1000, 5000][random.below(4) as usize];
                sim.pass(random.below(ms));
            }
            6..12 if !sim.jobs.is_empty() => {
                let at = random.below(sim.jobs.len() as u64) as usize;
                let job = sim.jobs[at].clone();
                let leaving = job.asked || job.ended;
                if !job.confirmed && random.one_in(10) {
                    sim.jobs.remove(at);
                    sim.fact(&Fact::not_started(job.job, 5));
                } else if !job.confirmed {
                    sim.started_job(job.job);
                } else if leaving && !random.one_in(4) || random.one_in(shaky) {
                    let cause = Cause::from_number(random.below(4)).unwrap();
                    let code = random.below(3) as u32;
                    sim.ended_job(job.job, cause, code);
                } else if !job.ready {
                    sim.ready_job(job.job);
                } else {
                    sim.fact(&Fact::heartbeat(job.job));
                }
            }
            12 => {
                // Made-up facts, some of them nearly right.
                let job = match sim.jobs.first() {
                    Some(job) if random.one_in(2) => job.job ^ 1 << random.below(20),
                    _ => random.below(1 << 30),
                };
                if sim.jobs.iter().all(|j| j.job != job) {
                    let before = (sim.engine.wanted, sim.engine.alive());
                    let status = sim.fact(&Fact::ended(job, Cause::Exit, 1));
                    assert_ne!(status, chos_abi::call::Status::Ok);
                    assert_eq!(before, (sim.engine.wanted, sim.engine.alive()));
                }
            }
            13..16 if sim.engine.installed() >> row & 1 != 0 => {
                let name = format!("{:?}", sim.engine.services[row].about.name);
                sim.start(&name);
            }
            16 => drop(sim.engine.stop_service(&ADMIN, row)),
            17 if sim.engine.installed() >> row & 1 != 0 => {
                let name = format!("{:?}", sim.engine.services[row].about.name);
                sim.restart(&name);
            }
            18 => {
                let t = random.below(8) as usize;
                match random.below(4) {
                    0 => drop(sim.engine.run_task(&ADMIN, t)),
                    1 => drop(sim.engine.end_task(&ADMIN, t)),
                    2 => drop(sim.engine.enable_task(&ADMIN, t, random.one_in(2))),
                    _ => drop(sim.fact(&Fact::happened(super::sim::name("bang")))),
                }
            }
            19 if random.one_in(20) => {
                // The clock jumps, or the zone changes.
                let back = random.below(100_000);
                sim.utc = sim.utc + random.below(100_000) - back;
                sim.zone = random.below(1800) as i32 - 900;
            }
            20 if random.one_in(50) => {
                // A change to a file. Only a stopped service takes it.
                let file = Sim::file(&random_service(random, row as u64, services));
                if sim.install(&file).is_ok() {
                    sim.disabled.remove(&format!("s{row}")); // The file decides again.
                    sim.restarts.remove(&format!("s{row}"));
                }
            }
            22 if random.one_in(8) && sim.engine.installed() >> row & 1 != 0 => {
                let word = random.pick(&["startup", "delayed", "demand", "disabled"]);
                let start = Start::from_word(word.as_bytes()).unwrap();
                sim.engine.change_start(&ADMIN, row, start);
                let name = format!("{:?}", sim.engine.services[row].about.name);
                if start == Start::Disabled {
                    sim.disabled.insert(name);
                } else {
                    sim.disabled.remove(&name);
                }
            }
            21 if random.one_in(200) => {
                let engine = load(&save(&sim.engine)).unwrap();
                sim.restarts.clear();
                after_restart(&mut sim, engine, Begin::Resume);
            }
            _ => {
                let level = crate::log::Level::from_number(random.below(5)).unwrap();
                if let Some(job) = sim.jobs.first() {
                    let job = job.job;
                    sim.engine.say(job, level, b"something to say");
                }
            }
        }
        check(&sim);
        if random.one_in(slow) {
            while let Some(action) = sim.engine.next_action() {
                sim.take(action);
                if random.one_in(slow * 8) {
                    break;
                }
            }
        }
        if event % 1000 == 0 {
            check_log(&sim.engine.log);
        }
    }
    sim
}

/// Whatever happened before, the system must settle and shut down when asked.
fn close(mut sim: Sim) {
    sim.engine.shut_down(&ADMIN, false, 60_000);
    for _ in 0..200 {
        check(&sim);
        if sim.obey().iter().any(|o| o.starts_with("power-off")) {
            assert_eq!(sim.engine.alive(), 0);
            for i in 0..SERVICES {
                let state = sim.engine.state(i);
                assert!(matches!(state, State::Stopped | State::Failed));
            }
            return;
        }
        sim.pass(1_000);
    }
    panic!("it never turned off");
}

fn storms(from: u64, count: u64) {
    let mut starts = 0;
    for seed in from..from + count {
        let sim = std::panic::catch_unwind(|| storm(seed, 10_000));
        let sim = sim.unwrap_or_else(|_| panic!("storm {seed} failed"));
        starts += sim.starts;
        close(sim);
    }
    assert!(starts > count * 100, "the storm was too calm: {starts}");
}

// A million events in all, split so that they run side by side.

#[test]
fn storm_1() {
    storms(0, 25);
}

#[test]
fn storm_2() {
    storms(25, 25);
}

#[test]
fn storm_3() {
    storms(50, 25);
}

#[test]
fn storm_4() {
    storms(75, 25);
}
