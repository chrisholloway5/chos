//! Screenshot: the whole screen, a window or an area, to the clipboard, a file or Paint.

mod common;

use chos_desktop::apps::App;
use chos_desktop::event::key;
use chos_desktop::geom::Rect;
use chos_desktop::list::Form;
use chos_desktop::state::{NONE, Popup};
use common::Desk;

/// A desktop with a window in it, which has some colours of its own.
fn desk() -> Desk {
    let mut d = Desk::new(1280, 720);
    d.wait(1);
    d.open_app(App::Calculator);
    d
}

fn keys(d: &mut Desk, held: &[u32], code: u32) {
    for &key in held {
        d.hold(key);
    }
    d.key(code);
    for &key in held.iter().rev() {
        d.release(key);
    }
}

/// The size of the picture on the clipboard.
fn copied(d: &Desk) -> [i32; 2] {
    let size = d.picture(d.copied_picture());
    [size.w, size.h]
}

/// What the screen shows without a pointer, as `[x, y]` to a colour.
fn screen(d: &mut Desk) -> Vec<u32> {
    d.pictures.wants_screen |= 4;
    let picture = d.colours_shown();
    d.pictures.wants_screen &= !4;
    picture
}

/// Compares the copied picture with an area of the screen.
fn assert_copied(d: &Desk, screen: &[u32], area: Rect) {
    let number = d.copied_picture();
    assert_eq!(copied(d), [area.w, area.h]);
    for y in (0..area.h).step_by(3) {
        for x in (0..area.w).step_by(3) {
            let there = screen[((area.y + y) * d.screen_w + area.x + x) as usize] & 0xff_ffff;
            assert_eq!(d.pixel(number, x, y), there, "at {x}, {y}");
        }
    }
}

#[test]
fn the_whole_screen_goes_to_the_clipboard() {
    let mut d = desk();
    let before = screen(&mut d);
    d.key(key::PRINT);
    assert_eq!(d.copied_picture(), NONE, "it is not there before the screen is");
    d.capture();
    assert_copied(&d, &before, Rect::new(0, 0, 1280, 720));
    assert!(d.sees("Screenshot copied") && d.active != NONE);
    // Nobody asked again.
    let number = d.copied_picture();
    d.capture();
    assert_eq!(d.copied_picture(), number);
    // The notification opens the window, and there it is.
    d.press("Screenshot copied");
    assert!(d.sees("1280 × 720") && d.sees("Copied, but not in a file yet."));
}

#[test]
fn the_window_in_use_can_be_taken() {
    let mut d = desk();
    let before = screen(&mut d);
    keys(&mut d, &[key::ALT], key::PRINT);
    d.capture();
    let area = d.area(d.active);
    assert_copied(&d, &before, area);

    let mut d = Desk::new(1280, 720);
    keys(&mut d, &[key::ALT], key::PRINT);
    d.capture();
    assert!(d.sees("No window is in use.") && d.copied_picture() == NONE);
}

#[test]
fn a_shortcut_saves_a_file() {
    let mut d = desk();
    keys(&mut d, &[key::SUPER], key::PRINT);
    d.capture();
    assert!(d.file("/Users/me/Pictures/Screen 1.png").is_some());
    assert!(!d.shows_popup(Popup::Start));
}

#[test]
fn an_area_is_dragged_with_the_mouse() {
    let mut d = desk();
    let before = screen(&mut d);
    keys(&mut d, &[key::SUPER, key::SHIFT], b'S' as u32);
    d.capture();
    assert!(d.shows_popup(Popup::Snip));
    assert!(d.sees("Drag over an area"));
    // A click alone marks nothing.
    d.click((500, 300));
    assert!(d.shows_popup(Popup::Snip));
    // From any corner to any other.
    d.drag((700, 500), (400, 200));
    assert!(d.shows_popup(Popup::None));
    assert_copied(&d, &before, Rect::new(400, 200, 301, 301));
    // The calculator under it noticed nothing of it.
    assert_eq!(screen(&mut d).len(), before.len());
    d.check().unwrap();
}

#[test]
fn an_area_is_chosen_with_the_keyboard_alone() {
    let mut d = desk();
    d.go((400, 200));
    keys(&mut d, &[key::SUPER, key::SHIFT], b'S' as u32);
    d.capture();
    d.key(key::RIGHT);
    d.key(key::DOWN);
    d.with(key::CTRL, key::LEFT);
    d.key(key::ENTER);
    assert!(d.sees("Move to the other corner and press Enter."));
    d.with(key::SHIFT, key::RIGHT);
    d.with(key::SHIFT, key::DOWN);
    d.key(key::UP);
    d.key(key::ENTER);
    assert!(d.shows_popup(Popup::None));
    assert_eq!(copied(&d), [51, 41]);
}

#[test]
fn a_chosen_window_comes_to_the_front_first() {
    let mut d = desk();
    let behind = d.active;
    let about = d.open_app(App::About);
    let (x, y) = d.grip(about);
    d.drag((x, y), (x + 200, y + 60));
    let mark = d.area(behind);
    let front = d.area(d.active);
    assert!(mark.meet(&front).w > 0, "they must cover each other");
    keys(&mut d, &[key::SUPER, key::SHIFT], b'S' as u32);
    d.capture();
    d.key(key::TAB);
    assert!(d.sees("Click a window"));
    let corner = (mark.x + 4, mark.y + 4);
    assert!(!front.contains(corner.0, corner.1), "this part of it can be seen");
    d.click(corner);
    assert!(d.shows_popup(Popup::None) && d.copied_picture() == NONE);
    assert_eq!(d.active, behind);
    let now = screen(&mut d);
    d.capture();
    assert_copied(&d, &now, mark);

    // With the keyboard: from the one under the pointer to the next.
    keys(&mut d, &[key::SUPER, key::SHIFT], b'S' as u32);
    d.capture();
    d.key(key::TAB);
    d.key(key::RIGHT);
    d.key(key::ENTER);
    assert_eq!(d.active, about);
    d.capture();
    assert_eq!(copied(&d), [front.w, front.h]);
}

#[test]
fn the_window_goes_out_of_the_way_and_comes_back() {
    let mut d = Desk::new(1280, 720);
    d.wait(1);
    let before = screen(&mut d);
    let slot = d.open_app(App::Screenshot);
    assert!(d.sees("Nothing taken yet"));
    d.press("Whole screen");
    d.press("New");
    assert!(!d.shows(slot));
    d.capture();
    assert!(d.shows(slot) && d.active == slot && d.sees("1280 × 720"));
    let number = d.copied_picture();
    // Only the mark of a running program on the taskbar is new.
    let height = d.work().h * 1280;
    let same = |i: &i32| d.pixel(number, i % 1280, i / 1280) == before[*i as usize] & 0xff_ffff;
    assert!((0..height).step_by(7).all(|i| same(&i)), "the window is in its own picture");

    // To a file, and to Paint.
    d.with(key::CTRL, b'S' as u32);
    assert!(d.sees("Screen 1.png saved in Pictures"));
    let png = d.file("/Users/me/Pictures/Screen 1.png").unwrap();
    let reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
    assert_eq!(reader.info().size(), (1280, 720));
    d.press("Edit in Paint");
    let paint = d.active;
    assert!(d.window(paint).app == App::Paint && d.sees("1280 × 720"));
    let list = d.look_at();
    let mut shapes = list.shapes[..list.count as usize].iter().rev();
    let canvas = shapes.find(|s| s.form == Form::Picture).unwrap().set;
    assert!(
        (0..height).step_by(7).all(|i| {
            d.pixel(canvas, i % 1280, i / 1280) == d.pixel(number, i % 1280, i / 1280)
        })
    );
    d.check().unwrap();
    // It is in no file that Paint knows of, so it is not thrown away without a word.
    d.with(key::ALT, key::F4);
    assert!(d.window(paint).open != 0 && d.sees("Don't save"), "{}", common::tell(&d));
}

#[test]
fn it_waits_before_it_takes_one() {
    let mut d = desk();
    let slot = d.open_app(App::Screenshot);
    d.press("No delay");
    d.press("3 seconds");
    d.press("New");
    assert!(d.sees("Taking a picture in 3 seconds"));
    d.wait(1001);
    assert!(d.sees("Taking a picture in 2 seconds") && d.sees("Stop"));
    d.press("Stop");
    d.wait(4000);
    assert!(d.shows(slot) && d.pictures.wants_screen == 0);
    // Meanwhile a menu can be opened, and it is in the picture.
    d.press("Whole screen");
    d.press("New");
    d.right_click((20, 600));
    assert!(d.shows_popup(Popup::Menu));
    for _ in 0..3 {
        d.wait(1001);
    }
    assert!(d.shows_popup(Popup::Menu) && !d.shows(slot));
    let now = screen(&mut d);
    d.capture();
    assert_copied(&d, &now, Rect::new(0, 0, 1280, 720));
}

#[test]
fn choosing_can_be_stopped_in_many_ways() {
    for way in 0..5 {
        let mut d = desk();
        let slot = d.open_app(App::Screenshot);
        d.press("New");
        d.capture();
        assert!(d.shows_popup(Popup::Snip) && !d.shows(slot));
        match way {
            0 => d.key(key::ESCAPE),
            // The cross on the right of the panel.
            1 => d.click((834, 36)),
            2 => d.right_click((600, 400)),
            3 => {
                d.drag((600, 400), (601, 401));
                d.key(key::ESCAPE);
            }
            // The picture no longer fits the screen.
            _ => d.send(chos_desktop::event::Event::new(
                chos_desktop::event::Kind::Screen,
                0,
                1000,
                700,
            )),
        }
        assert!(d.shows_popup(Popup::None) && d.shows(slot), "way {way}");
        assert_eq!(d.copied_picture(), NONE);
        d.check().unwrap();
        // Nothing is left behind.
        let free = (0..16).filter(|&i| d.picture(i).w == 0).count();
        assert_eq!(free, 16, "way {way}");
    }
}

#[test]
fn closing_the_window_drops_its_picture() {
    let mut d = desk();
    d.open_app(App::Screenshot);
    d.press("Whole screen");
    d.press("New");
    d.capture();
    assert_eq!((0..16).filter(|&i| d.picture(i).w != 0).count(), 2);
    d.with(key::ALT, key::F4);
    // The clipboard keeps its own.
    assert_eq!((0..16).filter(|&i| d.picture(i).w != 0).count(), 1);
    d.check().unwrap();
}
