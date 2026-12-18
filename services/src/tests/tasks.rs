use super::sim::{ADMIN, ISSUER, Sim, name};
use crate::clock::When;
use crate::engine::{Begin, Cause, Fact, permit};
use crate::service::{Code, Why};
use chos_abi::capability::Rights;

const NONE: [&str; 0] = [];

fn task(lines: &str) -> String {
    let lines = lines.replace(';', "\n");
    let program = if lines.contains("service =") { "" } else { "program = /t\naccount = u\n" };
    format!("[task]\nname = t\n{program}{lines}\n")
}

/// Seconds since 1970 of a local time.
fn local(text: &str) -> u64 {
    When::parse(format!("once {text}").as_bytes(), &mut &b""[..]).unwrap().at as u64
}

impl Sim {
    /// Sets the wall clock, given as UTC.
    fn set(&mut self, utc: &str) {
        self.utc = local(utc) - self.up_ms / 1000;
        self.pass(0);
    }

    /// Lets time pass minute by minute and returns the local times at which the
    /// task started. Each run ends at once.
    fn watch(&mut self, minutes: u64) -> Vec<String> {
        let mut times = vec![];
        for _ in 0..minutes {
            self.pass(60_000);
            for order in self.runs() {
                assert_eq!(order, "start t");
                let mut out = crate::text::Text::<32>::new();
                crate::clock::write_minute(self.engine.clock.local(), &mut out);
                times.push(format!("{out:?}"));
            }
        }
        times
    }

    /// The same as `obey`, for tasks that finish at once.
    fn runs(&mut self) -> Vec<String> {
        let orders = self.obey();
        for job in self.jobs.clone() {
            if job.is_task {
                self.ended_job(job.job, Cause::Exit, 0);
            }
        }
        orders
    }

    fn with_task(utc: &str, zone: i32, lines: &str) -> Sim {
        let mut sim = Sim::new();
        sim.zone = zone;
        sim.set(utc);
        sim.install(&task(lines)).unwrap();
        sim.engine.begin(Begin::PowerOn);
        sim
    }

    fn log_has(&mut self, text: &str) -> bool {
        self.command("journalctl -u t").1.contains(text)
    }
}

#[test]
fn every_kind_of_timetable() {
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = daily 12:30");
    assert_eq!(sim.watch(2 * 1440), ["2026-12-18 12:30", "2026-12-19 12:30"]);
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = weekly sat,mon 01:00");
    assert_eq!(sim.watch(8 * 1440), ["2026-12-19 01:00", "2026-12-21 01:00", "2026-12-26 01:00"]);
    let mut sim = Sim::with_task("2027-01-30 12:00", 0, "when = monthly 31 23:59");
    assert_eq!(sim.watch(40 * 1440), ["2027-01-31 23:59", "2027-02-28 23:59"]);
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = once 2026-12-18 13:00");
    assert_eq!(sim.watch(1440), ["2026-12-18 13:00"]);
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = every 25m");
    assert_eq!(sim.watch(60), ["2026-12-18 12:25", "2026-12-18 12:50"]);
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = startup");
    assert_eq!(sim.obey(), ["start t"]);
    assert_eq!(sim.watch(1440), NONE);
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = event disk-full");
    sim.fact(&Fact::happened(name("disk-fine")));
    assert_eq!(sim.obey(), NONE);
    sim.fact(&Fact::happened(name("disk-full")));
    assert_eq!(sim.obey(), ["start t"]);
}

#[test]
fn summer_time_neither_skips_nor_repeats() {
    // Central Europe, 28 March 2027: 02:00 becomes 03:00 at 01:00 UTC.
    for (time, expected) in [
        ("01:30", "2027-03-28 01:30"),
        ("02:30", "2027-03-28 03:00"),
        ("03:30", "2027-03-28 03:30"),
    ] {
        let mut sim = Sim::with_task("2027-03-27 23:30", 60, &format!("when = daily {time}"));
        let mut times = sim.watch(89);
        sim.zone = 120;
        times.extend(sim.watch(600));
        assert_eq!(times, [expected], "{time}");
        assert!(!sim.log_has("Missed"));
    }
    // 31 October 2027: 03:00 becomes 02:00 at 01:00 UTC.
    for (time, expected) in [
        ("01:30", "2027-10-31 01:30"),
        ("02:30", "2027-10-31 02:30"),
        ("03:30", "2027-10-31 03:30"),
    ] {
        let mut sim = Sim::with_task("2027-10-30 22:30", 120, &format!("when = daily {time}"));
        let mut times = sim.watch(149);
        sim.zone = 60;
        times.extend(sim.watch(600));
        assert_eq!(times, [expected], "{time}");
    }
    // `every` takes no notice at all.
    let mut sim = Sim::with_task("2027-10-31 00:00", 120, "when = every 30m");
    let mut count = sim.watch(50).len();
    sim.zone = 60;
    count += sim.watch(71).len();
    assert_eq!(count, 4); // In 121 minutes.
}

#[test]
fn runs_missed_while_off_follow_the_rule() {
    for (missed, runs) in [("skip", 0), ("run", 1)] {
        // The clock is moved four days on, as after a long sleep.
        let lines = format!("when = daily 02:30;missed = {missed}");
        let mut sim = Sim::with_task("2026-12-18 12:00", 0, &lines);
        sim.watch(1);
        sim.set("2026-12-22 12:00");
        assert_eq!(sim.runs().len(), runs, "{missed}"); // Once, not four times.
        assert_eq!(sim.log_has("Missed its run of 2026-12-19 02:30"), runs == 0);
        assert_eq!(sim.watch(1440), ["2026-12-23 02:30"]);
        assert!(sim.command("journalctl").1.contains("The clock was moved forward by 3d"));
    }
    // A few minutes late is not missed.
    let mut sim = Sim::with_task("2026-12-18 02:00", 0, "when = daily 02:30");
    sim.pass(34 * 60_000);
    assert_eq!(sim.obey(), ["start t"]);
}

#[test]
fn a_clock_that_goes_back_is_handled() {
    // A small correction does not run anything twice.
    let mut sim = Sim::with_task("2026-12-18 02:00", 0, "when = daily 02:30");
    assert_eq!(sim.watch(31).len(), 1);
    sim.set("2026-12-18 02:20");
    assert_eq!(sim.watch(60), NONE);
    // A clock that was years ahead must not keep the task waiting for years.
    sim.set("2031-01-01 12:00");
    sim.watch(1);
    sim.set("2026-12-18 12:00");
    assert_eq!(sim.watch(1440), ["2026-12-19 02:30"]);
    // What ran once stays done.
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = once 2026-12-18 13:00");
    assert_eq!(sim.watch(120).len(), 1);
    sim.set("2026-12-18 08:00");
    assert_eq!(sim.watch(1440), NONE);
}

#[test]
fn without_a_clock_timetables_wait() {
    let mut sim = Sim::new();
    sim.utc = 0;
    sim.engine = super::sim::empty();
    sim.pass(0);
    sim.install(&task("when = daily 12:30")).unwrap();
    sim.engine.begin(Begin::PowerOn);
    assert_eq!(sim.watch(3000), NONE);
    sim.set("2026-12-18 12:00");
    assert_eq!(sim.watch(60), ["2026-12-18 12:30"]);
}

#[test]
fn copies_only_overlap_when_allowed() {
    for (overlap, expected) in [("no", 1), ("wait", 1), ("yes", 4)] {
        let lines = format!("when = every 1m;overlap = {overlap}");
        let mut sim = Sim::with_task("2026-12-18 12:00", 0, &lines);
        let mut most = 0;
        for _ in 0..10 {
            sim.pass(60_000);
            sim.orders();
            most = most.max(sim.jobs.len());
            assert_eq!(sim.engine.tasks[0].copies_running() as usize, sim.jobs.len());
        }
        assert_eq!(most, expected, "{overlap}");
        sim.ended("t", 0);
        // `wait` makes up for it, with one run however many were due.
        assert_eq!(sim.orders().len(), (overlap == "wait") as usize, "{overlap}");
        assert_eq!(sim.log_has("Left out a run"), overlap != "wait");
    }
}

#[test]
fn a_long_gap_gives_one_run_and_keeps_the_rhythm() {
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = every 10m");
    sim.pass(47 * 60_000);
    assert_eq!(sim.runs(), ["start t"]);
    sim.pass(3 * 60_000 - 1);
    assert_eq!(sim.obey(), NONE);
    sim.pass(1);
    assert_eq!(sim.obey(), ["start t"]);
}

#[test]
fn a_task_that_runs_too_long_is_stopped() {
    let lines = "when = startup;time-limit = 10s;stop-limit = 5s";
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, lines);
    sim.orders();
    sim.started("t");
    sim.pass(10_000);
    assert_eq!(sim.orders(), ["stop t"]);
    sim.pass(5_000);
    assert_eq!(sim.orders(), ["end t"]);
    sim.ended("t", 9);
    assert_eq!(sim.engine.tasks[0].last.why, Why::TooLong);
    // One that the kernel never starts is given up as well.
    sim.engine.run_task(&ADMIN, 0);
    sim.orders();
    sim.pass(30_000);
    assert_eq!(sim.orders(), ["end t"]);
    sim.ended_job(sim.job("t"), Cause::Exit, 0);
    assert_eq!(sim.engine.tasks[0].last.why, Why::NotReady);
}

#[test]
fn tasks_can_be_run_ended_and_turned_off_by_hand() {
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = daily 12:30");
    let id = sim.engine.tasks[0].id;
    let reader = permit(ISSUER, id, Rights::READ);
    assert_eq!(sim.engine.run_task(&reader, 0).code, Code::NotAllowed);
    assert_eq!(sim.engine.end_task(&reader, 0).code, Code::NotAllowed);
    assert_eq!(sim.engine.enable_task(&reader, 0, false).code, Code::NotAllowed);
    assert_eq!(sim.engine.remove_task(&reader, 0).code, Code::NotAllowed);
    let runner = permit(ISSUER, id, Rights::RUN);
    assert_eq!(sim.engine.run_task(&runner, 0).code, Code::Done);
    assert_eq!(sim.orders(), ["start t"]);
    assert_eq!(sim.engine.run_task(&runner, 0).code, Code::Busy);
    assert_eq!(sim.engine.remove_task(&ADMIN, 0).code, Code::Busy);
    assert_eq!(sim.engine.end_task(&runner, 0).code, Code::Done);
    assert_eq!(sim.obey(), ["stop t"]);
    assert_eq!(sim.engine.end_task(&runner, 0).code, Code::Already);
    sim.engine.enable_task(&ADMIN, 0, false);
    assert_eq!(sim.watch(1440), NONE);
    // Nothing was missed while it was off.
    sim.engine.enable_task(&ADMIN, 0, true);
    assert_eq!(sim.watch(60), ["2026-12-19 12:30"]);
    assert_eq!(sim.engine.remove_task(&ADMIN, 0).code, Code::Done);
}

#[test]
fn a_task_can_start_a_service() {
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = every 1m;service = backup");
    sim.pass(60_000);
    assert_eq!(sim.orders(), NONE);
    assert!(sim.log_has("This service is not installed: backup"));
    sim.add("disk");
    sim.add("backup; needs = disk;restart = no");
    sim.pass(60_000);
    assert_eq!(sim.obey(), ["start disk", "start backup"]);
    sim.pass(60_000);
    assert_eq!(sim.orders(), NONE);
    // A failure does not stop it from being tried again at its next time.
    sim.ended("backup", 1);
    sim.pass(60_000);
    assert_eq!(sim.obey(), ["start backup"]);
}

#[test]
fn a_timetable_cannot_undo_the_limit_on_restarts() {
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = every 1s;service = bad");
    sim.add("bad; restart-delay = 10s;restart-limit = 2 in 1h");
    sim.pass(1_000);
    for _ in 0..2 {
        assert_eq!(sim.obey(), ["start bad"]);
        sim.ended("bad", 1);
        for _ in 0..9 {
            sim.pass(1_000);
            assert_eq!(sim.orders(), NONE);
        }
        // It waits for its next try, so the task did not start it again.
        let page = sim.command("journalctl -u t -n 1").1;
        assert!(page.contains("This service was asked to run already: bad"), "{page}");
        sim.pass(1_000);
    }
}

#[test]
fn shutdown_also_ends_tasks() {
    let mut sim = Sim::with_task("2026-12-18 12:00", 0, "when = startup;stop-limit = 1h");
    sim.orders();
    sim.started("t");
    sim.engine.shut_down(&ADMIN, false, 5_000);
    assert_eq!(sim.orders(), ["stop t"]);
    sim.pass(5_000);
    assert_eq!(sim.orders(), ["end t"]);
    sim.ended("t", 1);
    assert_eq!(sim.orders(), ["power-off 0"]);
    assert_eq!(sim.engine.run_task(&ADMIN, 0).code, Code::Closing);
}
