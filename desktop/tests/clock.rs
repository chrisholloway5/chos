//! Alarms, the timer and the stopwatch, as people use them, and what happens without a window.

mod common;

use chos_desktop::apps::App;
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::state::{NONE, WINDOWS};
use common::{Desk, NOW, tell};

/// Lets the PC's clock say this many seconds after [`NOW`], in this time zone.
fn at(d: &mut Desk, seconds: i32, zone: i32) {
    let ms = d.ms + 10;
    d.send(Event::new(Kind::Tick, ms, NOW + seconds, zone));
}

/// Opens the clock and makes an alarm for 07:00 that has this name and goes off on these days.
fn with_alarm(days: &[&str]) -> Desk {
    let mut d = Desk::new(1600, 900);
    // 06:10 on a Friday.
    at(&mut d, 0, 60);
    d.open_app(App::Clock);
    d.press("Alarms");
    d.press("New alarm");
    assert!(tell(&d).contains("drop-down: Hour, 07"));
    d.type_text("Up");
    for day in days {
        d.press(day);
    }
    d.press("Save");
    assert!(d.sees("07:00") && d.sees("Up"));
    d
}

fn count(d: &Desk) -> u32 {
    d.notes.count
}

#[test]
fn an_alarm_goes_off_once_without_a_window() {
    let mut d = with_alarm(&[]);
    assert!(tell(&d).contains("switch: Use the alarm at 07:00, on"));
    let slot = d.active;
    d.close(slot);
    at(&mut d, 48 * 60, 60);
    assert_eq!(count(&d), 0);
    at(&mut d, 50 * 60, 60);
    assert_eq!(count(&d), 1);
    assert!(d.sees("Alarm, 07:00") && d.sees("Up"));
    // Not again, neither in the next minute nor on the next day.
    at(&mut d, 51 * 60, 60);
    at(&mut d, 24 * 3600 + 50 * 60, 60);
    assert_eq!(count(&d), 1);
    d.open_app(App::Clock);
    assert!(tell(&d).contains("switch: Use the alarm at 07:00, off"));
}

#[test]
fn an_alarm_with_days_comes_again() {
    let mut d = with_alarm(&["Fri", "Sat"]);
    assert!(d.sees("Fri, Sat, in "));
    for day in 0..9 {
        at(&mut d, day * 24 * 3600 + 50 * 60, 60);
    }
    // Two Fridays and two Saturdays.
    assert_eq!(count(&d), 4);
}

#[test]
fn an_alarm_that_is_off_stays_silent_and_one_that_is_gone_too() {
    let mut d = with_alarm(&[]);
    d.press("On");
    at(&mut d, 50 * 60, 60);
    assert_eq!(count(&d), 0);
    let mut d = with_alarm(&["Fri"]);
    d.with(key::SHIFT, key::F6);
    assert!(tell(&d).contains("button: Delete the alarm at 07:00"));
    d.key(key::ENTER);
    assert!(!d.sees("07:00"));
    at(&mut d, 50 * 60, 60);
    assert_eq!(count(&d), 0);
}

#[test]
fn a_clock_that_jumps_loses_no_alarm_and_repeats_none_when_it_is_set_back() {
    // The PC slept through it.
    let mut d = with_alarm(&[]);
    at(&mut d, 5 * 3600, 60);
    assert_eq!(count(&d), 1);
    // Summer time starts, and 07:00 never was on the clock.
    let mut d = with_alarm(&[]);
    at(&mut d, 45 * 60, 120);
    assert_eq!(count(&d), 1);
    // The time goes back by ten minutes just before.
    let mut d = with_alarm(&[]);
    at(&mut d, 49 * 60, 60);
    at(&mut d, 39 * 60, 60);
    assert_eq!(count(&d), 0);
    at(&mut d, 50 * 60, 60);
    assert_eq!(count(&d), 1);
    // Nobody knows the time for a while.
    let mut d = with_alarm(&[]);
    let ms = d.ms + 10;
    d.send(Event::new(Kind::Tick, ms, 0, 60));
    at(&mut d, 60 * 60, 60);
    assert_eq!(count(&d), 0);
}

#[test]
fn do_not_disturb_is_said_where_it_matters() {
    let mut d = with_alarm(&[]);
    d.habits.quiet = 1;
    assert!(d.sees("Do not disturb is on"));
    at(&mut d, 50 * 60, 60);
    assert_eq!(count(&d), 1);
    assert!(!d.sees("Alarm, 07:00"));
}

#[test]
fn there_is_room_for_twelve_alarms_and_cities() {
    let mut d = Desk::new(1600, 1100);
    d.open_app(App::Clock);
    for i in 0..13 {
        d.press("Add a city");
        for _ in 0..=i {
            d.key(key::DOWN);
        }
        d.key(key::ENTER);
    }
    assert_eq!(tell(&d).matches("button: Remove ").count(), 12);
    assert!(tell(&d).contains("button: Add a city, not available now"));
    d.press("Alarms");
    for _ in 0..13 {
        d.press("New alarm");
        d.key(key::ENTER);
    }
    assert_eq!(tell(&d).matches("button: Delete the alarm").count(), 12);
    // Changing the last one changes nothing else.
    for _ in 0..2 {
        d.with(key::SHIFT, key::F6);
    }
    d.key(key::ENTER);
    d.type_text("last");
    d.key(key::ENTER);
    assert_eq!(tell(&d).matches("last").count(), 1);
}

#[test]
fn the_timer_pauses_and_ends_without_a_window() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Clock);
    d.press("Timer");
    // Nothing to count down yet.
    assert!(tell(&d).contains("button: Start, not available now"));
    d.press("3 min");
    d.press("Start");
    d.wait(62_000);
    d.press("Pause");
    assert!(d.sees("1:58"));
    d.wait(600_000);
    assert!(d.sees("1:58"));
    d.press("Go on");
    d.task_click(App::Clock);
    let slot = (0..WINDOWS as u32).find(|&s| d.window(s).open != 0).unwrap();
    d.close(slot);
    assert_eq!(d.active, NONE);
    d.wait(115_000);
    assert_eq!(count(&d), 0);
    d.wait(5_000);
    assert_eq!(count(&d), 1);
    assert!(d.sees("Time is up: 3 minutes."));
    d.wait(300_000);
    assert_eq!(count(&d), 1);
}

#[test]
fn the_stopwatch_counts_while_nobody_looks() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Clock);
    d.press("Stopwatch");
    d.key(key::ESCAPE);
    d.type_text(" ");
    d.wait(1230);
    d.type_text("l");
    d.close(slot);
    d.wait(60_000);
    d.open_app(App::Clock);
    d.type_text("l ");
    assert!(d.sees("1:01.23"));
    assert!(d.sees("Lap 1: 0:01.23, in all 0:01.23"));
    assert!(d.sees("Lap 2: 1:00.00, in all 1:01.23"));
    d.wait(5000);
    assert!(d.sees("1:01.23"));
    // It goes on from there.
    d.type_text(" ");
    d.wait(1000);
    d.type_text("l");
    assert!(d.sees("Lap 3: 0:01.00, in all 1:02.23"));
    // Only so many laps fit.
    d.type_text(&"l".repeat(60));
    assert!(d.sees("Lap 50: ") && !d.sees("Lap 51: "));
    assert!(tell(&d).contains("button: Lap, not available now"));
    d.type_text("r");
    assert!(d.sees("0:00.00") && !d.sees("Lap 1: "));
}

/// Nothing is drawn while nothing moves.
#[test]
fn a_clock_that_nobody_sees_costs_nothing() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Clock);
    d.press("Stopwatch");
    d.key(key::ESCAPE);
    d.type_text(" ");
    let quiet = |d: &mut Desk| {
        d.changed = 0;
        d.wait(40);
        d.changed == 0
    };
    assert!(!quiet(&mut d));
    d.minimise(slot);
    d.wait(1000);
    assert!(quiet(&mut d));
}

#[test]
fn the_large_time_follows_am_and_pm() {
    let mut d = Desk::new(1600, 900);
    at(&mut d, 7 * 3600 - 47, 60);
    d.open_app(App::Clock);
    assert!(d.sees("13:10:05"));
    d.habits.half_days = 1;
    assert!(d.sees("1:10:05 pm") && !d.sees("13:10"));
}
