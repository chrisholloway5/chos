use super::sim::{ADMIN, ISSUER, Sim, empty, text};
use crate::define::{FILE_MAX, Fault, Problem};
use crate::engine::{Engine, permit};
use crate::text::{Page, Text};
use chos_abi::capability::Rights;

pub const PRINT: &str = "\
# Sends documents to printers.
[service]
name = print-queue
description = Sends documents to printers
program = /system/print-queue
options = --quiet
account = print
start = delayed 3m
needs = files, network
wants = log-view
after = clock
conflicts = old-print
ready = signal
restart = on-failure
restart-delay = 2s to 1m
restart-limit = 3 in 10m
start-limit = 45s
stop-limit = 10s
heartbeat = 15s
memory = 256M
gpu-time = 20%
allow = channel network read write
allow = folder /print jobs/new read write share
";

pub const CLEAN: &str = "\
[task]
name = clean-up
description = Removes old files
program = /system/clean-up
account = system
when = weekly mon,thu 02:30
missed = run
overlap = wait
time-limit = 1h
allow = folder /temp read write
";

fn write(engine: &Engine, name: &str) -> String {
    let mut out = Box::new(Page::new());
    match engine.find_service(name.as_bytes()) {
        Some(i) => engine.write_service(i, &mut out),
        None => engine.write_task(engine.find_task(name.as_bytes()).unwrap(), &mut out),
    }
    text(out.bytes())
}

fn refuse(file: &str) -> String {
    let mut sim = Sim::new();
    let error = sim.install(file).expect_err(file);
    // Nothing may be left behind.
    assert_eq!(sim.engine.installed(), 0);
    assert_eq!(sim.engine.used, 0);
    assert_eq!(sim.engine.tasks_used, 0);
    error
}

#[test]
fn files_are_written_as_they_are_read() {
    let mut sim = Sim::new();
    sim.install(PRINT).unwrap();
    sim.install(CLEAN).unwrap();
    let printed = write(&sim.engine, "print-queue");
    for line in PRINT.lines().skip(1) {
        assert!(printed.contains(line), "{line} is missing from\n{printed}");
    }
    for name in ["print-queue", "clean-up"] {
        let printed = write(&sim.engine, name);
        let mut other = Sim::new();
        other.install(&printed).unwrap();
        assert_eq!(write(&other.engine, name), printed);
    }
    let i = sim.row("print-queue");
    assert_eq!(sim.engine.services[i].about.allow_count, 2);
    let allow = sim.engine.services[i].about.allow[1];
    assert_eq!(allow.thing.bytes(), b"folder /print jobs/new");
    assert_eq!(allow.rights, Rights::READ.or(Rights::WRITE).or(Rights::SHARE));
}

#[test]
fn the_examples_in_the_documentation_work() {
    let page = include_str!("../../../docs/services.md").replace('\r', "");
    let mut sim = Sim::new();
    sim.install(page.split("```").nth(1).unwrap()).unwrap();
    let list = page.split("has a `when`: ").nth(1).unwrap().split(". ").next().unwrap();
    let mut count = 0;
    for when in list.split('`').skip(1).step_by(2) {
        count += 1;
        let file = format!("[task]\nname = t{count}\nservice = a\nmissed = run\nwhen = {when}\n");
        sim.install(&file).unwrap_or_else(|error| panic!("{when}: {error}"));
    }
    assert_eq!(count, 7);
}

#[test]
fn windows_line_ends_and_the_mark_some_editors_add_are_fine() {
    let mut sim = Sim::new();
    sim.install(&format!("\u{feff}{}", PRINT.replace('\n', "\r\n"))).unwrap();
    assert_eq!(sim.engine.services[sim.row("print-queue")].about.name.bytes(), b"print-queue");
}

#[test]
fn every_mistake_names_its_line_and_says_what_to_do() {
    let with = |line: &str| refuse(&Sim::file(&format!("a;{line}")));
    let expect = |error: String, parts: &[&str]| {
        for part in parts {
            assert!(error.contains(part), "{part:?} is missing from {error:?}");
        }
    };
    expect(refuse(""), &["has to begin with [service] or [task]"]);
    expect(refuse("# only a comment"), &["has to begin"]);
    expect(refuse("\n\nname = a"), &["Line 3: ", "has to begin"]);
    expect(refuse("[service]\n[task]"), &["Line 2: ", "Only one"]);
    expect(refuse(&"#".repeat(FILE_MAX + 1)), &["longer than 8192 bytes"]);
    expect(with("programm = /x"), &["Line 5: ", "no setting", "programm"]);
    expect(with("restart"), &["Line 5: ", "name = value"]);
    expect(with("when = daily 02:30"), &["Line 5: ", "other kind", "when"]);
    expect(with("name = b"), &["Line 5: ", "already", "name"]);
    expect(with("restart = sometimes"), &["Line 5: ", "restart: sometimes", "on-failure"]);
    expect(with("description = a\u{7}b"), &["Line 5: ", "cannot be shown"]);
    expect(with("description = \u{202e}txt.exe"), &["Line 5: ", "cannot be shown"]);
    expect(with("needs = a"), &["names itself", "a"]);
    expect(with("needs = b;conflicts = b"), &["conflict", "b"]);
    expect(with("start = used"), &["needs a line for: listen"]);
    expect(with("listen = port 80"), &["start = used"]);
    expect(refuse("[service]\nname = a\naccount = b"), &["needs a line for: program"]);
    expect(refuse("[service]\nname = a\nprogram = /b"), &["needs a line for: account"]);
    expect(refuse("[service]\nprogram = /b"), &["needs a line for: name"]);
    expect(refuse("[task]\nname = a\nprogram = /b\naccount = c"), &["needs a line for: when"]);
    expect(
        refuse("[task]\nname = a\nwhen = startup\nservice = b\nmemory = 1M"),
        &["own settings", "memory"],
    );
    let many: Vec<_> = (0..17).map(|i| format!("s{i}")).collect();
    expect(with(&format!("needs = {}", many.join(", "))), &["Line 5: ", "up to 16"]);
    for value in [
        "memory = 0K",
        "memory = 65G",
        "memory = lots",
        "gpu-time = 0%",
        "gpu-time = 101%",
        "gpu-time = 10",
        "gpu-time = %",
        "stop-limit = 0s",
        "stop-limit = 2h",
        "heartbeat = 10",
        "restart-delay = 10ms",
        "restart-delay = 10s to 1s",
        "restart-delay = 1s until 2s",
        "restart-limit = 0 in 1m",
        "restart-limit = 17 in 1m",
        "restart-limit = 5",
        "restart-limit = 5 in 2d",
        "start = never",
        "start = startup 5m",
        "listen = port 0",
        "listen = port 65536",
        "listen = pipe a",
        "needs = B",
        "needs = b, b",
        "needs = ../b",
        "allow = read",
        "allow = folder /x",
        "allow = folder /x fly",
        "allow = a read;allow = a write",
        "options =",
    ] {
        let error = with(value);
        assert!(error.starts_with("Line "), "{value}: {error}");
        assert!(error.contains("not right for"), "{value}: {error}");
    }
    expect(refuse("[service]\nname = -a"), &["Line 2: ", "not right for name: -a"]);
    expect(refuse("[service]\nname = a\nprogram = b"), &["Line 3: ", "starting with /"]);
}

#[test]
fn random_damage_never_gets_past_the_checks() {
    let mut engine = empty();
    let mut seed = 99u32;
    let mut random = |below: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % below
    };
    let mut accepted = 0;
    for round in 0..40_000 {
        let mut file = if round % 2 == 0 { PRINT } else { CLEAN }.as_bytes().to_vec();
        for _ in 0..1 + random(3) {
            let at = random(file.len());
            match random(4) {
                0 => file[at] = random(256) as u8,
                1 => drop(file.drain(at..(at + random(30)).min(file.len()))),
                2 => file.insert(at, b" =\n,[#0z"[random(8)]),
                _ => {
                    let part = file[at..(at + random(60)).min(file.len())].to_vec();
                    file.splice(at..at, part);
                }
            }
        }
        let mut fault = Fault::NONE;
        if engine.install(&ADMIN, &file, &mut fault) {
            accepted += 1;
            // Whatever was accepted must be a file that can be read again.
            let name = engine.draft.about.name;
            let printed = write(&engine, std::str::from_utf8(name.bytes()).unwrap());
            let mut other = empty();
            assert!(other.install(&ADMIN, printed.as_bytes(), &mut fault), "{printed}");
        } else {
            assert_ne!(fault.problem, Problem::None);
            let mut out = Text::<400>::new();
            fault.write(&mut out);
            assert!(!out.is_empty() && !out.is_full());
        }
        for i in 0..64 {
            if engine.installed() >> i & 1 != 0 {
                engine.remove_service(&ADMIN, i);
            }
        }
        for t in 0..32 {
            engine.remove_task(&ADMIN, t);
        }
        assert_eq!(engine.used, 0);
    }
    assert!(accepted > 2_000 && accepted < 35_000, "{accepted}");
}

#[test]
fn loops_are_found_and_described() {
    let mut sim = Sim::new();
    sim.add("a; needs = b");
    sim.add("b; after = c");
    sim.add("x; needs = a");
    let before = sim.engine.graph.links;
    let error = sim.install(&Sim::file("c; needs = a")).unwrap_err();
    assert!(error.contains("wait for each other for ever"), "{error}");
    for part in ["a needs b", "b waits for c", "c needs a"] {
        assert!(error.contains(part), "{error}");
    }
    assert!(!error.contains('x'), "{error}");
    // Everything is as it was, and still works.
    assert_eq!(sim.engine.graph.links, before);
    assert!(sim.engine.find_service(b"c").is_none());
    sim.add("c");
    sim.start("x");
    assert_eq!(sim.obey(), ["start b", "start a", "start x"]);
}

#[test]
fn files_only_replace_what_is_stopped_and_only_for_those_who_may() {
    let mut sim = Sim::with(&["a"]);
    sim.start("a");
    assert!(sim.install(&Sim::file("a; memory = 1M")).unwrap_err().contains("Stop it first"));
    sim.stop("a");
    sim.obey();
    sim.add("a; memory = 1M");
    assert_eq!(sim.engine.services[0].about.memory_kib, 1024);
    let reader = permit(ISSUER, 0, Rights::READ.or(Rights::RUN));
    let mut fault = Fault::NONE;
    assert!(!sim.engine.install(&reader, Sim::file("b").as_bytes(), &mut fault));
    assert_eq!(fault.problem, Problem::NotAllowed);
}

#[test]
fn there_is_room_for_64_services_and_32_tasks() {
    let mut sim = Sim::new();
    for i in 0..64 {
        sim.add(&format!("s{i}"));
    }
    assert!(sim.install(&Sim::file("more")).unwrap_err().contains("no room"));
    for i in 0..32 {
        sim.install(&CLEAN.replace("clean-up", &format!("t{i}"))).unwrap();
    }
    assert!(sim.install(CLEAN).unwrap_err().contains("no room"));
    // A name that is only mentioned takes a row as well, and gives it back.
    let row = sim.row("s5");
    sim.engine.remove_service(&ADMIN, row);
    assert!(sim.install(&Sim::file("new; needs = other")).unwrap_err().contains("no room"));
    sim.add("new; needs = s4");
}

#[test]
fn the_longest_file_fits_in_a_record() {
    let long = |letter: &str, n: usize| letter.repeat(n);
    let names = |first: &str| {
        (0..16).map(|i| format!("{first}{}{i:02}", long("x", 29))).collect::<Vec<_>>().join(",")
    };
    let mut file = format!(
        "[service]\nname = {}\ndescription = {}\nprogram = /{}\noptions = {}\naccount = {}\n",
        long("n", 32),
        long("d", 120),
        long("p", 95),
        long("o", 96),
        long("a", 32)
    );
    file += &format!("needs = {}\nwants = {}\nafter = {}\n", names("a"), names("b"), names("a"));
    for i in 0..8 {
        file += &format!("allow = {i}{} read write run share revoke\n", long("t", 63));
    }
    let mut sim = Sim::new();
    sim.install(&file).unwrap();
    let printed = write(&sim.engine, &long("n", 32));
    assert!(printed.len() < FILE_MAX, "{}", printed.len());
    Sim::new().install(&printed).unwrap();
}
