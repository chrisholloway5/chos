//! On-Screen Keyboard: every key does what the same key of a real keyboard does.

mod common;

use chos_desktop::apps::{self, App, keyboard};
use chos_desktop::control::Label;
use chos_desktop::event::key;
use chos_desktop::state::{CTRL, Popup, SHIFT};
use common::{Desk, centre};

/// An editor and the keyboard, which never gets the typing itself.
fn desk() -> (Desk, u32) {
    let mut d = Desk::new(1600, 1000);
    d.wait(1);
    let editor = d.open_app(App::Editor);
    let keyboard = d.open_app(App::Keyboard);
    assert_eq!(d.active, editor);
    (d, keyboard)
}

/// Where the key is that says this now.
fn place(d: &Desk, slot: u32, says: &str) -> (i32, i32) {
    for id in 1.. {
        let part = apps::part(d, slot, id);
        assert!(part.id() != 0, "no key says {says}");
        let mut label = Label::new();
        keyboard::printed(d, id, &mut label);
        if label.bytes() == says.as_bytes() {
            return centre(part.area);
        }
    }
    unreachable!()
}

fn press(d: &mut Desk, slot: u32, names: &[&str]) {
    for name in names {
        let at = place(d, slot, name);
        d.click(at);
    }
}

fn text(d: &mut Desk) -> String {
    d.with(key::CTRL, b'A' as u32);
    d.with(key::CTRL, b'C' as u32);
    String::from_utf8(d.apps.clipboard.text().to_vec()).unwrap()
}

#[test]
fn it_types_into_the_window_in_use() {
    let (mut d, slot) = desk();
    press(&mut d, slot, &["Shift", "T", "e", "a", "Enter", "2", "Shift", "\"", "x", "Backspace"]);
    assert_eq!(text(&mut d), "Tea\n2\"");
    press(&mut d, slot, &["Caps", "A", "B", "1", "Shift", "c", "Caps", "d", "#", "Shift", "£"]);
    assert_eq!(text(&mut d), "AB1cd#£", "the selected text makes way");
    d.check().unwrap();
}

/// Every key types what it says, alone and with Shift.
#[test]
fn what_it_says_is_what_it_types() {
    let (mut d, slot) = desk();
    for shift in [false, true] {
        let mut expected = String::new();
        for id in 1..=84 {
            if shift {
                press(&mut d, slot, &["Shift"]);
            }
            let mut label = Label::new();
            keyboard::printed(&d, id, &mut label);
            let says = String::from_utf8(label.bytes().to_vec()).unwrap();
            if says.chars().count() == 1 && !"←→↑↓".contains(&says) {
                let at = centre(apps::part(&d, slot, id).area);
                d.click(at);
                expected += &says;
            } else if shift {
                press(&mut d, slot, &["Shift"]);
            }
        }
        assert_eq!(expected.chars().count(), 48);
        assert_eq!(text(&mut d), expected);
        d.key(key::DELETE);
    }
}

#[test]
fn held_keys_wait_for_the_next_one() {
    let (mut d, slot) = desk();
    press(&mut d, slot, &["o", "n", "e"]);
    press(&mut d, slot, &["Ctrl"]);
    assert_eq!(d.held, CTRL);
    press(&mut d, slot, &["a"]);
    assert_eq!(d.held, 0, "it is let go of after the key");
    press(&mut d, slot, &["Ctrl", "x", "Ctrl", "v", "Ctrl", "v"]);
    assert_eq!(text(&mut d), "oneone");
    // Pressed again, it is let go of without a key.
    press(&mut d, slot, &["Shift", "Shift"]);
    assert_eq!(d.held, 0);
    // A key held on a real keyboard stays down.
    d.hold(key::SHIFT);
    press(&mut d, slot, &["A"]);
    assert_eq!(d.held, SHIFT);
    d.release(key::SHIFT);
    // Also if it was first held on this one.
    press(&mut d, slot, &["Shift", "B"]);
    d.hold(key::SHIFT);
    press(&mut d, slot, &["C"]);
    assert_eq!(d.held, SHIFT);
    d.release(key::SHIFT);
    press(&mut d, slot, &["Shift"]);
    let keyboard = d.order[d.count as usize - 1];
    d.title_click(keyboard, 0);
    assert_eq!(d.held, 0, "closing it lets go of everything");
}

#[test]
fn a_key_that_stays_down_types_again() {
    let (mut d, slot) = desk();
    let at = place(&d, slot, "x");
    d.go(at);
    d.down();
    d.wait(400);
    assert!(d.sees("x") && !d.sees("xx"));
    for _ in 0..10 {
        d.wait(60);
    }
    d.up();
    for _ in 0..10 {
        d.wait(60);
    }
    let typed = text(&mut d);
    assert!((6..=10).contains(&typed.len()), "{typed}");
    // Caps Lock and Shift do not go on and off.
    let at = place(&d, slot, "Caps");
    d.go(at);
    d.down();
    (0..21).for_each(|_| d.wait(60));
    d.up();
    press(&mut d, slot, &["A"]);
}

#[test]
fn it_works_the_start_menu_and_other_menus() {
    let (mut d, slot) = desk();
    press(&mut d, slot, &["Win", "Win"]);
    assert!(d.shows_popup(Popup::Start));
    press(&mut d, slot, &["c", "a", "l", "c"]);
    assert!(d.shows_popup(Popup::Start), "typing leaves it open");
    press(&mut d, slot, &["Enter"]);
    assert_eq!(d.window(d.active).app, App::Calculator);
    // A shortcut with the Windows key, which opens no menu afterwards.
    press(&mut d, slot, &["Win", "e"]);
    assert_eq!(d.window(d.active).app, App::Files);
    assert!(d.shows_popup(Popup::None) && d.held == 0);
    press(&mut d, slot, &["Alt", "F4", "Alt", "F4"]);
    assert_eq!(d.window(d.active).app, App::Editor);
    press(&mut d, slot, &["a", "Ctrl", "a", "Menu"]);
    assert!(d.shows_popup(Popup::Menu), "there is something to copy");
    press(&mut d, slot, &["↓", "Esc"]);
    assert!(d.shows_popup(Popup::None));
    press(&mut d, slot, &["Alt", "Tab"]);
    assert_eq!(d.held, 0);
    // Its own menu is not hidden behind it, and a click beside that closes it.
    let grip = d.grip(slot);
    d.right_click(grip);
    assert!(d.shows_popup(Popup::Menu) && !d.floats(slot));
    let at = place(&d, slot, "a");
    d.click(at);
    assert!(d.shows_popup(Popup::None));
    d.check().unwrap();
}
