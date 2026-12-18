//! Faults that a review found, each with the test that shows it.

use super::files::CLEAN;
use super::saving::{after_restart, load, reseal, save};
use super::sim::{ADMIN, ISSUER, Sim, empty, name};
use crate::define::Start;
use crate::engine::{Begin, Cause, Fact, permit};
use crate::log::Level;
use crate::save::{Loaded, Progress};
use crate::service::{Code, State, Why};
use chos_abi::capability::Rights;

const NONE: [&str; 0] = [];

fn has(sim: &mut Sim, line: &str, code: u32, part: &str) {
    let (got, page) = sim.command(line);
    assert!(page.contains(part), "{line}: {part:?} is missing from\n{page}");
    assert_eq!(got, code, "{line}\n{page}");
}

#[test]
fn a_disabled_service_never_starts_again_by_itself() {
    let mut sim = Sim::with(&["a", "b; needs = a"]);
    sim.start("b");
    sim.obey();
    let a = sim.row("a");
    sim.engine.change_start(&ADMIN, a, Start::Disabled);
    assert_eq!(sim.state("a"), State::Running);
    assert_eq!(sim.restart("a").code, Code::Disabled);
    sim.ended("a", 1);
    assert_eq!(sim.state("a"), State::Failed);
    assert!(sim.command("journalctl -u a").1.contains("It is disabled, so it stays off."));
    assert_eq!(sim.obey(), ["stop b"]);
    sim.pass(60_000);
    assert_eq!(sim.orders(), NONE);
    // Disabled while it waits for its next try.
    let mut sim = Sim::with(&["a"]);
    sim.start("a");
    sim.obey();
    sim.ended("a", 1);
    sim.engine.change_start(&ADMIN, 0, Start::Disabled);
    assert_eq!(sim.state("a"), State::Stopped);
    assert_eq!(sim.why("a"), "It is disabled.");
    sim.pass(60_000);
    assert_eq!(sim.orders(), NONE);
    // Disabled while the kernel has not taken the order to start it yet.
    let mut sim = Sim::with(&["a"]);
    sim.start("a");
    sim.engine.change_start(&ADMIN, 0, Start::Disabled);
    assert_eq!(sim.orders(), NONE);
    assert_eq!(sim.state("a"), State::Stopped);
    sim.pass(60_000);
    assert_eq!(sim.orders(), NONE);
}

#[test]
fn a_task_cannot_undo_the_limit_after_it_was_reached() {
    let mut sim = Sim::new();
    sim.add("bad; restart-delay = 1s;restart-limit = 2 in 1h");
    sim.install("[task]\nname = t\nwhen = every 1s\nservice = bad").unwrap();
    sim.engine.begin(Begin::PowerOn);
    for _ in 0..600 {
        sim.pass(1_000);
        sim.obey();
        if sim.state("bad") == State::Running {
            sim.ended("bad", 1);
        }
    }
    assert_eq!(sim.starts, 3, "one start and two restarts");
    // Once the hour is over, the timetable may try again.
    for _ in 0..3_100 {
        sim.pass(1_000);
        sim.obey();
    }
    assert_eq!(sim.state("bad"), State::Running);
}

#[test]
fn resuming_does_not_start_what_someone_stopped() {
    let mut sim = Sim::with(&["a; wants = b;start = startup", "b"]);
    sim.obey();
    sim.stop("b");
    sim.obey();
    let engine = load(&save(&sim.engine)).unwrap();
    after_restart(&mut sim, engine, Begin::Resume);
    assert_eq!(sim.obey(), ["start a"]);
}

#[test]
fn a_service_that_keeps_failing_does_not_hold_up_the_rest() {
    let mut sim = Sim::with(&[
        "net; start = startup;restart-delay = 1h",
        "vpn; start = startup;needs = net",
        "web; start = startup;after = net, vpn",
    ]);
    assert_eq!(sim.orders(), ["start net"]);
    sim.started("net");
    sim.ended("net", 1);
    assert_eq!(sim.obey(), ["start web"]);
    assert_eq!(sim.state("vpn"), State::Waiting);
}

#[test]
fn a_one_time_task_runs_again_after_it_gets_a_new_date() {
    let mut sim = Sim::new();
    let task = |day| format!("[task]\nname = t\nprogram = /t\naccount = u\nwhen = once {day}\n");
    sim.install(&task("2026-12-18 12:01")).unwrap();
    sim.engine.begin(Begin::PowerOn);
    sim.pass(60_000);
    sim.obey();
    sim.ended("t", 0);
    sim.install(&task("2026-12-18 12:10")).unwrap();
    sim.pass(1_000);
    sim.pass(600_000);
    assert_eq!(sim.obey(), ["start t"]);
    sim.ended("t", 0);
    // The same date again is no reason to run again.
    sim.install(&task("2026-12-18 12:10")).unwrap();
    assert_eq!(sim.engine.tasks[0].enabled, 0);
}

#[test]
fn an_update_does_not_cancel_a_delayed_start() {
    let mut sim = Sim::with(&["a; start = delayed 1m", "b; start = delayed 1m"]);
    sim.add("a; start = delayed 1m;memory = 1M");
    let b = sim.row("b");
    sim.engine.change_start(&ADMIN, b, Start::Startup);
    // Not even a restart of the kernel makes it wait for ever.
    let engine = load(&save(&sim.engine)).unwrap();
    let mut resumed = Sim::with(&[]);
    resumed.known = sim.known.clone();
    after_restart(&mut resumed, engine, Begin::Resume);
    resumed.pass(120_000);
    assert_eq!(resumed.obey(), ["start a", "start b"]);
    sim.pass(60_000);
    assert_eq!(sim.obey(), ["start a", "start b"]);
}

#[test]
fn an_unknown_time_is_not_shown_as_the_last_known_one() {
    let sim = Sim::with(&["a"]);
    let engine = load(&save(&sim.engine)).unwrap();
    let mut sim = Sim::new();
    sim.engine = engine;
    sim.engine.fact(&Fact::time(0, 0, 0));
    sim.engine.begin(Begin::PowerOn);
    has(&mut sim, "journalctl -n 1", 0, "(clock not set)");
}

#[test]
fn a_right_given_twice_is_a_mistake() {
    // Is this the folder "to read", or the folder "to"?
    let mut sim = Sim::new();
    let error = sim.install(&Sim::file("a; allow = folder /to read read")).unwrap_err();
    assert!(error.contains("not right for allow"), "{error}");
}

#[test]
fn nothing_can_start_from_half_a_save() {
    let mut sim = Sim::with(&["a"]);
    sim.start("a");
    sim.obey();
    let records = save(&sim.engine);
    let mut engine = empty();
    let mut progress = Progress::default();
    for record in &records[..2] {
        assert_eq!(engine.load_next(&mut progress, record), Loaded::More);
    }
    engine.start_service(&ADMIN, 0);
    engine.shut_down(&ADMIN, false, 0);
    assert_eq!(engine.next_action(), None);
}

/// Changes one number in a record, with the checksums made right again.
fn forge(
    sim: &Sim,
    record: usize,
    word: usize,
    value: u64,
) -> Result<Box<crate::engine::Engine>, Loaded> {
    let mut records = save(&sim.engine);
    let at = 16 + word * 8;
    records[record][at..at + 8].copy_from_slice(&value.to_le_bytes());
    reseal(&mut records);
    load(&records)
}

#[test]
fn forged_saves_cannot_overflow_or_start_nothing() {
    let mut sim = Sim::with(&["a"]);
    sim.install("[task]\nname = t\nwhen = startup\nservice = a").unwrap();
    // Started as often as can be counted.
    let mut engine = forge(&sim, 1, 3, u32::MAX as u64).unwrap();
    engine.begin(Begin::Resume);
    engine.start_service(&ADMIN, 0);
    while engine.next_action().is_some() {}
    // A task that starts a service has no program of its own to run.
    assert_eq!(forge(&sim, 2, 6, 1).err(), Some(Loaded::Nonsense));
    // As many lost log entries as can be counted.
    assert!(forge(&sim, 0, 8, u64::MAX).is_err());
    // A wait for the next try that would last for ages.
    sim.start("a");
    sim.obey();
    sim.ended("a", 1);
    assert_eq!(forge(&sim, 1, 6, 1 << 47).err(), Some(Loaded::Nonsense));
}

#[test]
fn an_absurd_time_does_not_overflow() {
    let mut sim = Sim::with(&["a; start = delayed", "b; heartbeat = 1h"]);
    sim.start("b");
    sim.obey();
    for _ in 0..3 {
        sim.engine.fact(&Fact::time(u64::MAX, u64::MAX, i32::MAX));
        while sim.engine.next_action().is_some() {}
    }
}

#[test]
fn a_name_shared_with_a_task_shows_nothing_of_the_task() {
    let mut sim = Sim::with(&["backup"]);
    sim.install(&CLEAN.replace("clean-up", "backup")).unwrap();
    let t = sim.engine.find_task(b"backup").unwrap();
    sim.engine.run_task(&ADMIN, t);
    sim.orders();
    let job = sim.job("backup");
    sim.engine.say(job, Level::Info, b"a secret");
    let id = sim.engine.services[0].id;
    let who = permit(ISSUER, id, Rights::READ);
    for line in ["journalctl -u backup", "systemctl status backup"] {
        assert!(!sim.command_as(&who, line, 0).1.contains("secret"), "{line}");
    }
    let who = permit(ISSUER, sim.engine.tasks[t].id, Rights::READ);
    assert!(sim.command_as(&who, "journalctl -u backup", 0).1.contains("secret"));
    has(&mut sim, "journalctl -u backup", 0, "a secret");
}

#[test]
fn nothing_can_pose_as_the_system_in_the_log() {
    let mut sim = Sim::new();
    let error = sim.install(&Sim::file("system")).unwrap_err();
    assert!(error.contains("belongs to chos itself"), "{error}");
}

#[test]
fn a_command_never_leaves_out_part_of_what_was_asked() {
    let mut sim = Sim::with(&["a", "b"]);
    for line in [
        "systemctl start a b",
        "systemctl list-units --failed",
        "systemctl poweroff --when=tomorrow",
        "systemctl list-timers a",
        "sc start a b",
        "sc config a start= auto obj= someone",
        "sc query a b",
        "net start a b",
        "net stop a b",
        "journalctl -u a -u b",
    ] {
        let (code, page) = sim.command(line);
        assert_ne!(code, 0, "{line}");
        assert!(!page.is_empty(), "{line}");
    }
    assert_eq!(sim.orders(), NONE);
    assert!(!sim.engine.is_closing());
    assert_eq!(sim.engine.services[0].start, Start::Demand);
}

#[test]
fn messages_are_true_and_useful() {
    let mut sim = Sim::with(&["a", "b; after = a", "c; needs = a;start = delayed 1h"]);
    let id = sim.engine.services[0].id;
    let who = permit(ISSUER, id, Rights::READ);
    assert!(!sim.command_as(&who, "systemctl status", 0).1.contains("Everything is fine"));
    // `b` waits for `a` to go away, not to be ready.
    sim.start("a");
    sim.obey();
    sim.stop("a");
    sim.orders();
    sim.start("b");
    assert_eq!(sim.why("b"), "Waiting for a to stop.");
    sim.obey();
    // `c` has not started yet, so it is not using `a`.
    sim.start("a");
    sim.obey();
    has(&mut sim, "sc stop a", 0, "STOP_PENDING");
    sim.obey();
    // Advice that works.
    has(&mut sim, "systemctl mask a", 0, "a now starts: never, it is disabled.");
    has(&mut sim, "systemctl start a", 1, "systemctl unmask a");
    has(&mut sim, "systemctl enable a", 1, "systemctl unmask a");
    has(&mut sim, "systemctl unmask a", 0, "a now starts: on demand.");
    // A new service has only just got into its state.
    sim.pass(3_600_000);
    sim.add("new");
    has(&mut sim, "systemctl status new", 3, "(0s ago)");
    let error = sim.install("[service]\nname = x\ndescription = a\tb\n").unwrap_err();
    assert!(error.contains("a tab"), "{error}");
}

#[test]
fn a_task_whose_service_cannot_start_does_not_say_finished() {
    let mut sim = Sim::with(&["a"]);
    sim.install("[task]\nname = t\nwhen = event go\nservice = a").unwrap();
    sim.fact(&Fact::happened(name("go")));
    sim.obey();
    has(&mut sim, "schtasks /query", 0, "Finished.");
    sim.stop("a");
    sim.obey();
    sim.engine.remove_service(&ADMIN, 0);
    sim.fact(&Fact::happened(name("go")));
    has(&mut sim, "schtasks /query", 0, "Its service could not start.");
    assert_ne!(sim.engine.tasks[0].last.why, Why::Finished);
}

#[test]
fn a_restart_that_had_to_wait_still_counts() {
    let mut sim = Sim::with(&["net", "a; needs = net;restart-delay = 1s;restart-limit = 1 in 1h"]);
    sim.start("a");
    sim.obey();
    sim.ended("a", 1);
    sim.pass(1_000); // The order to restart `a` is on its way.
    sim.ended_job(sim.job("net"), Cause::Crash, 1);
    assert_eq!(sim.orders(), NONE);
    sim.pass(1_000);
    sim.obey();
    assert_eq!(sim.state("a"), State::Running);
    // It only counts what really started.
    assert_eq!(sim.engine.services[sim.row("a")].starts, 2);
    sim.ended("a", 1);
    assert_eq!(sim.state("a"), State::Failed);
}
