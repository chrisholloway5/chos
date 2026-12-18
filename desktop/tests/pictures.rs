//! Pictures in video memory, and as files.

mod common;

use chos_desktop::apps::{App, ME};
use chos_desktop::event::key;
use chos_desktop::geom::Rect;
use chos_desktop::list::Form;
use chos_desktop::pictures::{self, HIGH, JOBS, MOST_EACH, PICTURES, WIDE};
use chos_desktop::place::Action;
use chos_desktop::state::NONE;
use chos_shell::files::{BLOCK, BLOCKS, FILE, Id};
use common::{Desk, Hand, centre, screen};

const RED: u32 = 0xff0000;
const BLUE: u32 = 0x0000ff;

fn done(d: &mut Desk) {
    pictures::finish(d, &[]);
    d.check().unwrap();
}

/// A window to own the pictures.
fn desk() -> (Desk, u32) {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::About);
    (d, slot)
}

fn add_file(d: &mut Desk, name: &str, contents: &[u8]) -> Id {
    let home = d.apps.home;
    let file = d.apps.files.create(ME, home, name.as_bytes(), FILE).unwrap();
    d.apps.files.write(ME, file, 0, contents).unwrap();
    file
}

#[test]
fn a_picture_can_be_drawn_on() {
    let (mut d, slot) = desk();
    let one = d.new_picture(slot, 40, 30, RED);
    assert_eq!(d.picture(one), Rect::new(0, 0, 40, 30));
    // It is drawn after the event.
    done(&mut d);
    assert!(d.colours(one).iter().all(|&c| c == RED));

    // Half of this lies outside.
    assert!(d.fill_picture(one, Rect::new(30, 20, 100, 100), BLUE));
    assert!(d.draw_line(one, [5, 5], [25, 5], 3, 0xffff_ffff));
    done(&mut d);
    let is = |d: &Desk, x: i32, y: i32| d.pixel(one, x, y);
    assert_eq!([is(&d, 29, 20), is(&d, 30, 20), is(&d, 39, 29)], [RED, BLUE, BLUE]);
    // Three pixels high, with round ends.
    let white = 0xff_ffff;
    let column = |d: &Desk, x: i32| (3..8).map(|y| is(d, x, y) == white).collect::<Vec<_>>();
    assert_eq!(column(&d, 10), [false, true, true, true, false]);
    assert_eq!(column(&d, 4), [false, true, true, true, false]);
    assert_eq!(column(&d, 3), [false; 5]);
    assert_eq!(d.pixel(one, 40, 0), 0, "there is nothing outside");
    // A line that comes from outside on one side and leaves on the other.
    assert!(d.fill_picture(one, Rect::new(0, 0, 40, 30), BLUE));
    assert!(d.draw_line(one, [-20, 15], [60, 15], 1, RED));
    done(&mut d);
    let row = |d: &Desk, y: i32| (0..40).all(|x| is(d, x, y) == RED);
    assert_eq!([row(&d, 14), row(&d, 15), row(&d, 16)], [false, true, false]);
    assert_eq!(d.colours(one).iter().filter(|&&c| c == BLUE).count(), 40 * 29);
    d.set_pixel(one, -1, 3, white);
    d.set_pixel(one, 7, 20, white);
    assert_eq!(d.pixel(one, 7, 20), white);
}

#[test]
fn copies_keep_every_pixel_or_make_averages() {
    let (mut d, slot) = desk();
    let from = d.new_picture(slot, 8, 8, 0);
    let to = d.new_picture(slot, 16, 16, 0);
    done(&mut d);
    for y in 0..8 {
        for x in 0..8 {
            d.set_pixel(from, x, y, (x * 30 * 0x10000 + y * 30) as u32);
        }
    }
    let whole = Rect::new(0, 0, 8, 8);
    assert!(d.copy_picture(from, whole, to, Rect::new(3, 4, 8, 8)));
    done(&mut d);
    for y in 0..8 {
        for x in 0..8 {
            assert_eq!(d.pixel(to, x + 3, y + 4), d.pixel(from, x, y));
        }
    }
    // Twice as large: each pixel becomes four.
    assert!(d.copy_picture(from, whole, to, Rect::new(0, 0, 16, 16)));
    done(&mut d);
    for (x, y) in [(0, 0), (1, 1), (15, 15), (6, 9)] {
        assert_eq!(d.pixel(to, x, y), d.pixel(from, x / 2, y / 2));
    }
    // Half as large: each pixel is the average of four.
    assert!(d.copy_picture(from, whole, to, Rect::new(0, 0, 4, 4)));
    done(&mut d);
    assert_eq!(d.pixel(to, 1, 2), 75 * 0x10000 + 135);
    assert!(!d.copy_picture(to, whole, to, whole), "not onto itself");
    assert!(!d.copy_picture(from, Rect::new(9, 9, 2, 2), to, whole), "nothing to copy");
}

#[test]
fn there_are_limits() {
    let (mut d, slot) = desk();
    assert_eq!(d.new_picture(slot, WIDE + 1, 10, 0), NONE);
    assert_eq!(d.new_picture(slot, 10, 0, 0), NONE);
    let mine: Vec<u32> = (0..MOST_EACH).map(|_| d.new_picture(slot, 10, 10, 0)).collect();
    assert!(!mine.contains(&NONE));
    assert_eq!(d.new_picture(slot, 10, 10, 0), NONE, "one window cannot take them all");
    done(&mut d);
    let mut count = MOST_EACH as usize;
    while count < PICTURES {
        let other = d.open_app(App::About);
        while count < PICTURES && d.new_picture(other, 10, 10, 0) != NONE {
            count += 1;
        }
    }
    let other = d.open_app(App::About);
    assert_eq!(d.new_picture(other, 10, 10, 0), NONE);
    done(&mut d);
    // They go away with their window.
    d.close(slot);
    d.wait(1);
    assert_ne!(d.new_picture(other, 10, 10, 0), NONE);
    done(&mut d);

    let (mut d, slot) = desk();
    let one = d.new_picture(slot, 10, 10, 0);
    for _ in 1..JOBS {
        assert!(d.fill_picture(one, Rect::new(0, 0, 1, 1), RED));
    }
    assert!(!d.fill_picture(one, Rect::new(5, 5, 1, 1), RED), "too much for one event");
    done(&mut d);
    assert_eq!([d.pixel(one, 0, 0), d.pixel(one, 5, 5)], [RED, 0]);
}

#[test]
fn a_picture_comes_back_from_its_file() {
    let (mut d, slot) = desk();
    // Widths that need each number of bytes to fill up a row, and one of several blocks.
    for (i, (w, h)) in [(1, 1), (2, 3), (3, 2), (4, 5), (401, 203)].into_iter().enumerate() {
        let one = d.new_picture(slot, w, h, 0);
        done(&mut d);
        for y in 0..h {
            for x in 0..w {
                d.set_pixel(one, x, y, (x * 7919 + y * 104_729) as u32);
            }
        }
        let name = format!("{i}.bmp");
        let file = add_file(&mut d, &name, b"something old");
        d.save_picture(one, file).unwrap();
        assert!(d.save_picture(one, file).is_err(), "one at a time");
        done(&mut d);
        let bytes = d.file(&format!("/Users/me/{name}")).unwrap();
        let row = (w as usize * 3).next_multiple_of(4);
        assert_eq!(bytes.len(), 54 + row * h as usize);
        assert_eq!(&bytes[..2], b"BM");
        // The last row comes first, and starts with blue.
        let colour = d.pixel(one, 0, h - 1);
        assert_eq!(bytes[54..57], [colour as u8, (colour >> 8) as u8, (colour >> 16) as u8]);
        assert!(bytes[54..].chunks(row).all(|r| r[w as usize * 3..].iter().all(|&b| b == 0)));

        let two = d.load_picture(slot, file).unwrap();
        done(&mut d);
        assert_eq!((d.picture(two), d.colours(two)), (d.picture(one), d.colours(one)));
        d.close_picture(one);
        d.close_picture(two);
    }
}

/// A file with one row of two pixels, as other programs write them.
fn small(bits: u16, height: i32) -> Vec<u8> {
    let mut file = vec![0; 60];
    file[..2].copy_from_slice(b"BM");
    file[10..14].copy_from_slice(&60u32.to_le_bytes());
    file[14..18].copy_from_slice(&40u32.to_le_bytes());
    file[18..22].copy_from_slice(&2i32.to_le_bytes());
    file[22..26].copy_from_slice(&height.to_le_bytes());
    file[26] = 1;
    file[28..30].copy_from_slice(&bits.to_le_bytes());
    file.extend([1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 13, 14, 15, 16, 17, 18]);
    file
}

#[test]
fn files_from_elsewhere_are_read_or_refused_with_a_reason() {
    let (mut d, slot) = desk();
    for (i, (bits, height, expected)) in [
        (24, 1, [0x030201, 0x060504]),
        (32, 1, [0x030201, 0x070605]),
        // The row at the bottom comes first, unless the height is below zero.
        (24, 2, [0x0d0c0b, 0x100f0e]),
        (24, -2, [0x030201, 0x060504]),
    ]
    .into_iter()
    .enumerate()
    {
        let file = add_file(&mut d, &format!("{i}.bmp"), &small(bits, height));
        let one = d.load_picture(slot, file).unwrap();
        done(&mut d);
        assert_eq!([d.pixel(one, 0, 0), d.pixel(one, 1, 0)], expected, "{bits} {height}");
        d.close_picture(one);
    }
    let text = add_file(&mut d, "text.bmp", b"not a picture");
    assert!(d.load_picture(slot, text).is_err());
    for (what, at, value) in [
        ("packed", 30, 1),
        ("8 bits", 28, 8),
        ("too wide", 19, 99),
        ("no width", 18, 0),
        ("too short", 22, 9),
        ("starts after its end", 12, 1),
        ("an old kind of head", 14, 12),
    ] {
        let mut bytes = small(24, 1);
        bytes[at] = value;
        let file = add_file(&mut d, &format!("{what}.bmp"), &bytes);
        assert!(d.load_picture(slot, file).is_err(), "{what}");
        done(&mut d);
    }
    // Nothing is left over.
    assert!((0..PICTURES as u32).all(|i| d.picture(i).w == 0));
    assert!(d.load_picture(slot, Id::NONE).is_err());
}

#[test]
fn the_screen_can_be_saved_and_hung_on_the_wall() {
    let mut d = Desk::new(640, 480);
    d.right_click((400, 100));
    let number = (0..d.menu_count()).find(|&i| d.menu_item(i) == Action::SaveScreen).unwrap();
    d.click(centre(d.menu_row(number)));
    // Neither the menu nor the pointer is in the way.
    assert_eq!(d.look_at().shapes.iter().filter(|s| s.form == Form::Arrow).count(), 0);
    let list: *const _ = d.look_at();
    // SAFETY: the list stays where it is, and nothing changes it here.
    let expected = screen::colour(unsafe { &*list }, &d.pixels);
    d.capture();
    assert!(d.sees("saved in Pictures"));
    assert!(d.sees("In memory only"), "say that it does not last");
    let bytes = d.file("/Users/me/Pictures/Screen 1.png").unwrap();
    assert!(bytes.starts_with(b"\x89PNG") && bytes.len() < 640 * 480 * 3 / 2, "{}", bytes.len());
    assert!((0..PICTURES as u32).all(|i| d.picture(i).w == 0), "it is not needed any more");
    // Asked for nothing: nothing happens.
    d.capture();
    assert!(d.file("/Users/me/Pictures/Screen 2.png").is_none());

    // Files can use it as the wallpaper.
    d.open_app(App::Files);
    d.on(Hand::Double, "Pictures");
    d.on(Hand::Right, "Screen 1.png");
    d.press("Use as wallpaper");
    let wall = d.wallpaper();
    assert_ne!(wall, NONE);
    assert_eq!(d.colours(wall), expected);
    d.with(key::ALT, key::F4);
    let shown = d.look_at().shapes.iter().filter(|s| s.form == Form::Picture).count();
    assert_eq!(shown, 1);
    // It can be chosen against in Settings.
    d.set_scale(0);
    d.go((5, 5));
    d.send(chos_desktop::event::Event::new(chos_desktop::event::Kind::Screen, 0, 1600, 900));
    d.open_app(App::Settings);
    assert!(d.sees("Your picture"));
    for _ in 0..5 {
        d.key(key::TAB);
    }
    d.key(key::LEFT);
    assert_eq!(d.wallpaper(), NONE);
    assert!(!d.sees("Your picture"));
}

/// Several plain pictures of a whole large screen fit, and then there is a clear message.
#[test]
fn a_full_disk_says_so() {
    let mut d = Desk::new(WIDE, HIGH);
    let slot = d.open_app(App::About);
    let each = (54 + WIDE as usize * HIGH as usize * 3).div_ceil(BLOCK);
    let fit = BLOCKS / each;
    assert!(fit >= 4);
    let one = d.new_picture(slot, WIDE, HIGH, RED);
    done(&mut d);
    for i in 0..fit {
        let file = add_file(&mut d, &format!("{i}.bmp"), b"");
        d.save_picture(one, file).unwrap();
        done(&mut d);
    }
    let file = add_file(&mut d, "more.bmp", b"");
    assert!(d.save_picture(one, file).unwrap_err().starts_with(b"The disk is full."));
    d.save_screen();
    d.capture();
    assert!(d.sees("The disk is full"));
    assert!(d.file("/Users/me/Pictures/Screen 1.png").is_none(), "no empty file stays behind");
    // Packed ones are much smaller, so there is room for many once two of those are gone.
    for name in [b"0.bmp", b"1.bmp"] {
        let home = d.apps.home;
        let old = d.apps.files.find(ME, home, name).unwrap();
        d.apps.files.remove(ME, old).unwrap();
    }
    for _ in 0..fit + 1 {
        d.save_screen();
        d.capture();
        assert!(d.sees("saved in Pictures"));
    }
}
