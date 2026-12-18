//! What windows do when they are clicked, dragged and switched.

mod common;

use chos_desktop::apps::App;
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::geom::Rect;
use chos_desktop::state::{NONE, Popup, Snap, Spot, WINDOWS};
use common::{Desk, centre};

/// Two overlapping windows: Settings behind, About in front.
fn two() -> (Desk, u32, u32) {
    let mut d = Desk::new(1600, 900);
    let settings = d.open_app(App::Settings);
    let about = d.open_app(App::About);
    (d, settings, about)
}

#[test]
fn a_click_brings_a_window_to_the_front() {
    let (mut d, settings, about) = two();
    assert_eq!(d.active, about);
    let behind = d.area(settings);
    let corner = (behind.x + 40, behind.y + 60);
    assert!(!d.area(about).contains(corner.0, corner.1));
    d.click(corner);
    assert_eq!(d.active, settings);
    assert_eq!(d.order[..2], [about, settings]);
    // Now a place where both overlap belongs to the other window.
    d.go(centre(d.area(about)));
    assert_eq!(d.hit(d.pointer_x, d.pointer_y).index, settings);
}

#[test]
fn clicking_the_desktop_takes_the_keyboard_away_from_windows() {
    let (mut d, ..) = two();
    d.click((1500, 700));
    assert_eq!((d.active, d.spot()), (NONE, Spot::Desktop));
}

#[test]
fn dragging_the_title_moves_a_window_and_nothing_else() {
    let (mut d, settings, about) = two();
    let (before, other) = (d.area(about), d.area(settings));
    let (x, y) = d.grip(about);
    d.drag((x, y), (x + 100, y + 60));
    assert_eq!(d.area(about), before.moved(100, 60));
    assert_eq!(d.area(settings), other);
    // After letting go, the window stays.
    d.go((10, 400));
    assert_eq!(d.area(about), before.moved(100, 60));
}

#[test]
fn a_shaky_click_does_not_move_a_window() {
    let (mut d, _, about) = two();
    let before = d.area(about);
    let (x, y) = d.grip(about);
    d.drag((x, y), (x + 2, y - 3));
    assert_eq!(d.area(about), before);
}

#[test]
fn escape_puts_a_dragged_window_back() {
    let (mut d, _, about) = two();
    let before = d.area(about);
    d.go(d.grip(about));
    d.down();
    d.go((1300, 600));
    assert_ne!(d.area(about), before);
    d.key(key::ESCAPE);
    assert_eq!(d.area(about), before);
    d.go((200, 300));
    d.up();
    assert_eq!(d.area(about), before);
}

#[test]
fn every_edge_and_corner_resizes_its_own_side() {
    // Which way to pull, and how the left, top, right and bottom should move.
    let pulls = [
        ((-1, 0), [1, 0, 0, 0]),
        ((1, 0), [0, 0, 1, 0]),
        ((0, -1), [0, 1, 0, 0]),
        ((0, 1), [0, 0, 0, 1]),
        ((-1, -1), [1, 1, 0, 0]),
        ((1, -1), [0, 1, 1, 0]),
        ((-1, 1), [1, 0, 0, 1]),
        ((1, 1), [0, 0, 1, 1]),
    ];
    for ((dx, dy), moves) in pulls {
        for out in [-30, 30] {
            let (mut d, _, about) = two();
            let a = d.area(about);
            let side = |way: i32, low: i32, size: i32| match way {
                -1 => low - 3,
                1 => low + size + 2,
                _ => low + size / 2,
            };
            let from = (side(dx, a.x, a.w), side(dy, a.y, a.h));
            d.go(from);
            assert_eq!(d.spot(), Spot::Edge, "at {dx},{dy}");
            d.drag(from, (from.0 + dx * out, from.1 + dy * out));
            let b = d.area(about);
            let moved = [b.x - a.x, b.y - a.y, b.right() - a.right(), b.bottom() - a.bottom()];
            let ways = [-out, -out, out, out];
            for i in 0..4 {
                assert_eq!(moved[i], moves[i] * ways[i], "side {i} for {dx},{dy} by {out}");
            }
        }
    }
}

#[test]
fn a_window_stops_shrinking_at_its_smallest_size() {
    let (mut d, _, about) = two();
    let a = d.area(about);
    let [w, h] = d.smallest(App::About);
    // Pulling the left and top edges far to the right and down must not push the
    // other two edges.
    d.drag((a.x - 3, a.y - 3), (a.right() + 300, a.bottom() + 100));
    assert_eq!(d.area(about), Rect::new(a.right() - w, a.bottom() - h, w, h));
}

#[test]
fn double_clicking_the_title_fills_the_screen_and_back() {
    let (mut d, _, about) = two();
    let before = d.area(about);
    d.double_click(d.grip(about));
    assert_eq!((d.window(about).snap, d.area(about)), (Snap::Full, Rect::new(0, 0, 1600, 852)));
    d.double_click(d.grip(about));
    assert_eq!((d.window(about).snap, d.area(about)), (Snap::Free, before));
    // Two slow clicks are not a double click.
    d.click(d.grip(about));
    d.click(d.grip(about));
    assert_eq!(d.window(about).snap, Snap::Free);
}

#[test]
fn the_title_buttons_work() {
    let (mut d, settings, about) = two();
    let before = d.area(about);
    d.title_click(about, 1);
    assert_eq!(d.window(about).snap, Snap::Full);
    d.title_click(about, 1);
    assert_eq!(d.area(about), before);
    d.title_click(about, 2);
    assert!(!d.shows(about) && d.active == settings);
    d.title_click(settings, 0);
    assert_eq!((d.window(settings).open, d.count, d.active), (0, 1, NONE));
}

#[test]
fn letting_go_somewhere_else_cancels_a_button() {
    let (mut d, _, about) = two();
    d.go(centre(d.title_button(about, 0)));
    d.down();
    d.go((1500, 700));
    d.up();
    assert_eq!(d.count, 2);
}

#[test]
fn dragging_to_an_edge_snaps_with_a_preview() {
    let halves = [
        ((0, 400), Snap::Left, Rect::new(0, 0, 800, 852)),
        ((1599, 400), Snap::Right, Rect::new(800, 0, 800, 852)),
        ((800, 0), Snap::Full, Rect::new(0, 0, 1600, 852)),
        ((0, 10), Snap::TopLeft, Rect::new(0, 0, 800, 426)),
        ((1599, 10), Snap::TopRight, Rect::new(800, 0, 800, 426)),
        ((0, 800), Snap::BottomLeft, Rect::new(0, 426, 800, 426)),
        ((1599, 800), Snap::BottomRight, Rect::new(800, 426, 800, 426)),
    ];
    for (to, snap, area) in halves {
        let (mut d, _, about) = two();
        let before = d.area(about);
        d.go(d.grip(about));
        d.down();
        d.go((700, 500));
        assert_eq!(d.preview().w, 0);
        d.go(to);
        let preview = d.preview();
        assert!(preview.w > 0 && preview.meet(&area) == preview, "{snap:?}");
        assert_eq!(d.window(about).snap, Snap::Free);
        d.up();
        assert_eq!((d.window(about).snap, d.area(about)), (snap, area));
        assert_eq!(d.preview().w, 0);

        // Pulling it away gives it its old size back, still under the pointer.
        let grip = d.grip(about);
        d.drag(grip, (820, 300));
        let free = d.area(about);
        assert_eq!((d.window(about).snap, free.w, free.h), (Snap::Free, before.w, before.h));
        assert!(d.title(about).contains(820, 300));
    }
}

#[test]
fn a_snapped_window_remembers_where_it_was() {
    let (mut d, _, about) = two();
    let before = d.area(about);
    d.drag(d.grip(about), (0, 400));
    d.double_click(d.grip(about));
    assert_eq!(d.window(about).snap, Snap::Full);
    d.double_click(d.grip(about));
    assert_eq!(d.area(about), before);
}

#[test]
fn the_windows_key_and_arrows_snap() {
    let (mut d, _, about) = two();
    let before = d.area(about);
    for (code, snap) in [
        (key::LEFT, Snap::Left),
        (key::UP, Snap::TopLeft),
        (key::RIGHT, Snap::Right),
        (key::DOWN, Snap::BottomRight),
        (key::UP, Snap::Right),
        (key::UP, Snap::TopRight),
        (key::UP, Snap::Full),
        (key::DOWN, Snap::Free),
    ] {
        d.with(key::SUPER, code);
        assert_eq!(d.window(about).snap, snap);
    }
    assert_eq!(d.area(about), before);
    assert_eq!(d.popup, Popup::None, "the Windows key was not pressed alone");
    d.with(key::SUPER, key::DOWN);
    assert!(!d.shows(about));
}

#[test]
fn the_taskbar_opens_minimises_and_restores() {
    let mut d = Desk::new(1600, 900);
    d.task_click(App::Settings);
    let slot = d.active;
    let before = d.area(slot);
    assert_eq!(d.count, 1);
    d.task_click(App::Settings);
    assert!(!d.shows(slot) && d.active == NONE);
    d.task_click(App::Settings);
    assert!(d.shows(slot) && d.active == slot);
    assert_eq!((d.count, d.area(slot)), (1, before));
}

#[test]
fn the_taskbar_goes_through_all_windows_of_an_app() {
    let mut d = Desk::new(1600, 900);
    let slots = [0; 3].map(|_| d.open_app(App::About));
    assert_eq!(d.windows_of(App::About), 3);
    let mut seen = Vec::new();
    for _ in 0..3 {
        d.task_click(App::About);
        seen.push(d.active);
    }
    assert_eq!(seen, slots);
}

#[test]
fn settings_has_only_one_window() {
    let (mut d, settings, _) = two();
    assert_eq!(d.open_app(App::Settings), settings);
    assert_eq!(d.count, 2);
}

#[test]
fn there_is_a_limit_to_the_number_of_windows() {
    let mut d = Desk::new(1600, 900);
    for _ in 0..WINDOWS + 3 {
        d.open_app(App::About);
    }
    assert_eq!(d.count as usize, WINDOWS);
    // Settings cannot open now, and nothing breaks.
    d.task_click(App::Settings);
    assert_eq!(d.windows_of(App::Settings), 0);
}

#[test]
fn alt_tab_switches_to_the_last_used_window_first() {
    let mut d = Desk::new(1600, 900);
    let [a, b, c] = [0; 3].map(|_| d.open_app(App::About));
    d.with(key::ALT, key::TAB);
    assert_eq!(d.active, b);
    d.with(key::ALT, key::TAB);
    assert_eq!(d.active, c);

    d.hold(key::ALT);
    d.key(key::TAB);
    d.key(key::TAB);
    assert!(d.shows_popup(Popup::Switcher) && d.active == c);
    d.release(key::ALT);
    assert_eq!((d.active, d.popup), (a, Popup::None));

    // Backwards, and the other key that does the same.
    d.hold(key::ALT);
    d.with(key::SHIFT, b'`' as u32);
    d.release(key::ALT);
    assert_eq!(d.active, b);
}

#[test]
fn alt_tab_can_be_cancelled_and_brings_back_minimised_windows() {
    let (mut d, settings, about) = two();
    d.hold(key::ALT);
    d.key(key::TAB);
    d.key(key::ESCAPE);
    d.release(key::ALT);
    assert_eq!((d.active, d.popup), (about, Popup::None));

    d.minimise(settings);
    d.with(key::ALT, key::TAB);
    assert!(d.active == settings && d.shows(settings));

    // With no window in use, it goes to the last one used.
    d.click((1500, 700));
    d.with(key::ALT, key::TAB);
    assert_eq!(d.active, settings);
}

#[test]
fn alt_f4_closes_the_window_in_use() {
    let (mut d, settings, about) = two();
    d.with(key::ALT, key::F4);
    assert_eq!((d.window(about).open, d.active), (0, settings));
}

#[test]
fn show_desktop_puts_windows_away_and_back() {
    let (mut d, settings, about) = two();
    let third = d.open_app(App::About);
    d.minimise(third);
    d.click(centre(d.corner()));
    assert!(!d.shows(settings) && !d.shows(about) && d.active == NONE);
    d.with(key::SUPER, b'D' as u32);
    assert!(d.shows(settings) && d.shows(about) && d.active == about);
    assert!(!d.shows(third), "it was minimised before, so it stays that way");
}

#[test]
fn windows_cannot_be_dragged_out_of_reach() {
    for step in 0..3 {
        for to in [(0, 899), (1599, 899), (0, 0), (1599, 0), (800, 899), (1599, 450)] {
            let mut d = Desk::new(1600, 900);
            d.set_scale(step);
            let about = d.open_app(App::About);
            // Take it near an end of the title bar, so that most of it can leave.
            for end in [0, 1] {
                let title = d.title(about);
                let free = d.title_button(about, 2).x;
                let x = if end == 0 { title.x + 10 } else { free - 10 };
                d.go((x, title.y + 10));
                d.down();
                d.go(to);
                // Not letting go at once: `check` looks at every step.
                d.go((to.0 + 1, to.1 - 1));
                d.up();
                d.snap(about, Snap::Free);
                let title = d.title(about);
                let free = Rect { w: title.w - 3 * d.px(46), ..title };
                let seen = free.meet(&d.work());
                assert!(seen.w >= d.px(60) && seen.h == title.h, "{to:?} {seen:?}");
            }
        }
    }
}

#[test]
fn a_smaller_screen_brings_windows_back_onto_it() {
    let (mut d, _, about) = two();
    d.drag(d.grip(about), (1500, 820));
    assert!(d.area(about).meet(&d.work()) != d.area(about));
    d.send(Event::new(Kind::Screen, 0, 700, 500));
    assert_eq!((d.screen_w, d.screen_h), (700, 500));
    assert_eq!(d.area(about).meet(&d.work()), d.area(about));
    // Sizes no screen has are brought into range.
    d.send(Event::new(Kind::Screen, 0, -5, i32::MAX));
    assert_eq!((d.screen_w, d.screen_h), (640, 2160));
}

#[test]
fn losing_the_keyboard_lets_go_of_everything() {
    let (mut d, _, about) = two();
    let before = d.area(about);
    d.hold(key::ALT);
    d.go(d.grip(about));
    d.down();
    d.go((1200, 600));
    d.send(Event::new(Kind::Away, 0, 0, 0));
    assert_eq!((d.held, d.area(about)), (0, before));
    d.go((300, 300));
    assert_eq!(d.area(about), before);
}
