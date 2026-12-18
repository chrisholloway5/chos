//! Six million random events, and proof that sorting shapes into squares does not
//! change the picture.

mod common;

use std::collections::HashSet;

use chos_desktop::apps::{self, App, ME};
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::font::{self, Font};
use chos_desktop::guard;
use chos_desktop::layout::layout;
use chos_desktop::list::{Bin, CROWDED, List, SHAPES, TEXT, tiles};
use chos_desktop::shade::shade;
use chos_desktop::state::{Hold, NONE, State, WINDOWS};
use chos_desktop::storm::Storm;
use chos_shell::files::Id;
use common::{built, zeroed};

const SEEDS: u64 = 20;
const EVENTS: u32 = 300_000;

/// As on the GPU, but a picture of the screen is always grey. Working it out takes long here,
/// and what becomes of it does not depend on its colours.
fn event(state: &mut State, list: &mut List, event: &Event) {
    let asked = event.kind == Kind::Captured && state.pictures.wants_screen != 0;
    if asked {
        layout(state, &Font::new(font::file()), list);
    }
    let size = if asked { state.screen_w * state.screen_h } else { 0 };
    common::screen::event_with(state, event, &vec![0x80_8080; size as usize]);
}

/// Draws the state and checks that everything fits and makes sense.
fn check_list(state: &State, list: &mut List) {
    layout(state, &Font::new(font::file()), list);
    assert_eq!(list.lost, 0, "{} shapes, {} letters", list.count, list.text_count);
    for shape in &list.shapes[..list.count as usize] {
        let numbers = [shape.radius, shape.width, shape.clip_radius];
        assert!(shape.area.iter().chain(&numbers).all(|n| n.is_finite()), "{shape:?}");
        let [x, y, right, bottom] = shape.clip.map(i32::from);
        assert!(x >= 0 && y >= 0 && right <= list.width && bottom <= list.height, "{shape:?}");
    }
}

/// Runs one storm. Returns the kinds of thing that happened in it, and the most
/// shapes and letters in one picture.
fn storm(seed: u64) -> (HashSet<String>, u32, u32) {
    let mut state = zeroed::<State>();
    let mut list = zeroed::<List>();
    state.start(1600, 900, &Font::new(font::file()));
    // Storms close windows faster than they open them, so some start with many.
    for _ in 1..seed {
        state.open(App::About);
    }
    let mut random = Storm::new(seed);
    let mut seen = HashSet::new();
    let (mut shapes, mut letters) = (0, 0);
    for i in 0..EVENTS {
        let e = random.event(&state);
        event(&mut state, &mut list, &e);
        if let Err(wrong) = state.check() {
            panic!("seed {seed}, event {i}, {e:?}: {wrong}");
        }
        seen.insert(format!("{:?}", state.popup));
        seen.insert(format!("{:?}", state.drag.hold));
        seen.insert(format!("preview {:?}", state.drag.preview));
        seen.insert(format!("scale {}", state.look.scale));
        seen.insert(format!("{} windows", state.count));
        for slot in 0..WINDOWS as u32 {
            // These are never the one in use.
            if state.shows(slot) && !state.window(slot).app.takes_keys() {
                seen.insert(format!("app {:?}", state.window(slot).app));
            }
        }
        if state.active != NONE {
            seen.insert(format!("app {:?}", state.window(state.active).app));
            seen.insert(format!("snap {:?}", state.window(state.active).snap));
            if state.window(state.active).scroll > 0 {
                seen.insert("scrolled".into());
            }
        }
        for (name, happened) in [
            ("busy", apps::is_busy(&state)),
            ("notice", !state.notice.is_empty()),
            ("file found", state.found_count > 0),
            ("leaving", state.leaving != 0),
            ("noted", state.notes.count > 1),
            ("pinned", state.is_pinned(App::About)),
            ("all programs", state.start_all != 0),
            ("on top", (0..WINDOWS).any(|w| state.shows(w as u32) && state.windows[w].top != 0)),
            ("overflow", state.bar_is_full()),
            (
                "saved",
                state.apps.files.find(ME, Id::TOP, b"/Users/me/Pictures/Screen 1.png").is_ok(),
            ),
            ("ruled", guard::rule_count(&state) > 0),
            ("firewall asks", guard::question(&state, 0).is_some()),
            ("terminal asks", state.guard.asked.what != guard::NOTHING),
            ("logged", guard::log_line(&state, true, 0).is_some()),
            ("settings file", state.apps.files.is_there(state.prefs.file)),
            ("contrast", state.look.contrast != 0),
            ("hung", state.wallpaper() != NONE),
            ("told", !state.apps.system.told.is_empty()),
            ("focus", state.active != NONE && state.window(state.active).focus != 0),
        ] {
            if happened {
                seen.insert(name.into());
            }
        }
        if (0..WINDOWS as u32).any(|w| state.shows(w) && apps::is_unsaved(&state, w)) {
            seen.insert("unsaved".into());
        }
        if state.drag.hold == Hold::Resize {
            seen.insert(format!("edges {}", state.drag.edges));
        }
        if i % 20 == 0 {
            check_list(&state, &mut list);
            shapes = shapes.max(list.count);
            letters = letters.max(list.text_count);
        }
    }
    (seen, shapes, letters)
}

#[test]
fn millions_of_random_events_leave_the_desktop_in_order() {
    let runs: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = (1..=SEEDS).map(|seed| s.spawn(move || storm(seed))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let seen: HashSet<_> = runs.iter().flat_map(|r| r.0.iter().cloned()).collect();
    // A storm that never gets anywhere would prove nothing.
    let mut expected: Vec<String> = Vec::new();
    let popups = ["Start", "Menu", "Switcher", "List", "Notes", "Bar", "Snip"];
    expected.extend(popups.map(String::from));
    for name in ["Move", "Resize", "Scroll", "App", "scrolled"] {
        expected.push(name.into());
    }
    for name in ["busy", "notice", "file found", "leaving", "unsaved", "noted", "pinned"] {
        expected.push(name.into());
    }
    for name in ["all programs", "on top", "overflow", "told", "focus", "saved", "hung"] {
        expected.push(name.into());
    }
    for name in ["ruled", "firewall asks", "terminal asks", "logged", "settings file", "contrast"] {
        expected.push(name.into());
    }
    for snap in
        ["Full", "Left", "Right", "TopLeft", "TopRight", "BottomLeft", "BottomRight", "Free"]
    {
        expected.push(format!("snap {snap}"));
        expected.push(format!("preview {snap}"));
    }
    expected.extend([1, 2, 4, 5, 6, 8, 9, 10].map(|e| format!("edges {e}")));
    expected.extend(built().into_iter().map(|a| format!("app {a:?}")));
    expected.extend((0..3).map(|s| format!("scale {s}")));
    expected.extend((0..=WINDOWS).map(|n| format!("{n} windows")));
    for what in expected {
        assert!(seen.contains(&what), "the storm never reached: {what}");
    }
    let most = |pick: fn(&(HashSet<String>, u32, u32)) -> u32| runs.iter().map(pick).max();
    let (shapes, letters) = (most(|r| r.1).unwrap(), most(|r| r.2).unwrap());
    println!("most in one picture: {shapes} of {SHAPES} shapes, {letters} of {TEXT} letters");
}

#[test]
fn squares_do_not_change_the_picture() {
    let font = Font::new(font::file());
    let mut list = zeroed::<List>();
    let mut random = Storm::new(99);
    for dark in 0..2 {
        let mut state = zeroed::<State>();
        state.start(700, 500, &font);
        for _ in 0..3000 {
            let e = random.event(&state);
            // Keep the picture small, so that the test is quick.
            if !matches!(e.kind, Kind::Screen) {
                event(&mut state, &mut list, &e);
            }
        }
        state.look.dark = dark;
        event(&mut state, &mut list, &Event::new(Kind::KeyDown, key::SUPER, 0, 0));
        event(&mut state, &mut list, &Event::new(Kind::KeyUp, key::SUPER, 0, 0));
        layout(&state, &font, &mut list);
        let (columns, rows) = (tiles(list.width), tiles(list.height));
        let mut bins = vec![Bin::EMPTY; (columns * rows) as usize];
        // With this, every pixel goes through every shape instead.
        let all = vec![Bin { count: CROWDED, ..Bin::EMPTY }; bins.len()];
        for (i, bin) in bins.iter_mut().enumerate() {
            bin.fill(&list, i as i32 % columns, i as i32 / columns);
        }
        let colour =
            |list: &List, bins: &[Bin], x, y| shade(list, &state.pixels, bins, &font, x, y);
        assert!(bins.iter().all(|b| b.count > 0 && b.count < list.count));
        for y in 0..list.height {
            for x in 0..list.width {
                let (a, b) = (colour(&list, &bins, x, y), colour(&list, &all, x, y));
                assert_eq!(a, b, "at {x},{y}");
            }
        }
    }
}

#[test]
fn the_same_events_always_give_the_same_desktop() {
    let run = || {
        let mut state = zeroed::<State>();
        state.start(1600, 900, &Font::new(font::file()));
        let mut list = zeroed::<List>();
        let mut random = Storm::new(7);
        for _ in 0..20_000 {
            let e = random.event(&state);
            event(&mut state, &mut list, &e);
        }
        state
    };
    assert!(run().bytes() == run().bytes());
}
