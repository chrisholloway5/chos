//! ZIP Files, and packing and unpacking from Files.

mod common;

use chos_desktop::apps::{self, App, ME};
use chos_desktop::control::Widget;
use chos_desktop::event::key;
use chos_shell::files::{BLOCK, FILE, FOLDER, Id};
use chos_shell::pack::crc::crc;
use common::{Desk, tell};

const HOME: &str = "/Users/me";

fn desk() -> Desk {
    let mut d = Desk::new(1600, 900);
    // They make files of their own, such as the log.
    d.start_services();
    d
}

/// Puts a file in the home folder.
fn put(d: &mut Desk, name: &str, bytes: &[u8]) -> Id {
    let files = &mut d.apps.files;
    let folder = files.find(ME, Id::TOP, HOME.as_bytes()).unwrap();
    let id = files.create(ME, folder, name.as_bytes(), FILE).unwrap();
    files.write(ME, id, 0, bytes).unwrap();
    id
}

/// Waits until everything is done, and says how many steps that took.
fn finish(d: &mut Desk) -> u32 {
    let mut steps = 0;
    while apps::is_busy(d) {
        d.wait(4);
        steps += 1;
        assert!(steps < 100_000);
    }
    steps
}

/// A ZIP file as other programs make them, without compression.
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut all, mut list) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let start = all.len() as u32;
        let mut about = vec![20, 0, 0, 0, 0, 0, 0x00, 0x60, 0x92, 0x5d];
        about.extend(crc(0, bytes).to_le_bytes());
        about.extend((bytes.len() as u32).to_le_bytes());
        about.extend((bytes.len() as u32).to_le_bytes());
        about.extend((name.len() as u16).to_le_bytes());
        about.extend([0, 0]);
        all.extend(b"PK\x03\x04");
        all.extend(&about);
        all.extend(name.as_bytes());
        all.extend(*bytes);
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&about);
        list.extend([0; 10]);
        list.extend(start.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let count = (files.len() as u16).to_le_bytes();
    let at = all.len() as u32;
    all.extend(&list);
    all.extend(b"PK\x05\x06\0\0\0\0");
    all.extend(count);
    all.extend(count);
    all.extend((list.len() as u32).to_le_bytes());
    all.extend(at.to_le_bytes());
    all.extend([0, 0]);
    all
}

/// Opens a ZIP file with this in it, and waits until the list is there.
fn open(d: &mut Desk, files: &[(&str, &[u8])]) -> Id {
    let id = put(d, "box.zip", &zip(files));
    apps::open_thing(d, id);
    finish(d);
    assert_eq!(d.windows_of(App::Archive), 1);
    id
}

#[test]
fn files_are_packed_and_unpacked_with_the_keyboard() {
    let mut d = desk();
    put(&mut d, "letter.txt", b"Dear all, dear all, dear all, dear all, dear all");
    d.open_app(App::Files);
    d.with(key::CTRL, b'A' as u32);
    d.key(key::MENU);
    assert!(d.sees("Pack into a ZIP file"));
    // A ZIP file is the only thing that can be unpacked.
    assert!(!d.sees("Unpack"));
    d.press("Pack into a ZIP file");
    finish(&mut d);
    let name = if d.file("/Users/me/me.zip").is_some() { "me" } else { "Home" };
    let packed = d.file(&format!("{HOME}/{name}.zip")).unwrap();
    assert!(packed.starts_with(b"PK\x03\x04"));
    assert!(d.sees("Packed ") && d.sees("letter.txt"), "{}", tell(&d));
    // From the list: the first row and Enter unpack one, and none unpacks everything.
    d.key(key::ENTER);
    finish(&mut d);
    assert!(d.sees("Unpacked "), "{}", tell(&d));
    let copy = d.file(&format!("{HOME}/{name}/letter.txt")).unwrap();
    assert_eq!(copy, d.file("/Users/me/letter.txt").unwrap());
    d.press("Show folder");
    assert_eq!(d.windows_of(App::Files), 2, "{}", tell(&d));
}

#[test]
fn one_row_is_unpacked_with_all_that_is_in_it() {
    let mut d = desk();
    let files: [(&str, &[u8]); 4] =
        [("a.txt", b"one"), ("in/", b""), ("in/b.txt", b"two"), ("inside.txt", b"three")];
    open(&mut d, &files);
    assert!(d.sees("3 files and 1 folder, 1 KB in all."), "{}", tell(&d));
    d.key(key::DOWN);
    d.key(key::DOWN);
    d.key(key::ENTER);
    finish(&mut d);
    assert!(d.sees("Unpacked 1 file to the folder box."), "{}", tell(&d));
    assert_eq!(d.file("/Users/me/box/in/b.txt").unwrap(), b"two");
    assert!(d.file("/Users/me/box/a.txt").is_none());
    assert!(d.file("/Users/me/box/inside.txt").is_none());
    // Twice on a row, and the second time there is a box already.
    let row = {
        let list = d.look_at();
        common::script::find(list, "inside.txt").unwrap()
    };
    d.double_click(row);
    finish(&mut d);
    assert_eq!(d.file("/Users/me/box (2)/inside.txt").unwrap(), b"three", "{}", tell(&d));
    d.press("Unpack all");
    finish(&mut d);
    assert!(d.sees("Unpacked 3 files to the folder box (3)."), "{}", tell(&d));
}

/// Names that climb out, cut files and wrong check numbers do no harm and are said.
#[test]
fn bad_files_are_refused() {
    let mut d = desk();
    let before = d.apps.files.usage().entries;
    let files: [(&str, &[u8]); 4] = [
        ("../out.txt", b"x"),
        ("/tmp/out.txt", b"x"),
        ("C:\\out.txt", b"x"),
        ("good.txt", b"good"),
    ];
    open(&mut d, &files);
    assert!(d.sees("3 left out. ../out.txt: "), "{}", tell(&d));
    // It starts at the left, and the reason can be read to its end.
    assert!(tell(&d).contains("note: 3 left out."), "{}", tell(&d));
    let cut = |d: &mut Desk| common::script::read_out(d.look_at()).contains('\u{2026}');
    assert!(!cut(&mut d));
    d.press("Unpack all");
    finish(&mut d);
    assert!(d.sees("Unpacked 1 file to the folder box. 3 left out."), "{}", tell(&d));
    assert!(!cut(&mut d));
    for path in ["/Users/me/out.txt", "/Users/out.txt", "/tmp/out.txt", "/out.txt"] {
        assert!(d.file(path).is_none(), "{path}");
    }
    // The ZIP file, the folder and the good file.
    assert_eq!(d.apps.files.usage().entries, before + 3);

    let mut bad = zip(&[("a.txt", b"hello")]);
    bad[36] ^= 1;
    for (name, bytes) in [("cut.zip", &bad[..40]), ("words.zip", b"no ZIP file"), ("0.zip", b"")] {
        let id = put(&mut d, name, bytes);
        apps::open_thing(&mut d, id);
        finish(&mut d);
        assert!(d.sees("This is not a ZIP or tar file") || d.sees("damaged"), "{}", tell(&d));
        assert!(!d.sees("Unpacked"));
    }
    let id = put(&mut d, "wrong.zip", &bad);
    apps::open_thing(&mut d, id);
    finish(&mut d);
    d.press("Unpack all");
    finish(&mut d);
    // Nothing came out, so there is no empty folder either.
    assert!(d.sees("Nothing was unpacked. 1 left out. a.txt: "), "{}", tell(&d));
    assert!(!d.sees("Show folder"));
    assert!(d.apps.files.find(ME, Id::TOP, b"/Users/me/wrong").is_err());
}

#[test]
fn a_full_disk_leaves_no_empty_folder() {
    let mut d = desk();
    let big = vec![7; 3 * BLOCK];
    open(&mut d, &[("big", &big)]);
    let rest = put(&mut d, "rest", b"");
    let mut size = 1 << 27;
    while size >= BLOCK {
        let now = d.apps.files.info(rest).unwrap().size as usize;
        if d.apps.files.set_size(ME, rest, now + size).is_err() {
            size /= 2;
        }
    }
    d.press("Unpack all");
    finish(&mut d);
    assert!(d.sees("The disk is full."), "{}", tell(&d));
    assert!(!d.sees("Show folder"));
    assert!(d.apps.files.find(ME, Id::TOP, b"/Users/me/box").is_err());
}

#[test]
fn stopping_and_closing_leave_nothing_behind() {
    let mut big = Vec::new();
    for i in 0..400_000u32 {
        big.push((i.wrapping_mul(2_654_435_761) >> 13) as u8);
    }
    for close in [false, true] {
        let mut d = desk();
        put(&mut d, "big", &big);
        let slot = d.open_app(App::Files);
        let before = d.apps.files.usage().entries;
        d.with(key::CTRL, b'A' as u32);
        d.key(key::MENU);
        d.press("Pack into a ZIP file");
        for _ in 0..20 {
            d.wait(4);
        }
        assert!(apps::is_busy(&d) && d.sees("Packing, "), "{}", tell(&d));
        // Nothing else can start until then.
        if !close {
            let row = put(&mut d, "other.zip", &zip(&[("a", b"a")]));
            apps::open_thing(&mut d, row);
            assert!(d.sees("ZIP Files is still busy."));
            d.apps.files.remove(ME, row).unwrap();
        }
        if close {
            d.with(key::ALT, key::F4);
            assert_eq!(d.windows_of(App::Archive), 0);
            assert!(d.sees("Packing was stopped"), "{}", tell(&d));
        } else {
            d.press("Stop");
            assert!(d.sees("Stopped. There is no ZIP file."));
        }
        assert!(!apps::is_busy(&d));
        assert_eq!(d.apps.files.usage().entries, before);
        assert!(d.window(slot).open != 0);
    }
}

/// Files shows "Unpack" for a ZIP file, and the bell tells when the work is done.
#[test]
fn it_works_on_while_the_owner_does_something_else() {
    let mut d = desk();
    let data = vec![b'a'; 500_000];
    put(&mut d, "0 first.zip", &zip(&[("data.txt", &data)]));
    d.open_app(App::Files);
    d.press("0 first.zip");
    d.key(key::MENU);
    d.press("Unpack");
    d.wait(4);
    d.open_app(App::Calculator);
    finish(&mut d);
    assert_eq!(d.file("/Users/me/0 first/data.txt").unwrap().len(), 500_000);
    assert!(d.sees("Unpacked 0 first.zip"), "{}", tell(&d));
}

/// More than it can show is still unpacked as far as there is room.
#[test]
fn a_long_list_says_what_is_not_shown() {
    let mut d = desk();
    let names: Vec<String> = (0..300).map(|i| format!("{i}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    open(&mut d, &files);
    assert!(d.sees("The last 44 are not shown."), "{}", tell(&d));
    d.press("Unpack all");
    finish(&mut d);
    assert!(!d.sees("Unpacked 300"), "{}", tell(&d));
}

/// The list follows the file, and is gone with it.
#[test]
fn the_list_is_never_old() {
    let mut d = desk();
    let id = open(&mut d, &[("a.txt", b"one")]);
    let next = zip(&[("b.txt", b"two")]);
    d.apps.files.write(ME, id, 0, &next).unwrap();
    d.wait(10);
    finish(&mut d);
    assert!(d.sees("b.txt") && !d.sees("a.txt"), "{}", tell(&d));
    d.apps.files.remove(ME, id).unwrap();
    d.wait(10);
    assert!(d.sees("The file is gone.") && !d.sees("b.txt"), "{}", tell(&d));
}

#[test]
fn a_file_is_chosen_with_the_open_button() {
    let mut d = desk();
    put(&mut d, "box.zip", &zip(&[("a.txt", b"one")]));
    let files = &mut d.apps.files;
    let home = files.find(ME, Id::TOP, HOME.as_bytes()).unwrap();
    let _ = files.create(ME, home, b"Downloads", FOLDER);
    d.open_app(App::Archive);
    assert!(d.sees("Open a ZIP or tar file."));
    d.press("Open");
    d.enter("box.zip");
    assert!(d.sees("There is no such file or folder."), "{}", tell(&d));
    let up = d.look_for(Widget::Tool);
    d.click(up);
    d.press("box.zip");
    d.key(key::ENTER);
    finish(&mut d);
    assert!(d.sees("a.txt"), "{}", tell(&d));
}
