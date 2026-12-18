//! The programs about the system: Services, System Log and the others. What they do is checked
//! with the commands in the Terminal, and the other way round.

mod common;

use chos_desktop::apps::App;
use chos_desktop::control::Widget;
use chos_desktop::event::key;
use chos_desktop::jobs;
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
