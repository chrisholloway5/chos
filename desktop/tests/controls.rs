//! The parts that all programs share, each used by mouse and by keyboard.

mod common;

use chos_desktop::apps::{self, App};
use chos_desktop::control::{Part, Ui, Widget};
use chos_desktop::event::key;
use chos_desktop::geom::Rect;
use chos_desktop::list::Form;
use chos_desktop::place::Action;
use chos_desktop::state::{NONE, Popup, Spot};
use common::{Desk, Hand, centre};

/// Settings, with one of its tabs open.
fn settings(tab: &str) -> (Desk, u32) {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Settings);
    d.press(tab);
    (d, slot)
}

/// The first part of a kind in a window.
fn part(d: &Desk, slot: u32, kind: Widget) -> Part {
    let at = d.look_for(kind);
    apps::part_at(d, slot, at.0, at.1)
}

/// Presses Tab until the keyboard is on a part of this kind.
fn tab_to(d: &mut Desk, slot: u32, kind: Widget) {
    for _ in 0..40 {
        d.key(key::TAB);
        if apps::focused(d, slot).widget == kind {
            return;
        }
    }
    panic!("the Tab key never gets to {kind:?}");
}

fn choose(d: &mut Desk, action: Action) {
    let number = (0..d.menu_count()).find(|&i| d.menu_item(i) == action);
    let number = number.unwrap_or_else(|| panic!("{action:?} is not in the menu"));
    d.click(centre(d.menu_row(number)));
}

#[test]
fn tabs_open_with_the_mouse_and_the_arrow_keys() {
    let (mut d, _) = settings("Notifications");
    assert!(d.sees("Time on the screen") && !d.sees("Accent colour"));
    // The keyboard is now on the tab.
    d.key(key::RIGHT);
    assert!(d.sees("Your folder"));
    d.key(key::DOWN);
    assert!(d.sees("No programs open together with chos."));
    for _ in 0..9 {
        d.key(key::RIGHT);
    }
    assert!(d.sees("Version 0.1"), "there is nothing after the last");
    for page in ["Find files", "Less movement", "When you shut", "Your folder", "Show not"] {
        d.key(key::LEFT);
        assert!(d.sees(page), "{page}");
    }
    for page in ["Time zone", "Swap the mouse", "points. It is", "Accent colour", "Accent colour"] {
        d.key(key::UP);
        assert!(d.sees(page), "{page}");
    }
}

#[test]
fn switches_and_check_boxes_turn_on_and_off() {
    let (mut d, slot) = settings("Notifications");
    let at = d.look_for(Widget::Switch);
    d.click(at);
    assert_eq!(d.habits.quiet, 1);
    d.click(at);
    assert_eq!(d.habits.quiet, 0);
    // The space bar and Enter do the same.
    d.type_text(" ");
    assert_eq!(d.habits.quiet, 1);
    d.key(key::ENTER);
    assert_eq!(d.habits.quiet, 0);
    // Letting go somewhere else changes nothing.
    d.drag(at, (at.0, at.1 + 200));
    assert_eq!(d.habits.quiet, 0);

    d.press("Time and language");
    assert!(d.sees("06:10"));
    tab_to(&mut d, slot, Widget::CheckBox);
    d.type_text(" ");
    assert_eq!(d.habits.half_days, 1);
    assert!(d.sees("6:10 am"));
    d.click(d.look_for(Widget::CheckBox));
    assert!(d.sees("06:10"));
}

#[test]
fn a_slider_follows_the_mouse_and_the_keys() {
    let (mut d, slot) = settings("Mouse and keyboard");
    let area = part(&d, slot, Widget::Slider).area;
    let middle = area.y + area.h / 2;
    d.go((area.x + 3, middle));
    d.down();
    assert_eq!(d.habits.double_ms, 200, "it goes there at once");
    d.go((area.right() + 300, middle + 100));
    assert_eq!(d.habits.double_ms, 900, "also when the pointer leaves it");
    d.go((area.x + area.w / 2, middle));
    assert_eq!(d.habits.double_ms, 550);
    d.up();
    d.go((area.x, middle));
    assert_eq!(d.habits.double_ms, 550);
    for (code, expected) in [
        (key::RIGHT, 600),
        (key::UP, 650),
        (key::LEFT, 600),
        (key::DOWN, 550),
        (key::PAGE_UP, 800),
        (key::PAGE_UP, 900),
        (key::HOME, 200),
        (key::LEFT, 200),
        (key::END, 900),
    ] {
        d.key(code);
        assert_eq!(d.habits.double_ms, expected);
    }
}

#[test]
fn the_time_for_a_double_click_is_used() {
    let (mut d, _) = settings("Mouse and keyboard");
    for (ms, pause, answer) in [
        (500, 300, "That was a double click"),
        (200, 300, "That was a single click"),
        (900, 800, "That was a double click"),
    ] {
        d.habits.double_ms = ms;
        let at = d.look_for(Widget::Button);
        d.go(at);
        for _ in 0..2 {
            d.down();
            d.up();
            d.wait(pause);
        }
        assert!(d.sees(answer), "{ms} {pause}");
        // After a while the program wakes up and clears the answer. Nothing else happened.
        d.wait(1000);
        assert!(d.sees(answer));
        d.wait(1100);
        assert!(!d.sees(answer));
        d.wait(1000);
    }
}

#[test]
fn a_number_box_has_two_ends() {
    let (mut d, slot) = settings("Notifications");
    let area = part(&d, slot, Widget::Number).area;
    let middle = area.y + area.h / 2;
    d.click((area.x + 5, middle));
    assert_eq!(d.habits.toast_seconds, 4);
    d.click((area.right() - 5, middle));
    d.click((area.right() - 5, middle));
    assert_eq!(d.habits.toast_seconds, 6);
    d.click((area.x + area.w / 2, middle));
    assert_eq!(d.habits.toast_seconds, 6, "the number itself is not a button");
    d.key(key::UP);
    assert!(d.sees("7 seconds"));
    for _ in 0..40 {
        d.key(key::DOWN);
    }
    assert!(d.sees("2 seconds"));
}

#[test]
fn a_drop_down_opens_a_list() {
    let (mut d, slot) = settings("Time and language");
    let before = d.habits.date_form;
    let box_at = d.look_for(Widget::Choice);
    d.click(box_at);
    assert_eq!((d.popup, d.list_count()), (Popup::List, 3));
    assert!(d.sees("Fri 18 Dec") && d.sees("18/12/2026") && d.sees("2026-12-18"));
    d.click(centre(d.list_row(2)));
    assert_eq!((d.popup, d.habits.date_form), (Popup::None, 2));
    d.click(box_at);
    d.click((5, 5));
    assert_eq!((d.popup, d.habits.date_form), (Popup::None, 2), "nothing was chosen");

    // With the keyboard: the arrows change it, and Enter opens the list.
    d.click(d.title_middle(slot));
    // It goes on from here to the time zone, and then round to this one again.
    tab_to(&mut d, slot, Widget::Choice);
    tab_to(&mut d, slot, Widget::Choice);
    d.key(key::UP);
    assert_eq!(d.habits.date_form, 1);
    d.key(key::ENTER);
    assert_eq!((d.popup, d.choice), (Popup::List, 1));
    d.key(key::UP);
    d.key(key::ENTER);
    assert_eq!((d.popup, d.habits.date_form), (Popup::None, 0));
    d.key(key::ENTER);
    d.key(key::DOWN);
    d.key(key::ESCAPE);
    assert_eq!((d.popup, d.habits.date_form), (Popup::None, before));
}

#[test]
fn a_table_sorts_by_any_column() {
    let mut d = Desk::new(1600, 900);
    for app in [App::Calculator, App::Terminal, App::Editor] {
        d.open_app(app);
    }
    let slot = d.open_app(App::Tasks);
    let names = |d: &mut Desk| {
        let wanted = ["Calculator", "Terminal", "Untitled - Text Editor", "Task Manager"];
        let body = d.body(slot);
        let mut found: Vec<(i32, usize)> = (0..wanted.len())
            .filter_map(|i| {
                // The words are also on title bars and the taskbar.
                let rows = common::script::all(d.look_at(), wanted[i]);
                let row = rows.into_iter().find(|&(x, y)| body.contains(x, y))?;
                Some((row.1, i))
            })
            .collect();
        found.sort();
        found.into_iter().map(|(_, i)| i).collect::<Vec<_>>()
    };
    d.press("Window");
    let sorted = names(&mut d);
    assert_eq!(sorted.len(), 4, "every window has a row");
    d.press("Window");
    let turned = names(&mut d);
    assert_eq!(turned, sorted.iter().rev().copied().collect::<Vec<_>>());
    // The selection stays with its task, whatever its row is.
    d.press("Calculator");
    d.press("Window");
    assert_eq!(names(&mut d), sorted);
    d.key(key::DELETE);
    assert_eq!(d.windows_of(App::Calculator), 0);
    // And with the keyboard.
    tab_to(&mut d, slot, Widget::Heading);
    d.key(key::ENTER);
    assert_eq!(names(&mut d).len(), 3);
}

#[test]
fn notifications_show_up_and_stay_in_a_list() {
    let (mut d, _) = settings("Notifications");
    d.press("Send one");
    assert!(d.sees("This is a notification"));
    assert_eq!((d.notes.count, d.notes.unread), (1, 1));
    d.wait(4000);
    assert!(d.sees("This is a notification"));
    d.wait(1200);
    assert!(!d.sees("This is a notification"), "it goes after 5 seconds");
    // Quiet: only in the list.
    d.click(d.look_for(Widget::Switch));
    d.press("Send one");
    assert!(!d.sees("This is a notification"));
    d.click(centre(d.clock()));
    assert_eq!((d.popup, d.notes.count, d.notes.unread), (Popup::Notes, 2, 0));
    assert!(d.sees("This is a notification"));
    assert!(d.sees("Friday 18 December 2026"), "the calendar day");
    // Opening one opens its program, and takes it off the list.
    d.with(key::SUPER, b'D' as u32);
    d.click(centre(d.clock()));
    d.click(centre(d.note_row(0)));
    assert_eq!((d.popup, d.notes.count), (Popup::None, 1));
    assert_eq!(d.window(d.active).app, App::Settings);
    // With the keyboard, and the switch there is the same one.
    d.with(key::SUPER, b'N' as u32);
    assert_eq!(d.popup, Popup::Notes);
    d.press("Clear all");
    assert_eq!(d.notes.count, 0);
    assert!(d.sees("No notifications"));
    d.click(centre(d.notes_quiet()));
    assert_eq!((d.popup, d.habits.quiet), (Popup::Notes, 0));
    d.click(centre(d.clock()));
    assert_eq!(d.popup, Popup::None);
}

#[test]
fn the_oldest_notification_makes_room() {
    let mut d = Desk::new(1600, 900);
    for i in 0..40 {
        d.notify(App::About, format!("Number {i}").as_bytes(), b"");
        d.check().unwrap();
    }
    assert_eq!(d.notes.count, 16);
    d.click(centre(d.clock()));
    assert!(d.sees("Number 39") && !d.sees("Number 23"));
    d.go(centre(d.note_row(0)));
    for _ in 0..40 {
        d.wheel(1);
    }
    assert!(d.sees("Number 24"));
}

#[test]
fn a_window_can_stay_on_top() {
    let mut d = Desk::new(1600, 900);
    let calculator = d.open_app(App::Calculator);
    d.right_click(d.title_middle(calculator));
    choose(&mut d, Action::KeepOnTop);
    let other = d.open_app(App::Editor);
    assert_eq!(d.active, other, "the keyboard goes to the new window");
    assert_eq!(d.order[d.count as usize - 1], calculator);
    d.click(centre(d.area(calculator)));
    assert_eq!(d.active, calculator);
    // Closing what was in front gives the keyboard to a usual window first.
    let third = d.open_app(App::About);
    d.with(key::ALT, key::F4);
    assert_eq!((d.window(third).open, d.active), (0, other));
    // With the keyboard: the menu of the title bar.
    d.focus(calculator);
    d.hold(key::ALT);
    d.key(b' ' as u32);
    d.release(key::ALT);
    assert_eq!(d.popup, Popup::Menu);
    choose(&mut d, Action::StopOnTop);
    d.focus(other);
    assert_eq!(d.order[d.count as usize - 1], other);
}

#[test]
fn a_program_can_type_for_the_owner() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Editor);
    for letter in "Tea".chars() {
        d.send_char(letter as u32);
    }
    d.send_key(key::BACKSPACE);
    d.wait(1);
    assert!(d.sees("Te") && !d.sees("Tea"));
    // Keys that do not fit are left out, and nothing breaks.
    for _ in 0..20 {
        d.send_char('x' as u32);
    }
    d.wait(1);
    assert!(d.sees("Texxxxxxxx") && !d.sees("Texxxxxxxxx"));
}

#[test]
fn programs_can_be_pinned_and_unpinned() {
    let mut d = Desk::new(1600, 900);
    assert!(!d.is_pinned(App::About));
    assert_eq!(d.task_button(App::About), Rect::default());
    d.key(key::SUPER);
    d.press("All programs");
    // With many programs, this one is further down.
    d.go(centre(d.start_item(1)));
    for _ in 0..40 {
        if !d.sees("About this PC") {
            d.wheel(1);
        }
    }
    d.on(Hand::Right, "About this PC");
    choose(&mut d, Action::PinToBar);
    assert!(d.task_button(App::About).w > 0);
    d.task_click(App::About);
    assert_eq!(d.window(d.active).app, App::About);
    d.with(key::ALT, key::F4);
    assert!(d.task_button(App::About).w > 0, "it stays there");
    d.right_click(centre(d.task_button(App::About)));
    choose(&mut d, Action::UnpinFromBar);
    assert_eq!(d.task_button(App::About), Rect::default());
    // A program that runs is always there, and goes when it ends.
    let slot = d.open_app(App::About);
    assert!(d.task_button(App::About).w > 0);
    d.title_click(slot, 0);
    assert_eq!(d.task_button(App::About), Rect::default());

    // The start menu, with the keyboard.
    d.key(key::SUPER);
    let before = d.start_count();
    d.key(key::RIGHT);
    d.key(key::MENU);
    assert_eq!(d.popup, Popup::Menu);
    choose(&mut d, Action::UnpinFromStart);
    d.popup = Popup::None;
    d.key(key::SUPER);
    assert_eq!(d.start_count(), before - 1);
}

#[test]
fn programs_without_room_on_the_taskbar_are_in_a_list() {
    let mut d = Desk::new(640, 600);
    d.set_scale(2);
    d.open_app(App::About);
    assert!(d.bar_is_full());
    let hidden = d.bar_apps.count - d.bar_shown();
    assert_eq!(d.task_button(App::About), Rect::default());
    d.click(centre(d.overflow()));
    assert_eq!((d.popup, d.list_count()), (Popup::List, hidden));
    assert!(d.sees("About this PC"));
    d.click(centre(d.overflow()));
    assert_eq!(d.popup, Popup::None, "the same button closes it");
    d.click(centre(d.overflow()));
    let last = d.list_row(hidden - 1);
    d.click(centre(last));
    // That was the program in front, so its window is put away.
    assert_eq!((d.popup, d.active), (Popup::None, NONE));
    assert_eq!(d.windows_of(App::About), 1);

    // With the keyboard: Win+T, along the bar, and Enter.
    d.with(key::SUPER, b'T' as u32);
    assert_eq!(d.popup, Popup::Bar);
    while d.bar_stop(d.choice).spot != Spot::Overflow {
        d.key(key::RIGHT);
    }
    d.key(key::ENTER);
    assert_eq!(d.popup, Popup::List);
    d.key(key::DOWN);
    d.key(key::ESCAPE);
    assert_eq!(d.popup, Popup::None);
}

/// Buttons on the taskbar never cover each other, the clock or the edge of the screen.
#[test]
fn the_taskbar_has_room_for_what_it_shows() {
    for (width, scale) in [(1600, 0), (1280, 2), (900, 1), (800, 2), (640, 0), (640, 2)] {
        let mut d = Desk::new(width, 600);
        d.set_scale(scale);
        d.open_app(App::About);
        let mut end = 0;
        for place in 0..d.bar_stops() {
            let area = d.bar_place(&d.bar_stop(place));
            assert!(
                area.x >= end && area.w > 0,
                "{width} at {scale}: {area:?} starts before {end}"
            );
            end = area.right();
        }
        assert!(end <= width);
    }
}

/// What is scrolled out of sight cannot be hit, even if nothing else is there.
#[test]
fn only_what_is_seen_can_be_hit() {
    let hit = |y: i32| {
        let mut ui = Ui::find(5, y);
        let old = ui.narrow(Rect::new(0, 10, 100, 100), true);
        ui.add(Part::new(Widget::Row, 7, Rect::new(0, 0, 50, 20)), "half of it is above the list");
        ui.widen(old, true);
        ui.answer().is_some()
    };
    assert_eq!([hit(9), hit(10), hit(19), hit(20)], [false, true, true, false]);
}

/// A question makes all of its window wait, so all of it is dark.
#[test]
fn the_title_bar_is_dark_behind_a_question() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Editor);
    d.type_text("x");
    let dark = |d: &mut Desk| {
        let title = d.title(slot);
        let list = d.look_at();
        list.shapes[..list.count as usize].iter().any(|s| {
            s.form == Form::Fill
                && s.colour == 0x4d000000
                && s.area.map(|v| v as i32) == [title.x, title.y, title.right(), title.bottom()]
        })
    };
    assert!(!dark(&mut d));
    d.with(key::ALT, key::F4);
    assert!(dark(&mut d));
    d.key(key::ESCAPE);
    assert!(!dark(&mut d));
}

/// Nothing is drawn again while nothing happens, also not for an open program.
#[test]
fn a_desktop_at_rest_draws_nothing() {
    for app in common::built() {
        let mut d = Desk::new(1600, 900);
        d.start_services();
        let slot = d.open_app(app);
        // A typing mark blinks and Task Manager measures. Those are not at rest.
        d.minimise(slot);
        d.wait(8);
        d.changed = 0;
        for _ in 0..2000 {
            d.wait(8);
            // The clock on the taskbar changes once a minute.
            assert!(d.changed == 0, "{app:?} wants a new picture");
        }
    }
}
