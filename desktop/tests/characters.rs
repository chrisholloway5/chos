//! Character Map: it shows what the fonts have, finds it and copies it.

mod common;

use chos_desktop::apps::{App, characters};
use chos_desktop::control::Label;
use chos_desktop::event::key;
use chos_desktop::font::{ASCII, CHARS, EXTRA};
use common::Desk;

fn desk() -> Desk {
    let mut d = Desk::new(1600, 1000);
    d.open_app(App::Characters);
    d
}

fn copied(d: &Desk) -> &str {
    std::str::from_utf8(d.apps.clipboard.text()).unwrap()
}

/// Empties the box and looks for something else.
fn find(d: &mut Desk, words: &str) {
    d.key(key::ESCAPE);
    d.type_text(words);
}

#[test]
fn every_character_can_be_reached_and_copied() {
    let mut d = desk();
    let mut all: Vec<char> = (0..ASCII as u8).map(|i| (b' ' + i) as char).collect();
    all.extend(EXTRA);
    assert_eq!(all.len(), CHARS);
    for (i, c) in all.iter().enumerate() {
        d.key(key::ENTER);
        assert_eq!(copied(&d), c.to_string(), "number {i}");
        assert!(d.sees(&format!("U+{:04X}", *c as u32)), "{c}");
        d.key(key::RIGHT);
    }
    // There is nothing after the last one.
    d.key(key::ENTER);
    assert_eq!(copied(&d), "\u{fffd}");
    d.check().unwrap();
}

#[test]
fn every_name_is_its_own_and_finds_it() {
    let mut d = desk();
    let mut names = Vec::new();
    let ascii = (0..ASCII as u8).map(|i| (b' ' + i) as char);
    for c in ascii.chain(EXTRA) {
        find(&mut d, &format!("U+{:04X}", c as u32));
        d.key(key::ENTER);
        assert_eq!(copied(&d), c.to_string());

        let mut name = Label::new();
        characters::name(c, &mut name);
        let name = String::from_utf8(name.bytes().to_vec()).unwrap();
        assert!(d.sees(&name), "{name}");
        find(&mut d, &name);
        d.key(key::PAGE_UP);
        d.key(key::PAGE_UP);
        let found = (0..CHARS).any(|_| {
            d.key(key::ENTER);
            d.key(key::RIGHT);
            copied(&d) == c.to_string()
        });
        assert!(found, "{name}");
        assert!(!names.contains(&name), "{name} is there twice");
        names.push(name);
    }
}

#[test]
fn it_is_found_by_name_by_number_or_by_itself() {
    let mut d = desk();
    for (words, expected) in [
        ("euro", "€"),
        ("arrow down", "↓"),
        ("DOWN ar", "↓"),
        ("U+00E9", "é"),
        ("e9", "é"),
        ("u+2713", "✓"),
        ("acute", "é"),
        ("times", "×"),
        ("£", "£"),
        ("tick", "✓"),
        ("digit 7", "7"),
    ] {
        find(&mut d, words);
        d.key(key::ENTER);
        assert_eq!(copied(&d), expected, "{words}");
    }
    // One letter means that letter, small and as a capital.
    find(&mut d, "q");
    d.key(key::ENTER);
    assert_eq!(copied(&d), "Q");
    d.key(key::RIGHT);
    d.key(key::ENTER);
    assert_eq!(copied(&d), "q");

    find(&mut d, "elephant");
    assert!(d.sees("No character has this name."));
    d.key(key::ENTER);
    assert_eq!(copied(&d), "q", "nothing new was copied");
    d.key(key::ESCAPE);
    assert!(!d.sees("No character has this name."));
}

#[test]
fn it_works_with_the_mouse() {
    let mut d = desk();
    find(&mut d, "copyright");
    let slot = d.active;
    let body = d.body(slot);
    // The first character found stands at the top on the left.
    let place = (body.x + 40, body.y + 80);
    d.click(place);
    d.press("Copy");
    assert_eq!(copied(&d), "©");
    assert!(d.sees("Copied ©"));
    find(&mut d, "registered");
    d.double_click(place);
    assert_eq!(copied(&d), "®");
    // And into another program.
    d.open_app(App::Editor);
    d.with(key::CTRL, b'V' as u32);
    assert!(d.sees("®"));
}

#[test]
fn it_scrolls_to_what_is_chosen() {
    let mut d = desk();
    let slot = d.active;
    let area = d.area(slot);
    d.drag((area.right() - 2, area.bottom() - 2), (area.x + 10, area.y + 10));
    for code in [key::PAGE_DOWN, key::DOWN, key::UP, key::PAGE_UP] {
        for _ in 0..30 {
            d.key(code);
            d.check().unwrap();
        }
        let end = d.scroll_end(slot);
        let at = d.window(slot).scroll;
        if code == key::PAGE_DOWN {
            assert!(end > 0 && at > end - 60, "{at} of {end}");
        }
    }
    assert_eq!(d.window(slot).scroll, 0);
}
