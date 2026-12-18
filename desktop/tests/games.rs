//! The games, played by hand and by keyboard.

mod common;

use chos_desktop::apps::{self, App};
use chos_desktop::control::Widget;
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::state::Popup;
use common::{Desk, centre};

/// A desktop on which the next games are always the same.
fn desk(seed: u32) -> Desk {
    let mut d = Desk::new(1600, 1000);
    d.send(Event::new(Kind::Seed, seed, 0, 0));
    d.wait(10);
    d
}

// ---- Mine Finder ----

const FIRST: u32 = 0x100;

fn square(d: &Desk, at: u32) -> (i32, i32) {
    centre(apps::part(d, d.active, FIRST + at).area)
}

fn covered(d: &Desk, at: u32) -> bool {
    apps::part(d, d.active, FIRST + at).widget == Widget::Button
}

#[test]
fn a_minefield_is_played_with_the_mouse() {
    let mut d = desk(1);
    d.open_app(App::Mines);
    assert!(d.sees("Right-click sets a flag."));
    assert!((0..81).all(|at| covered(&d, at)));
    // A flag, and away again. No menu may open.
    let last = square(&d, 80);
    d.right_click(last);
    assert_eq!(d.popup, Popup::None);
    assert!(d.sees("9"));
    d.click(last);
    assert!(covered(&d, 80), "a flag protects its square");
    d.right_click(last);
    assert!(d.sees("10"));
    d.click(square(&d, 40));
    let open = (0..81).filter(|&at| !covered(&d, at)).count();
    assert!(open >= 9, "only {open} squares opened");
    // The clock runs, and stands still while the window is closed.
    d.wait(62_000);
    assert!(d.sees("1:02"), "{}", common::script::read_out(d.look_at()));
    d.with(key::ALT, key::F4);
    d.wait(50_000);
    d.open_app(App::Mines);
    assert!(d.sees("1:02"));
    assert_eq!((0..81).filter(|&at| !covered(&d, at)).count(), open);
    d.press("New game");
    assert!((0..81).all(|at| covered(&d, at)));
    assert!(d.sees("0:00"));
}

#[test]
fn both_buttons_open_what_is_left_around_a_number() {
    // Whichever of the two goes down or comes up first.
    for order in 0..4 {
        let mut d = desk(2);
        d.open_app(App::Mines);
        d.click(square(&d, 40));
        let (number, mines) = ready_number(&d);
        for &mine in &mines {
            d.right_click(square(&d, mine));
        }
        let before = (0..81).filter(|&at| covered(&d, at)).count();
        let (x, y) = square(&d, number);
        d.go((x, y));
        let [first, second] = if order & 1 == 0 { [0, 1] } else { [1, 0] };
        let [third, fourth] = if order & 2 == 0 { [0, 1] } else { [1, 0] };
        for (kind, button) in
            [(Kind::Down, first), (Kind::Down, second), (Kind::Up, third), (Kind::Up, fourth)]
        {
            d.send(Event::new(kind, button, x, y));
        }
        let after = (0..81).filter(|&at| covered(&d, at)).count();
        assert!(after < before, "order {order}: {before} and then {after} covered");
        assert!(!d.sees("That was a mine."));
        assert_eq!(d.popup, Popup::None);
        // The flags are still the same.
        assert!(mines.iter().all(|&m| covered(&d, m)));
        assert!(d.sees(&(10 - mines.len()).to_string()));
    }
}

/// An open number with all mines around it known, and something else left to open, worked out
/// from the description only, as a player would.
fn ready_number(d: &Desk) -> (u32, Vec<u32>) {
    let told = common::tell(d);
    let about = |at: u32| {
        let line = format!("Square in row {}, column {}, ", at / 9 + 1, at % 9 + 1);
        told.lines().find_map(|l| l.split_once(&line)).unwrap().1.to_string()
    };
    let around = |at: u32| {
        (0..81).filter(move |&n| {
            n != at && (n / 9).abs_diff(at / 9) < 2 && (n % 9).abs_diff(at % 9) < 2
        })
    };
    let near = |at| about(at).strip_prefix("open, mines near: ").and_then(|n| n.parse().ok());
    // A number with just as many covered squares around it as mines names them all.
    let mut mines: Vec<u32> = Vec::new();
    for at in 0..81 {
        let left: Vec<u32> = around(at).filter(|&n| covered(d, n)).collect();
        if near(at) == Some(left.len()) {
            mines.extend(left);
        }
    }
    for at in 0..81 {
        let known: Vec<u32> = around(at).filter(|n| mines.contains(n)).collect();
        let more = around(at).any(|n| covered(d, n) && !mines.contains(&n));
        if near(at) == Some(known.len()) && more {
            return (at, known);
        }
    }
    panic!("this field has no number that is ready:\n{told}");
}

#[test]
fn a_minefield_is_played_with_the_keyboard() {
    // Space opens the middle of the field. Take a game in which that leaves the corner covered.
    let start = |seed| {
        let mut d = desk(seed);
        d.open_app(App::Mines);
        d.type_text(" ");
        assert!(!covered(&d, 40));
        d
    };
    let mut d = (1..).map(start).find(|d| covered(d, 0)).unwrap();
    let slot = d.active;
    d.key(key::HOME);
    d.key(key::PAGE_UP);
    d.type_text("f");
    assert!(covered(&d, 0) && d.sees("9"));
    d.key(key::ENTER);
    assert!(covered(&d, 0));
    d.type_text("F");
    assert!(d.sees("10"));
    // Another size, with the Tab key and the arrows.
    d.key(key::TAB);
    assert_eq!(apps::focused(&d, slot).widget, Widget::Choice);
    d.key(key::DOWN);
    assert!(d.sees("Medium, 40 mines"));
    d.key(key::DOWN);
    assert!(d.sees("Large, 99 mines"));
    assert_ne!(apps::part(&d, slot, FIRST + 479).id(), 0);
    let side = apps::part(&d, slot, FIRST).area.w;
    assert!(side >= 26, "the window grew, but squares are only {side} wide");
    d.key(key::ESCAPE);
    d.type_text("n");
    d.key(key::END);
    d.key(key::PAGE_DOWN);
    d.key(key::ENTER);
    assert!(!covered(&d, 479));
}

#[test]
fn a_mine_ends_the_game_and_the_best_time_is_kept() {
    let mut d = desk(4);
    d.open_app(App::Mines);
    d.click(square(&d, 40));
    // Opening every square finds a mine sooner or later.
    for at in 0..81 {
        d.click(square(&d, at));
    }
    assert!(d.sees("That was a mine."));
    assert!((0..81).all(|at| !covered(&d, at)));
    let mines: Vec<u32> = {
        let told = common::tell(&d);
        let is_mine = |at: &u32| {
            let line = format!("Square in row {}, column {}, a mine", at / 9 + 1, at % 9 + 1);
            told.contains(&line)
        };
        (0..81).filter(is_mine).collect()
    };
    assert_eq!(mines.len(), 10);

    // Win one: the same seed at the same time gives the same field.
    let mut d = desk(4);
    d.open_app(App::Mines);
    d.click(square(&d, 40));
    for at in (0..81).filter(|at| !mines.contains(at)) {
        d.click(square(&d, at));
    }
    assert!(d.sees("You found every mine in"), "{}", common::script::read_out(d.look_at()));
    assert!(d.sees("That is your best time."));
    d.press("New game");
    assert!(d.sees("Best time:"));
}
