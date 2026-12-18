//! Paint: drawing with every tool, going back, selecting, and saving.

mod common;

use chos_desktop::apps::{self, App};
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::list::Form;
use chos_desktop::state::{NONE, WINDOWS};
use common::{Desk, Hand};

const WHITE: u32 = 0xff_ffff;
const RED: u32 = 0xe03c3c;

fn desk() -> Desk {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    d.open_app(App::Paint);
    d
}

/// The canvas on the screen: its number, and where it is. It comes before what floats on it.
fn canvas(d: &mut Desk) -> (u32, [i32; 4]) {
    let list = d.look_at();
    let shapes = &list.shapes[..list.count as usize];
    let found = shapes.iter().find(|s| s.form == Form::Picture).expect("a canvas");
    (found.set, found.area.map(|n| n as i32))
}

/// The place on the screen of a pixel, at 100%.
fn at(d: &mut Desk, x: i32, y: i32) -> (i32, i32) {
    let (_, area) = canvas(d);
    (area[0] + x, area[1] + y)
}

fn pixel(d: &mut Desk, x: i32, y: i32) -> u32 {
    let (number, _) = canvas(d);
    d.pixel(number, x, y)
}

fn size(d: &mut Desk) -> [i32; 2] {
    let (number, _) = canvas(d);
    let whole = d.picture(number);
    [whole.w, whole.h]
}

/// Everything on the canvas.
fn all(d: &mut Desk) -> (i32, Vec<u32>) {
    let (number, _) = canvas(d);
    (d.picture(number).w, d.colours(number).iter().map(|c| c & WHITE).collect())
}

/// Drags the mouse through some pixels.
fn stroke(d: &mut Desk, points: &[[i32; 2]]) {
    let start = at(d, points[0][0], points[0][1]);
    d.go(start);
    d.down();
    for &[x, y] in &points[1..] {
        let to = at(d, x, y);
        d.go(to);
    }
    d.up();
}

fn click(d: &mut Desk, x: i32, y: i32) {
    let place = at(d, x, y);
    d.go(place);
    d.down();
    d.up();
    // Two clicks in one place are not a double click here.
    d.wait(1000);
}

fn settle(d: &mut Desk) {
    for _ in 0..40 {
        d.wait(10);
    }
}

/// Presses the part with this number in the window.
fn press(d: &mut Desk, id: u32) {
    let part = chos_desktop::apps::part(d, d.active, id);
    assert_eq!(part.id(), id);
    d.click(common::centre(part.area));
}

/// Gives a control another value.
fn set(d: &mut Desk, id: u32, value: i32) {
    let slot = d.active;
    chos_desktop::apps::set(d, slot, id, value);
}

// Some of the numbers that Paint gives to its parts.
const TURN: u32 = 11;
const ACROSS: u32 = 12;
const OVER: u32 = 13;
const PAPER: u32 = 51;
const MIX: u32 = 53;
const INSIDE: u32 = 61;
const CROP: u32 = 68;
/// Red, in the row of colours.
const RED_POT: u32 = 103;

fn undo(d: &mut Desk) {
    d.with(key::CTRL, b'Z' as u32);
}

fn redo(d: &mut Desk) {
    d.with(key::CTRL, b'Y' as u32);
}

#[test]
fn a_stroke_can_be_undone_and_done_again() {
    let mut d = desk();
    let empty = all(&mut d);
    assert!(empty.1.iter().all(|&c| c == WHITE));
    press(&mut d, RED_POT);
    d.type_text("b");
    stroke(&mut d, &[[100, 100], [200, 120], [220, 300]]);
    assert_eq!(pixel(&mut d, 150, 110), RED);
    assert!(d.sees("*Untitled - Paint"));
    let drawn = all(&mut d);
    // The edges are soft.
    assert!(drawn.1.iter().any(|&c| c != WHITE && c != RED));
    stroke(&mut d, &[[300, 300], [310, 310]]);
    undo(&mut d);
    assert!(all(&mut d) == drawn);
    undo(&mut d);
    assert!(all(&mut d) == empty);
    assert!(d.sees("Untitled - Paint") && !d.sees("*Untitled"));
    undo(&mut d);
    redo(&mut d);
    assert!(all(&mut d) == drawn);
    // Escape takes back what is being drawn now.
    let place = at(&mut d, 400, 100);
    d.go(place);
    d.down();
    d.go((place.0 + 80, place.1));
    assert!(all(&mut d) != drawn);
    d.key(key::ESCAPE);
    d.go((place.0 + 100, place.1));
    d.up();
    assert!(all(&mut d) == drawn);
}

#[test]
fn a_brush_that_crosses_its_own_line_leaves_no_mark() {
    let mut d = desk();
    d.type_text("b]]]]]]");
    stroke(&mut d, &[[50, 50], [250, 73]]);
    let once = all(&mut d);
    undo(&mut d);
    stroke(&mut d, &[[50, 50], [250, 73], [50, 50], [250, 73]]);
    assert!(all(&mut d) == once);
}

#[test]
fn a_shape_follows_the_mouse_and_leaves_nothing_behind() {
    let mut d = desk();
    press(&mut d, RED_POT);
    for (letter, inside) in [("r", false), ("o", false), ("l", true)] {
        d.type_text(letter);
        stroke(&mut d, &[[100, 100], [300, 250]]);
        let direct = all(&mut d);
        assert_eq!(pixel(&mut d, 200, 175) == RED, inside, "{letter}");
        undo(&mut d);
        stroke(&mut d, &[[100, 100], [700, 420], [20, 10], [130, 400], [300, 250]]);
        assert!(all(&mut d) == direct, "{letter}");
        undo(&mut d);
    }
}

#[test]
fn boxes_and_ellipses_have_the_right_size_and_colours() {
    let mut d = desk();
    press(&mut d, RED_POT);
    // The second colour becomes blue with the right button.
    let blue = chos_desktop::apps::part(&d, d.active, 118).area;
    d.right_click(common::centre(blue));
    d.key(key::ESCAPE);
    d.type_text("r");
    set(&mut d, INSIDE, 2);
    stroke(&mut d, &[[10, 20], [60, 50]]);
    let (w, pixels) = all(&mut d);
    let [mut red, mut blue] = [0, 0];
    for (i, &colour) in pixels.iter().enumerate() {
        let (x, y) = (i as i32 % w, i as i32 / w);
        let inside = (10..=60).contains(&x) && (20..=50).contains(&y);
        let middle = (13..=57).contains(&x) && (23..=47).contains(&y);
        let expected = if middle { 0x3a6fd8 } else { [WHITE, RED][inside as usize] };
        assert_eq!(colour, expected, "{x} {y}");
        red += (colour == RED) as i32;
        blue += (colour == 0x3a6fd8) as i32;
    }
    assert_eq!((red, blue), (51 * 31 - 45 * 25, 45 * 25));

    // An ellipse is the same from all sides, and touches its box.
    undo(&mut d);
    d.type_text("o");
    stroke(&mut d, &[[100, 100], [180, 140]]);
    let (w, pixels) = all(&mut d);
    let find = |x: i32, y: i32| pixels[(y * w + x) as usize];
    for y in 95..146 {
        for x in 95..186 {
            assert_eq!(find(x, y), find(280 - x, 240 - y), "{x} {y}");
            if !(100..=180).contains(&x) || !(100..=140).contains(&y) {
                assert_eq!(find(x, y), WHITE);
            }
        }
    }
    assert_ne!(find(140, 100), WHITE);
    assert_ne!(find(100, 120), WHITE);
    assert_eq!(find(140, 120), 0x3a6fd8);

    // With Shift, both sides are the same.
    undo(&mut d);
    d.hold(key::SHIFT);
    stroke(&mut d, &[[300, 100], [380, 110]]);
    d.release(key::SHIFT);
    assert_ne!(pixel(&mut d, 340, 180), WHITE);
    assert_eq!(pixel(&mut d, 340, 181), WHITE);
}

/// Fills a place the slow, simple way.
fn flood(w: i32, pixels: &mut [u32], x: i32, y: i32, colour: u32) {
    let h = pixels.len() as i32 / w;
    let seed = pixels[(y * w + x) as usize];
    let like = |c: u32| {
        (0..3).all(|i| {
            let part = |c: u32| (c >> (8 * i) & 0xff) as i32;
            (part(c) - part(seed)).abs() <= 25
        })
    };
    let (mut open, mut seen) = (vec![(x, y)], vec![false; pixels.len()]);
    seen[(y * w + x) as usize] = true;
    while let Some((x, y)) = open.pop() {
        for (nx, ny) in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
            let at = (ny * w + nx) as usize;
            if nx >= 0 && ny >= 0 && nx < w && ny < h && !seen[at] && like(pixels[at]) {
                seen[at] = true;
                open.push((nx, ny));
            }
        }
    }
    for (pixel, seen) in pixels.iter_mut().zip(seen) {
        if seen {
            *pixel = colour;
        }
    }
}

#[test]
fn filling_goes_exactly_as_far_as_it_should() {
    let mut d = desk();
    // A long way round: walls that leave one gap each, in turns at the top and the bottom.
    d.type_text("p");
    for i in 0..30 {
        let x = 20 + i * 25;
        let (top, bottom) = if i % 2 == 0 { (0, 430) } else { (20, 449) };
        stroke(&mut d, &[[x, top], [x, bottom]]);
    }
    d.type_text("b");
    stroke(&mut d, &[[100, 100], [600, 400], [300, 50]]);
    press(&mut d, RED_POT);
    d.type_text("f");
    for (x, y) in [(5, 5), (790, 300), (100, 100), (130, 440)] {
        let (w, mut expected) = all(&mut d);
        let before = expected.clone();
        flood(w, &mut expected, x, y, RED);
        click(&mut d, x, y);
        let mut ticks = 0;
        while d.sees("Filling") {
            d.wait(10);
            ticks += 1;
            assert!(ticks < 100);
        }
        assert!(all(&mut d).1 == expected, "from {x}, {y}");
        undo(&mut d);
        assert!(all(&mut d).1 == before);
    }
    // Escape stops it, and then nothing is filled.
    let (_, before) = all(&mut d);
    let place = at(&mut d, 5, 5);
    d.click(place);
    d.key(key::ESCAPE);
    settle(&mut d);
    assert!(all(&mut d).1 == before);
}

#[test]
fn a_part_can_be_selected_moved_copied_and_cut_out() {
    let mut d = desk();
    press(&mut d, RED_POT);
    d.type_text("r");
    set(&mut d, INSIDE, 1);
    stroke(&mut d, &[[100, 100], [119, 109]]);
    let first = all(&mut d);
    d.type_text("s");
    stroke(&mut d, &[[100, 100], [119, 109]]);
    assert!(d.sees("20 × 10 of 800 × 450"));
    // Moved with the mouse, and one more with the keyboard.
    stroke(&mut d, &[[105, 105], [305, 205]]);
    d.key(key::RIGHT);
    click(&mut d, 500, 400);
    let moved = all(&mut d);
    let count = |pixels: &[u32]| pixels.iter().filter(|&&c| c == RED).count();
    assert_eq!(count(&moved.1), 200);
    assert_eq!(pixel(&mut d, 301, 200), RED);
    assert_eq!(pixel(&mut d, 300, 200), WHITE);
    undo(&mut d);
    assert!(all(&mut d) == first);

    // Escape puts it back as it was.
    stroke(&mut d, &[[100, 100], [119, 109]]);
    stroke(&mut d, &[[105, 105], [305, 205]]);
    d.key(key::ESCAPE);
    assert!(all(&mut d) == first);

    // Copied twice.
    stroke(&mut d, &[[100, 100], [119, 109]]);
    d.with(key::CTRL, b'C' as u32);
    d.with(key::CTRL, b'V' as u32);
    stroke(&mut d, &[[5, 5], [405, 405]]);
    d.with(key::CTRL, b'V' as u32);
    click(&mut d, 500, 400);
    assert_eq!(count(&all(&mut d).1), 600);
    undo(&mut d);
    undo(&mut d);
    assert!(all(&mut d) == first);

    // Only the selected part stays.
    stroke(&mut d, &[[95, 95], [124, 114]]);
    press(&mut d, CROP);
    assert_eq!(size(&mut d), [30, 20]);
    let (_, small) = all(&mut d);
    assert_eq!(count(&small), 200);
    assert_eq!((small[0], small[5 * 30 + 5]), (WHITE, RED));
    undo(&mut d);
    assert!(all(&mut d) == first);

    d.with(key::CTRL, b'A' as u32);
    d.with(key::CTRL, b'X' as u32);
    assert_eq!(count(&all(&mut d).1), 0);
    undo(&mut d);
    assert!(all(&mut d) == first);
    stroke(&mut d, &[[100, 100], [109, 109]]);
    d.key(key::DELETE);
    assert_eq!(count(&all(&mut d).1), 100);
    d.check().unwrap();
}

#[test]
fn text_is_written_where_the_click_was() {
    let mut d = desk();
    let empty = all(&mut d);
    d.type_text("t");
    click(&mut d, 100, 100);
    d.type_text("Hexlo");
    d.key(key::LEFT);
    d.key(key::LEFT);
    d.key(key::BACKSPACE);
    d.type_text("l");
    let (w, pixels) = all(&mut d);
    let dark: Vec<[i32; 2]> = (0..pixels.len() as i32)
        .filter(|&i| pixels[i as usize] != WHITE)
        .map(|i| [i % w, i / w])
        .collect();
    assert!(dark.len() > 100);
    assert!(dark.iter().all(|&[x, y]| (98..170).contains(&x) && (100..130).contains(&y)));
    // Escape takes it away.
    d.key(key::ESCAPE);
    assert!(all(&mut d) == empty);
    // Typing "Hello" at once looks the same.
    click(&mut d, 100, 100);
    d.type_text("Hello");
    d.key(key::ENTER);
    assert!(all(&mut d).1 == pixels);
    // The second line is a step of its own.
    d.type_text("there");
    d.type_text("\u{20ac}");
    click(&mut d, 400, 400);
    assert!(all(&mut d).1 != pixels);
    d.key(key::ESCAPE);
    undo(&mut d);
    assert!(all(&mut d).1 == pixels);
    undo(&mut d);
    assert!(all(&mut d) == empty);
    // It does not stop at the edge with an error.
    click(&mut d, 780, 440);
    d.type_text(&"wide ".repeat(100));
    d.key(key::ENTER);
    d.type_text("below the edge");
    d.key(key::ENTER);
    d.check().unwrap();
}

#[test]
fn the_keyboard_alone_can_draw() {
    let mut d = desk();
    press(&mut d, RED_POT);
    let place = at(&mut d, 0, 0);
    d.type_text("l");
    d.key(key::RIGHT);
    d.hold(key::SHIFT);
    for _ in 0..5 {
        d.key(key::RIGHT);
        d.key(key::DOWN);
    }
    d.release(key::SHIFT);
    d.key(b' ' as u32);
    d.hold(key::SHIFT);
    for _ in 0..10 {
        d.key(key::RIGHT);
    }
    d.release(key::SHIFT);
    d.key(key::ENTER);
    assert_eq!(pixel(&mut d, 100, 50), RED);
    assert_eq!(pixel(&mut d, 100, 54), WHITE);
    assert!(d.sees("150, 50"));
    // Every tool has a place in the order of the Tab key, and everything else too.
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..60 {
        d.key(key::TAB);
        seen.insert(d.window(d.active).focus);
    }
    for id in [2, 5, 13, 37, 60, 50, 52, 53, RED_POT] {
        assert!(seen.contains(&id), "{id} in {seen:?}");
    }
    let _ = place;
}

#[test]
fn every_pixel_is_where_the_mouse_is_at_every_zoom() {
    let mut d = desk();
    d.type_text("p");
    let middle = {
        let body = d.body(d.active);
        (body.x + body.w / 2 + 50, body.y + body.h / 2)
    };
    for _ in 0..16 {
        d.go(middle);
        d.hold(key::CTRL);
        d.wheel(-1);
        d.release(key::CTRL);
        d.wheel(1);
        let before = all(&mut d);
        d.click(middle);
        d.wait(1000);
        let (w, after) = all(&mut d);
        let changed: Vec<usize> = (0..after.len()).filter(|&i| after[i] != before.1[i]).collect();
        let (_, area) = canvas(&mut d);
        let [x, y] = [middle.0 - area[0], middle.1 - area[1]];
        let zoom = (area[2] - area[0]) as f32 / w as f32;
        let expected = (y as f32 / zoom) as i32 * w + (x as f32 / zoom) as i32;
        if before.1[expected as usize] == WHITE {
            assert_eq!(changed, [expected as usize], "at {zoom}");
        }
        // Far to the side and back.
        d.hold(key::SHIFT);
        d.wheel(100);
        d.release(key::SHIFT);
        d.check().unwrap();
    }
}

/// Also on the smallest screen with the largest letters, no two parts are in the same place.
#[test]
fn nothing_is_on_top_of_something_else() {
    for (width, height) in [(1600, 900), (1000, 640), (800, 600), (640, 480)] {
        for scale in 0..3 {
            let mut d = Desk::new(width, height);
            d.look.scale = scale;
            let slot = d.open_app(App::Paint);
            let parts: Vec<_> = (0..200)
                .map(|id| apps::part(&d, slot, id).area)
                .filter(|area| area.w > 0 && area.h > 0)
                .collect();
            assert!(parts.len() > 20);
            for (i, a) in parts.iter().enumerate() {
                for b in &parts[..i] {
                    let both = a.meet(b);
                    assert!(
                        both.w <= 0 || both.h <= 0,
                        "{a:?} and {b:?} at {width} by {height}, size {scale}"
                    );
                }
            }
        }
    }
}

#[test]
fn plus_and_minus_zoom_in_and_out() {
    let mut d = desk();
    let wide = |d: &mut Desk| {
        let (_, area) = canvas(d);
        area[2] - area[0]
    };
    let first = wide(&mut d);
    d.type_text("+");
    let larger = wide(&mut d);
    d.type_text("--");
    assert!(larger > first && wide(&mut d) < first);
    d.type_text("+");
    assert_eq!(wide(&mut d), first);
}

#[test]
fn the_size_can_change_and_change_back() {
    let mut d = desk();
    press(&mut d, RED_POT);
    d.type_text("b");
    stroke(&mut d, &[[100, 100], [700, 420]]);
    let first = all(&mut d);
    d.press("New size");
    d.type_text("1000");
    d.key(key::TAB);
    d.type_text("300");
    d.key(key::ENTER);
    assert_eq!(size(&mut d), [1000, 300]);
    assert_eq!(pixel(&mut d, 100, 100), RED);
    assert_eq!(pixel(&mut d, 900, 290), WHITE);
    let cut = all(&mut d);
    undo(&mut d);
    assert_eq!(size(&mut d), [800, 450]);
    assert!(all(&mut d) == first);
    redo(&mut d);
    assert!(all(&mut d) == cut);
    undo(&mut d);

    // Nonsense is refused, with a word about why.
    d.press("New size");
    for wrong in ["0", "3841", "99999999999", "-5", "x", ""] {
        d.with(key::CTRL, b'A' as u32);
        d.key(key::DELETE);
        d.type_text(wrong);
        d.key(key::ENTER);
        assert!(d.sees("Each side can be 1 to 3840"), "{wrong}");
    }
    d.key(key::ESCAPE);
    assert!(all(&mut d) == first);

    // Stretched, all of it stays.
    d.press("New size");
    d.type_text("400");
    d.key(key::TAB);
    d.type_text("250");
    d.press("Stretch the picture to fit");
    d.press("Change");
    assert_eq!(size(&mut d), [400, 250]);
    assert_eq!(pixel(&mut d, 200, 144), RED);
    undo(&mut d);

    // Four quarters, and twice over, are the same as nothing.
    for (id, times) in [(TURN, 4), (ACROSS, 2), (OVER, 2)] {
        for _ in 0..times {
            press(&mut d, id);
        }
        assert!(all(&mut d) == first);
        for _ in 0..times {
            undo(&mut d);
        }
        assert!(all(&mut d) == first);
    }
    d.check().unwrap();
}

#[test]
fn turning_puts_every_pixel_in_its_place() {
    let mut d = desk();
    press(&mut d, RED_POT);
    d.type_text("b");
    stroke(&mut d, &[[100, 100], [700, 420], [650, 20]]);
    let (w, old) = all(&mut d);
    let h = old.len() as i32 / w;
    let find = |x: i32, y: i32| old[(y * w + x) as usize];
    for (id, how) in [(TURN, 0), (ACROSS, 1), (OVER, 2)] {
        press(&mut d, id);
        let (wide, new) = all(&mut d);
        assert_eq!(wide, if how == 0 { h } else { w });
        for (i, &colour) in new.iter().enumerate() {
            let (x, y) = (i as i32 % wide, i as i32 / wide);
            let expected = match how {
                0 => find(y, h - 1 - x),
                1 => find(w - 1 - x, y),
                _ => find(x, h - 1 - y),
            };
            assert_eq!(colour, expected);
        }
        undo(&mut d);
    }
}

#[test]
fn any_row_of_changes_can_be_undone_and_done_again() {
    let mut d = Desk::new(2560, 1440);
    d.wait(1);
    d.open_app(App::Paint);
    d.with(key::SUPER, key::UP);
    let mut known = vec![all(&mut d)];
    let mut random = 7u32;
    let mut next = |below: i32| {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        (random >> 8) as i32 % below
    };
    for round in 0..40 {
        d.key(key::ESCAPE);
        d.key(key::ESCAPE);
        let [w, h] = size(&mut d);
        let id = 100 + next(20) as u32;
        press(&mut d, id);
        match next(8) {
            0 => press(&mut d, 11 + next(3) as u32),
            1 => {
                d.press("New size");
                d.type_text(&format!("{}", 200 + next(600)));
                d.key(key::TAB);
                d.type_text(&format!("{}", 200 + next(300)));
                d.key(key::ENTER);
            }
            2 if w > 60 && h > 60 => {
                d.type_text("s");
                stroke(&mut d, &[[10, 10], [50, 40]]);
                stroke(&mut d, &[[20, 20], [next(w), next(h)]]);
                d.type_text("b");
            }
            3 => {
                d.type_text("f");
                click(&mut d, next(w), next(h));
                settle(&mut d);
            }
            4 => {
                d.type_text("t");
                click(&mut d, next(w), next(h));
                d.type_text("Some words");
                d.key(key::ENTER);
                d.key(key::ESCAPE);
            }
            _ => {
                let tool = ["b", "p", "e", "l", "r", "o"][next(6) as usize];
                d.type_text(tool);
                stroke(&mut d, &[[next(w), next(h)], [next(w), next(h)], [next(w), next(h)]]);
            }
        }
        let now = all(&mut d);
        if now != *known.last().unwrap() {
            known.push(now);
        }
        d.check().unwrap_or_else(|e| panic!("{round}: {e}"));
    }
    // Some steps change nothing that can be seen, so skip what looks the same.
    let mut left = known.clone();
    for _ in 0..60 {
        let now = all(&mut d);
        while left.last() != Some(&now) {
            left.pop().expect("a picture that was there before");
        }
        undo(&mut d);
    }
    assert_eq!(left.len(), 1);
    for _ in 0..60 {
        redo(&mut d);
    }
    assert!(all(&mut d) == *known.last().unwrap());
}

#[test]
fn it_saves_asks_and_opens_again() {
    let mut d = desk();
    press(&mut d, RED_POT);
    d.type_text("b");
    stroke(&mut d, &[[100, 100], [700, 420]]);
    let drawn = all(&mut d);
    // Closing asks first. "Save" asks for a name, and then the window closes.
    d.with(key::ALT, key::F4);
    assert!(d.sees("Save the changes to this picture?"));
    d.key(key::ESCAPE);
    assert!(d.sees("*Untitled"));
    d.with(key::ALT, key::F4);
    d.key(key::ENTER);
    assert!(d.sees("Picture.png"));
    d.with(key::CTRL, b'A' as u32);
    d.type_text("tree");
    d.key(key::ENTER);
    settle(&mut d);
    assert_eq!(d.active, NONE);
    let file = d.file("/Users/me/Pictures/tree.png").expect("a file");
    assert!(file.len() < 100_000, "{}", file.len());

    // It opens again, with nothing to save and nothing to undo.
    d.open_app(App::Paint);
    d.with(key::CTRL, b'O' as u32);
    d.type_text("tree.png");
    d.key(key::ENTER);
    settle(&mut d);
    assert!(d.sees("tree.png - Paint") && !d.sees("*tree.png"));
    assert!(all(&mut d) == drawn);
    undo(&mut d);
    assert!(all(&mut d) == drawn);

    // Saved again without a question, also as another file. Replacing one asks.
    d.type_text("e");
    stroke(&mut d, &[[100, 100], [700, 420]]);
    assert!(d.sees("*tree.png"));
    d.with(key::CTRL, b'S' as u32);
    settle(&mut d);
    assert!(!d.sees("*tree.png") && d.sees("Saved in memory"));
    undo(&mut d);
    assert!(d.sees("*tree.png"));
    redo(&mut d);
    assert!(!d.sees("*tree.png"));
    d.press("Save as");
    d.with(key::CTRL, b'A' as u32);
    d.type_text("other.bmp");
    d.key(key::ENTER);
    settle(&mut d);
    assert!(d.sees("other.bmp - Paint"));
    d.press("Save as");
    d.with(key::CTRL, b'A' as u32);
    d.type_text("tree.png");
    d.key(key::ENTER);
    assert!(d.sees("Replace the file with that name?"));
    d.key(key::ENTER);
    settle(&mut d);
    assert!(d.sees("tree.png - Paint"));
    d.check().unwrap();
}

#[test]
fn it_says_so_when_there_is_no_room_for_more_pictures() {
    let mut d = desk();
    for _ in 0..WINDOWS {
        d.open_app(App::Paint);
        d.check().unwrap();
    }
    assert!(d.sees("There is no room for a picture."));
    // None of this does anything there.
    d.type_text("fbt");
    for letter in b"ASCVXZYN" {
        d.with(key::CTRL, *letter as u32);
        d.key(key::ESCAPE);
        d.key(key::ESCAPE);
        d.check().unwrap();
    }
}

#[test]
fn the_sliders_mix_any_colour() {
    let mut d = desk();
    press(&mut d, MIX);
    for (i, value) in [18, 52, 86].into_iter().enumerate() {
        set(&mut d, 55 + i as u32, value);
    }
    press(&mut d, MIX);
    d.type_text("p");
    click(&mut d, 10, 10);
    assert_eq!(pixel(&mut d, 10, 10), 0x123456);
    // The dropper gives it to the other colour.
    press(&mut d, PAPER);
    d.type_text("k");
    click(&mut d, 10, 10);
    d.type_text("e");
    stroke(&mut d, &[[100, 100], [140, 100]]);
    assert_eq!(pixel(&mut d, 120, 100), 0x123456);
}

#[test]
fn the_words_under_the_mouse_say_what_a_button_is() {
    let mut d = desk();
    let part = chos_desktop::apps::part(&d, d.active, 34).area;
    d.on(Hand::Move, "Undo");
    d.go(common::centre(part));
    assert!(d.sees("Fill (F)"));
    d.send(Event::new(Kind::Away, 0, 0, 0));
}
