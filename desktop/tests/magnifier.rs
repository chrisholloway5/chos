//! Magnifier: it shows exactly what is on the screen, only larger.

mod common;

use chos_desktop::apps::{self, App, Title};
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::geom::{Rect, max};
use chos_desktop::list::Lens;
use chos_desktop::state::{NONE, WINDOWS};
use common::{Desk, centre};

const WIDTH: i32 = 1600;
const HEIGHT: i32 = 1000;
const PLUS: u32 = b'=' as u32;
const MINUS: u32 = b'-' as u32;

fn desk() -> Desk {
    let mut d = Desk::new(WIDTH, HEIGHT);
    d.wait(1);
    d
}

fn lens(d: &mut Desk) -> Lens {
    d.look_at().lens
}

/// The part of the screen that can be seen in it.
fn source(lens: &Lens) -> Rect {
    let part = |size: i32| (size + lens.zoom - 1) / lens.zoom;
    Rect::new(lens.from[0], lens.from[1], part(lens.area.w), part(lens.area.h))
}

/// True if two colours are the same but for the fine grain, which depends on the place.
fn alike(a: u32, b: u32) -> bool {
    [0, 8, 16].iter().all(|s| (a >> s & 255).abs_diff(b >> s & 255) <= 1)
}

/// Compares every pixel of the lens with `before`, the screen without the Magnifier.
/// Near the pointer it may differ, if `but` says so: its shape depends on what it is on.
fn is_right(d: &mut Desk, before: &[u32], but: i32) {
    let lens = lens(d);
    let now = d.colours_shown();
    for y in 0..lens.area.h {
        for x in 0..lens.area.w {
            let here = ((lens.area.y + y) * WIDTH + lens.area.x + x) as usize;
            let (from_x, from_y) = (lens.from[0] + x / lens.zoom, lens.from[1] + y / lens.zoom);
            if max((from_x - d.pointer_x).abs(), (from_y - d.pointer_y).abs()) < but {
                continue;
            }
            let (is, was) = (now[here], before[(from_y * WIDTH + from_x) as usize]);
            assert!(alike(is, was), "{is:06x} and not {was:06x} at {x}, {y}");
        }
    }
}

#[test]
fn it_shows_the_screen_enlarged() {
    let mut d = desk();
    d.open_app(App::Files);
    d.go((600, 420));
    let before = d.colours_shown();
    d.open_app(App::Magnifier);
    for zoom in 2..=8 {
        d.go((601, 420));
        d.go((600, 420));
        let lens = lens(&mut d);
        assert_eq!(lens.zoom, zoom);
        assert_eq!(centre(source(&lens)), (600, 420));
        is_right(&mut d, &before, 0);
        d.with(key::SUPER, PLUS);
    }
    assert_eq!(lens(&mut d).zoom, 8, "that is the most");
}

#[test]
fn it_looks_through_itself() {
    let mut d = desk();
    let editor = d.open_app(App::Editor);
    d.type_text("Behind");
    // The editor fills the screen, so that the Magnifier is in front of it.
    d.double_click(d.title_middle(editor));
    d.go((1300, 200));
    let before = d.colours_shown();
    let slot = d.open_app(App::Magnifier);
    d.go((1299, 200));
    d.go((1300, 200));
    let area = d.area(slot);
    let lens = lens(&mut d);
    let from = source(&lens);
    assert!(area.contains(from.x, from.y) && area.contains(from.right() - 1, from.bottom() - 1));
    is_right(&mut d, &before, 24);
    d.check().unwrap();
}

#[test]
fn it_follows_what_was_used_last() {
    let mut d = desk();
    d.open_app(App::Editor);
    d.open_app(App::Magnifier);
    d.with(key::SUPER, PLUS);
    d.go((1500, 900));
    let shown = source(&lens(&mut d));
    assert!(shown.contains(1500, 900));
    let mut last = shown;
    for line in ["one", "two", "three"] {
        d.type_text(line);
        let mark = d.look_at().mark;
        let shown = source(&lens(&mut d));
        assert!(shown.contains(mark[0], mark[1]) && shown != last);
        assert!(!shown.contains(1500, 900));
        last = shown;
        d.key(key::ENTER);
    }
    // It does not jump while the mark blinks.
    let shown = source(&lens(&mut d));
    for _ in 0..8 {
        d.wait(200);
        assert_eq!(source(&lens(&mut d)), shown);
    }
    d.go((1500, 900));
    d.go((1501, 900));
    assert!(source(&lens(&mut d)).contains(1501, 900));
}

/// Nobody can lose sight of the keyboard: wherever it is, the lens shows that place.
#[test]
fn it_follows_the_keyboard_everywhere() {
    let mut d = desk();
    d.open_app(App::Magnifier);
    for app in [App::Terminal, App::Paint, App::Settings, App::Characters, App::Calculator] {
        d.open_app(app);
        for _ in 0..3 {
            d.key(key::TAB);
            let mark = d.look_at().mark;
            assert!(mark[0] >= 0, "{} does not say where its keyboard is", app as u32);
            assert!(source(&lens(&mut d)).contains(mark[0], mark[1]));
        }
    }
    d.key(key::SUPER);
    let mut places = Vec::new();
    for _ in 0..3 {
        d.key(key::RIGHT);
        places.push(d.look_at().mark);
    }
    places.dedup();
    assert_eq!(places.len(), 3, "each choice in the start menu is somewhere else");
    d.type_text("pai");
    let mark = d.look_at().mark;
    assert!(source(&lens(&mut d)).contains(mark[0], mark[1]));
}

#[test]
fn it_never_shows_more_than_the_screen() {
    let mut d = desk();
    let slot = d.open_app(App::Magnifier);
    let screen = Rect::new(0, 0, WIDTH, HEIGHT);
    let corners = [(0, 0), (WIDTH - 1, 0), (0, HEIGHT - 1), (WIDTH - 1, HEIGHT - 1)];
    for _ in 2..=8 {
        for corner in corners {
            d.go(corner);
            let shown = source(&lens(&mut d));
            assert!(shown.contains(corner.0, corner.1));
            assert_eq!(shown.meet(&screen), shown);
        }
        d.with(key::SUPER, PLUS);
    }
    // Partly outside of the screen, and then as large as the screen.
    let title = d.title_middle(slot);
    d.drag(title, (WIDTH - 1, HEIGHT - 100));
    d.colours_shown();
    let title = d.title_middle(slot);
    d.double_click((title.0.min(WIDTH - 20), title.1));
    d.colours_shown();
    for (width, height) in [(640, 480), (1024, 600), (3840, 2160)] {
        d.send(Event::new(Kind::Screen, 0, width, height));
        d.go((width - 1, height - 1));
        let lens = lens(&mut d);
        if lens.zoom > 0 {
            let screen = Rect::new(0, 0, width, height);
            let shown = source(&lens);
            assert_eq!(shown.meet(&screen), shown);
            assert_eq!(lens.area.meet(&screen), lens.area);
        }
    }
}

#[test]
fn the_windows_key_opens_and_closes_it() {
    let mut d = desk();
    let editor = d.open_app(App::Editor);
    let is_open = |d: &Desk| {
        (0..WINDOWS as u32).any(|i| d.window(i).open != 0 && d.window(i).app == App::Magnifier)
    };
    d.with(key::SUPER, MINUS);
    assert!(!is_open(&d), "there is nothing to make smaller");
    d.with(key::SUPER, PLUS);
    assert!(is_open(&d) && lens(&mut d).zoom == 2);
    assert_eq!(d.active, editor, "typing goes on");
    d.with(key::SUPER, PLUS);
    d.with(key::SUPER, PLUS);
    d.with(key::SUPER, MINUS);
    assert_eq!(lens(&mut d).zoom, 3);
    d.with(key::SUPER, key::ESCAPE);
    assert!(!is_open(&d) && d.active == editor);
    assert_eq!(lens(&mut d).zoom, 0);
    d.with(key::SUPER, PLUS);
    assert_eq!(lens(&mut d).zoom, 3, "it is as it was left");
    // Nothing of that was typed.
    let mut title = Title::new();
    apps::title(&d, editor, &mut title);
    assert!(!title.bytes().starts_with(b"*"));
    assert_ne!(d.active, NONE);
}

/// The button for more and less works with the mouse.
#[test]
fn the_buttons_change_the_zoom() {
    let mut d = desk();
    let slot = d.open_app(App::Magnifier);
    let part = apps::part(&d, slot, 1);
    let area = part.area;
    d.click((area.right() - 8, centre(area).1));
    assert_eq!(lens(&mut d).zoom, 3);
    d.click((area.x + 8, centre(area).1));
    assert_eq!(lens(&mut d).zoom, 2);
    d.go(centre(area));
    d.wheel(1);
    d.check().unwrap();
}
