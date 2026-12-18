use super::files::{CLEAN, PRINT};
use super::sim::{ADMIN, ISSUER, Sim, text};
use crate::engine::{Begin, permit};
use crate::log::Level;
use crate::service::State;
use crate::text::is_readable;
use chos_abi::capability::Rights;

fn shop() -> Sim {
    let mut sim = Sim::with(&[
        "data; description = Keeps the data;start = startup",
        "shop; needs = data;start = startup",
        "spare",
    ]);
    sim.obey();
    sim.pass(60_000);
    sim
}

fn expect(sim: &mut Sim, line: &str, code: u32, parts: &[&str]) -> String {
    let (got, page) = sim.command(line);
    assert_eq!(got, code, "{line}\n{page}");
    for part in parts {
        assert!(page.contains(part), "{line}: {part:?} is missing from\n{page}");
    }
    page
}

#[test]
fn systemctl_looks_and_acts_as_people_expect() {
    let mut sim = shop();
    expect(
        &mut sim,
        "systemctl status data",
        0,
        &[
            "data - Keeps the data\n",
            "Active: active (running) since 2026-12-18 12:00 (1m 0s ago)",
            "Starts: at start-up",
            "Program: /bin/data",
            "2026-12-18 12:00:00 data: Running.",
        ],
    );
    expect(&mut sim, "systemctl status data.service", 0, &["data"]);
    expect(&mut sim, "systemctl status spare", 3, &["inactive", "It has not been started."]);
    expect(&mut sim, "systemctl status nope", 4, &["There is no service with this name"]);
    expect(&mut sim, "systemctl status", 0, &["No service has failed.", "running   2"]);
    expect(&mut sim, "systemctl is-active data", 0, &["active\n"]);
    expect(&mut sim, "systemctl is-active spare", 3, &["inactive\n"]);
    expect(&mut sim, "systemctl start spare", 0, &["Starting spare."]);
    assert_eq!(sim.state("spare"), State::Starting);
    expect(&mut sim, "systemctl start spare", 0, &[]);
    sim.obey();
    expect(&mut sim, "systemctl restart data", 0, &[]);
    assert_eq!(sim.obey(), ["stop shop", "stop data", "start data", "start shop"]);
    expect(&mut sim, "systemctl stop data", 0, &["Stopping data."]);
    assert_eq!(sim.obey(), ["stop shop", "stop data"]);
    expect(&mut sim, "systemctl is-enabled data", 0, &["enabled"]);
    expect(&mut sim, "systemctl disable data", 0, &[]);
    expect(&mut sim, "systemctl is-enabled data", 1, &["disabled"]);
    expect(&mut sim, "systemctl enable data", 0, &[]);
    expect(&mut sim, "systemctl mask data", 0, &[]);
    expect(&mut sim, "systemctl is-enabled data", 1, &["masked"]);
    expect(&mut sim, "systemctl start shop", 1, &["It needs a service that is disabled: data"]);
    expect(&mut sim, "systemctl start data", 1, &["systemctl unmask"]);
    expect(&mut sim, "systemctl unmask data", 0, &[]);
    expect(&mut sim, "systemctl start shop", 0, &[]);
    expect(
        &mut sim,
        "systemctl list-units",
        0,
        &["UNIT", "data", "Keeps the data", "activating", "waiting", "3 services."],
    );
    expect(&mut sim, "systemctl cat data", 0, &["[service]\nname = data\n"]);
    expect(&mut sim, "systemctl dance data", 1, &["dance", "Use: systemctl"]);
    expect(&mut sim, "systemctl start", 5, &["Give the name"]);
    expect(&mut sim, "systemctl poweroff", 0, &["Shutting down"]);
    assert!(sim.engine.is_closing());
    expect(&mut sim, "systemctl restart shop", 1, &["The PC is shutting down."]);
}

#[test]
fn journalctl_filters_and_follows() {
    let mut sim = shop();
    let [data, spare] = {
        sim.start("spare");
        sim.obey();
        ["data", "spare"].map(|n| sim.job(n))
    };
    sim.engine.say(data, Level::Error, b"disk on fire");
    sim.engine.say(spare, Level::Debug, b"tick");
    let all = expect(&mut sim, "journalctl", 0, &["system: ", "disk on fire", "tick"]);
    assert!(all.contains("2026-12-18 12:01:00 data error: disk on fire\n"));
    let page = expect(&mut sim, "journalctl -u data", 0, &["disk on fire"]);
    assert!(page.lines().all(|l| l.contains(" data")), "{page}");
    for line in ["journalctl -p err", "journalctl -p 3", "journalctl -perr -u data"] {
        let page = expect(&mut sim, line, 0, &["disk on fire"]);
        assert_eq!(page.lines().count(), 1, "{line}");
    }
    let page = expect(&mut sim, "journalctl -n 2", 0, &["disk on fire", "tick"]);
    assert_eq!(page.lines().count(), 2);
    expect(&mut sim, "journalctl -u nobody", 0, &["No entries."]);
    for line in ["journalctl -p loud", "journalctl -n x", "journalctl -u", "journalctl -z"] {
        expect(&mut sim, line, 1, &[]);
    }

    let (first, page) = sim.command_as(&ADMIN, "journalctl -f -u data", 0);
    assert!(page.contains("disk on fire") && first.follow != 0);
    let (second, page) = sim.command_as(&ADMIN, "journalctl -f -u data", first.follow);
    assert_eq!((page.as_str(), second), ("", first));
    sim.engine.say(spare, Level::Info, b"not this");
    for i in 0..300 {
        let mut line = format!("line {i} ");
        line.push_str(&"x".repeat(100));
        sim.engine.say(data, Level::Info, line.as_bytes());
    }
    // More than one page. Nothing may be left out or shown twice.
    let (mut after, mut lines) = (first.follow, vec![]);
    loop {
        let (reply, page) = sim.command_as(&ADMIN, "journalctl -f -u data", after);
        if page.is_empty() {
            break;
        }
        lines.extend(page.lines().map(str::to_string));
        after = reply.follow;
    }
    assert_eq!(lines.len(), 300);
    for (i, line) in lines.iter().enumerate() {
        assert!(line.contains(&format!("line {i} ")), "{line}");
    }
    // Without -f it shows the newest ones that fit.
    let page = expect(&mut sim, "journalctl -n 1000", 0, &["line 299 "]);
    assert!(!page.contains("line 0 "));
}

#[test]
fn sc_and_net_look_and_act_as_people_expect() {
    let mut sim = shop();
    expect(
        &mut sim,
        "sc query data",
        0,
        &["SERVICE_NAME: data\n", "STATE              : 4  RUNNING"],
    );
    expect(&mut sim, "SC QUERY", 0, &["SERVICE_NAME: spare", ": 1  STOPPED"]);
    expect(&mut sim, "sc qc shop", 0, &["2  AUTO_START", "DEPENDENCIES       :  data"]);
    expect(&mut sim, "sc query nope", 1060, &["1060"]);
    expect(&mut sim, "sc start data", 1056, &["[SC] FAILED 1056"]);
    expect(&mut sim, "sc stop spare", 1062, &["1062"]);
    expect(&mut sim, "sc stop data", 1051, &["1051", "These running services need it: shop"]);
    expect(&mut sim, "net stop data", 2, &["would stop too: shop", "/y"]);
    assert_eq!(sim.state("data"), State::Running);
    expect(&mut sim, "net stop data /y", 0, &["The data service is stopping."]);
    assert_eq!(sim.obey(), ["stop shop", "stop data"]);
    expect(&mut sim, "net start", 0, &["These services are running:"]);
    expect(&mut sim, "net start shop", 0, &["The shop service is starting."]);
    expect(&mut sim, "sc query shop", 0, &["2  START_PENDING", "Waiting for data to be ready."]);
    sim.obey();
    assert!(sim.command("net start").1.contains("   shop\n"));
    expect(&mut sim, "sc config spare start= disabled", 0, &["SUCCESS"]);
    expect(&mut sim, "sc config spare start=disabled", 0, &["SUCCESS"]);
    expect(&mut sim, "sc start spare", 1058, &["disabled"]);
    expect(&mut sim, "sc config spare start= auto", 0, &["SUCCESS"]);
    expect(&mut sim, "sc config spare start= delayed-auto", 0, &["SUCCESS"]);
    expect(&mut sim, "sc config spare start= sometimes", 1, &["sometimes"]);
    expect(&mut sim, "sc fly spare", 1, &["fly"]);
    expect(&mut sim, "net use", 1, &["use"]);
}

#[test]
fn tasks_are_listed_for_both_worlds() {
    let mut sim = Sim::new();
    sim.install(CLEAN).unwrap();
    sim.install("[task]\nname = now\nprogram = /now\naccount = a\nwhen = every 15m").unwrap();
    sim.install("[task]\nname = last\nprogram = /l\naccount = a\nwhen = monthly 31 04:00").unwrap();
    sim.install("[task]\nname = nightly\nservice = backup\nwhen = daily 01:00").unwrap();
    sim.engine.begin(Begin::PowerOn);
    sim.pass(1_000);
    expect(
        &mut sim,
        "schtasks",
        0,
        &[
            "clean-up                 2026-12-21 02:30  Ready     It has not run yet.",
            "now                      in 14m 59s        Ready",
        ],
    );
    expect(&mut sim, "schtasks /run /tn \"\\now\"", 0, &["asked to run"]);
    expect(&mut sim, "schtasks /query /tn now", 0, &["Running"]);
    sim.obey();
    expect(&mut sim, "schtasks /run /tn now", 1, &["still running"]);
    expect(&mut sim, "schtasks /end /tn now", 0, &["asked to stop"]);
    sim.obey();
    expect(&mut sim, "schtasks /query /tn now", 0, &["Ready", "because someone asked"]);
    expect(&mut sim, "schtasks /change /tn now /disable", 0, &["changed"]);
    expect(&mut sim, "schtasks /query", 0, &["never             Disabled"]);
    expect(&mut sim, "systemctl list-timers", 0, &["2026-12-21 02:30", "weekly mon,thu 02:30"]);
    expect(
        &mut sim,
        "crontab -l",
        0,
        &[
            "# clean-up\n30 2 * * 1,4 /system/clean-up",
            "# now, turned off\n# */15 * * * * /now",
            "# cron cannot say this: monthly 31 04:00  /l",
            "0 1 * * * systemctl start backup",
        ],
    );
    expect(&mut sim, "schtasks /delete /tn now /f", 0, &["removed"]);
    expect(&mut sim, "schtasks /query /tn now", 1, &["There is no task"]);
    for line in ["schtasks /create", "schtasks /change /tn last", "schtasks x", "crontab -e"] {
        expect(&mut sim, line, 1, &[]);
    }
}

#[test]
fn commands_show_only_what_the_caller_may_see() {
    let mut sim = shop();
    let id = sim.engine.services[sim.row("spare")].id;
    let spare = permit(ISSUER, id, Rights::READ);
    let run = |sim: &mut Sim, line: &str| {
        let (reply, page) = sim.command_as(&spare, line, 0);
        (reply.code, page)
    };
    for line in ["systemctl list-units", "sc query", "net start", "systemctl status"] {
        let page = run(&mut sim, line).1;
        assert!(!page.contains("data") && !page.contains("shop"), "{line}\n{page}");
    }
    assert_eq!(run(&mut sim, "systemctl status data").0, 4);
    assert_eq!(run(&mut sim, "journalctl").0, 1);
    assert_eq!(run(&mut sim, "journalctl -u data").0, 1);
    assert_eq!(run(&mut sim, "journalctl -u spare").0, 0);
    let (code, page) = run(&mut sim, "systemctl start spare");
    assert_eq!(code, 4);
    assert!(page.contains("You may not do this. You need the right to control: spare"));
    assert_eq!(run(&mut sim, "sc start spare").0, 5);
    assert_eq!(run(&mut sim, "systemctl poweroff").0, 1);
    assert_eq!(sim.state("spare"), State::Stopped);
}

#[test]
fn the_fullest_system_fits_on_a_page() {
    let mut sim = Sim::new();
    for i in 0..64 {
        let long = "d".repeat(120);
        let name = format!("{}{i:02}", "n".repeat(30));
        sim.add(&format!("{name}; description = {long}; start = startup"));
    }
    for i in 0..32 {
        let name = format!("{}{i:02}", "t".repeat(30));
        sim.install(&CLEAN.replace("clean-up", &name)).unwrap();
    }
    sim.engine.begin(Begin::PowerOn);
    for line in [
        "systemctl",
        "systemctl list-timers",
        "sc query",
        "net start",
        "schtasks /query",
        "crontab -l",
        "journalctl -n 1000",
    ] {
        let (code, page) = sim.command(line);
        assert_eq!(code, 0);
        assert!(page.len() <= 16384);
        assert!(page.ends_with('\n'));
        assert!(!page.contains("did not fit"), "{line}");
        assert!(page.lines().all(|l| is_readable(l.as_bytes())), "{line}");
    }
}

#[test]
fn hostile_lines_do_no_harm() {
    let mut sim = shop();
    sim.install(PRINT).unwrap();
    sim.install(CLEAN).unwrap();
    let parts: [&[u8]; 24] = [
        b"systemctl",
        b"sc",
        b"net",
        b"schtasks",
        b"journalctl",
        b"crontab",
        b"start",
        b"stop",
        b"query",
        b"-u",
        b"-p",
        b"-n",
        b"-f",
        b"/tn",
        b"data",
        b"clean-up",
        b"\"",
        b"\x1b[2J\xff",
        b"restart",
        b"start=",
        b"/run",
        b"99999999999999999999",
        b"-",
        b"",
    ];
    let mut seed = 3usize;
    for _ in 0..30_000 {
        let mut line = vec![];
        for _ in 0..1 + (seed >> 40) % 6 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            line.extend_from_slice(parts[(seed >> 33) % parts.len()]);
            line.push(b' ');
        }
        let mut page = Box::new(crate::text::Page::new());
        crate::commands::command(&mut sim.engine, &ADMIN, &line, 0, &mut page);
        assert!(text(page.bytes()).lines().all(|l| is_readable(l.as_bytes())));
        sim.orders();
    }
    let long = "a ".repeat(40);
    assert_eq!(sim.command(&long).0, 1);
    assert_eq!(sim.command("").0, 127);
}
