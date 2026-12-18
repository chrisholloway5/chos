//! The programs about the system: Services, System Log and the others. What they do is checked
//! with the commands in the Terminal, and the other way round.

mod common;

use chos_desktop::apps::{self, App};
use chos_desktop::control::Widget;
use chos_desktop::event::key;
use chos_desktop::jobs::{self, ROOT};
use chos_desktop::state::NONE;
use chos_shell::files::{FILE, FOLDER, Id};
use common::{Desk, script};

fn desk(app: App) -> Desk {
    let mut d = Desk::new(1600, 1000);
    d.start_services();
    d.open_app(app);
    d
}

/// Lets a second go by, in steps as on a real PC.
fn second(d: &mut Desk) {
    for _ in 0..100 {
        d.wait(10);
    }
}

#[track_caller]
fn sees(d: &mut Desk, words: &str) {
    if !d.sees(words) {
        panic!("no {words:?} in {}", script::read_out(d.look_at()));
    }
}

fn is_open(d: &Desk, app: App) -> bool {
    d.find_window(app, true) != NONE
}

/// Types commands in a Terminal, and closes it again.
fn commands(d: &mut Desk, lines: &[&str]) {
    let slot = d.open_app(App::Terminal);
    for line in lines {
        d.enter(line);
    }
    d.ask_close(slot);
    d.wait(10);
}

// ---- Services ----

#[test]
fn services_start_and_stop_with_the_mouse() {
    let mut d = desk(App::Services);
    d.press("search");
    sees(&mut d, "Finds your files when you type in the start menu");
    d.press("Stop");
    assert!(!d.apps.jobs.is_on(jobs::SEARCH));
    sees(&mut d, "Someone stopped it.");
    d.press("Start");
    assert!(d.apps.jobs.is_on(jobs::SEARCH));
    sees(&mut d, "2 times");
    d.press("Restart");
    second(&mut d);
    sees(&mut d, "3 times");
    assert!(d.apps.jobs.is_on(jobs::SEARCH));
}

#[test]
fn services_start_and_stop_with_the_keyboard() {
    let mut d = desk(App::Services);
    d.key(key::DOWN);
    d.key(key::DOWN);
    d.tab_to(Widget::Button, "Stop");
    d.key(key::ENTER);
    assert!(!d.apps.jobs.is_on(jobs::SEARCH));
    d.tab_to(Widget::Choice, "With chos");
    d.key(key::ENTER);
    d.key(key::END);
    d.key(key::ENTER);
    sees(&mut d, "Never");
    commands(&mut d, &["sc start search"]);
    assert!(!d.apps.jobs.is_on(jobs::SEARCH), "it may never start");
}

#[test]
fn stopping_what_others_need_asks_first() {
    let mut d = desk(App::Services);
    d.press("notifications");
    d.press("Stop");
    sees(&mut d, "This stops too: alerts");
    d.key(key::ESCAPE);
    assert!(d.apps.jobs.is_on(jobs::NOTIFICATIONS));
    d.press("Stop");
    d.key(key::ENTER);
    assert!(!d.apps.jobs.is_on(jobs::NOTIFICATIONS) && !d.apps.jobs.is_on(jobs::ALERTS));
    // Starting the one that needs it starts both.
    d.press("Tells you when a service or a scheduled task fails");
    d.press("Start");
    second(&mut d);
    assert!(d.apps.jobs.is_on(jobs::NOTIFICATIONS) && d.apps.jobs.is_on(jobs::ALERTS));
    // It names what needs those in turn, too.
    let lines = [
        "echo \"[service]\" > look.service",
        "echo \"name = look\" >> look.service",
        "echo \"program = /system/run\" >> look.service",
        "echo \"options = journalctl -f\" >> look.service",
        "echo \"account = me\" >> look.service",
        "echo \"needs = alerts\" >> look.service",
        "systemctl link look.service",
        "systemctl start look",
    ];
    commands(&mut d, &lines);
    d.press("Shows messages from programs, and keeps a list");
    d.press("Stop");
    sees(&mut d, "This stops too: ");
    sees(&mut d, "look");
    let words = script::read_out(d.look_at());
    let named = words.split("This stops too: ").nth(1).unwrap();
    assert!(named.contains("look") && named.contains("alerts"), "{words}");
}

#[test]
fn services_shows_why_one_failed() {
    let mut d = desk(App::Services);
    commands(&mut d, &["sc create broken binpath= \"cat nothing.txt\"", "sc start broken"]);
    d.press("broken");
    sees(&mut d, "Waiting");
    for _ in 0..60 {
        second(&mut d);
    }
    sees(&mut d, "Failed");
    d.press("Log");
    second(&mut d);
    sees(&mut d, "cat: nothing.txt: There is no such file or folder.");
    assert!(!d.sees("search"), "only what broken did");
}

#[test]
fn without_the_right_the_buttons_say_so() {
    let mut d = desk(App::Services);
    commands(&mut d, &["useradd anna", "gpasswd -a anna admins", "gpasswd -d me admins"]);
    d.press("search");
    d.press("Stop");
    assert!(d.apps.jobs.is_on(jobs::SEARCH));
    assert!(d.notice.bytes().starts_with(b"You may not do this."));
}

// ---- System Log ----

#[test]
fn the_log_can_be_filtered_and_searched() {
    let mut d = desk(App::Log);
    second(&mut d);
    sees(&mut d, "The service system has started.");
    commands(&mut d, &["sc create noisy binpath= \"echo a Green word\"", "sc start noisy"]);
    second(&mut d);
    sees(&mut d, "a Green word");
    d.tab_to(Widget::Field, "");
    d.type_text("gREEN");
    second(&mut d);
    sees(&mut d, "a Green word");
    assert!(!d.sees("The service system has started."));
    d.type_text("x");
    second(&mut d);
    sees(&mut d, "Nothing like this is in the log.");
    d.key(key::ESCAPE);
    second(&mut d);
    sees(&mut d, "The service system has started.");
    // Only what is wrong, which is nothing.
    d.tab_to(Widget::Choice, "Everything");
    d.key(key::ENTER);
    d.key(key::END);
    d.key(key::ENTER);
    second(&mut d);
    assert_eq!(d.apps.log.rows_shown(), 0);
}

#[test]
fn an_entry_of_the_log_can_be_read_and_copied() {
    let mut d = desk(App::Log);
    second(&mut d);
    d.key(key::DOWN);
    d.key(key::END);
    sees(&mut d, "Installed.");
    d.with(key::CTRL, u32::from(b'C'));
    let copied = String::from_utf8(d.apps.clipboard.text().to_vec()).unwrap();
    assert_eq!(copied, "2026-12-18 06:10:52, notifications, Information: Installed.");
}

/// What is chosen stays chosen when new entries come in above it.
#[test]
fn new_entries_do_not_move_the_choice() {
    let mut d = desk(App::Log);
    second(&mut d);
    d.press("The service system has started.");
    let before = d.apps.log.rows_shown();
    commands(&mut d, &["net stop search", "net start search"]);
    second(&mut d);
    assert!(d.apps.log.rows_shown() > before);
    d.with(key::CTRL, u32::from(b'C'));
    assert!(d.apps.clipboard.text().ends_with(b"The service system has started."));
}

/// Far more entries than the log keeps, while somebody looks at it.
/// In the smallest window too.
#[test]
fn an_entry_can_be_read_in_a_low_window() {
    let mut d = desk(App::Log);
    let area = d.area(d.active);
    d.drag((area.right() - 2, area.bottom() - 2), (area.x + 5, area.y + 5));
    assert!(d.area(d.active).h < 330 && !d.sees("Copy"));
    d.key(key::DOWN);
    sees(&mut d, "Copy");
    assert!(common::tell(&d).contains("Information: "), "{}", common::tell(&d));
}

#[test]
fn a_full_log_drops_the_oldest() {
    let mut d = desk(App::Log);
    commands(&mut d, &["sc create noisy binpath= \"help\""]);
    for _ in 0..80 {
        chos_desktop::orders::act(&mut d, b"sc start noisy");
        for _ in 0..60 {
            d.wait(10);
        }
    }
    second(&mut d);
    second(&mut d);
    assert_eq!(d.apps.log.rows_shown(), 1024);
    d.key(key::END);
    d.key(key::HOME);
    sees(&mut d, "It finished by itself.");
}

// ---- Scheduled Tasks ----

#[test]
fn a_reminder_is_made_with_the_keyboard_and_comes_in_time() {
    let mut d = desk(App::Schedule);
    d.tab_to(Widget::Button, "New");
    d.key(key::ENTER);
    d.type_text("Tea Break");
    d.key(key::TAB);
    d.key(key::DOWN);
    d.key(key::DOWN);
    d.key(key::TAB);
    d.type_text("Drink some \"good\" tea");
    d.tab_to(Widget::Number, "07");
    d.key(key::DOWN);
    d.key(key::TAB);
    for _ in 0..12 {
        d.key(key::UP);
    }
    d.tab_to(Widget::Button, "Save");
    d.key(key::ENTER);
    sees(&mut d, "tea-break");
    sees(&mut d, "Every day at 06:12");
    second(&mut d);
    sees(&mut d, "2026-12-18 06:12");
    // A minute and a bit: the clock says 06:10:52.
    let mut seconds = 0;
    while d.notice.is_empty() && seconds < 100 {
        d.later(1);
        seconds += 1;
    }
    assert_eq!(d.notice.bytes(), b"Drink some \"good\" tea");
    assert_eq!(d.notes.get(0).unwrap().title.bytes(), b"tea-break");
    assert!((67..72).contains(&seconds), "{seconds}");
    sees(&mut d, "2026-12-19 06:12");
    sees(&mut d, "1 time");
}

/// The command line has a meaning for some signs, but somebody who writes a reminder does not.
#[test]
fn a_reminder_says_exactly_what_was_typed() {
    let mut d = desk(App::Schedule);
    let words = "Pay $20 to %USERNAME% & `ls` > *.txt; it\\'s \"due\" $(now)";
    d.press("New");
    d.type_text("bill");
    d.press("Run a command");
    d.press("Remind me");
    d.tab_to(Widget::Field, "");
    d.type_text(words);
    d.press("Save");
    let shown = words.replace('\'', "’");
    for _ in 0..2 {
        d.press("Run now");
        second(&mut d);
        assert_eq!(std::str::from_utf8(d.notice.bytes()).unwrap(), shown);
        d.notice.clear();
        // The form opens it as a reminder again.
        d.press("Edit");
        sees(&mut d, "Remind me");
        sees(&mut d, &shown);
        d.press("Save");
    }
}

#[test]
fn a_task_says_what_is_missing() {
    let mut d = desk(App::Schedule);
    d.press("New");
    d.press("Save");
    assert_eq!(d.notice.bytes(), b"Give the task a name first.");
    // The keyboard is already in the right place.
    d.type_text("jobs");
    d.press("Save");
    assert_eq!(d.notice.bytes(), b"Write the command first.");
    d.type_text(&"x".repeat(81));
    d.press("Save");
    assert_eq!(d.notice.bytes(), b"This is too long. There is room for 80 letters.");
    d.key(key::BACKSPACE);
    d.press("Every day");
    d.press("On some days of the week");
    for day in ["Mon", "Tue", "Wed", "Thu", "Fri"] {
        d.press(day);
    }
    d.press("Save");
    assert_eq!(d.notice.bytes(), b"Choose at least one day.");
    d.press("Sun");
    d.press("Save");
    sees(&mut d, "Sun at 07:00");
    sees(&mut d, "2026-12-20 07:00");
    // A name that is taken, and one that nobody could type.
    for (name, says) in [("jobs", "There is a task with this name."), ("a/b", "name")] {
        d.press("New");
        d.type_text(name);
        d.tab_to(Widget::Field, "");
        d.type_text("echo hello");
        d.press("Save");
        let notice = String::from_utf8(d.notice.bytes().to_vec()).unwrap();
        assert!(notice.contains(says), "{notice}");
        sees(&mut d, "What to do");
        d.press("Cancel");
    }
    assert!(d.apps.jobs.engine().find_task(b"a/b").is_none());
}

#[test]
fn a_task_is_edited_run_turned_off_and_deleted() {
    let mut d = desk(App::Schedule);
    commands(
        &mut d,
        &["schtasks /create /tn diary /tr \"echo hello >> diary.txt\" /sc daily /st 23:00"],
    );
    d.press("diary");
    d.press("Run now");
    second(&mut d);
    assert_eq!(d.file("/Users/me/diary.txt").unwrap(), b"hello\n");
    d.press("Edit");
    sees(&mut d, "echo hello >> diary.txt");
    d.press("Every day");
    d.press("Every few hours");
    d.tab_to(Widget::Number, "");
    d.key(key::UP);
    d.press("Save");
    sees(&mut d, "Every 2 hours");
    d.press("Turn off");
    sees(&mut d, "Turned off");
    d.later(3 * 3600);
    assert_eq!(d.file("/Users/me/diary.txt").unwrap(), b"hello\n", "it was off");
    d.press("Turn on");
    d.later(3 * 3600);
    assert_eq!(d.file("/Users/me/diary.txt").unwrap(), b"hello\nhello\n");
    d.press("Delete");
    d.press("Cancel");
    sees(&mut d, "diary");
    d.key(key::DELETE);
    d.key(key::ENTER);
    assert!(d.apps.jobs.engine().find_task(b"diary").is_none());
}

/// The form cannot change what the parts of the desktop do, only when they do it.
#[test]
fn our_own_tasks_keep_their_work() {
    let mut d = desk(App::Schedule);
    let about = |d: &Desk| {
        let engine = d.apps.jobs.engine();
        let task = &engine.tasks[engine.find_task(b"recycle-bin").unwrap()];
        let about = &task.about;
        (about.program.bytes().to_vec(), about.description.bytes().to_vec(), task.plan.when.kind)
    };
    let before = about(&d);
    d.press("recycle-bin");
    d.press("Edit");
    sees(&mut d, "A part of the desktop");
    d.press("Every day");
    d.press("Every month");
    d.press("Save");
    sees(&mut d, "of the month at");
    let after = about(&d);
    assert_eq!((&before.0, &before.1), (&after.0, &after.1));
    assert!(before.2 != after.2 && !before.1.is_empty());
}

/// Everything that the form can save, it can open again.
#[test]
fn every_timetable_comes_back_the_same() {
    let lines = [
        "once /sd 2026-12-24 /st 18:30",
        "minute /mo 45",
        "hourly /mo 5",
        "daily /st 23:59",
        "weekly /d sat,sun /st 09:05",
        "monthly /d 31 /st 00:00",
        "onstart",
    ];
    let mut d = desk(App::Schedule);
    for line in lines {
        commands(
            &mut d,
            &[&format!("schtasks /create /tn same /tr \"net start search\" /sc {line}")],
        );
        let when = |d: &Desk| {
            let engine = d.apps.jobs.engine();
            let task = &engine.tasks[engine.find_task(b"same").unwrap()];
            let w = task.plan.when;
            (w.kind, w.at, w.every_ms, w.second, w.days, task.about.options.bytes().to_vec())
        };
        let before = when(&d);
        d.press("same");
        d.press("Edit");
        d.press("Save");
        assert!(d.sees("What it runs"), "{line}: the form is still open");
        assert!(before == when(&d), "{line} has changed");
        commands(&mut d, &["schtasks /delete /f /tn same"]);
    }
}

#[test]
fn the_history_of_a_task_is_in_the_log() {
    let mut d = desk(App::Schedule);
    commands(&mut d, &["schtasks /create /tn wrong /tr \"cat nothing.txt\" /sc daily /st 23:00"]);
    d.press("wrong");
    d.press("Run now");
    second(&mut d);
    d.press("Log");
    second(&mut d);
    sees(&mut d, "cat: nothing.txt: There is no such file or folder.");
    assert!(is_open(&d, App::Log));
}

// ---- Start-up Programs ----

#[test]
fn start_up_programs_open_after_a_restart() {
    let mut d = desk(App::Startup);
    // The calculator with the mouse, the text editor with the keyboard.
    d.press("Calculator");
    d.press("Turn on");
    sees(&mut d, "Opens as number 1");
    // A button leaves the keys to the list.
    d.key(key::UP);
    d.key(key::ENTER);
    sees(&mut d, "Opens as number 2");
    d.press("Files");
    d.press("Turn on");
    d.press("Turn off");
    assert!(!d.sees("Opens as number 3"));
    d.press("Restart chos");
    d.press("Cancel");
    assert!(is_open(&d, App::Startup));
    d.press("Restart chos");
    d.key(key::ENTER);
    for _ in 0..5 {
        second(&mut d);
    }
    assert!(is_open(&d, App::Calculator) && is_open(&d, App::Editor));
    assert!(!is_open(&d, App::Files) && !is_open(&d, App::Startup));
}

#[test]
fn start_up_programs_says_when_nothing_will_open() {
    let mut d = desk(App::Startup);
    sees(&mut d, "Choose what opens by itself");
    commands(&mut d, &["sc config start-up start= demand"]);
    sees(&mut d, "Nothing will open by itself");
}

// ---- Users and Permissions ----

/// The row of an account in the file system's list, if it is there.
fn account(d: &Desk, name: &str) -> Option<usize> {
    d.apps.files.accounts.user(name.as_bytes())
}

#[test]
fn an_account_needs_a_proper_name() {
    let mut d = desk(App::Users);
    sees(&mut d, "There are no passwords");
    d.press("Add");
    assert_eq!(d.notice.bytes(), b"Type a name first.");
    d.type_text("Anna B");
    d.press("Add");
    assert!(d.notice.bytes().starts_with(b"A name has up to 32 of a to z"));
    assert!(account(&d, "Anna B").is_none());
}

#[test]
fn an_account_is_added_promoted_and_deleted() {
    let mut d = desk(App::Users);
    d.press("New account");
    d.type_text("anna");
    d.key(key::ENTER);
    sees(&mut d, "Ordinary account");
    assert!(account(&d, "anna").is_some());
    assert!(d.apps.files.find(ROOT, Id::TOP, b"/home/anna").is_ok());
    d.press("Make administrator");
    let admin = |d: &Desk| d.apps.files.accounts.is_admin(1001);
    assert!(admin(&d));
    d.press("Make ordinary");
    assert!(!admin(&d));
    // First not, then with the files.
    d.press("Delete");
    d.key(key::ESCAPE);
    assert!(account(&d, "anna").is_some());
    d.press("Delete");
    d.press("Delete files");
    assert!(account(&d, "anna").is_none());
    let files = &d.apps.files;
    assert!(files.find(ROOT, Id::TOP, b"/home/anna").is_err());
    // The other answer keeps the files, so nobody else can get that name by accident.
    commands(&mut d, &["useradd ben"]);
    d.press("ben");
    d.press("Delete");
    d.press("Keep files");
    assert!(account(&d, "ben").is_none());
    assert!(d.apps.files.find(ROOT, Id::TOP, b"/home/ben").is_ok());
    d.press("New account");
    d.type_text("ben");
    d.key(key::ENTER);
    assert!(account(&d, "ben").is_none());
    d.key(key::ESCAPE);
    // The one who sits here has to stay.
    d.press("me");
    d.press("Delete");
    assert!(!d.sees("Keep files"), "there is nothing to ask");
    assert!(account(&d, "me").is_some());
    let says = |d: &Desk| String::from_utf8(d.notice.bytes().to_vec()).unwrap();
    assert_eq!(says(&d), "You cannot remove the account that you are using.");
    d.press("Make ordinary");
    assert_eq!(says(&d), "At least one person has to stay an administrator.");
}

/// Nobody can sign in as the other administrator, so this cannot be undone.
#[test]
fn giving_up_the_own_rights_asks_first() {
    let mut d = desk(App::Users);
    commands(&mut d, &["useradd anna", "gpasswd -a anna admins"]);
    let admin = |d: &Desk| d.apps.files.accounts.is_admin(apps::ME.user);
    d.press("me");
    d.press("Make ordinary");
    sees(&mut d, "Make yourself an ordinary account?");
    d.key(key::ESCAPE);
    assert!(admin(&d));
    // The box in the list of groups does the same.
    d.press("Groups");
    let place = apps::part(&d, d.active, 41).area;
    d.click(common::centre(place));
    sees(&mut d, "Make yourself an ordinary account?");
    assert!(admin(&d));
    d.press("Cancel");
    assert!(admin(&d));
    d.press("Accounts");
    d.press("Make ordinary");
    d.press("Make ordinary");
    assert!(!admin(&d));
    sees(&mut d, "You are an ordinary account");
    sees(&mut d, "Ordinary account, you");
    // Somebody else goes without a question.
    let mut d = desk(App::Users);
    commands(&mut d, &["useradd anna", "gpasswd -a anna admins"]);
    d.press("anna");
    d.press("Make ordinary");
    sees(&mut d, "Ordinary account");
}

#[test]
fn groups_are_made_and_filled_with_the_keyboard() {
    let mut d = desk(App::Users);
    commands(&mut d, &["useradd anna"]);
    d.tab_to(Widget::Tab, "Accounts");
    d.key(key::RIGHT);
    d.tab_to(Widget::Field, "");
    d.type_text("family");
    d.key(key::ENTER);
    sees(&mut d, "Who is in family");
    sees(&mut d, "Nobody");
    d.tab_to(Widget::CheckBox, "");
    d.tab_to(Widget::CheckBox, "");
    d.type_text(" ");
    let accounts = &d.apps.files.accounts;
    let group = accounts.group(b"family").unwrap();
    assert!(accounts.is_in(accounts.user(b"me").unwrap(), group));
    commands(&mut d, &["gpasswd -a anna family"]);
    sees(&mut d, "me, anna");
    d.press("family");
    d.key(key::DELETE);
    d.key(key::ENTER);
    assert!(d.apps.files.accounts.group(b"family").is_none());
}

#[test]
fn who_may_use_a_file_is_shown_and_changed() {
    let mut d = desk(App::Users);
    commands(&mut d, &["useradd anna", "echo hi > /tmp/open.txt", "echo hi > shut.txt"]);
    d.press("Files");
    // A place by its name, and one that does not exist.
    let go = |d: &mut Desk, path: &str| {
        d.tab_to(Widget::Field, "");
        d.with(key::CTRL, u32::from(b'A'));
        d.type_text(path);
        d.key(key::ENTER);
    };
    go(&mut d, "/nowhere");
    assert_eq!(d.notice.bytes(), b"There is no such file or folder.");
    go(&mut d, "/tmp/open.txt");
    let mode = |d: &Desk, path: &str| {
        let files = &d.apps.files;
        let info = files.info(files.find(ROOT, Id::TOP, path.as_bytes()).unwrap()).unwrap();
        (info.mode & 0o777, info.owner, info.group)
    };
    assert_eq!(mode(&d, "/tmp/open.txt"), (0o644, 1000, 1000));
    sees(&mut d, "Only read");
    // What everyone else may do is the last row: first take reading away, then let them change.
    d.press("Everyone else");
    for _ in 0..9 {
        d.tab_to(Widget::CheckBox, "");
        if apps::focused(&d, d.active).id() == 66 {
            break;
        }
    }
    d.type_text(" ");
    assert_eq!(mode(&d, "/tmp/open.txt").0, 0o640);
    assert!(!d.sees("Only read"));
    // Anna owns it from now on, so the ticks are hers.
    d.tab_to(Widget::Choice, "me");
    d.key(key::DOWN);
    assert_eq!(mode(&d, "/tmp/open.txt"), (0o640, 1001, 1000));
    sees(&mut d, "Only the owner can change the ticks.");
    // Files in a home folder are out of reach for the others, whatever their own ticks say.
    go(&mut d, "C:\\Users\\me\\shut.txt");
    assert_eq!(mode(&d, "/Users/me/shut.txt").0, 0o644);
    sees(&mut d, "Nothing, because a folder above it is closed");
    commands(&mut d, &["chmod 755 ."]);
    assert!(!d.sees("Nothing, because a folder above it is closed"));
    sees(&mut d, "Only read");
}

/// What the page says is what really happens when that account tries it.
#[test]
fn what_the_page_says_is_true() {
    let mut d = desk(App::Users);
    commands(&mut d, &["useradd anna", "chmod 755 .", "echo hi > a.txt"]);
    for mode in ["600", "604", "606", "602", "640", "660"] {
        commands(&mut d, &[&format!("chmod {mode} a.txt")]);
        let anna = d.apps.files.accounts.who(account(&d, "anna").unwrap());
        let files = &mut d.apps.files;
        let id = files.find(anna, Id::TOP, b"/Users/me/a.txt").unwrap();
        let reads = files.read(anna, id, 0, &mut [0; 8]).is_ok();
        let writes = files.set_size(anna, id, 2).is_ok();
        d.press("Files");
        d.tab_to(Widget::Field, "");
        d.with(key::CTRL, u32::from(b'A'));
        d.type_text("a.txt");
        d.key(key::ENTER);
        let says = match (reads, writes) {
            (true, true) => "Read and change",
            (true, false) => "Only read",
            (false, true) => "Change, but not read",
            _ => "Nothing",
        };
        // Me and root may always do both, so only count Anna's row.
        let seen = script::all(d.look_at(), says).len();
        assert_eq!(seen, if reads && writes { 3 } else { 1 }, "{mode}: {says}");
    }
}

#[test]
fn a_file_is_chosen_from_a_list() {
    let mut d = desk(App::Users);
    commands(&mut d, &["echo hi > first.txt"]);
    d.press("Files");
    d.press("Choose file");
    d.press("Documents");
    d.press("Open");
    d.press("Cancel");
    sees(&mut d, "C:\\Users\\me");
    d.press("Choose file");
    d.press("first.txt");
    d.key(key::ENTER);
    sees(&mut d, "C:\\Users\\me\\first.txt");
    // Gone is gone, and the page says so.
    commands(&mut d, &["rm first.txt"]);
    sees(&mut d, "Choose a file or folder first.");
}

/// Somebody else's home may be closed while a folder in it is not. No path leads there, so this
/// list must not either.
#[test]
fn the_largest_files_are_only_those_that_can_be_reached() {
    let mut d = desk(App::Storage);
    commands(&mut d, &["useradd anna"]);
    let files = &mut d.apps.files;
    let anna = files.accounts.who(files.accounts.user(b"anna").unwrap());
    let home = files.find(ROOT, Id::TOP, b"/home/anna").unwrap();
    let open = files.create(anna, home, b"open", FOLDER).unwrap();
    let diary = files.create(anna, open, b"diary.txt", FILE).unwrap();
    files.write(anna, diary, 0, &[b'x'; 60_000]).unwrap();
    files.set_mode(anna, diary, 0o644).unwrap();
    files.set_mode(anna, open, 0o755).unwrap();
    d.press("Largest files");
    for (mode, seen) in [(0o755, true), (0o700, false), (0o755, true)] {
        d.apps.files.set_mode(anna, home, mode).unwrap();
        d.wait(10);
        assert_eq!(d.sees("diary.txt"), seen, "{mode:o}");
    }
}
