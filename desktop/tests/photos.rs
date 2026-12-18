//! Photos: looking at the pictures in a folder, turning them and saving that.

mod common;

use chos_desktop::apps::{App, ME};
use chos_desktop::event::key;
use chos_desktop::list::Form;
use chos_desktop::state::NONE;
use chos_shell::files::{FILE, FOLDER, Id};
use common::{Desk, Hand, centre};

/// A picture as another program would write it. The colour of a pixel says where it is.
fn picture(w: u32, h: u32, mark: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, w, h);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let pixels: Vec<u8> =
        (0..h).flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, mark])).collect();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    bytes
}

fn add(d: &mut Desk, name: &str, contents: &[u8]) -> Id {
    let home = d.apps.home;
    let files = &mut d.apps.files;
    let folder = match files.find(ME, home, b"Pictures") {
        Ok(folder) => folder,
        Err(_) => files.create(ME, home, b"Pictures", FOLDER).unwrap(),
    };
    let file = files.create(ME, folder, name.as_bytes(), FILE).unwrap();
    files.write(ME, file, 0, contents).unwrap();
    file
}

fn settle(d: &mut Desk) {
    for _ in 0..40 {
        d.wait(10);
    }
}

/// Photos with three pictures in its folder, and something that is none.
fn desk() -> Desk {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    add(&mut d, "a.png", &picture(40, 20, 1));
    add(&mut d, "b.png", &picture(2000, 1500, 2));
    add(&mut d, "c.png", &picture(64, 64, 3));
    add(&mut d, "notes.txt", b"no picture");
    d.open_app(App::Photos);
    settle(&mut d);
    d
}

/// The picture on the screen: its number, and where it is.
fn shown(d: &mut Desk) -> Option<(u32, [i32; 4])> {
    let list = d.look_at();
    let shapes = &list.shapes[..list.count as usize];
    let found = shapes.iter().rev().find(|s| s.form == Form::Picture)?;
    Some((found.set, found.area.map(|n| n as i32)))
}

fn colour(d: &mut Desk, x: i32, y: i32) -> u32 {
    let (number, _) = shown(d).unwrap();
    d.pixel(number, x, y)
}

#[test]
fn it_says_so_if_there_is_nothing_to_show() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Photos);
    settle(&mut d);
    assert!(d.sees("No picture is open") && shown(&mut d).is_none());
    // None of this can do any harm.
    for code in [key::LEFT, key::RIGHT, key::DELETE, key::UP, b'R' as u32] {
        d.key(code);
    }
    d.type_text("+-01");
    d.with(key::CTRL, b'S' as u32);
    d.with(key::CTRL, b'C' as u32);
    assert!(d.sees("No picture is open") && d.copied_picture() == NONE);
}

#[test]
fn it_goes_through_the_pictures_of_a_folder() {
    let mut d = desk();
    assert!(d.sees("a.png - Photos") && d.sees("1 of 3") && d.sees("40 × 20"));
    d.key(key::RIGHT);
    settle(&mut d);
    assert!(d.sees("b.png - Photos") && d.sees("2 of 3"));
    d.key(key::PAGE_DOWN);
    settle(&mut d);
    assert!(d.sees("c.png - Photos"));
    // After the last one comes the first, not the text.
    d.key(key::RIGHT);
    settle(&mut d);
    assert!(d.sees("a.png - Photos"));
    d.key(key::LEFT);
    settle(&mut d);
    assert!(d.sees("c.png - Photos") && colour(&mut d, 5, 9) == 0x050903);
    // Only one picture is in memory at a time.
    assert_eq!((0..16).filter(|&i| d.picture(i).w > 0).count(), 1);

    // A new file counts at once, and one that is deleted is gone.
    add(&mut d, "d.png", &picture(8, 8, 4));
    d.wait(10);
    assert!(d.sees("3 of 4"));
    d.key(key::DELETE);
    settle(&mut d);
    assert!(d.sees("d.png - Photos") && d.sees("3 of 3") && d.sees("Moved to the Recycle Bin."));
    assert!(d.file("/Users/me/Pictures/c.png").is_none());
}

#[test]
fn it_zooms_where_the_mouse_is() {
    let mut d = desk();
    d.key(key::RIGHT);
    settle(&mut d);
    // All of it can be seen at first.
    let (_, [left, top, right, bottom]) = shown(&mut d).unwrap();
    let body = d.body(d.active);
    assert!(left >= body.x && right <= body.right() && top > body.y && bottom < body.bottom());
    assert!((right - left) * 1500 / 2000 - (bottom - top) <= 1);
    let at = (left + 300, top + 200);
    d.go(at);
    // The place in the picture under the mouse, in parts of 1000.
    let under = |d: &mut Desk| {
        let (_, [left, top, right, bottom]) = shown(d).unwrap();
        ((at.0 - left) * 1000 / (right - left), (at.1 - top) * 1000 / (bottom - top))
    };
    let before = under(&mut d);
    for _ in 0..6 {
        d.wheel(-1);
        let now = under(&mut d);
        assert!((now.0 - before.0).abs() <= 3 && (now.1 - before.1).abs() <= 3, "{now:?}");
    }
    assert!(d.sees("300%"));
    // It moves with the mouse, but not further than its edge.
    let (_, area) = shown(&mut d).unwrap();
    d.drag(at, (at.0 - 50, at.1 - 30));
    assert_eq!(shown(&mut d).unwrap().1, [area[0] - 50, area[1] - 30, area[2] - 50, area[3] - 30]);
    for _ in 0..20 {
        d.drag(at, (at.0 + 400, at.1 + 400));
    }
    assert_eq!(shown(&mut d).unwrap().1[0], body.x);
    // The same with the keyboard.
    d.hold(key::SHIFT);
    d.key(key::RIGHT);
    d.release(key::SHIFT);
    assert_eq!(shown(&mut d).unwrap().1[0], body.x - 60);
    d.type_text("1");
    let (_, area) = shown(&mut d).unwrap();
    assert_eq!([area[2] - area[0], area[3] - area[1]], [2000, 1500]);
    d.type_text("0");
    assert_eq!(shown(&mut d).unwrap().1, [left, top, right, bottom]);
    for _ in 0..20 {
        d.type_text("-");
    }
    assert!(d.sees("5%"));
    for _ in 0..20 {
        d.type_text("+");
    }
    assert!(d.sees("800%"));
}

#[test]
fn a_turned_picture_can_be_saved_or_not() {
    let mut d = desk();
    d.type_text("r");
    d.key(b'R' as u32);
    let (number, _) = shown(&mut d).unwrap();
    assert_eq!([d.picture(number).w, d.picture(number).h], [20, 40]);
    // What was at the bottom on the left is now at the top on the left.
    assert_eq!(colour(&mut d, 0, 0), 0x001301);
    assert_eq!(colour(&mut d, 19, 39), 0x270001);
    assert!(d.sees("*a.png - Photos") && d.sees("Turned, but not saved yet."));
    // Going on asks first.
    d.key(key::RIGHT);
    assert!(d.sees("Save the turned picture a.png?"));
    d.press("Cancel");
    assert!(d.sees("*a.png - Photos"));
    d.key(key::RIGHT);
    d.press("Don't save");
    settle(&mut d);
    assert!(d.sees("b.png - Photos"));
    d.key(key::LEFT);
    settle(&mut d);
    assert_eq!(colour(&mut d, 39, 19), 0x271301, "the file is as it was");

    // Four times is no change at all.
    for _ in 0..3 {
        d.press("Rotate");
        assert!(d.sees("*a.png"));
    }
    d.press("Rotate");
    assert!(!d.sees("*a.png") && colour(&mut d, 39, 19) == 0x271301);
    d.press("Rotate");
    d.with(key::ALT, key::F4);
    d.press("Save");
    assert_eq!(d.count, 0, "it closes after saving");
    let bytes = d.file("/Users/me/Pictures/a.png").unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
    let mut out = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut out).unwrap();
    assert_eq!((info.width, info.height, &out[..3]), (20, 40, &[0, 19, 1][..]));
    // And it is read again like that.
    d.open_app(App::Photos);
    settle(&mut d);
    assert!(d.sees("20 × 40") && colour(&mut d, 0, 0) == 0x001301);
}

#[test]
fn files_change_under_it() {
    let mut d = desk();
    let file = d.apps.files.find(ME, Id::TOP, b"/Users/me/Pictures/a.png").unwrap();
    let new = picture(30, 30, 9);
    d.apps.files.cut_to(ME, file, 0).unwrap();
    d.apps.files.write(ME, file, 0, &new).unwrap();
    settle(&mut d);
    assert!(d.sees("30 × 30") && colour(&mut d, 1, 2) == 0x010209);
    // Half of it is missing.
    d.apps.files.cut_to(ME, file, new.len() / 2).unwrap();
    settle(&mut d);
    assert!(d.sees("Some of this picture is damaged."));
    // What is missing would be lost for good, so it cannot be turned.
    d.key(b'R' as u32);
    assert!(!d.sees("*a.png"));
    d.apps.files.remove(ME, file).unwrap();
    d.wait(10);
    assert!(d.sees("The file was deleted."));

    let other = add(&mut d, "broken.png", b"\x89PNG\r\n\x1a\nnothing");
    chos_desktop::apps::open_thing(&mut d, other);
    settle(&mut d);
    assert!(d.sees("This picture cannot be shown"));
}

#[test]
fn a_large_picture_comes_bit_by_bit() {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    add(&mut d, "large.png", &picture(3000, 2000, 7));
    d.open_app(App::Files);
    d.on(Hand::Double, "Pictures");
    d.on(Hand::Double, "large.png");
    let mut steps = 0;
    while d.is_reading() {
        assert!(d.sees("Reading, "));
        d.wait(8);
        steps += 1;
        assert!(steps < 3000);
    }
    assert!(steps > 0 && !d.sees("Reading"));
    assert!(colour(&mut d, 2999, 1999) == 0xb7_cf07);
    // Another window waits until that is done.
    add(&mut d, "other.png", &picture(3000, 2000, 8));
    d.wait(8);
    d.key(key::RIGHT);
    d.wait(8);
    assert!(d.is_reading());
    let third = add(&mut d, "third.png", &picture(50, 50, 5));
    chos_desktop::apps::open_thing(&mut d, third);
    d.wait(8);
    assert!(d.sees("Waiting for another picture."));
    while d.is_reading() || d.sees("Waiting") {
        d.wait(8);
    }
    assert!(d.sees("50 × 50") && colour(&mut d, 3, 4) == 0x030405);
}

#[test]
fn a_file_can_be_chosen_and_hung_on_the_wall() {
    let mut d = desk();
    d.press("Open");
    d.press("notes.txt");
    d.key(key::ENTER);
    assert!(d.sees("Photos opens files that end with"));
    d.press("c.png");
    d.key(key::ENTER);
    settle(&mut d);
    assert!(d.sees("c.png - Photos"));
    d.with(key::CTRL, b'O' as u32);
    d.key(key::ESCAPE);
    assert!(d.sees("c.png - Photos"));
    let view = shown(&mut d).unwrap().1;
    d.right_click(((view[0] + view[2]) / 2, (view[1] + view[3]) / 2));
    d.press("Use as wallpaper");
    let wall = d.wallpaper();
    assert!(wall != NONE && d.pixel(wall, 7, 8) == 0x070803);
    d.with(key::CTRL, b'C' as u32);
    let copied = d.copied_picture();
    assert!(copied != NONE && d.pixel(copied, 7, 8) == 0x070803);
    // Both stay when the window goes.
    d.with(key::ALT, key::F4);
    assert_eq!((d.wallpaper(), d.copied_picture()), (wall, copied));
    assert_eq!((0..16).filter(|&i| d.picture(i).w > 0).count(), 2);
    d.go(centre(d.bar()));
}

#[test]
fn with_one_picture_there_is_nowhere_to_go() {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    add(&mut d, "a.png", &picture(40, 20, 1));
    add(&mut d, "notes.txt", b"no picture");
    d.open_app(App::Photos);
    settle(&mut d);
    assert!(d.sees("1 of 1"));
    let off = |d: &Desk| {
        let all = common::tell(d);
        all.contains("button: Previous picture, not available now")
            && all.contains("button: Next picture, not available now")
    };
    assert!(off(&d), "{}", common::tell(&d));
    // The keyboard says why, and does not ask about the turned picture for nothing.
    d.key(b'R' as u32);
    settle(&mut d);
    d.key(key::RIGHT);
    settle(&mut d);
    assert!(d.sees("There is no other picture in this folder."));
    assert!(!d.sees("Don't save") && d.sees("*a.png - Photos"));
    add(&mut d, "b.png", &picture(8, 8, 2));
    d.wait(10);
    assert!(!off(&d));
}
