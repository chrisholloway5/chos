//! The services and scheduled tasks, and the commands about them and about accounts, typed in
//! a Terminal.

mod common;

use chos_desktop::apps::{App, ME};
use chos_desktop::event::key;
use chos_desktop::guard;
use chos_desktop::jobs;
use chos_desktop::orders;
use chos_shell::files::{FILE, Id};
use common::{Desk, script, tell};

/// A desktop whose services have started, with a large Terminal.
fn desk() -> Desk {
    let mut d = Desk::new(1900, 1200);
    d.start_services();
    terminal(&mut d);
    d
}

fn terminal(d: &mut Desk) {
    let slot = d.open_app(App::Terminal);
    let grip = d.grip(slot);
    d.double_click(grip);
}

/// Types a command in a cleared Terminal, and checks that the answer has all of these.
#[track_caller]
fn ask(d: &mut Desk, command: &str, answers: &[&str]) {
    d.enter("clear");
    d.enter(command);
    for answer in answers {
        if !d.sees(answer) {
            panic!("{command}: no {answer:?} in {}", script::read_out(d.look_at()));
        }
    }
}

/// The text form of the log, which the service log-file keeps.
fn log(d: &Desk) -> String {
    String::from_utf8(d.file("/var/log/system.log").unwrap_or_default()).unwrap()
}

#[test]
fn our_own_services_start() {
    let mut d = desk();
    ask(&mut d, "systemctl", &["notifications", "alerts", "search", "log-file"]);
    ask(&mut d, "sc query search", &["RUNNING"]);
    // It opened its programs, and is done.
    ask(&mut d, "sc query start-up", &["STOPPED"]);
    ask(&mut d, "schtasks /query", &["recycle-bin", "temporary-files", "2026-12-19 03:00"]);
    ask(&mut d, "journalctl -u search", &["search: Running."]);
    let log = log(&d);
    assert!(log.starts_with("2026-12-18 06:10:5"), "{log}");
    assert!(log.contains("search"));
}

#[test]
fn search_works_only_while_its_service_runs() {
    let mut d = desk();
    let find = |d: &mut Desk, seen: bool| {
        d.key(key::SUPER);
        d.type_text("readme");
        assert_eq!(d.sees("readme.txt"), seen);
        assert_eq!(d.sees("the service search is stopped"), !seen);
        d.key(key::ESCAPE);
        d.key(key::ESCAPE);
    };
    d.enter("echo hello > readme.txt");
    d.enter("clear");
    find(&mut d, true);
    ask(&mut d, "systemctl stop search", &[]);
    d.enter("clear");
    find(&mut d, false);
    ask(&mut d, "net start search", &[]);
    d.enter("clear");
    find(&mut d, true);
}

#[test]
fn alarms_are_the_work_of_a_service() {
    let mut d = desk();
    d.open_app(App::Clock);
    d.press("Alarms");
    for _ in 0..2 {
        d.press("New alarm");
        d.press("Save");
    }
    d.minutes_later(50);
    assert_eq!(d.notes.count, 2);
    let terminal = (0..).find(|&w| d.window(w).app == App::Terminal).unwrap();
    d.focus(terminal);
    ask(&mut d, "journalctl -u reminders", &["Clock: Alarm, 07:00"]);
    assert!(log(&d).contains("Clock: Alarm, 07:00"));
    ask(&mut d, "systemctl stop reminders", &[]);

    d.open_app(App::Clock);
    assert!(d.sees("the service reminders is stopped"));
    d.press("New alarm");
    d.press("Save");
    d.minutes_later(70);
    assert_eq!(d.notes.count, 2, "nothing goes off while it is stopped");
    // It did not go off, so it is still there for tomorrow.
    assert!(tell(&d).contains("switch: Use the alarm at 08:00, on"));
    d.focus(terminal);
    ask(&mut d, "systemctl start reminders", &[]);
    d.minutes_later(24 * 60);
    assert_eq!(d.notes.count, 3);
}

/// How many notifications come from a timer of one minute and an event in half an hour.
fn timer_and_event(stopped: bool) -> u32 {
    let mut d = desk();
    if stopped {
        ask(&mut d, "systemctl stop reminders", &[]);
    }
    d.open_app(App::Clock);
    d.press("Timer");
    d.press("1 min");
    d.press("Start");
    assert_eq!(d.sees("the service reminders is stopped"), stopped);
    d.open_app(App::Calendar);
    d.press("New event");
    d.type_text("Dentist");
    assert_eq!(d.sees("No reminder comes"), stopped);
    d.key(key::ENTER);
    let before = d.notes.count;
    d.later(70);
    d.minutes_later(50);
    d.notes.count - before
}

#[test]
fn the_timer_and_the_calendar_need_that_service_too() {
    assert_eq!(timer_and_event(false), 2);
    assert_eq!(timer_and_event(true), 0);
}

#[test]
fn notifications_stop_and_say_so() {
    let mut d = desk();
    let before = d.notes.count;
    d.enter("systemctl stop notifications");
    d.enter("notify Tea is ready");
    assert_eq!(d.notes.count, before);
    assert!(d.sees("A message was not shown"));
    d.enter("systemctl start notifications");
    d.enter("notify Tea is ready");
    assert_eq!(d.notes.count, before + 1);
}

#[test]
fn a_service_of_your_own_runs_a_command() {
    let mut d = desk();
    ask(&mut d, "sc create hello binpath= \"echo it works > hello.txt\"", &["SUCCESS"]);
    ask(&mut d, "sc create hello binpath= \"echo\"", &["1073"]);
    assert!(d.file("/home/me/hello.txt").is_none(), "nobody started it");
    ask(&mut d, "systemctl start hello", &[]);
    assert_eq!(d.file("/home/me/hello.txt").unwrap(), b"it works\n");
    ask(&mut d, "sc delete hello", &["SUCCESS"]);
    ask(&mut d, "sc query hello", &["1060"]);
}

#[test]
fn a_failure_shows_its_reason_and_an_alert() {
    let mut d = desk();
    let before = d.notes.count;
    ask(&mut d, "sc create broken binpath= \"cat nothing.txt\"", &["SUCCESS"]);
    ask(&mut d, "systemctl start broken", &[]);
    ask(&mut d, "systemctl status broken", &["nothing.txt"]);
    // It tries again a few times before it gives up.
    assert_eq!(d.notes.count, before);
    d.later(120);
    assert!(d.notes.count > before, "an alert tells about it");
    assert!(log(&d).contains("broken error"), "{}", log(&d));
}

#[test]
fn a_task_runs_at_its_time() {
    let mut d = desk();
    let make = "schtasks /create /tn tea /tr \"echo tea >> tea.txt\" /sc once";
    ask(&mut d, make, &["needs a time"]);
    ask(&mut d, &format!("{make} /st 06:12"), &["needs a date"]);
    ask(&mut d, &format!("{make} /st 06:99 /sd 2026-12-18"), &["when"]);
    ask(&mut d, &format!("{make} /st 06:12 /sd 2026-12-18"), &["SUCCESS"]);
    ask(&mut d, &format!("{make} /st 06:12 /sd 2026-12-18"), &["add /f"]);
    ask(&mut d, "schtasks /query", &["tea", "2026-12-18 06:12"]);
    ask(&mut d, "schtasks /run /tn tea", &["SUCCESS"]);
    assert_eq!(d.file("/home/me/tea.txt").unwrap(), b"tea\n");
    // The clock of the PC is what counts.
    d.later(90);
    assert_eq!(d.file("/home/me/tea.txt").unwrap(), b"tea\ntea\n");
    d.later(90);
    assert_eq!(d.file("/home/me/tea.txt").unwrap(), b"tea\ntea\n", "once is once");
    ask(&mut d, "schtasks /delete /tn tea /f", &["SUCCESS"]);
}

#[test]
fn a_task_can_start_a_service() {
    let mut d = desk();
    d.enter("systemctl stop search");
    let make = "schtasks /create /tn look /tr \"net start search\" /sc minute /mo 5";
    ask(&mut d, make, &["SUCCESS"]);
    ask(&mut d, "schtasks /run /tn look", &["SUCCESS"]);
    ask(&mut d, "sc query search", &["RUNNING"]);
}

#[test]
fn a_command_that_goes_on_is_stopped_in_the_end() {
    let mut d = desk();
    ask(&mut d, "sc create slow binpath= \"journalctl -f\"", &["SUCCESS"]);
    d.enter("systemctl start slow");
    ask(&mut d, "sc query slow", &["RUNNING"]);
    d.enter("systemctl stop slow");
    ask(&mut d, "sc query slow", &["STOPPED"]);
}

#[test]
fn a_file_describes_a_service() {
    let mut d = desk();
    for line in ["[service]", "name = kettle", "program = /system/run", "options = echo boils"] {
        d.enter(&format!("echo \"{line}\" >> kettle.service"));
    }
    ask(&mut d, "systemctl link kettle.service", &["account"]);
    d.enter("echo \"account = me\" >> kettle.service");
    ask(&mut d, "systemctl link kettle.service", &["Added: kettle"]);
    d.enter("systemctl start kettle");
    ask(&mut d, "journalctl -u kettle", &["boils"]);
    ask(&mut d, "systemctl link nothing.service", &["not"]);
}

#[test]
fn old_things_are_deleted_and_new_ones_stay() {
    let mut d = desk();
    d.enter("echo 1 > old.txt");
    d.enter("trash old.txt");
    d.enter("echo 1 > /tmp/old");
    ask(&mut d, "schtasks /run /tn recycle-bin", &["SUCCESS"]);
    ask(&mut d, "journalctl -u recycle-bin", &["Deleted 0 old items."]);
    assert!(d.file("/tmp/old").is_some());
    // The tasks run by themselves, at night.
    d.days_later(31);
    d.enter("echo 1 > /tmp/new");
    ask(&mut d, "journalctl -u recycle-bin", &["Deleted 1 old item."]);
    ask(&mut d, "journalctl -u temporary-files", &["Deleted 1 old item."]);
    assert!(d.file("/tmp/old").is_none());
    assert!(d.file("/tmp/new").is_some());
    ask(&mut d, "restore old.txt", &[]);
    assert!(d.file("/home/me/old.txt").is_none());
}

#[test]
fn the_bin_keeps_things_for_thirty_days() {
    let mut d = desk();
    d.enter("echo 1 > old.txt");
    d.enter("trash old.txt");
    let in_bin = |d: &Desk| d.apps.files.first_in_bin(jobs::ROOT).exists();
    d.days_later(29);
    ask(&mut d, "schtasks /run /tn recycle-bin", &["SUCCESS"]);
    assert!(in_bin(&d));
    d.days_later(1);
    ask(&mut d, "schtasks /run /tn recycle-bin", &["SUCCESS"]);
    assert!(!in_bin(&d));
}

#[test]
fn accounts_and_groups() {
    let mut d = desk();
    ask(&mut d, "id", &["uid=1000(me)", "10(admins)"]);
    ask(&mut d, "useradd anna", &["Added the account: anna"]);
    ask(&mut d, "useradd anna", &["already"]);
    ask(&mut d, "net user", &["root", "me", "anna"]);
    ask(&mut d, "groupadd family", &["Added the group: family"]);
    ask(&mut d, "usermod -aG family anna", &["Now in the group"]);
    ask(&mut d, "id anna", &["(anna)", "(family)"]);
    ask(&mut d, "net localgroup family", &["anna"]);
    d.enter("echo hello > letter.txt");
    d.enter("chown anna:family letter.txt");
    ask(&mut d, "ls -l letter.txt", &["anna", "family"]);
    ask(&mut d, "userdel me", &["cannot remove the account that you are using"]);
    ask(&mut d, "userdel -r anna", &["Removed the account and its files"]);
    ask(&mut d, "ls /home", &["me"]);
    assert!(!d.sees("anna"));
    ask(&mut d, "chown nobody letter.txt", &["There is no account"]);
}

#[test]
fn starting_again_keeps_everything_but_what_ran() {
    let mut d = desk();
    ask(&mut d, "sc create hello binpath= \"echo it works\" start= auto", &["SUCCESS"]);
    ask(&mut d, "startup add calculator", &["Opens when chos starts: Calculator"]);
    d.enter("reboot");
    assert_eq!(d.quit, 0);
    d.start_services();
    d.start_services();
    assert!(d.sees("Calculator"));
    assert_eq!(d.count, 1);
    terminal(&mut d);
    ask(&mut d, "journalctl -u hello", &["it works"]);
    ask(&mut d, "startup", &["Calculator"]);
    ask(&mut d, "startup remove calculator", &["No longer opens"]);
    // A second time too.
    d.enter("shutdown /r");
    d.start_services();
    d.start_services();
    assert_eq!(d.count, 0);
    d.open_app(App::Terminal);
    d.enter("shutdown /s");
    assert_eq!(d.quit, 1);
}

#[test]
fn only_administrators_change_the_system() {
    let mut d = desk();
    ask(&mut d, "gpasswd -d me admins", &["At least one person has to stay"]);
    d.enter("useradd anna");
    d.enter("usermod -aG admins anna");
    ask(&mut d, "gpasswd -d me admins", &["No longer in the group: me"]);
    ask(&mut d, "systemctl stop search", &["You may not do this."]);
    ask(&mut d, "sc create x binpath= \"echo\"", &["You are not allowed to do this."]);
    let firewall = guard::digest(&d);
    for command in [
        "useradd x",
        "groupadd x",
        "gpasswd -a me admins",
        "shutdown /s",
        "chown root nothing",
        "firewall block files",
        "ufw disable",
    ] {
        ask(&mut d, command, &["dministrator"]);
    }
    assert_eq!(guard::digest(&d), firewall);
    assert_eq!(d.quit, 0);
    assert!(d.apps.jobs.is_on(jobs::SEARCH));
    // Looking is for everyone.
    ask(&mut d, "sc query search", &["RUNNING"]);
}

#[test]
fn a_page_that_follows_the_log_stops_with_ctrl_c() {
    let mut d = desk();
    d.enter("journalctl -f");
    assert!(chos_desktop::apps::is_busy(&d));
    d.with(key::CTRL, u32::from(b'C'));
    d.wait(10);
    d.wait(10);
    assert!(!chos_desktop::apps::is_busy(&d));
}

/// A long message takes the Terminal and a task more than a moment, but it is still one.
#[test]
fn a_message_of_many_words_stays_whole() {
    let long = "This is a much longer message than one line has room for, so that it takes \
                all of three lines to say it";
    let mut d = Desk::new(1600, 900);
    d.start_services();
    d.open_app(App::Terminal);
    d.enter(&format!("notify {long}"));
    assert_eq!(d.notes.count, 1);
    assert_eq!(d.notes.get(0).unwrap().text.bytes(), long.as_bytes());
    // None of it is cut on the screen either.
    let all = common::script::read_out(d.look_at()).replace(" | ", " ");
    assert!(all.contains(long), "{all}");
    let long = "A task can say a bit less, but this too is far more than ten or twelve words";
    d.enter(&format!("schtasks /create /tn long /tr \"notify {long}\" /sc daily /st 10:00"));
    d.enter("schtasks /run /tn long");
    assert_eq!(d.notes.count, 2);
    assert_eq!(d.notes.get(0).unwrap().text.bytes(), long.as_bytes());
}

/// The cleaner of /tmp looks at a few files at a time. If one of those goes to another folder
/// before the next look, what is in that folder is none of its business.
#[test]
fn the_cleaner_of_temporary_files_stays_in_their_folder() {
    let mut d = desk();
    d.enter("mkdir keep");
    d.enter("echo 1 > old.txt");
    d.days_later(31);
    for ticks in 0..8 {
        let files = &mut d.apps.files;
        let find = |files: &chos_shell::files::Files, path: &str| {
            files.find(ME, Id::TOP, path.as_bytes()).unwrap()
        };
        let (keep, temporary) = (find(files, "/home/me/keep"), find(files, "/tmp"));
        let mut names = Vec::new();
        for i in 0..40 {
            names.push((files.create(ME, temporary, format!("{i}").as_bytes(), FILE).unwrap(), i));
        }
        orders::run(&mut d, ME, Id::TOP, b"schtasks /run /tn temporary-files", 0);
        for _ in 0..ticks {
            d.wait(10);
        }
        let files = &mut d.apps.files;
        for &(id, i) in &names {
            files.move_to(ME, id, keep, format!("{i}").as_bytes(), false).unwrap();
        }
        let old = files.find(ME, Id::TOP, b"/home/me/old.txt").unwrap();
        files.move_to(ME, old, keep, b"old.txt", false).unwrap();
        for _ in 0..50 {
            d.wait(10);
        }
        assert!(d.file("/home/me/keep/old.txt").is_some(), "deleted after {ticks} ticks");
        let (files, home) = (&mut d.apps.files, Id::TOP);
        let home = files.find(ME, home, b"/home/me").unwrap();
        files.move_to(ME, old, home, b"old.txt", false).unwrap();
        for (id, _) in names {
            files.remove_tree(ME, id).unwrap();
        }
    }
}
