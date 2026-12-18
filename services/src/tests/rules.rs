use super::sim::{ADMIN, ISSUER, Sim, name};
use crate::define::Start;
use crate::engine::{Begin, Cause, Fact, permit};
use crate::log::Level;
use crate::service::{Code, State};
use chos_abi::call::Status;
use chos_abi::capability::{Capability, Rights};

const NONE: [&str; 0] = [];

#[test]
fn nothing_runs_until_the_kernel_says_so() {
    let mut sim = Sim::with(&["a; ready = signal"]);
    sim.start("a");
    assert_eq!(sim.state("a"), State::Starting);
    assert_eq!(sim.why("a"), "The kernel was asked to start it.");
    let job = {
        assert_eq!(sim.orders(), ["start a"]);
        sim.job("a")
    };
    // Ready does not count before the kernel has confirmed that it exists.
    sim.fact(&Fact::ready(job));
    assert_eq!(sim.state("a"), State::Starting);
    sim.started("a");
    assert_eq!(sim.state("a"), State::Starting);
    assert_eq!(sim.why("a"), "Started. It has not said that it is ready yet.");
    sim.ready("a");
    assert_eq!(sim.state("a"), State::Running);
    sim.stop("a");
    assert_eq!(sim.state("a"), State::Stopping);
    sim.ended("a", 0);
    assert_eq!(sim.state("a"), State::Stopped);
    assert_eq!(sim.why("a"), "Someone stopped it.");
}

#[test]
fn services_start_side_by_side_and_wait_only_for_what_they_need() {
    let mut sim = Sim::with(&[
        "shop; start = startup;needs = web, data",
        "web; needs = net",
        "data; needs = disk",
        "net; ready = signal",
        "disk",
        "other; start = startup",
    ]);
    let mut first = sim.orders();
    first.sort();
    assert_eq!(first, ["start disk", "start net", "start other"]);
    sim.started("disk");
    assert_eq!(sim.orders(), ["start data"]);
    sim.started("data");
    sim.started("net");
    assert_eq!(sim.orders(), NONE);
    assert_eq!(sim.state("web"), State::Waiting);
    assert_eq!(sim.why("web"), "Waiting for net to be ready.");
    sim.ready("net");
    assert_eq!(sim.orders(), ["start web"]);
    sim.started("web");
    assert_eq!(sim.orders(), ["start shop"]);
}

#[test]
fn services_stop_in_reverse_order() {
    let mut sim = Sim::with(&["a", "b; needs = a", "c; needs = b", "d; after = c", "free"]);
    for name in ["c", "d", "free"] {
        sim.start(name);
    }
    assert_eq!(sim.obey(), ["start a", "start free", "start b", "start c", "start d"]);
    sim.stop("a");
    assert_eq!(sim.orders(), ["stop c"]);
    sim.ended("c", 0);
    assert_eq!(sim.orders(), ["stop b"]);
    sim.ended("b", 0);
    assert_eq!(sim.orders(), ["stop a"]);
    assert_eq!(sim.why("c"), "It needs another service, which stopped: a.");
    // `d` only starts after `c`. It does not need it, so it goes on.
    assert_eq!(sim.state("d"), State::Running);
    assert_eq!(sim.state("free"), State::Running);
}

#[test]
fn wants_is_a_wish_and_not_a_need() {
    let mut sim = Sim::with(&["a; wants = b, c, gone", "b; restart = no", "c", "x; conflicts = c"]);
    sim.start("x");
    sim.obey();
    sim.start("a");
    let mut first = sim.orders();
    first.sort();
    assert_eq!(first, ["start a", "start b"]); // `c` would have to push out `x`.
    sim.started("a");
    sim.started("b");
    sim.ended("b", 1);
    assert_eq!(sim.state("b"), State::Failed);
    assert_eq!(sim.state("a"), State::Running);
}

#[test]
fn after_waits_but_does_not_start_anything() {
    let mut sim = Sim::with(&["a; after = b", "b; ready = signal;restart = no"]);
    sim.start("a");
    assert_eq!(sim.obey(), ["start a"]);
    sim.stop("a");
    sim.obey();
    sim.start("b");
    sim.start("a");
    assert_eq!(sim.orders(), ["start b"]);
    sim.started("b");
    assert_eq!(sim.why("a"), "Waiting for b to be ready.");
    // Once `b` has settled, for better or worse, `a` may start.
    sim.ended("b", 1);
    assert_eq!(sim.orders(), ["start a"]);
}

#[test]
fn a_person_can_swap_rivals_but_the_system_does_not() {
    let mut sim = Sim::with(&[
        "old; start = startup",
        "user-of-old; needs = old",
        "new; start = startup;conflicts = old",
    ]);
    assert_eq!(sim.obey(), ["start old"]);
    assert_eq!(sim.why("new"), "It cannot run together with: old.");
    sim.start("user-of-old");
    sim.obey();
    sim.start("new");
    assert_eq!(sim.orders(), ["stop user-of-old"]);
    assert_eq!(sim.why("new"), "Waiting for old to stop.");
    sim.ended("user-of-old", 0);
    assert_eq!(sim.orders(), ["stop old"]);
    sim.ended("old", 0);
    assert_eq!(sim.orders(), ["start new"]);
    assert_eq!(sim.why("old"), "It cannot run together with: new.");
    // It works the other way round too, although only one file says so.
    sim.started("new");
    sim.start("old");
    assert_eq!(sim.obey(), ["stop new", "start old"]);
}

#[test]
fn what_cannot_work_is_refused_with_the_reason() {
    let mut sim = Sim::with(&[
        "a; needs = gone",
        "b; needs = off",
        "off; start = disabled",
        "c; needs = d",
        "d; conflicts = c",
    ]);
    assert_eq!(sim.start("a").code, Code::NeedMissing);
    assert_eq!(sim.start("b").code, Code::NeedDisabled);
    assert_eq!(sim.start("off").code, Code::Disabled);
    assert_eq!(sim.start("c").code, Code::Conflict);
    assert_eq!(sim.orders(), NONE);
    assert_eq!(sim.engine.wanted, 0);
    assert_eq!(sim.start("d").code, Code::Done);
    assert_eq!(sim.start("d").code, Code::Already);
    assert_eq!(sim.stop("a").code, Code::Already);
}

#[test]
fn a_failure_stays_with_those_it_concerns() {
    let mut sim =
        Sim::with(&["data; restart = no", "shop; needs = data", "shop2; needs = shop", "music"]);
    sim.start("shop2");
    sim.start("music");
    sim.obey();
    sim.ended("data", 7);
    assert_eq!(sim.state("data"), State::Failed);
    assert_eq!(sim.why("data"), "It ended with code 7.");
    assert_eq!(sim.obey(), ["stop shop2", "stop shop"]);
    assert_eq!(sim.why("shop"), "It needs another service, which failed: data.");
    assert_eq!(sim.state("music"), State::Running);
}

#[test]
fn those_that_need_a_restarted_service_come_back_with_it() {
    let mut sim = Sim::with(&["data", "shop; needs = data", "music"]);
    sim.start("shop");
    sim.start("music");
    sim.obey();
    sim.ended_job(sim.job("data"), Cause::Crash, 11);
    assert_eq!(sim.why("data"), "It crashed with code 11. Next try in 1s.");
    assert_eq!(sim.obey(), ["stop shop"]);
    assert_eq!(sim.state("shop"), State::Waiting);
    sim.pass(1000);
    assert_eq!(sim.obey(), ["start data", "start shop"]);
    // The same when a person restarts it.
    sim.restart("data");
    assert_eq!(sim.obey(), ["stop shop", "stop data", "start data", "start shop"]);
    assert_eq!(sim.engine.services[sim.row("shop")].tried, 0);
}

#[test]
fn restarts_wait_longer_each_time_and_then_stop() {
    let mut sim = Sim::with(&["a; restart-delay = 1s to 5s;restart-limit = 4 in 1m"]);
    sim.start("a");
    for wait in [1000, 2000, 4000, 5000] {
        sim.obey();
        sim.ended("a", 1);
        assert_eq!(sim.state("a"), State::Waiting);
        sim.pass(wait - 1);
        assert_eq!(sim.orders(), NONE);
        sim.pass(1);
        assert!(sim.engine.actions_waiting() == 1);
    }
    sim.obey();
    sim.ended("a", 1);
    assert_eq!(sim.state("a"), State::Failed);
    assert_eq!(sim.why("a"), "It ended with code 1. Gave up after 4 automatic restarts.");
    sim.pass(3_600_000);
    assert_eq!(sim.orders(), NONE);
    // A person can always try again, and then it gets all its tries back.
    sim.start("a");
    sim.restarts.clear();
    sim.obey();
    sim.ended("a", 1);
    assert_eq!(sim.why("a"), "It ended with code 1. Next try in 1s.");
}

#[test]
fn the_restart_limit_counts_any_stretch_of_time() {
    let mut sim = Sim::with(&["a; restart-delay = 1s;restart-limit = 2 in 10s"]);
    sim.start("a");
    // One failure every 6 seconds is never more than 2 in 10.
    for _ in 0..50 {
        sim.obey();
        sim.pass(5000);
        sim.ended("a", 1);
        sim.pass(1000);
    }
    sim.obey();
    assert_eq!(sim.state("a"), State::Running);
    // One every 4 seconds is too many.
    sim.pass(3000);
    sim.ended("a", 1);
    sim.pass(1000);
    sim.obey();
    sim.pass(3000);
    sim.ended("a", 1);
    assert_eq!(sim.state("a"), State::Failed);
}

#[test]
fn restart_rules() {
    for (rule, code, state) in [
        ("no", 1, State::Failed),
        ("no", 0, State::Stopped),
        ("on-failure", 1, State::Waiting),
        ("on-failure", 0, State::Stopped),
        ("always", 1, State::Waiting),
        ("always", 0, State::Waiting),
    ] {
        let mut sim = Sim::with(&[&format!("a; restart = {rule}"), "b; needs = a"]);
        sim.start("b");
        sim.obey();
        sim.ended("a", code);
        assert_eq!(sim.state("a"), state, "{rule} {code}");
        // Nothing stays up, or goes on waiting, without what it needs.
        sim.obey();
        let expected = if state == State::Waiting { state } else { State::Stopped };
        assert_eq!(sim.state("b"), expected, "{rule} {code}");
    }
}

#[test]
fn slow_starts_and_stops_have_a_limit() {
    let mut sim =
        Sim::with(&["a; ready = signal;start-limit = 10s;stop-limit = 5s;restart-delay = 100ms"]);
    sim.start("a");
    sim.orders();
    sim.started("a");
    sim.pass(9_999);
    assert_eq!(sim.orders(), NONE);
    sim.pass(1);
    assert_eq!(sim.orders(), ["end a"]);
    sim.ended("a", 9);
    assert_eq!(sim.why("a"), "It was not ready within 10s. Next try in 1s.");
    sim.pass(100);
    sim.obey();
    sim.stop("a");
    assert_eq!(sim.orders(), ["stop a"]);
    sim.pass(5_000);
    assert_eq!(sim.orders(), ["end a"]);
    // Not even that helped. It must still not be started a second time.
    sim.start("a");
    for _ in 0..5 {
        sim.pass(10_000);
        assert_eq!(sim.orders(), ["end a"]);
    }
    assert_eq!(sim.state("a"), State::Stopping);
    sim.ended("a", 9);
    assert_eq!(sim.orders(), ["start a"]);
}

#[test]
fn a_kernel_that_never_answers_is_not_believed_to_have_started_anything() {
    let mut sim = Sim::with(&["a; restart = no"]);
    sim.start("a");
    assert_eq!(sim.orders(), ["start a"]);
    sim.pass(30_000);
    assert_eq!(sim.orders(), ["end a"]);
    let job = sim.job("a");
    sim.jobs.clear();
    assert_eq!(sim.fact(&Fact::not_started(job, 7)), Status::Ok);
    assert_eq!(sim.why("a"), "It was not ready within 30s.");
    sim.start("a");
    sim.orders();
    let job = sim.job("a");
    sim.jobs.clear();
    sim.fact(&Fact::not_started(job, 7));
    assert_eq!(sim.why("a"), "The kernel could not start it. Code 7.");
}

#[test]
fn a_silent_service_is_ended_and_restarted() {
    let mut sim = Sim::with(&["a; heartbeat = 10s"]);
    sim.start("a");
    sim.obey();
    for _ in 0..10 {
        sim.pass(9_999);
        let job = sim.job("a");
        sim.fact(&Fact::heartbeat(job));
    }
    assert_eq!(sim.state("a"), State::Running);
    sim.pass(10_000);
    assert_eq!(sim.orders(), ["end a"]);
    sim.ended("a", 0);
    assert_eq!(sim.why("a"), "It gave no sign of life for 10s. Next try in 1s.");
}

#[test]
fn over_the_limits_is_explained() {
    let mut sim = Sim::with(&["a; memory = 64M;gpu-time = 5%"]);
    for (cause, text) in [
        (
            Cause::Memory,
            "It was ended for using more memory than its limit of 64M. Next try in 1s.",
        ),
        (
            Cause::GpuTime,
            "It was ended for using more of the GPU than its share of 5%. Next try in 1s.",
        ),
    ] {
        sim.start("a");
        sim.obey();
        sim.ended_job(sim.job("a"), cause, 0);
        assert_eq!(sim.why("a"), text);
    }
}

#[test]
fn facts_about_old_or_invented_jobs_change_nothing() {
    let mut sim = Sim::with(&["a"]);
    sim.start("a");
    sim.obey();
    let old = sim.job("a");
    sim.ended("a", 1);
    sim.pass(1000);
    sim.obey();
    for fact in [
        Fact::ended(old, Cause::Crash, 1),
        Fact::started(old, 5),
        Fact::heartbeat(old),
        Fact::not_started(old, 1),
    ] {
        assert_eq!(sim.fact(&fact), Status::StaleHandle);
    }
    for job in [0, 1, u64::MAX, old + (100 << 8), old | 0xff] {
        assert_ne!(sim.fact(&Fact::ended(job, Cause::Exit, 1)), Status::Ok);
    }
    assert_eq!(sim.state("a"), State::Running);
    assert_eq!(sim.engine.ignored, 9);
    assert!(sim.engine.program(old).is_none());
    assert_eq!(sim.engine.say(old, Level::Info, b"hello"), Status::StaleHandle);
}

#[test]
fn delayed_services_start_later_or_when_needed() {
    let mut sim = Sim::with(&[
        "a; start = delayed",
        "b; start = delayed 10s",
        "c; needs = b",
        "d; start = delayed 5s",
    ]);
    assert_eq!(sim.orders(), NONE);
    assert_eq!(sim.why("a"), "Its start is delayed. It starts in 2m 0s.");
    sim.start("c");
    assert_eq!(sim.obey(), ["start b", "start c"]);
    sim.stop("d");
    assert_eq!(sim.why("d"), "Someone stopped it.");
    sim.pass(119_999);
    assert_eq!(sim.obey(), NONE);
    sim.pass(1);
    assert_eq!(sim.obey(), ["start a"]);
}

#[test]
fn a_service_starts_when_its_port_or_channel_is_used() {
    let mut sim = Sim::with(&[
        "share; start = used;listen = port 445;restart = no",
        "print; start = used;listen = channel print",
    ]);
    sim.fact(&Fact::port_used(80));
    sim.fact(&Fact::channel_used(name("other")));
    assert_eq!(sim.orders(), NONE);
    sim.fact(&Fact::port_used(445));
    sim.fact(&Fact::port_used(445));
    assert_eq!(sim.obey(), ["start share"]);
    sim.fact(&Fact::channel_used(name("print")));
    assert_eq!(sim.obey(), ["start print"]);
    assert_eq!(sim.engine.listener(b"print"), Some(sim.row("print")));
    // Someone who keeps knocking must not get a failed service restarted for ever.
    sim.ended("share", 1);
    sim.fact(&Fact::port_used(445));
    assert_eq!(sim.orders(), NONE);
    assert_eq!(sim.state("share"), State::Failed);
}

#[test]
fn shutdown_stops_everything_in_order_and_then_turns_off() {
    let mut sim = Sim::with(&["a; start = startup", "b; start = startup;needs = a"]);
    sim.add("late; start = delayed 5s");
    sim.obey();
    assert!(sim.engine.shut_down(&ADMIN, false, 60_000));
    assert_eq!(sim.start("a").code, Code::Closing);
    sim.pass(10_000);
    assert_eq!(sim.obey(), ["stop b", "stop a", "power-off 0"]);
    sim.pass(100_000);
    assert_eq!(sim.obey(), NONE);
    assert_eq!(sim.why("a"), "The PC is shutting down.");
}

#[test]
fn shutdown_does_not_wait_for_ever() {
    let mut sim = Sim::with(&[
        "a; start = startup;stop-limit = 1h",
        "b; start = startup;needs = a;stop-limit = 1h",
    ]);
    sim.obey();
    assert!(sim.engine.shut_down(&ADMIN, true, 30_000));
    assert_eq!(sim.orders(), ["stop b"]);
    sim.pass(29_999);
    assert_eq!(sim.orders(), NONE);
    sim.pass(1);
    let mut orders = sim.orders();
    orders.sort();
    assert_eq!(orders, ["end a", "end b"]);
    sim.ended("b", 9);
    assert_eq!(sim.orders(), NONE);
    // `a` cannot even be ended. After a last wait, the PC restarts without it.
    sim.pass(10_000);
    let orders = sim.orders();
    assert_eq!(orders.last().unwrap(), "reboot 1");
}

#[test]
fn control_needs_the_right_capability() {
    let mut sim = Sim::with(&["a", "b; needs = a", "c; conflicts = a"]);
    let [a, b, c] = ["a", "b", "c"].map(|n| sim.row(n));
    let only = |sim: &Sim, row: usize, rights| permit(ISSUER, sim.engine.services[row].id, rights);
    let run_a = only(&sim, a, Rights::RUN);
    let run_b = only(&sim, b, Rights::RUN);
    let run_c = only(&sim, c, Rights::RUN);
    let read_a = only(&sim, a, Rights::READ.or(Rights::WRITE));

    assert_eq!(sim.engine.start_service(&read_a, a).code, Code::NotAllowed);
    assert_eq!(sim.engine.start_service(&run_b, a).code, Code::NotAllowed);
    // Starting something includes what its file says it needs.
    assert_eq!(sim.engine.start_service(&run_b, b).code, Code::Done);
    sim.obey();
    // But nobody may stop another's service by way of their own.
    let answer = sim.engine.stop_service(&run_a, a);
    assert_eq!((answer.code, answer.about as usize), (Code::NotAllowed, b));
    assert_eq!(sim.engine.restart_service(&run_a, a).code, Code::NotAllowed);
    assert_eq!(sim.engine.start_service(&run_c, c).code, Code::NotAllowed);
    assert_eq!(sim.engine.change_start(&run_a, a, Start::Disabled).code, Code::NotAllowed);
    assert_eq!(sim.engine.change_start(&read_a, a, Start::Disabled).code, Code::Done);
    assert!(!sim.engine.shut_down(&run_a, false, 1));
    assert_eq!(sim.engine.remove_service(&read_a, c).code, Code::NotAllowed);
    assert_eq!(sim.orders(), NONE);

    // A handle for something else that has the same number, or with nothing in it.
    let other = Capability { object: 1, ..ADMIN };
    let hollow = Capability { length: 0, ..ADMIN };
    for who in [other, hollow] {
        assert_eq!(sim.engine.start_service(&who, c).code, Code::NotAllowed);
    }
    // An old right does not reach a new service that happens to take the same row.
    sim.engine.remove_service(&ADMIN, c);
    sim.add("new");
    assert_eq!(sim.row("new"), c);
    assert_eq!(sim.engine.start_service(&run_c, c).code, Code::NotAllowed);
}

#[test]
fn start_types_can_be_changed_and_survive_an_update() {
    let mut sim = Sim::with(&["a; start = startup", "b"]);
    sim.obey();
    let a = sim.row("a");
    assert_eq!(sim.engine.change_start(&ADMIN, a, Start::Demand).code, Code::Done);
    assert_eq!(sim.engine.change_start(&ADMIN, a, Start::Demand).code, Code::Already);
    assert_eq!(sim.engine.change_start(&ADMIN, a, Start::Used).code, Code::Conflict);
    assert_eq!(sim.state("a"), State::Running); // It is not stopped by this.
    sim.stop("a");
    sim.obey();
    sim.add("a; start = startup;memory = 2M");
    assert_eq!(sim.engine.services[a].start, Start::Demand);
    sim.add("a; start = disabled");
    assert_eq!(sim.engine.services[a].start, Start::Disabled);
    assert_eq!(sim.start("a").code, Code::Disabled);
}

#[test]
fn stopping_and_starting_while_it_is_still_stopping() {
    let mut sim = Sim::with(&["a"]);
    sim.start("a");
    sim.obey();
    sim.stop("a");
    sim.orders();
    assert_eq!(sim.start("a").code, Code::Done);
    assert_eq!(sim.why("a"), "It was asked to stop. It will start again.");
    assert_eq!(sim.orders(), NONE);
    sim.ended("a", 0);
    assert_eq!(sim.orders(), ["start a"]);
    // The kernel has the order, but has not carried it out yet.
    sim.stop("a");
    assert_eq!(sim.orders(), ["stop a"]);
    sim.started("a");
    assert_eq!(sim.state("a"), State::Stopping);
    sim.ended("a", 0);
    assert_eq!(sim.state("a"), State::Stopped);
    // The kernel does not even have the order yet, so it never sees it.
    sim.start("a");
    sim.stop("a");
    assert_eq!(sim.orders(), NONE);
    assert_eq!(sim.state("a"), State::Stopped);
}

#[test]
fn an_order_that_has_no_room_is_not_lost() {
    let names: Vec<_> = (0..64).map(|i| format!("s{i}; stop-limit = 1s")).collect();
    let mut sim = Sim::with(&names.iter().map(String::as_str).collect::<Vec<_>>());
    // The kernel does not look at its orders at all.
    let mut waiting = 0;
    for _ in 0..20 {
        for i in 0..64 {
            sim.start(&format!("s{i}"));
        }
        sim.pass(30_000);
        waiting = waiting.max(sim.engine.actions_waiting());
        for i in 0..64 {
            sim.stop(&format!("s{i}"));
        }
        sim.pass(30_000);
    }
    assert_eq!(waiting, 256);
    // When it comes back, everything still ends up as asked.
    for i in 0..64 {
        sim.start(&format!("s{i}"));
    }
    for _ in 0..10 {
        sim.obey();
        sim.pass(1000);
    }
    for i in 0..64 {
        assert_eq!(sim.state(&format!("s{i}")), State::Running);
    }
}

#[test]
fn begin_only_counts_once() {
    let mut sim = Sim::with(&["a; start = startup"]);
    sim.obey();
    sim.engine.begin(Begin::PowerOn);
    assert_eq!(sim.orders(), NONE);
}
