//! System Information, Performance and Storage: every figure is one that was measured or
//! counted, and what is not known says so.

mod common;

use chos_desktop::apps::{App, ME};
use chos_desktop::control::Widget;
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::machine::{self, UNKNOWN};
use chos_shell::files::{BLOCK, FILE, Id};
use common::{Desk, Hand};

fn measure(d: &mut Desk, which: u32, value: u64) {
    d.send(machine::number_event(which, value));
}

fn name(d: &mut Desk, which: u32, words: &str) {
    for event in (0..).map_while(|part| machine::text_event(which, words.as_bytes(), part)) {
        d.send(event);
    }
}

/// Makes a file with this many bytes.
fn file(d: &mut Desk, path: &str, size: usize) -> Id {
    let (folder, name) = path.rsplit_once('/').unwrap();
    let files = &mut d.apps.files;
    let folder = files.find(ME, Id::TOP, folder.as_bytes()).unwrap();
    let id = files.create(ME, folder, name.as_bytes(), FILE).unwrap();
    files.write(ME, id, 0, &vec![b'x'; size]).unwrap();
    id
}

/// Every line of a page, also those that must be scrolled to.
fn whole_page(d: &mut Desk) -> String {
    d.press("Copy all");
    String::from_utf8(d.apps.clipboard.text().to_vec()).unwrap()
}

#[test]
fn information_shows_what_was_measured_and_nothing_else() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Info);
    let all = whole_page(&mut d);
    for line in [
        "  Name: Not known",
        "  In use: Not known",
        "  Groups of cores: Not known",
        "  Driver: Not known",
        "  Processor: Not known",
        "  It can do: Not known",
        "  Memory: Not known",
        "  Network: No network card is connected yet",
    ] {
        assert!(all.lines().any(|l| l == line), "{line} is not in\n{all}");
    }
    assert_eq!(all.matches("Not known").count(), 10, "{all}");
    assert!(d.sees("Nobody has measured the PC yet."));

    d.send(Event::new(Kind::CardMemory, 97_887, 33_362, 0));
    d.send(Event::new(Kind::OurMemory, 300_000, 0, 0));
    measure(&mut d, machine::THREADS, 24);
    measure(&mut d, machine::MEMORY, 36_943_528);
    measure(&mut d, machine::MEMORY_USED, 3_236_328);
    measure(&mut d, machine::UNITS, 188);
    measure(&mut d, machine::CARD_HEAT, 41);
    measure(&mut d, machine::CARD_POWER, 85_790);
    measure(&mut d, machine::PROCESSOR_BUSY, 126);
    name(&mut d, machine::PROCESSOR_NAME, "Some Processor 9");
    name(&mut d, machine::SYSTEM_NAME, "Linux 6.1");
    name(&mut d, machine::DRIVER, "621.47");
    let all = whole_page(&mut d);
    for line in [
        "  Memory: 95.6 GB",
        "  In use: 32.6 GB, of which chos has 293 MB",
        "  Groups of cores: 188",
        "  Driver: 621.47",
        "  Now: 41 °C, 86 W",
        "  Processor: Some Processor 9",
        "  It can do: 24 things at the same time",
        "  Now: 13% busy. For chos it only passes on input",
        "  Memory: 35.2 GB, of which 3.1 GB in use",
        "  Measured by: Linux 6.1",
        "  Size: 1600 × 900 points",
    ] {
        assert!(all.lines().any(|l| l == line), "{line} is not in\n{all}");
    }
    assert_eq!(all.matches("Not known").count(), 1, "the name of the card\n{all}");
}

#[test]
fn information_can_be_read_and_copied_with_the_keyboard() {
    let mut d = Desk::new(1600, 900);
    for scale in 0..3 {
        d.set_scale(scale);
        let slot = d.open_app(App::Info);
        let least = App::Info.smallest().map(|n| d.scale().px(n));
        let area = d.area(slot);
        d.drag((area.right() - 2, area.bottom() - 2), (area.x + 1, area.y + 1));
        assert_eq!([d.area(slot).w, d.area(slot).h], least);
        assert!(d.sees("Version") && !d.sees("Sound"));
        d.key(key::END);
        assert!(d.sees("Sound") && d.sees("There is none yet"));
        d.key(key::HOME);
        assert!(d.sees("Version"));
        d.apps.clipboard.clear();
        d.with(key::CTRL, b'C' as u32);
        assert!(d.apps.clipboard.text().starts_with(b"chos\n  Version: 0.1"));
        d.close(slot);
    }
}

#[test]
fn the_graphs_have_a_gap_where_nobody_measured() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Graphs);
    assert!(d.sees("Nothing was measured in this time") && d.sees("Not known"));
    let bars = |d: &mut Desk| {
        let before = d.look_at().count;
        d.wait(1000);
        d.look_at().count as i64 - before as i64
    };
    // Each second with a measurement adds one bar, which is two shapes.
    measure(&mut d, machine::CARD_BUSY, 250);
    d.wait(1000);
    assert!(!d.sees("Nothing was measured in this time"));
    assert_eq!(bars(&mut d), 2);
    measure(&mut d, machine::CARD_BUSY, UNKNOWN);
    d.wait(1000);
    assert_eq!(bars(&mut d), 0);
    measure(&mut d, machine::CARD_BUSY, 0);
    d.wait(1000);
    assert_eq!(bars(&mut d), 1, "nothing at all is drawn as a line, which is one shape");
    // 25, 25, 0 and 0 percent.
    assert!(d.sees("13%") && d.sees("25%") && d.sees("0%"));

    // Ten seconds without any picture are ten gaps, not ten copies of the last figure.
    measure(&mut d, machine::CARD_BUSY, 900);
    d.wait(10_000);
    let count = d.look_at().count;
    d.press("The last minute");
    d.press("The last 10 minutes");
    assert!(d.sees("10 minutes ago") && d.sees("90%"));
    assert!(d.look_at().count < count, "the same samples in fewer bars");
    // After eleven minutes without measuring there is nothing left to show.
    measure(&mut d, machine::CARD_BUSY, UNKNOWN);
    d.wait(660_000);
    assert!(d.sees("Nothing was measured in this time"));
}

#[test]
fn every_graph_has_its_own_figures() {
    let mut d = Desk::new(1600, 900);
    d.send(Event::new(Kind::CardMemory, 24_576, 6144, 0));
    measure(&mut d, machine::PROCESSOR_BUSY, 500);
    measure(&mut d, machine::MEMORY, 8 << 20);
    measure(&mut d, machine::MEMORY_USED, 2 << 20);
    measure(&mut d, machine::CARD_POWER, 120_400);
    measure(&mut d, machine::CARD_HEAT, 60);
    d.send(Event::new(Kind::Frame, 4_250, 1000, 1000));
    d.wait(1000);
    let slot = d.open_app(App::Graphs);
    for (name, now, top) in [
        ("Graphics memory", "6 GB", "24 GB"),
        ("Processor", "50%", "100%"),
        ("Memory", "2 GB", "8 GB"),
        ("Time for a picture", "4.25 ms", "16.66 ms"),
        ("Power", "120 W", "150 W"),
        ("Temperature", "60 °C", "100 °C"),
    ] {
        d.press(name);
        assert!(d.sees(now) && d.sees(top), "{name}");
    }
    // The arrow keys go through them too.
    for _ in 0..6 {
        d.key(key::UP);
    }
    assert!(d.sees("How much of the time the card worked"));
    d.key(key::TAB);
    assert_eq!(chos_desktop::apps::focused(&d, slot).widget, Widget::Choice);
    d.key(key::ENTER);
    d.key(key::DOWN);
    d.key(key::ENTER);
    assert!(d.sees("10 minutes ago"));
}

#[test]
fn storage_adds_up_folders_and_finds_the_largest_files() {
    let mut d = Desk::new(1600, 900);
    file(&mut d, "/home/me/Documents/small.txt", 10);
    file(&mut d, "/home/me/Documents/middle.txt", 3 * BLOCK);
    file(&mut d, "/home/me/Pictures/large.txt", 2 << 20);
    d.wait(10);
    d.open_app(App::Storage);
    assert!(d.sees("2.1 MB of 128 MB is used"), "two, three and 128 blocks");
    assert!(d.sees("2 MB in 3 files") && d.sees("tmp") && d.sees("The bin is empty."));
    // Down to the home folder by keyboard.
    d.key(key::DOWN);
    d.key(key::ENTER);
    assert!(d.sees("C:\\Users"));
    d.key(key::DOWN);
    d.key(key::ENTER);
    let order = |d: &mut Desk, names: &[&str]| {
        let places: Vec<i32> =
            names.iter().map(|n| common::script::find(d.look_at(), n).unwrap().1).collect();
        assert!(places.windows(2).all(|two| two[0] < two[1]), "{names:?} {places:?}");
    };
    order(&mut d, &["Pictures", "Documents", "Desktop"]);
    assert!(d.sees("2 MB in 1 file") && d.sees("49 KB in 2 files") && d.sees("No files"));
    d.on(Hand::Double, "Documents");
    order(&mut d, &["middle.txt", "small.txt"]);
    // Back up, with the folder still selected.
    d.key(key::BACKSPACE);
    assert!(d.sees("Show in Files"));
    d.press("Largest files");
    order(
        &mut d,
        &[
            "C:\\Users\\me\\Pictures\\large.txt",
            "C:\\Users\\me\\Documents\\middle.txt",
            "C:\\Users\\me\\Documents\\small.txt",
        ],
    );
    // It counts again when something changes.
    file(&mut d, "/home/me/Music/huge.txt", 5 << 20);
    d.wait(10);
    order(&mut d, &["C:\\Users\\me\\Music\\huge.txt", "C:\\Users\\me\\Pictures\\large.txt"]);
    d.press("C:\\Users\\me\\Music\\huge.txt");
    d.press("Show in Files");
    assert_eq!(d.window(d.active).app, App::Files);
    assert!(d.sees("huge.txt"));
}

#[test]
fn emptying_the_bin_asks_first_and_makes_room() {
    let mut d = Desk::new(1600, 900);
    let used = d.apps.files.usage().blocks;
    file(&mut d, "/home/me/Music/huge.txt", 5 << 20);
    d.wait(10);
    d.open_app(App::Storage);
    d.press("Empty the bin");
    assert!(!d.sees("Empty the Recycle Bin?"), "there is nothing in it");
    d.press("Largest files");
    d.press("C:\\Users\\me\\Music\\huge.txt");
    d.key(key::DELETE);
    assert!(d.sees("5 MB of it is in the bin.") && !d.sees("huge.txt"));
    assert!(d.sees("5 MB of 128 MB is used"), "it still takes up room");
    d.press("Empty the bin");
    assert!(d.sees("1 thing is deleted for good."));
    d.key(key::ESCAPE);
    assert!(d.apps.files.first_in_bin(ME).exists());
    d.press("Empty the bin");
    d.press("Empty it");
    assert!(d.sees("The bin is empty. That made room for 5 MB"));
    assert_eq!(d.apps.files.usage().blocks, used);
    // If somebody else empties it, the question goes away.
    file(&mut d, "/home/me/Music/huge.txt", 5);
    let id = d.apps.files.find(ME, Id::TOP, b"/home/me/Music/huge.txt").unwrap();
    d.apps.files.recycle(ME, id).unwrap();
    d.wait(10);
    d.press("Empty the bin");
    assert!(d.sees("Empty the Recycle Bin?"));
    d.apps.files.remove_tree(ME, id).unwrap();
    d.wait(10);
    assert!(!d.sees("Empty the Recycle Bin?"));
}

/// What is not ours to delete stays, and it says why.
#[test]
fn storage_respects_permissions() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Storage);
    d.press("Users");
    d.press("Delete");
    assert!(d.sees("Users") && d.apps.files.find(ME, Id::TOP, b"/home/me").is_ok());
    assert!(!d.notice.is_empty());
    // The folder that is shown can disappear.
    let home = d.apps.home;
    let box_ = d.apps.files.create(ME, home, b"box", chos_shell::files::FOLDER).unwrap();
    d.wait(10);
    d.on(Hand::Double, "Users");
    d.on(Hand::Double, "me");
    d.on(Hand::Double, "box");
    assert!(d.sees("There is nothing in it"));
    d.apps.files.remove_tree(ME, box_).unwrap();
    d.wait(10);
    assert!(d.sees("Users") && d.sees("tmp"));
}

/// 256 files in the smallest window, where everything must still be in reach.
#[test]
fn storage_works_when_it_is_full_and_small() {
    let mut d = Desk::new(1600, 900);
    let home = d.apps.home;
    let mut made = 0;
    while d.apps.files.create(ME, home, format!("f{made:03}").as_bytes(), FILE).is_ok() {
        made += 1;
    }
    assert!(made > 200);
    d.wait(10);
    for scale in 0..3 {
        d.set_scale(scale);
        let slot = d.open_app(App::Storage);
        let least = App::Storage.smallest().map(|n| d.scale().px(n));
        let area = d.area(slot);
        d.drag((area.right() - 2, area.bottom() - 2), (area.x + 1, area.y + 1));
        assert_eq!([d.area(slot).w, d.area(slot).h], least);
        assert!(d.sees("256 of 256 files and folders."));
        d.press("Largest files");
        d.key(key::END);
        assert!(d.sees("f000") || d.sees(&format!("f{:03}", made - 1)), "the end of the list");
        assert!(d.sees("Show in Files"));
        d.close(slot);
    }
}
