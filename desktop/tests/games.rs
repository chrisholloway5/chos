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
    assert!(d.sees("Right-click or F sets a flag."));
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

// ---- Patience ----

/// Where every card is, from the description: its name, its pile, and where it is seen.
fn cards(d: &Desk) -> Vec<(String, String, u32)> {
    let mut all = Vec::new();
    let told = common::tell(d);
    for line in told.lines().filter(|l| l.contains("icon: ") && l.contains(", ")) {
        let (name, pile) = line.trim().strip_prefix("icon: ").unwrap().split_once(", ").unwrap();
        let pile = pile.trim_end_matches(", picked up");
        // There are icons on the desktop too.
        if !PILES.contains(&pile) {
            continue;
        }
        // The first on each pile is the one on top.
        let above = all.iter().filter(|(_, p, _)| p == pile).count() as u32;
        all.push((name.to_string(), pile.to_string(), above));
    }
    all
}

const PILES: [&str; 13] = [
    "stock",
    "drawn cards",
    "home pile 1",
    "home pile 2",
    "home pile 3",
    "home pile 4",
    "table pile 1",
    "table pile 2",
    "table pile 3",
    "table pile 4",
    "table pile 5",
    "table pile 6",
    "table pile 7",
];

fn height(d: &Desk, pile: usize) -> u32 {
    cards(d).iter().filter(|c| c.1 == PILES[pile]).count() as u32
}

/// The upper left corner of the top card of a pile, which can always be seen, or the place of
/// an empty one.
fn top(d: &Desk, pile: usize) -> (i32, i32) {
    let high = height(d, pile);
    let id = if high > 0 { FIRST + pile as u32 * 32 + high - 1 } else { 0x40 + pile as u32 };
    let area = apps::part(d, d.active, id).area;
    (area.x + 6, area.y + 6)
}

/// A card on top of one table pile that goes on another, found like a player does.
fn a_move(d: &Desk) -> Option<(usize, usize, String)> {
    let all = cards(d);
    let top = |pile: usize| all.iter().find(|c| c.1 == PILES[pile]).map(|c| c.0.clone());
    let ranks = ["Ace", "2", "3", "4", "5", "6", "7", "8", "9", "10", "Jack", "Queen", "King"];
    let read = |name: &str| {
        let (rank, suit) = name.split_once(" of ")?;
        let red = suit == "hearts" || suit == "diamonds";
        Some((ranks.iter().position(|r| *r == rank)?, red))
    };
    for from in 6..13 {
        for to in 6..13 {
            let (Some(name), Some(under)) = (top(from), top(to)) else { continue };
            let ((rank, red), (next, other)) = (read(&name)?, read(&under)?);
            if next == rank + 1 && red != other {
                return Some((from, to, name));
            }
        }
    }
    None
}

/// A game that starts with such a move.
fn patience() -> (Desk, usize, usize, String) {
    for seed in 1.. {
        let mut d = desk(seed);
        d.open_app(App::Cards);
        if let Some((from, to, name)) = a_move(&d) {
            return (d, from, to, name);
        }
    }
    unreachable!()
}

#[test]
fn cards_are_dragged_and_taken_back() {
    let (mut d, from, to, name) = patience();
    assert_eq!(cards(&d).len(), 28, "the cards in the stock are one thing");
    let before = cards(&d);
    let (start, goal) = (top(&d, from), top(&d, to));
    // Dropping them on nothing puts them back.
    d.drag(start, (start.0 + 10, start.1 + 400));
    assert_eq!(cards(&d), before);
    d.drag(start, goal);
    let after = cards(&d);
    assert!(after.iter().any(|c| c.0 == name && c.1 == PILES[to] && c.2 == 0), "{after:?}");
    assert!(d.sees("1 move, 0:00"));
    d.press("Undo");
    assert_eq!(cards(&d), before);
    assert!(d.sees("0 moves"));
    // The same with two clicks, and with Ctrl+Z.
    d.click(start);
    assert!(common::tell(&d).contains("picked up"));
    d.click(goal);
    assert_eq!(cards(&d), after);
    d.with(key::CTRL, b'Z' as u32);
    assert_eq!(cards(&d), before);
    // A second click on the same card puts it down.
    d.click(start);
    d.click(start);
    assert!(!common::tell(&d).contains("picked up"));
}

#[test]
fn cards_are_drawn_one_or_three_at_a_time() {
    let mut d = desk(1);
    let slot = d.open_app(App::Cards);
    let stock = centre(apps::part(&d, slot, 0x40).area);
    let left = |d: &Desk| {
        let told = common::tell(d);
        let line = told.lines().find(|l| l.contains("Draw from the stock")).unwrap().to_string();
        line.split(", ").nth(1).unwrap().split(' ').next().unwrap().parse::<u32>().unwrap()
    };
    assert_eq!(left(&d), 24);
    d.click(stock);
    assert_eq!((left(&d), height(&d, 1)), (23, 1));
    let drawn = d.look_for(Widget::Choice);
    d.click(drawn);
    d.press("Draw three");
    d.click(stock);
    assert_eq!((left(&d), height(&d, 1)), (20, 4));
    // Quick clicks count as well.
    d.go(stock);
    for _ in 0..7 {
        d.down();
        d.up();
        d.wait(50);
    }
    assert_eq!((left(&d), height(&d, 1)), (0, 24));
    d.click(stock);
    assert_eq!((left(&d), height(&d, 1)), (24, 0), "they go back");
    d.press("Start again");
    assert!(d.sees("0 moves"));
}

#[test]
fn a_double_click_sends_a_card_home() {
    // Find a deal with an ace on top of a pile.
    for seed in 1.. {
        let mut d = desk(seed);
        d.open_app(App::Cards);
        let ace = (6..13).find(|&pile| {
            cards(&d).iter().any(|c| c.1 == PILES[pile] && c.2 == 0 && c.0.starts_with("Ace"))
        });
        let Some(pile) = ace else { continue };
        let high = height(&d, pile);
        let place = top(&d, pile);
        d.double_click(place);
        assert_eq!((height(&d, 2), height(&d, pile)), (1, high - 1));
        return;
    }
}

#[test]
fn patience_is_played_with_the_keyboard() {
    let (mut d, from, to, name) = patience();
    let go = |d: &mut Desk, from: usize, to: usize| {
        for _ in 0..from.abs_diff(to) {
            d.key(if to > from { key::RIGHT } else { key::LEFT });
        }
    };
    go(&mut d, 6, from);
    d.type_text(" ");
    assert!(common::tell(&d).contains(&format!("{name}, {}, picked up", PILES[from])));
    go(&mut d, from, to);
    d.type_text(" ");
    assert!(cards(&d).iter().any(|c| c.0 == name && c.1 == PILES[to] && c.2 == 0));
    d.type_text("d");
    assert_eq!(height(&d, 1), 1);
    // Up to the stock, and draw from there.
    d.key(key::UP);
    d.key(key::UP);
    d.key(key::HOME);
    d.key(key::ENTER);
    assert_eq!(height(&d, 1), 2);
    assert!(d.sees("Space picks up and puts down"));
    d.key(key::F2);
    assert!(d.sees("0 moves"));
}

#[test]
fn a_game_waits_while_its_window_is_closed() {
    let (mut d, from, to, _) = patience();
    let (start, goal) = (top(&d, from), top(&d, to));
    d.drag(start, goal);
    let before = cards(&d);
    d.wait(30_000);
    assert!(d.sees("1 move, 0:30"));
    d.with(key::ALT, key::F4);
    d.wait(90_000);
    d.open_app(App::Cards);
    assert_eq!(cards(&d), before);
    assert!(d.sees("1 move, 0:30"));
    // Another game has other cards.
    d.press("New game");
    assert_ne!(cards(&d), before);
}

/// Plays whole games with the mouse, as well as a simple player can, until one is won.
#[test]
fn a_whole_game_can_be_won() {
    for seed in 1..60 {
        let mut d = desk(seed);
        let slot = d.open_app(App::Cards);
        d.title_click(slot, 1);
        let mut idle = 0;
        while idle < 30 {
            if d.sees("You won!") {
                assert!((2..6).all(|pile| height(&d, pile) == 13));
                // The clock stands still now.
                let score = common::script::read_out(d.look_at());
                d.wait(5000);
                assert_eq!(common::script::read_out(d.look_at()), score);
                return;
            }
            if apps::can(&d, slot, chos_desktop::place::Action::Finish) {
                d.press("Finish");
                d.wait(100);
                for _ in 0..400 {
                    d.wait(70);
                }
                assert!(d.sees("You won!"));
                continue;
            }
            let before = cards(&d);
            for pile in (1..13).filter(|p| !(2..6).contains(p)) {
                if height(&d, pile) > 0 {
                    let place = top(&d, pile);
                    d.double_click(place);
                }
            }
            for _ in 0..6 {
                let Some((from, to)) = best_move(&d) else { break };
                d.drag(from, to);
            }
            idle = if cards(&d) == before { idle + 1 } else { 0 };
            if idle > 0 {
                let before = height(&d, 1);
                let stock = centre(apps::part(&d, slot, 0x40).area);
                d.click(stock);
                if height(&d, 1) == 0 && before == 0 {
                    break;
                }
            }
        }
    }
    panic!("no game was won");
}

/// A move that turns a card over or uses a drawn one.
fn best_move(d: &Desk) -> Option<((i32, i32), (i32, i32))> {
    let cards = &d.apps.cards;
    for from in (6..13).chain([1]) {
        let first = cards.lowest(from);
        for to in 6..13 {
            if (from == 1 || first > 0) && cards.can_go(from, first, to) {
                let area = apps::part(d, d.active, FIRST + (from * 32 + first) as u32).area;
                return Some(((area.x + 6, area.y + 6), top(d, to)));
            }
        }
    }
    None
}
