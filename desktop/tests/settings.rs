//! Settings, the Settings Editor, and the file that holds what they say.

mod common;

use chos_desktop::apps::App;
use chos_desktop::control::Widget;
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::prefs::{self, COUNT, Pref};
use chos_desktop::state::{NONE, Popup, WINDOWS};
use common::{Desk, centre};

const FILE: &str = "/home/me/.config/settings.txt";

fn file(d: &Desk) -> String {
    String::from_utf8(d.file(FILE).unwrap_or_default()).unwrap()
}

fn values(d: &Desk) -> Vec<i32> {
    Pref::ALL.iter().map(|pref| pref.get(d)).collect()
}

fn normal() -> Vec<i32> {
    Pref::ALL.iter().map(|pref| pref.normal()).collect()
}

/// Writes to the settings file in the Terminal, like anybody could.
fn write(d: &mut Desk, command: &str) {
    let there = (0..WINDOWS as u32).find(|&w| d.shows(w) && d.window(w).app == App::Terminal);
    match there {
        Some(slot) => d.focus(slot),
        None => drop(d.open_app(App::Terminal)),
    }
    d.enter(command);
}

#[test]
fn a_fresh_desktop_is_normal_and_has_no_file() {
    let d = Desk::new(1600, 900);
    assert_eq!(values(&d), normal());
    assert!(prefs::is_all_normal(&d) && !prefs::can_undo(&d));
    assert_eq!(d.file(FILE), None);
}

#[test]
fn whatever_changes_a_setting_the_file_follows() {
    let mut d = Desk::new(1600, 900);
    // The button on the taskbar knows nothing about the file.
    d.click(centre(d.theme_button()));
    assert!(file(&d).contains("\ntheme = dark\n"), "{}", file(&d));
    d.open_app(App::Settings);
    d.press("125%");
    let text = file(&d);
    assert!(text.contains("\nsize = 125%\n") && text.contains("\nam-and-pm = off\n"));
    assert_eq!(text.lines().filter(|line| line.contains(" = ")).count(), COUNT);
    assert!(text.starts_with("# "));
}

#[test]
fn a_changed_file_takes_effect_at_once() {
    let mut d = Desk::new(1600, 900);
    write(&mut d, "mkdir .config");
    write(&mut d, "echo 'theme = dark' > .config/settings.txt");
    assert_eq!(d.look.dark, 1);
    // Other things on the way: capitals, spaces, notes, and a unit or none.
    write(&mut d, "echo '  Accent=LAGOON ' >> .config/settings.txt");
    write(&mut d, "echo '# mine' >> .config/settings.txt");
    write(&mut d, "echo 'double-click-ms = 700' >> .config/settings.txt");
    write(&mut d, "echo 'time-zone = utc+05:30' >> .config/settings.txt");
    assert_eq!((d.look.accent, d.habits.double_ms, d.habits.zone), (1, 700, 102));
    d.wait(10);
    assert!(d.sees("10:40"), "05:10 UTC is 10:40 there");
    assert!(file(&d).contains("# mine\n"), "notes stay");
    // Each is in there once, although some were written twice.
    write(&mut d, "echo 'theme = light' >> .config/settings.txt");
    assert_eq!(d.look.dark, 0, "the last one counts");
    d.click(centre(d.theme_button()));
    let text = file(&d);
    assert_eq!(text.matches("theme = ").count(), 1, "{text}");
    assert_eq!(text.matches("# mine").count(), 1, "{text}");
}

#[test]
fn nonsense_in_the_file_is_passed_over_and_said_so() {
    let mut d = Desk::new(1600, 900);
    d.click(centre(d.theme_button()));
    let before = values(&d);
    let lines = file(&d).lines().count();
    for wrong in ["theme = sideways", "speed = 9", "wheel-speed = 9000", "size", "= dark"] {
        write(&mut d, &format!("echo '{wrong}' >> .config/settings.txt"));
        assert_eq!(values(&d), before, "{wrong}");
    }
    d.open_app(App::Options);
    assert!(d.sees(&format!("Line {} of the file makes no sense", lines + 1)));
    // What was typed stays there to be put right, until a setting changes. Then the line that
    // the message is about is another one, or none at all.
    assert!(file(&d).contains("theme = sideways\n"));
    let on = d.look.dark;
    d.click(centre(d.theme_button()));
    d.click(centre(d.theme_button()));
    assert_eq!(d.look.dark, on);
    let text = file(&d);
    assert!(!text.contains("sideways") && text.contains("speed = 9\n"), "{text}");
    let at = text.lines().position(|line| line == "speed = 9").unwrap() + 1;
    assert!(d.sees(&format!("Line {at} of the file makes no sense")));
    write(&mut d, "echo 'wheel-speed = 9000' > .config/settings.txt");
    d.click(centre(d.theme_button()));
    d.click(centre(d.theme_button()));
    d.open_app(App::Options);
    assert!(!d.sees("makes no sense"), "{}", file(&d));
    // A file that is too long to be ours is neither read nor written.
    write(&mut d, "echo 'theme = light' > .config/settings.txt");
    assert_eq!(d.look.dark, 0);
    for _ in 0..7 {
        write(&mut d, "cat .config/settings.txt .config/settings.txt > more.txt");
        write(&mut d, "cat more.txt more.txt > .config/settings.txt");
    }
    while chos_desktop::apps::is_busy(&d) {
        d.wait(10);
    }
    let long = d.file(FILE).unwrap();
    assert!(long.len() > 4096);
    d.click(centre(d.theme_button()));
    assert_eq!(d.file(FILE).unwrap(), long);
    d.open_app(App::Options);
    assert!(d.sees("The file is longer than 4 KB"));
}

#[test]
fn a_file_that_cannot_be_made_is_reported() {
    let mut d = Desk::new(1600, 900);
    // A folder with the name of the file is in the way.
    write(&mut d, "mkdir -p .config/settings.txt");
    d.click(centre(d.theme_button()));
    assert_eq!(d.look.dark, 1, "the setting itself still works");
    d.open_app(App::Options);
    assert!(d.sees("The settings cannot be saved"));
    write(&mut d, "rmdir .config/settings.txt");
    d.click(centre(d.theme_button()));
    assert!(file(&d).contains("theme = light"));
}

#[test]
fn a_file_that_cannot_be_read_is_left_alone() {
    let mut d = Desk::new(1600, 900);
    write(&mut d, "mkdir -p .config");
    write(&mut d, "echo '# my own line' > .config/settings.txt");
    write(&mut d, "chmod 200 .config/settings.txt");
    d.click(centre(d.theme_button()));
    assert_eq!(d.look.dark, 1, "the setting itself still works");
    d.open_app(App::Options);
    assert!(d.sees("The settings cannot be saved"));
    write(&mut d, "chmod 600 .config/settings.txt");
    assert!(file(&d).contains("# my own line"), "{}", file(&d));
}

#[test]
fn every_change_can_be_undone() {
    let mut d = Desk::new(1600, 900);
    let mut history = vec![values(&d)];
    // Every setting gets every value it can have.
    for pref in Pref::ALL {
        let [low, high, step] = pref.range();
        for value in (low..=high).step_by(step as usize).take(3) {
            pref.set(&mut d, value);
            d.wait(1);
            if *history.last().unwrap() != values(&d) {
                history.push(values(&d));
            }
        }
    }
    assert!(history.len() > 30);
    let last = history.pop().unwrap();
    assert_eq!(last, values(&d));
    while let Some(before) = history.pop() {
        assert!(prefs::can_undo(&d));
        prefs::undo(&mut d);
        d.wait(1);
        assert_eq!(values(&d), before);
    }
    assert!(!prefs::can_undo(&d));
    assert!(file(&d).contains("theme = light"), "the file went back as well");
}

#[test]
fn the_editor_finds_changes_and_puts_back() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Options);
    assert!(d.sees("17 of 17 settings") && d.sees("Nothing was changed yet"));
    // By its name, by what it does, and by its name in the file.
    for (text, wanted) in
        [("contrast", "Strong contrast"), ("PHONE", "Turn the wheel the other way")]
    {
        d.type_text(text);
        assert!(d.sees(wanted) && d.sees("1 of 17 settings"), "{text}");
        d.key(key::ESCAPE);
    }
    d.type_text("no such thing");
    assert!(d.sees("No setting has this in it") && d.sees("0 of 17 settings"));
    d.key(key::ESCAPE);
    d.type_text("am-and");
    d.click(d.look_for(Widget::Switch));
    assert!(d.sees("6:10 am"));
    assert!(d.sees("Kept in C:\\Users\\me\\.config\\settings.txt"));
    d.press("Put back");
    assert!(d.sees("06:10") && !d.sees("Put back"));
    d.press("Undo");
    assert!(d.sees("6:10 am"));
    d.press("Undo");
    assert!(d.sees("06:10"));
    // All of them at once, and back again.
    d.look.dark = 1;
    d.wait(1);
    d.look.accent = 3;
    d.wait(1);
    let changed = values(&d);
    d.press("All back to normal");
    assert_eq!(values(&d), normal());
    d.with(key::CTRL, b'Z' as u32);
    assert_eq!(values(&d), changed);
    d.press("Open the file");
    assert_eq!(d.window(d.active).app, App::Editor);
    assert!(d.sees("accent = amber"));
    assert!(d.window(slot).open != 0);
}

#[test]
fn the_editor_works_with_the_keyboard_alone() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Options);
    d.type_text("typing mark");
    d.key(key::TAB);
    d.type_text(" ");
    assert_eq!(d.habits.still, 1);
    // Back goes past the buttons, which can be used now.
    d.key(key::TAB);
    d.key(key::ENTER);
    assert_eq!(d.habits.still, 0, "that was the button that puts it back");
    assert_eq!(chos_desktop::apps::focused(&d, slot).widget, Widget::Switch);
    d.key(key::ESCAPE);
    d.key(key::ESCAPE);
    d.type_text("double");
    d.with(key::CTRL, b'A' as u32);
    d.with(key::CTRL, b'C' as u32);
    assert_eq!(d.apps.clipboard.text(), b"double");
}

#[test]
fn settings_that_change_how_the_mouse_works() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Options);
    let far = |d: &mut Desk| {
        d.window_mut(slot).scroll = 300;
        d.wheel(1);
        d.window(slot).scroll - 300
    };
    d.go(centre(d.body(slot)));
    assert_eq!(far(&mut d), 96);
    d.habits.wheel_speed = 200;
    assert_eq!(far(&mut d), 192);
    d.habits.wheel_back = 1;
    assert_eq!(far(&mut d), -192);

    d.habits.swap_buttons = 1;
    let desktop = (1500, 400);
    d.click(desktop);
    assert_eq!(d.popup, Popup::Menu, "the left button has the menu now");
    d.key(key::ESCAPE);
    let start = centre(d.bar_button(0));
    d.right_click(start);
    assert_eq!(d.popup, Popup::Start);
    d.habits.swap_buttons = 0;
}

#[test]
fn less_movement_stops_the_typing_mark() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Editor);
    let seen = |d: &mut Desk| {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..30 {
            d.wait(100);
            seen.insert((d.caret_on(), d.look_at().count));
        }
        seen.len()
    };
    assert_eq!(seen(&mut d), 2);
    d.habits.still = 1;
    assert_eq!(seen(&mut d), 1);
}

#[test]
fn names_of_files_can_stay_out_of_the_start_menu() {
    let mut d = Desk::new(1600, 900);
    d.key(key::SUPER);
    d.type_text("docu");
    assert!(d.sees("Documents"));
    d.key(key::ESCAPE);
    d.habits.hide_files = 1;
    d.key(key::SUPER);
    d.type_text("docu");
    assert!(!d.sees("Documents") && d.found_count == 0);
}

#[test]
fn a_larger_pointer_is_larger() {
    let mut d = Desk::new(1600, 900);
    d.go((800, 300));
    let size = |d: &mut Desk| {
        let list = d.look_at();
        let [left, _, right, _] = list.shapes[list.count as usize - 1].area;
        right - left
    };
    let small = size(&mut d);
    d.habits.pointer = 2;
    assert!(size(&mut d) > 1.8 * small);
}

#[test]
fn privacy_forgets_what_was_copied_and_kept() {
    let mut d = Desk::new(1600, 900);
    d.apps.clipboard.set(b"a secret word");
    d.notify(App::Files, b"News", b"Something");
    d.open_app(App::Settings);
    d.press("Privacy");
    assert!(d.sees("13 bytes of text") && d.sees("1 in the list"));
    d.press("Forget it");
    d.press("Clear the list");
    assert!(d.sees("Nothing") && d.sees("0 in the list"));
    assert!(!d.bytes().windows(8).any(|part| part == b"a secret"), "it is wiped");
}

#[test]
fn accounts_shows_the_home_folder() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Settings);
    d.press("Accounts");
    assert!(d.sees("C:\\Users\\me"));
    d.press("Show it");
    assert_eq!(d.window(d.active).app, App::Files);
    assert!(d.sees("Documents"));
}

/// Only icons stand at the side of a small window, and they say what they are.
#[test]
fn a_small_window_names_the_page_above_it() {
    let mut d = Desk::new(700, 600);
    let slot = d.open_app(App::Settings);
    assert!(d.area(slot).w < 720);
    assert!(d.sees("Personalise") && !d.sees("Accessibility"));
    let body = d.body(slot);
    d.go((body.x + 28, body.y + 18 + 7 * 36 + 10));
    assert!(d.sees("Accessibility"));
    d.down();
    d.up();
    d.go((body.x + 300, body.y + 100));
    assert!(d.sees("Accessibility") && d.sees("Strong contrast"));
}

/// The values stay within their limits, whatever the machine outside says.
#[test]
fn a_chosen_time_zone_beats_that_of_the_machine() {
    let mut d = Desk::new(1600, 900);
    d.wait(10);
    assert!(d.sees("06:10"));
    Pref::Zone.set(&mut d, 80);
    d.wait(10);
    assert!(d.sees("17:10"), "UTC-12:00");
    d.send(Event::new(Kind::Tick, 100, common::NOW, 60 * 9));
    assert!(d.sees("17:10"));
    // A city has summer time, which comes by itself.
    write(&mut d, "echo 'time-zone = New York' > .config/settings.txt");
    const WEEK: i32 = 7 * 24 * 60 * 60;
    for (weeks, clock) in [(0, "00:10"), (20, "01:10")] {
        d.send(Event::new(Kind::Tick, 200, common::NOW + weeks * WEEK, 60 * 9));
        assert!(d.sees(clock), "{weeks}");
    }
    Pref::Accent.set(&mut d, 2);
    d.wait(10);
    assert!(file(&d).contains("time-zone = New York\n"));
    assert_eq!(d.icon, NONE);
}
