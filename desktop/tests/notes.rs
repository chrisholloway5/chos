//! Sticky notes and their files.

mod common;

use chos_desktop::apps::{App, ME};
use chos_desktop::event::key;
use chos_desktop::state::NONE;
use chos_shell::files::{FILE, Id};
use common::{Desk, centre, tell};

const ONE: &str = "/Users/me/Notes/Note 1.txt";

fn text(d: &Desk, path: &str) -> Option<String> {
    d.file(path).map(|bytes| String::from_utf8(bytes).unwrap())
}

fn with_note(words: &str) -> (Desk, u32) {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Notes);
    d.type_text(words);
    d.wait(700);
    (d, slot)
}

/// Puts a file among the notes, as another program would.
fn put(d: &mut Desk, name: &str, bytes: &[u8]) -> Id {
    let files = &mut d.apps.files;
    let home = files.find(ME, Id::TOP, b"/Users/me").unwrap();
    let folder = match files.find(ME, home, b"Notes") {
        Ok(id) => id,
        Err(_) => files.create(ME, home, b"Notes", chos_shell::files::FOLDER).unwrap(),
    };
    let id = files
        .find(ME, folder, name.as_bytes())
        .unwrap_or_else(|_| files.create(ME, folder, name.as_bytes(), FILE).unwrap());
    files.cut_to(ME, id, 0).unwrap();
    files.write(ME, id, 0, bytes).unwrap();
    d.wait(10);
    id
}

#[test]
fn a_note_is_a_file_soon_after_typing() {
    let (mut d, slot) = with_note("");
    assert_eq!(text(&d, ONE), None, "an empty note needs no file");
    d.type_text("Milk");
    d.wait(100);
    assert_eq!(text(&d, ONE), None);
    d.wait(600);
    assert_eq!(text(&d, ONE).unwrap(), "Colour: Yellow\nMilk");
    assert!(tell(&d).contains("window: Milk, in use"));
    // Closing writes at once.
    d.type_text(" and tea");
    d.title_click(slot, 0);
    assert_eq!(d.window(slot).open, 0);
    assert_eq!(text(&d, ONE).unwrap(), "Colour: Yellow\nMilk and tea");
    // Opening the program again brings the note back.
    let slot = d.open_app(App::Notes);
    assert!(tell(&d).contains("text: Text of the note, Milk and tea"));
    d.key(key::END);
    d.key(key::BACKSPACE);
    d.wait(700);
    assert_eq!(text(&d, ONE).unwrap(), "Colour: Yellow\nMilk and te");
    assert_eq!(d.window(slot).top, 1);
}

#[test]
fn the_colour_is_in_the_file() {
    let (mut d, _) = with_note("Milk");
    // From the text, the last part is the button that deletes, and the colours come before it.
    d.with(key::SHIFT, key::F6);
    d.with(key::SHIFT, key::F6);
    assert!(tell(&d).contains("option: Yellow, chosen"));
    d.key(key::RIGHT);
    d.key(key::RIGHT);
    assert!(tell(&d).contains("option: Blue, chosen"));
    d.wait(700);
    assert_eq!(text(&d, ONE).unwrap(), "Colour: Blue\nMilk");
    put(&mut d, "Note 1.txt", b"Colour: Pink\r\nNew words\r\n");
    assert!(tell(&d).contains("option: Pink, chosen"));
    assert!(tell(&d).contains("window: New words"));
}

#[test]
fn deleting_puts_it_in_the_bin() {
    let (mut d, slot) = with_note("Milk");
    d.type_text(" now");
    d.with(key::SHIFT, key::F6);
    d.key(key::ENTER);
    assert_eq!(d.window(slot).open, 0);
    assert!(d.sees("The note is in the Recycle Bin."));
    assert_eq!(text(&d, ONE), None);
    let id = d.apps.files.first_in_bin(ME);
    assert_eq!(d.apps.files.name(id), b"Note 1.txt");
    let mut start = [0; 64];
    let len = d.apps.files.read(ME, id, 0, &mut start).unwrap();
    assert_eq!(&start[..len], b"Colour: Yellow\nMilk now");
}

#[test]
fn a_note_whose_file_goes_away_closes_unless_that_loses_words() {
    let (mut d, slot) = with_note("Milk");
    let id = d.apps.files.find(ME, Id::TOP, ONE.as_bytes()).unwrap();
    d.apps.files.remove(ME, id).unwrap();
    d.wait(10);
    assert_eq!(d.window(slot).open, 0);

    let (mut d, slot) = with_note("Milk");
    d.type_text("shake");
    let id = d.apps.files.find(ME, Id::TOP, ONE.as_bytes()).unwrap();
    d.apps.files.remove(ME, id).unwrap();
    d.wait(10);
    assert_eq!(d.window(slot).open, 1);
    d.wait(700);
    assert_eq!(text(&d, ONE).unwrap(), "Colour: Yellow\nMilkshake");
}

#[test]
fn an_emptied_note_goes_away() {
    let (mut d, slot) = with_note("Milk");
    d.with(key::CTRL, b'A' as u32);
    d.key(key::DELETE);
    d.title_click(slot, 0);
    assert_eq!(text(&d, ONE), None);
}

/// A file that is too long to show is not among the notes, so it can never be cut off.
#[test]
fn long_and_strange_files_are_safe() {
    let mut d = Desk::new(1600, 900);
    let long = vec![b'x'; 5000];
    put(&mut d, "a.txt", &long);
    put(&mut d, "b.bmp", b"BM");
    put(&mut d, "c.txt", b"\xff\xfe\0\x01odd \xc3");
    let slot = d.open_app(App::Notes);
    assert!(tell(&d).contains("odd"));
    d.look_at();
    d.type_text("y");
    d.wait(700);
    assert_eq!(d.file("/Users/me/Notes/a.txt").unwrap(), long);
    // One that grows too long while it is open closes.
    put(&mut d, "c.txt", &long);
    assert_eq!(d.window(slot).open, 0);
    assert_eq!(d.file("/Users/me/Notes/c.txt").unwrap(), long);
    d.open_app(App::Notes);
    assert!(tell(&d).contains("window: New note"));
}

#[test]
fn a_full_disk_is_said_and_loses_nothing_at_the_first_try() {
    let (mut d, slot) = with_note("Milk");
    let home = d.apps.files.find(ME, Id::TOP, b"/Users/me").unwrap();
    let big = d.apps.files.create(ME, home, b"big", FILE).unwrap();
    let chunk = vec![0; 1 << 20];
    let mut at = 0;
    while d.apps.files.write(ME, big, at, &chunk).is_ok() {
        at += chunk.len();
    }
    let chunk = vec![0; 16 * 1024];
    while d.apps.files.write(ME, big, at, &chunk).is_ok() {
        at += chunk.len();
    }
    // The old block is still enough for a short note, so a new note is needed.
    d.key(key::F6);
    d.key(key::ENTER);
    let new = d.active;
    assert_ne!(new, slot);
    d.type_text("No room");
    d.title_click(new, 0);
    assert_eq!(d.window(new).open, 1);
    assert!(d.sees("The disk is full."));
    assert!(text(&d, "/Users/me/Notes/Note 2.txt").is_none(), "an empty note stays behind");
    d.title_click(new, 0);
    assert_eq!(d.window(new).open, 0);
    assert_eq!(text(&d, ONE).unwrap(), "Colour: Yellow\nMilk");
}

#[test]
fn a_note_that_is_full_says_so() {
    let (mut d, _) = with_note(&"abcdefghi ".repeat(200));
    d.type_text("z");
    assert!(d.sees("There is no more room on this note."));
    d.wait(700);
    assert_eq!(text(&d, ONE).unwrap().len(), 15 + 2000);
    // Far down, and the typing mark is in view.
    let slot = d.active;
    assert!(d.window(slot).scroll > 100);
    d.with(key::CTRL, key::HOME);
    assert_eq!(d.window(slot).scroll, 0);
    d.wheel(5);
    assert!(d.window(slot).scroll > 100);
}

#[test]
fn the_mouse_selects_and_the_menu_copies() {
    let (mut d, slot) = with_note("Milk and tea");
    let at = common::script::find(d.look_at(), "Milk and tea").unwrap();
    d.double_click(at);
    d.right_click(at);
    d.press("Copy");
    assert_eq!(d.apps.clipboard.text(), b"and");
    d.drag((at.0 - 45, at.1), (at.0 + 45, at.1));
    d.type_text("Nothing");
    d.wait(700);
    assert_eq!(text(&d, ONE).unwrap(), "Colour: Yellow\nNothing");
    assert_ne!(slot, NONE);
}

/// Somebody who types a note and deletes it at once has to find it in the bin too.
#[test]
fn a_note_that_was_just_typed_goes_to_the_bin() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Notes);
    d.type_text("Door code 4711");
    assert_eq!(text(&d, ONE), None, "it is too new for a file");
    let bin = centre(chos_desktop::apps::part(&d, slot, 4).area);
    d.click(bin);
    d.wait(10);
    assert_eq!(d.window(slot).open, 0);
    assert!(d.sees("The note is in the Recycle Bin."));
    let id = d.apps.files.first_in_bin(ME);
    assert!(id.exists());
    let mut kept = [0; 64];
    let len = d.apps.files.read(ME, id, 0, &mut kept).unwrap();
    assert!(kept[..len].ends_with(b"Door code 4711"));
    // A note without a word is not worth keeping.
    let slot = d.open_app(App::Notes);
    let bin = centre(chos_desktop::apps::part(&d, slot, 4).area);
    d.click(bin);
    assert_eq!(d.window(slot).open, 0);
    assert!(!d.apps.files.next_in_bin(ME, id).exists());
}
