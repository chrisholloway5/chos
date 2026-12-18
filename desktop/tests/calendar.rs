//! The calendar as people use it, its files, and reminders without a window.

mod common;

use chos_desktop::apps::{self, App, ME};
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::zones::CITIES;
use chos_shell::files::{FILE, Id};
use common::script::{self, Hand};
use common::{Desk, NOW, tell};

const FILE_PATH: &str = "/Users/me/Documents/Calendar.ics";

/// Lets the PC's clock say this many minutes after 06:10 on Friday 18 December 2026.
fn at(d: &mut Desk, minutes: i32) {
    let ms = d.ms + 10;
    d.send(Event::new(Kind::Tick, ms, NOW + minutes * 60, 60));
}

fn calendar() -> Desk {
    let mut d = Desk::new(1600, 900);
    at(&mut d, 0);
    d.open_app(App::Calendar);
    d
}

/// Adds an event with the form, at 07:00 today, with a reminder 15 minutes before.
fn add(d: &mut Desk, title: &str) {
    d.press("New event");
    d.type_text(title);
    assert!(tell(d).contains("drop-down: Hour, 07"));
    d.key(key::ENTER);
}

fn choose(d: &mut Desk, old: &str, new: &str) {
    d.press(old);
    d.press(new);
}

/// Puts a file in Documents and reads it with Calendar.
fn import(d: &mut Desk, name: &str, bytes: &[u8]) {
    let files = &mut d.apps.files;
    let folder = files.find(ME, Id::TOP, b"/Users/me/Documents").unwrap();
    let id = files.create(ME, folder, name.as_bytes(), FILE).unwrap();
    files.write(ME, id, 0, bytes).unwrap();
    apps::open_thing(d, id);
    let mut steps = 0;
    while apps::is_busy(d) {
        d.wait(1);
        steps += 1;
    }
    assert!(steps < 1500, "{steps}");
    assert_eq!(d.windows_of(App::Calendar), 1);
}

fn event(lines: &str) -> String {
    format!("BEGIN:VEVENT\r\n{lines}\r\nEND:VEVENT\r\n")
}

fn file(events: &str) -> Vec<u8> {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}END:VCALENDAR\r\n").into_bytes()
}

#[test]
fn the_keyboard_goes_from_day_to_day() {
    let mut d = calendar();
    let day = |d: &Desk| {
        let all = tell(d);
        let line = all.lines().find(|l| l.contains("row: ") && l.ends_with("chosen")).unwrap();
        line.trim().trim_start_matches("row: ").split(',').next().unwrap().to_owned()
    };
    assert_eq!(day(&d), "Friday 18 December 2026");
    assert!(tell(&d).contains("Friday 18 December 2026, today, chosen"));
    d.key(key::RIGHT);
    d.key(key::DOWN);
    assert_eq!(day(&d), "Saturday 26 December 2026");
    d.key(key::DOWN);
    assert_eq!(day(&d), "Saturday 2 January 2027");
    assert!(d.sees("January 2027"));
    d.key(key::HOME);
    assert_eq!(day(&d), "Monday 28 December 2026");
    d.key(key::END);
    assert_eq!(day(&d), "Sunday 3 January 2027");
    d.key(key::PAGE_UP);
    assert!(d.sees("December 2026"));
    d.type_text("t");
    assert_eq!(day(&d), "Friday 18 December 2026");
    // Into the day, and down its hours.
    d.key(key::ENTER);
    assert!(d.sees("Fri 18 Dec 2026"));
    assert_eq!(day(&d), "Fri 18 Dec 09:00");
    d.key(key::UP);
    assert_eq!(day(&d), "Fri 18 Dec 08:00");
    for _ in 0..30 {
        d.key(key::DOWN);
    }
    assert_eq!(day(&d), "Fri 18 Dec 23:00");
    d.type_text("w");
    assert!(d.sees("14 – 20 Dec 2026"));
    d.key(key::PAGE_DOWN);
    assert!(d.sees("21 – 27 Dec 2026"));
    d.key(key::ESCAPE);
    assert!(d.sees("December 2026"));
    // A press on a day of the month before does not move the days away under the mouse.
    d.press("1 Jan");
    assert!(d.sees("December 2026"));
    assert_eq!(day(&d), "Friday 1 January 2027");
    d.key(key::RIGHT);
    assert!(d.sees("January 2027"));
    assert_eq!(day(&d), "Saturday 2 January 2027");
}

#[test]
fn an_event_comes_with_its_reminder() {
    let mut d = calendar();
    d.press("New event");
    d.type_text("Dentist");
    d.key(key::TAB);
    d.type_text("Main Street 5");
    d.press("Save");
    assert!(d.sees("07:00 Dentist"));
    let words = "button: Dentist, Fri 18 Dec, 07:00 to 08:00, Main Street 5";
    assert!(tell(&d).contains(words), "{}", tell(&d));
    let slot = d.active;
    d.close(slot);
    at(&mut d, 34);
    assert_eq!(d.notes.count, 0);
    at(&mut d, 35);
    assert_eq!(d.notes.count, 1);
    assert!(d.sees("Dentist") && d.sees("Today at 07:00, Main Street 5"));
    at(&mut d, 36);
    at(&mut d, 24 * 60 + 35);
    assert_eq!(d.notes.count, 1, "it comes only once");
}

#[test]
fn a_weekly_event_can_lose_one_day() {
    let mut d = calendar();
    d.press("New event");
    d.type_text("Swimming");
    choose(&mut d, "Never", "Weekly");
    assert!(tell(&d).contains("check box: Fri, on, not available now"));
    d.press("Mon");
    d.press("Save");
    let count = |d: &Desk| tell(d).matches("button: Swimming").count();
    // Fridays from the 18th and Mondays from the 21st, until 10 January.
    assert_eq!(count(&d), 7);
    d.on(Hand::Click, "07:00 Swimming");
    assert!(d.sees("Weekly"));
    d.press("Delete");
    assert!(d.sees("Delete this event, or every time it comes?"));
    d.press("Only this one");
    assert_eq!(count(&d), 6);
    d.on(Hand::Click, "07:00 Swimming");
    d.press("Delete");
    d.press("Cancel");
    assert!(d.sees("Weekly"));
    d.press("Delete");
    d.press("All of them");
    assert_eq!(count(&d), 0);
    // On every one of its days, it reminds.
    add(&mut d, "Tea");
    d.on(Hand::Click, "07:00 Tea");
    choose(&mut d, "Never", "Daily");
    d.press("Save");
    for day in 0..5 {
        at(&mut d, day * 24 * 60 + 35);
    }
    assert_eq!(d.notes.count, 5);
}

#[test]
fn the_form_keeps_dates_possible() {
    let mut d = calendar();
    d.press("New event");
    d.press("18 Fri");
    d.key(key::END);
    d.key(key::ENTER);
    assert!(d.sees("31 Thu"));
    d.press("December");
    d.key(key::HOME);
    d.key(key::DOWN);
    d.key(key::ENTER);
    assert!(d.sees("28 Sat") && d.sees("February"), "28 February 2026 was a Saturday");
    d.press("Whole day");
    assert!(!tell(&d).contains("drop-down: Hour"));
    assert!(tell(&d).contains("number box: Length, 1 day, from 1 to 31"));
    choose(&mut d, "None", "At 09:00, 1 day before");
    choose(&mut d, "Never", "Monthly on the fourth Saturday");
    choose(&mut d, "For ever", "3 months, to 28 May 2026");
    d.press("Save");
    // It went to where the event is.
    assert!(d.sees("February 2026"));
    assert!(d.sees("No title"));
    d.key(key::PAGE_DOWN);
    assert!(tell(&d).contains("Saturday 28 March 2026, 1 event"));
    for _ in 0..3 {
        d.key(key::PAGE_DOWN);
    }
    assert!(d.sees("June 2026") && !d.sees("No title"));
}

#[test]
fn a_double_click_adds_an_event_at_that_hour() {
    let mut d = calendar();
    d.press("Week");
    let all = d.look_for(chos_desktop::control::Widget::Row);
    d.double_click(all);
    let what = tell(&d);
    assert!(what.contains("window: New event - Calendar"), "{what}");
    assert!(what.contains("drop-down: Day, 14 Mon"), "{what}");
    d.key(key::ESCAPE);
    assert!(tell(&d).contains("window: Calendar, in use"));
}

#[test]
fn a_full_day_says_how_many_there_are() {
    let mut d = calendar();
    for title in ["One", "Two", "Three", "Four"] {
        add(&mut d, title);
    }
    assert!(d.sees("07:00 One") && d.sees("3 more"));
    d.press("3 more");
    assert!(d.sees("Fri 18 Dec 2026"));
    for title in ["One", "Two", "Three", "Four"] {
        assert!(d.sees(title));
    }
    // The keyboard reaches all of them here.
    for _ in 0..4 {
        d.key(key::F6);
    }
    d.key(key::ENTER);
    let all = tell(&d);
    assert!(all.contains("window: Event - Calendar") && all.contains("text box: Title, Four"));
}

#[test]
fn events_go_to_a_file_and_back() {
    let mut d = calendar();
    d.press("Export");
    assert!(!d.sees("Cancel"), "there is nothing to write yet");
    d.press("New event");
    d.type_text("Lunch, with \u{e9}clairs; or not");
    choose(&mut d, "Never", "Daily");
    choose(&mut d, "For ever", "1 week, to 25 Dec 2026");
    d.press("Save");
    d.press("Export");
    d.press("Save");
    d.wait(10);
    d.wait(10);
    assert!(d.sees("Wrote 1 event to the file."));
    let text = String::from_utf8(d.file(FILE_PATH).unwrap()).unwrap();
    assert!(text.contains("SUMMARY:Lunch\\, with \u{e9}clairs\\; or not\r\n"), "{text}");
    assert!(text.contains("RRULE:FREQ=DAILY\r\n ;UNTIL=20261225T070000\r\n"), "{text}");
    assert!(text.ends_with("END:VEVENT\r\nEND:VCALENDAR\r\n"));
    // It is not there twice if it is read again.
    let file = d.file(FILE_PATH).unwrap();
    import(&mut d, "same.ics", &file);
    assert!(d.sees("Added 0 events") && d.sees("1 were here already."));
    // Another PC takes it.
    let mut other = calendar();
    import(&mut other, "new.ics", &file);
    assert!(other.sees("Added 1 event") && other.sees("Everything in the file is there."));
    assert!(tell(&other).contains("Friday 25 December 2026, 1 event"));
    assert!(!tell(&other).contains("Saturday 26 December 2026, 1 event"));
    // Writing over a file asks first.
    d.press("Export");
    d.press("Save");
    assert!(d.sees("There is a file with that name. Replace it?"));
    d.press("Cancel");
    d.press("Save");
    d.press("Replace");
    d.wait(10);
    d.wait(10);
    assert_eq!(d.file(FILE_PATH).unwrap().len(), file.len());
}

#[test]
fn one_day_of_a_series_can_be_moved() {
    let mut d = calendar();
    let events = event("UID:a\r\nSUMMARY:Class\r\nDTSTART:20261218T100000\r\nRRULE:FREQ=WEEKLY")
        + &event(
            "UID:a\r\nSUMMARY:Moved\r\nRECURRENCE-ID:20261225T100000\r\nDTSTART:20261224T100000",
        );
    import(&mut d, "a.ics", &file(&events));
    assert!(d.sees("Added 2 events"));
    let all = tell(&d);
    assert!(all.contains("Thursday 24 December 2026, 1 event"));
    assert!(!all.contains("Friday 25 December 2026, 1 event"));
    assert!(all.contains("Friday 1 January 2027, 1 event"));
}

/// Files are free to say first which day is different, and then what repeats.
#[test]
fn the_moved_day_may_come_first_in_the_file() {
    let mut d = calendar();
    let moved =
        "UID:a\r\nSUMMARY:Moved\r\nRECURRENCE-ID:20261225T100000\r\nDTSTART:20261224T100000";
    let off = "UID:a\r\nSTATUS:CANCELLED\r\nRECURRENCE-ID:20270101T100000\r\n\
               DTSTART:20270101T100000";
    let weekly = "UID:a\r\nSUMMARY:Class\r\nDTSTART:20261218T100000\r\nRRULE:FREQ=WEEKLY";
    let first = event(moved) + &event(off) + &event(weekly);
    import(&mut d, "a.ics", &file(&first));
    assert!(d.sees("Added 2 events") && d.sees("Everything in the file is there."));
    let right = |d: &Desk| {
        let all = tell(d);
        assert!(all.contains("Thursday 24 December 2026, 1 event"), "{all}");
        assert!(!all.contains("Friday 25 December 2026, 1 event"), "{all}");
        assert!(!all.contains("Friday 1 January 2027, 1 event"), "{all}");
        assert!(all.contains("Friday 8 January 2027, 1 event"), "{all}");
    };
    right(&d);
    // The other way round it comes to the same.
    let mut other = calendar();
    let last = event(weekly) + &event(off) + &event(moved);
    import(&mut other, "a.ics", &file(&last));
    assert!(other.sees("Added 2 events"));
    right(&other);
    import(&mut other, "b.ics", &file(&first));
    assert!(other.sees("Added 0 events"));
    right(&other);
}

#[test]
fn an_unknown_time_zone_of_the_pc_is_said() {
    let summer = file(&event("SUMMARY:Call\r\nDTSTART:20270701T100000Z"));
    let mut d = calendar();
    import(&mut d, "a.ics", &summer);
    // It takes more than one line, and all of them can be read.
    let all = script::read_out(d.look_at()).replace(" | ", " ");
    assert!(all.contains("Times may be an hour off: choose your city in Settings."), "{all}");
    let mut d = calendar();
    let city = CITIES.iter().position(|c| c.name.bytes() == b"Amsterdam").unwrap();
    d.habits.zone = city as u32 + 1;
    import(&mut d, "a.ics", &summer);
    assert!(d.sees("Everything in the file is there.") && !d.sees("an hour off"));
    d.press("Today");
    for _ in 0..7 {
        d.key(key::PAGE_DOWN);
    }
    assert!(d.sees("12:00 Call"), "ten o'clock in UTC is noon there in summer");
}

/// In the smallest window a day has no room for words, but it must not look empty.
#[test]
fn a_small_month_still_shows_where_the_events_are() {
    let mut d = calendar();
    let slot = d.active;
    let area = d.area(slot);
    d.drag((area.right() - 2, area.bottom() - 2), (area.x + 5, area.y + 5));
    let marks = |d: &mut Desk| {
        let colour = d.look.accent();
        let list = d.look_at();
        let shapes = &list.shapes[..list.count as usize];
        let is_dot = |a: [f32; 4]| a[2] - a[0] == 6.0 && a[3] - a[1] == 6.0;
        shapes.iter().filter(|s| s.colour == colour && is_dot(s.area)).count()
    };
    assert_eq!(marks(&mut d), 0);
    for (title, dots) in [("One", 1), ("Two", 2), ("Three", 3), ("Four", 3)] {
        add(&mut d, title);
        assert!(!d.sees("07:00"), "there is no room for it");
        assert_eq!(marks(&mut d), dots);
    }
}

#[test]
fn hostile_files_do_no_harm() {
    let mut d = calendar();
    import(&mut d, "a.ics", b"This is no calendar.");
    assert!(d.sees("This is not a calendar file."));
    import(&mut d, "b.ics", &vec![b'x'; 2 * 1024 * 1024 + 1]);
    assert!(d.sees("This file is too large for a calendar."));
    import(&mut d, "empty.ics", b"");
    assert!(d.sees("This is not a calendar file."));
    // Far more events than there is room for, all of them every day and as long as can be.
    let mut many = String::new();
    for i in 0..3000 {
        many += &event(&format!(
            "SUMMARY:{i}\r\nDTSTART:19700102T000000\r\nDURATION:P31D\r\nRRULE:FREQ=DAILY"
        ));
    }
    import(&mut d, "c.ics", &file(&many));
    assert!(d.sees("Added 200 events") && d.sees("2800 found no room."));
    assert!(tell(&d).contains("Friday 18 December 2026, 200 events, today"));
    d.press("New event");
    assert!(d.sees("There is no room for more events. Delete some first."));
    d.press("Week");
    assert!(d.sees("198 more"));
    d.press("Day");
    assert!(d.sees("196 more"));
    // The window closes while a file is read.
    import(&mut d, "d.txt", b"");
    let files = &mut d.apps.files;
    let folder = files.find(ME, Id::TOP, b"/Users/me/Documents").unwrap();
    let id = files.find(ME, folder, b"c.ics").unwrap();
    apps::open_thing(&mut d, id);
    d.wait(10);
    d.wait(10);
    let slot = (0..12).find(|&s| d.window(s).open != 0 && d.window(s).app == App::Calendar);
    d.close(slot.unwrap());
    let last = d.notes.get(0).unwrap().text;
    assert!(last.bytes().starts_with(b"Stopped early. "), "{last:?}", last = last.bytes());
}

fn fill_the_disk(d: &mut Desk) {
    let files = &mut d.apps.files;
    let home = files.find(ME, Id::TOP, b"/Users/me").unwrap();
    let id = files.create(ME, home, b"big", FILE).unwrap();
    let mut size = 1 << 27;
    while size > 0 {
        let now = files.info(id).unwrap().size as usize;
        if files.set_size(ME, id, now + size).is_err() {
            size /= 2;
        }
    }
}

#[test]
fn a_full_disk_is_said() {
    let mut d = calendar();
    add(&mut d, "Tea");
    fill_the_disk(&mut d);
    d.press("Export");
    d.press("Save");
    assert!(d.file(FILE_PATH).is_none());
    assert!(tell(&d).contains("text box: Name, Calendar.ics"), "the list of files stays open");
}

#[test]
fn a_full_disk_never_costs_the_old_file() {
    let mut d = calendar();
    import(&mut d, "before.ics", &file(&event("SUMMARY:Tea\r\nDTSTART:20261218T070000")));
    d.press("Export");
    d.press("Save");
    d.wait(10);
    d.wait(10);
    let old = d.file(FILE_PATH).unwrap();
    // So many that they need more room than the file has.
    let many = |i: u32| event(&format!("SUMMARY:Day {i}\r\nDTSTART:202612{:02}T0800", i + 1));
    let many: String = (0..30).map(|i| many(i).replace("T0800", "T080000")).collect();
    import(&mut d, "many.ics", &file(&many));
    fill_the_disk(&mut d);
    d.press("Export");
    d.press("Save");
    d.press("Replace");
    assert!(d.sees("The disk is full."));
    assert_eq!(d.file(FILE_PATH).unwrap(), old);
}

#[test]
fn after_a_long_sleep_old_reminders_stay_away() {
    for (minutes, came) in [(24 * 60, 1), (3 * 24 * 60, 0)] {
        let mut d = calendar();
        add(&mut d, "Tea");
        at(&mut d, minutes);
        assert_eq!(d.notes.count, came, "{minutes}");
    }
}

#[test]
fn without_a_clock_it_says_so() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Calendar);
    assert!(d.sees("January 2026"));
    assert!(tell(&d).contains("button: Today, not available now"));
}
