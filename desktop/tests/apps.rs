//! What the apps do when a person uses them. Everything here goes through the mouse,
//! the keyboard and the words on the screen.

mod common;

use chos_desktop::apps::{App, thing_icon};
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::icon::Icon;
use chos_desktop::state::{NONE, Popup};
use common::{Desk, Hand, centre};

const HOME: &str = "/home/me";

fn ctrl(d: &mut Desk, letter: u8) {
    d.with(key::CTRL, letter as u32);
}

/// A desktop with some files, and Files open in front.
fn with_files(names: &[&str]) -> Desk {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    d.open_app(App::Terminal);
    for name in names {
        d.enter(&format!("echo {name} > {name}"));
    }
    d.title_click(d.active, 0);
    d.open_app(App::Files);
    d
}

/// The path of a file in the home folder.
fn home(name: &str) -> String {
    format!("{HOME}/{name}")
}

// ---- Files ----

#[test]
fn files_opens_folders_and_goes_back_and_forward() {
    let mut d = with_files(&[]);
    assert!(d.sees(r"C:\Users\me"));
    d.type_text("p");
    d.key(key::ENTER);
    assert!(d.sees(r"C:\Users\me\Pictures") && d.sees("This folder is empty"));
    d.key(key::BACKSPACE);
    assert!(!d.sees(r"C:\Users\me\Pictures"));
    d.with(key::ALT, key::LEFT);
    assert!(d.sees(r"C:\Users\me\Pictures"));
    d.with(key::ALT, key::LEFT);
    assert!(!d.sees(r"C:\Users\me\Pictures"));
    d.with(key::ALT, key::RIGHT);
    assert!(d.sees(r"C:\Users\me\Pictures"));
    // The place bar takes both kinds of path.
    for path in [r"c:\users\me\music", "/home/me/Music", "~/Music", r"~\music"] {
        d.press("Home");
        ctrl(&mut d, b'L');
        ctrl(&mut d, b'A');
        d.type_text(path);
        d.key(key::ENTER);
        assert!(d.sees(r"C:\Users\me\Music"), "{path}");
    }
    ctrl(&mut d, b'L');
    ctrl(&mut d, b'A');
    d.type_text("nowhere");
    d.key(key::ENTER);
    assert!(d.sees("There is no such file or folder."));
}

#[test]
fn the_picture_next_to_a_name_says_what_it_is() {
    let number = |name: &str, folder| thing_icon(name.as_bytes(), folder) as u32;
    assert_eq!(number("holiday.png", false), Icon::Photos as u32);
    assert_eq!(number("holiday.BMP", false), Icon::Photos as u32);
    assert_eq!(number("holiday.png", true), Icon::YellowFolder as u32);
    assert_eq!(number("old.tar.gz", false), Icon::Zip as u32);
    assert_eq!(number("png", false), Icon::Paper as u32);
}

#[test]
fn files_can_be_selected_like_in_windows() {
    let mut d = with_files(&["a", "b", "c", "d"]);
    d.press("a");
    assert!(d.sees("1 selected"));
    d.hold(key::SHIFT);
    d.press("c");
    d.release(key::SHIFT);
    assert!(d.sees("3 selected"));
    d.hold(key::CTRL);
    d.press("b");
    d.release(key::CTRL);
    assert!(d.sees("2 selected"));
    d.key(key::DELETE);
    assert!(d.file(&home("a")).is_none() && d.file(&home("c")).is_none());
    assert!(d.file(&home("b")).is_some() && d.file(&home("d")).is_some());
    ctrl(&mut d, b'A');
    assert!(d.sees("8 selected"), "six folders and two files");
    d.key(key::ESCAPE);
    assert!(!d.sees("selected"));
}

#[test]
fn copy_paste_and_cut_paste_in_files() {
    let mut d = with_files(&["note.txt"]);
    d.press("note.txt");
    ctrl(&mut d, b'C');
    ctrl(&mut d, b'V');
    ctrl(&mut d, b'V');
    assert_eq!(d.file(&home("note - Copy.txt")).unwrap(), b"note.txt\n");
    assert!(d.file(&home("note - Copy (2).txt")).is_some());

    // Cut, then paste somewhere else.
    d.press("note.txt");
    ctrl(&mut d, b'X');
    assert!(d.file(&home("note.txt")).is_some(), "it stays until it is pasted");
    d.press("Documents");
    d.key(key::ENTER);
    ctrl(&mut d, b'V');
    assert!(d.file(&home("note.txt")).is_none());
    assert_eq!(d.file(&home("Documents/note.txt")).unwrap(), b"note.txt\n");
    // It moved once. Pasting again does nothing.
    ctrl(&mut d, b'V');
    assert!(d.file(&home("Documents/note - Copy.txt")).is_none());
}

#[test]
fn a_folder_cannot_be_put_inside_itself() {
    let mut d = with_files(&[]);
    d.type_text("m");
    ctrl(&mut d, b'X');
    d.key(key::ENTER);
    assert!(d.sees(r"C:\Users\me\Music"));
    ctrl(&mut d, b'V');
    assert!(d.sees("This folder is empty"));
    d.press("Home");
    d.type_text("m");
    d.key(key::ENTER);
    assert!(d.sees(r"C:\Users\me\Music"), "it is still there");
}

#[test]
fn names_can_be_changed_and_bad_ones_are_refused() {
    let mut d = with_files(&["one.txt", "two.txt"]);
    d.press("one.txt");
    d.key(key::F2);
    // The part before the dot is selected, so typing keeps the ending.
    d.type_text("first");
    d.key(key::ENTER);
    assert!(d.file(&home("first.txt")).is_some() && d.file(&home("one.txt")).is_none());

    d.press("first.txt");
    d.key(key::F2);
    d.type_text("two");
    d.key(key::ENTER);
    assert!(d.file(&home("first.txt")).is_some(), "two.txt already exists");
    // The reason stays when the next click only ends the typing.
    let body = d.body(d.active);
    d.click((body.x + body.w / 2, body.bottom() - 80));
    assert!(d.file(&home("first.txt")).is_some() && d.sees("already"));
    d.key(key::ESCAPE);

    d.press("first.txt");
    d.key(key::F2);
    d.type_text("a/b");
    d.key(key::ENTER);
    assert!(d.file(&home("first.txt")).is_some());
    d.key(key::ESCAPE);

    d.press("first.txt");
    d.key(key::F2);
    d.type_text("never");
    d.key(key::ESCAPE);
    assert!(d.file(&home("first.txt")).is_some());
}

#[test]
fn the_recycle_bin_keeps_things_until_it_is_emptied() {
    let mut d = with_files(&["keep.txt", "drop.txt"]);
    for name in ["keep.txt", "drop.txt"] {
        d.press(name);
        d.key(key::DELETE);
    }
    assert!(!d.sees("keep.txt"));
    d.press("Recycle Bin");
    d.press("keep.txt");
    d.press("Put back");
    assert_eq!(d.file(&home("keep.txt")).unwrap(), b"keep.txt\n");

    d.press("Empty the bin");
    assert!(d.sees("Empty the Recycle Bin?"));
    d.press("Cancel");
    assert!(d.sees("drop.txt"));
    d.press("Empty the bin");
    d.press("Delete");
    assert!(d.sees("The Recycle Bin is empty") && !d.sees("drop.txt"));

    // Shift+Delete skips the bin, but asks.
    d.press("Home");
    d.press("keep.txt");
    d.with(key::SHIFT, key::DELETE);
    assert!(d.sees("Delete for good?"));
    d.key(key::ENTER);
    assert!(d.file(&home("keep.txt")).is_none());
    d.press("Recycle Bin");
    assert!(d.sees("The Recycle Bin is empty"));
}

#[test]
fn putting_back_never_replaces_a_newer_file() {
    let mut d = with_files(&["a.txt"]);
    d.press("a.txt");
    d.key(key::DELETE);
    d.open_app(App::Terminal);
    d.enter("echo newer > a.txt");
    d.title_click(d.active, 0);
    d.press("Recycle Bin");
    d.press("a.txt");
    d.press("Put back");
    assert_eq!(d.file(&home("a.txt")).unwrap(), b"newer\n");
    // The old one stays in the bin, and the window says why.
    assert!(d.sees("Something with this name is already there.") && d.sees("a.txt"));
}

#[test]
fn every_window_shows_changes_made_elsewhere() {
    let mut d = with_files(&[]);
    let files = d.active;
    let terminal = d.open_app(App::Terminal);
    d.enter("mkdir fresh");
    d.enter("cls");
    d.focus(files);
    assert!(d.sees("fresh"));
    d.focus(terminal);
    d.enter("rmdir fresh");
    d.enter("cls");
    d.focus(files);
    assert!(!d.sees("fresh"));
}

// ---- The editor ----

/// The editor with a new file that holds `text`.
fn editor(text: &str) -> Desk {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    d.open_app(App::Editor);
    d.type_text(text);
    d
}

#[test]
fn the_editor_saves_and_opens_by_name() {
    let mut d = editor("first line");
    d.key(key::ENTER);
    d.type_text("Grüße");
    ctrl(&mut d, b'S');
    assert!(d.sees(r"C:\Users\me\Documents"));
    d.type_text("letter");
    d.key(key::ENTER);
    let saved = d.file(&home("Documents/letter.txt")).unwrap();
    assert_eq!(String::from_utf8(saved).unwrap(), "first line\nGrüße");
    assert!(d.sees("letter.txt - Text Editor") && !d.sees("*letter.txt"));
    d.with(key::ALT, key::F4);
    assert_eq!(d.count, 0, "nothing to ask about");

    d.open_app(App::Editor);
    ctrl(&mut d, b'O');
    // It starts where the last file was.
    d.on(Hand::Double, "letter.txt");
    assert!(d.sees("first line") && d.sees("letter.txt - Text Editor"));
}

#[test]
fn the_editor_never_loses_work_without_asking() {
    let mut d = editor("work");
    d.title_click(d.active, 0);
    assert!(d.sees("Save changes to Untitled?") && d.count == 1);
    d.key(key::ESCAPE);
    assert!(d.sees("work") && !d.sees("Save changes"));
    d.with(key::ALT, key::F4);
    d.press("Save");
    d.type_text("kept");
    d.key(key::ENTER);
    assert_eq!((d.count, d.file(&home("Documents/kept.txt")).unwrap()), (0, b"work".to_vec()));

    // Saving over another file asks first.
    let slot = d.open_app(App::Editor);
    d.type_text("other");
    ctrl(&mut d, b'S');
    d.type_text("kept");
    d.key(key::ENTER);
    assert!(d.sees("There is already a file with that name."));
    d.press("Cancel");
    assert_eq!(d.file(&home("Documents/kept.txt")).unwrap(), b"work");
    d.key(key::ENTER);
    d.press("Replace");
    assert_eq!(d.file(&home("Documents/kept.txt")).unwrap(), b"other");
    assert_eq!(d.window(slot).open, 1);
}

#[test]
fn the_editor_notices_changes_by_others() {
    let mut d = with_files(&["shared.txt"]);
    d.on(Hand::Double, "shared.txt");
    let editor = d.active;
    d.type_text("mine ");
    let terminal = d.open_app(App::Terminal);
    d.enter("echo theirs > shared.txt");
    d.focus(editor);
    ctrl(&mut d, b'S');
    assert!(d.sees("Replace the newer text?"));
    d.press("Cancel");
    assert_eq!(d.file(&home("shared.txt")).unwrap(), b"theirs\n");
    ctrl(&mut d, b'S');
    d.press("Replace");
    assert_eq!(d.file(&home("shared.txt")).unwrap(), b"mine shared.txt\n");

    // Deleted elsewhere: saving brings it back.
    d.focus(terminal);
    d.enter("rm shared.txt");
    d.focus(editor);
    assert!(d.sees("The file was deleted. Save to keep this text."));
    assert!(d.sees("*shared.txt"), "it is not saved any more");
}

#[test]
fn undo_select_copy_and_paste_in_the_editor() {
    let mut d = editor("one two three");
    d.with(key::CTRL, key::BACKSPACE);
    assert!(!d.sees("three"));
    ctrl(&mut d, b'Z');
    assert!(d.sees("one two three"));
    ctrl(&mut d, b'Y');
    assert!(!d.sees("three"));
    ctrl(&mut d, b'Z');

    // Select the last word with the keyboard and put it in front.
    d.key(key::END);
    d.hold(key::CTRL);
    d.with(key::SHIFT, key::LEFT);
    d.release(key::CTRL);
    ctrl(&mut d, b'X');
    d.key(key::HOME);
    ctrl(&mut d, b'V');
    assert!(d.sees("threeone two"));

    // The mouse selects too, and typing replaces that.
    let body = d.body(d.active);
    let (x, y) = place_of(&mut d, "threeone two");
    d.drag((body.x + 12, y), (x + 400, y));
    d.type_text("gone");
    assert!(d.sees("gone") && !d.sees("three"));
}

/// Where some text is on the screen.
fn place_of(d: &mut Desk, words: &str) -> (i32, i32) {
    common::script::find(d.look_at(), words).unwrap()
}

#[test]
fn shut_down_waits_for_every_unsaved_text() {
    let mut d = editor("first");
    d.open_app(App::Editor);
    d.type_text("second");
    d.open_app(App::Editor);
    let off = |d: &mut Desk| {
        d.key(key::SUPER);
        d.press("Shut down");
    };
    off(&mut d);
    assert!(d.quit == 0 && d.sees("Save changes"));
    d.press("Don't save");
    assert!(d.quit == 0 && d.sees("Save changes"));
    // Changing your mind stops it.
    d.press("Cancel");
    d.press("Undo");
    assert_eq!((d.quit, d.leaving), (0, 0));
    d.with(key::ALT, key::F4);
    assert_eq!(d.quit, 0);
    off(&mut d);
    while d.sees("Save changes") {
        d.press("Don't save");
    }
    assert_eq!(d.quit, 1);
}

#[test]
fn a_shut_down_that_was_left_alone_does_not_come_back_later() {
    let mut d = editor("first");
    let one = d.active;
    d.open_app(App::Files);
    d.key(key::SUPER);
    d.press("Shut down");
    assert!(d.leaving != 0 && d.sees("Save changes"));
    // Going on with something else instead of answering.
    d.task_click(App::Files);
    assert_eq!(d.leaving, 0);
    d.focus(one);
    d.press("Don't save");
    assert_eq!((d.quit, d.count), (0, 1), "only that window closes");
}

/// Types a name in the window for saving, and saves.
fn save_as(d: &mut Desk, name: &str) {
    d.press("Save as");
    ctrl(d, b'A');
    d.type_text(name);
    d.key(key::ENTER);
}

#[test]
fn two_editors_never_share_a_file() {
    let mut d = editor("one");
    save_as(&mut d, "same");
    d.open_app(App::Editor);
    d.type_text("two");
    save_as(&mut d, "same");
    assert!(d.sees("That file is open in another window. Close that first."));
    assert_eq!(d.file(&home("Documents/same.txt")).unwrap(), b"one");
    // Another name is fine, and so is the window's own file.
    ctrl(&mut d, b'A');
    d.type_text("else");
    d.key(key::ENTER);
    save_as(&mut d, "else");
    assert!(d.sees("Saved"));
    assert_eq!(d.file(&home("Documents/else.txt")).unwrap(), b"two");
}

#[test]
fn a_file_that_cannot_be_replaced_does_not_become_the_editors_own() {
    let mut d = with_files(&["mine.txt", "locked.txt"]);
    let terminal = d.open_app(App::Terminal);
    d.enter("chmod 444 locked.txt");
    d.close(terminal);
    d.on(Hand::Double, "mine.txt");
    d.type_text("new ");
    save_as(&mut d, "locked");
    assert!(d.sees("You do not have permission."), "it must say why");
    d.key(key::ESCAPE);
    ctrl(&mut d, b'S');
    assert_eq!(d.file(&home("mine.txt")).unwrap(), b"new mine.txt\n");
    assert_eq!(d.file(&home("locked.txt")).unwrap(), b"locked.txt\n");
}

#[test]
fn the_text_stays_when_the_file_may_no_longer_be_read() {
    let mut d = with_files(&["shared.txt"]);
    d.on(Hand::Double, "shared.txt");
    let editor = d.active;
    let terminal = d.open_app(App::Terminal);
    d.enter("chmod 200 shared.txt");
    d.enter("echo theirs > shared.txt");
    d.close(terminal);
    d.focus(editor);
    assert!(d.sees("shared.txt") && d.sees("11 bytes"), "the old text is still there");
    assert!(d.sees("You do not have permission."));
}

#[test]
fn columns_are_right_after_tabs_long_letters_and_jumps() {
    let mut d = editor("a");
    d.key(key::TAB);
    d.type_text("é€x");
    d.key(key::ENTER);
    // `check` counts again after every event, and compares.
    for code in [key::UP, key::HOME, key::RIGHT, key::RIGHT, key::RIGHT, key::DOWN, key::UP] {
        d.key(code);
    }
    d.key(key::END);
    assert!(d.sees("Line 1, column 8"));
}

/// The column that the editor in front says it is at, counted from 1.
fn column(d: &mut Desk) -> usize {
    (1..1000).find(|c| d.sees(&format!("column {c} "))).unwrap()
}

#[test]
fn a_click_finds_its_place_in_a_line_longer_than_the_view() {
    let mut d = editor("");
    d.key(key::TAB);
    d.type_text(&"0123456789".repeat(40));
    let (body, [w, _]) = (d.body(d.active), d.metrics.cell(d.scale()));
    let at = (body.x + 12 + 20 * w + 1, body.y + 55);
    d.click(at);
    let first = column(&mut d);
    assert!(first > 200, "the view is not at the right end");
    // The 27 letters to the left of the second click stay there.
    let shown = common::script::read_out(d.look_at());
    let row = shown.split(" | ").find(|text| text.contains("01234567890123456789")).unwrap();
    let left = format!("{}#", &row[..27]);
    d.click((at.0 + 7 * w, at.1));
    assert_eq!(column(&mut d), first + 7);
    // The tab fills the first four columns, and is one letter in the file.
    d.type_text("#");
    assert!(d.sees(&left), "no {left}");
    save_as(&mut d, "long");
    assert_eq!(d.file(&home("Documents/long.txt")).unwrap()[first + 7 - 4], b'#');
}

// ---- Terminal ----

#[test]
fn the_mouse_selects_text_in_the_terminal() {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    let slot = d.open_app(App::Terminal);
    d.enter("echo hello world");
    let (x, y) = place_of(&mut d, "hello world");
    // Exactly the second word: every letter is equally wide.
    let w = d.metrics.cell(d.scale())[0];
    let start = x - w * 11 / 2 + w * 6;
    d.drag((start, y), (start + w * 5, y));
    ctrl(&mut d, b'C');
    d.open_app(App::Editor);
    ctrl(&mut d, b'V');
    ctrl(&mut d, b'S');
    d.type_text("got");
    d.key(key::ENTER);
    let got = d.file(&home("Documents/got.txt")).unwrap();
    assert_eq!(String::from_utf8(got).unwrap().trim(), "world");
    assert_eq!(d.window(slot).open, 1);
}

#[test]
fn a_long_command_does_not_hold_up_the_desktop_and_can_be_stopped() {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    d.open_app(App::Terminal);
    d.enter("echo 1234567 > a");
    for (from, to) in [("a", "b"), ("b", "c"), ("c", "d"), ("d", "e")] {
        d.enter(&format!("cat {} > {to}", [from; 9].join(" ")));
        while chos_desktop::apps::is_busy(&d) {
            d.wait(10);
        }
    }
    d.type_text("sort e e > f");
    d.key(key::ENTER);
    d.wait(10);
    assert!(chos_desktop::apps::is_busy(&d));
    // Other windows still work.
    d.open_app(App::Calculator);
    d.type_text("6*7=");
    assert!(d.sees("42"));
    d.title_click(d.active, 0);
    ctrl(&mut d, b'C');
    d.wait(10);
    assert!(!chos_desktop::apps::is_busy(&d));
    d.enter("exit");
    assert_eq!(d.count, 0, "exit closes the window");
}

#[test]
fn a_closed_terminal_leaves_nothing_for_the_next() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Terminal);
    d.enter("echo my secret");
    d.type_text("half a line");
    d.title_click(d.active, 0);
    d.open_app(App::Terminal);
    assert!(!d.sees("secret") && !d.sees("half a line"));
    d.key(key::UP);
    assert!(!d.sees("secret"), "the history belongs to the closed window");
}

#[test]
fn the_terminal_scrolls_back() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Terminal);
    d.enter("echo the very first");
    d.enter("help");
    d.enter("help");
    assert!(!d.sees("the very first"));
    assert!(d.scroll_thumb(slot).h > 0);
    d.go(centre(d.body(slot)));
    d.wheel(-100);
    d.wheel(-100);
    assert!(d.sees("the very first"));
    d.type_text("x");
    assert!(!d.sees("the very first"), "typing goes back to the end");
}

// ---- Task Manager ----

#[test]
fn task_manager_and_kill_end_tasks() {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    let about = d.open_app(App::About);
    let editor = d.open_app(App::Editor);
    d.type_text("unsaved");
    let tasks = d.open_app(App::Tasks);
    assert!(d.sees("Not saved") && d.sees("Always on"));

    d.press("*Untitled - Text Editor");
    d.press("End task");
    assert_eq!((d.window(editor).open, d.active), (1, tasks), "the editor asks first");
    d.press("End task");
    assert_eq!(d.window(editor).open, 0, "the second time is an order");

    // The desktop itself cannot be ended.
    d.press("chos desktop");
    assert!(!d.sees("End task"));

    let id = d.window(about).id;
    d.open_app(App::Terminal);
    d.enter("ps -e");
    assert!(d.sees("chos desktop"));
    d.enter("kill 1");
    d.enter(&format!("kill {id}"));
    assert_eq!((d.window(about).open, d.windows_of(App::Terminal)), (0, 1));
}

#[test]
fn task_manager_shows_what_was_measured_and_nothing_else() {
    let mut d = Desk::new(1600, 900);
    d.wait(1);
    d.open_app(App::Tasks);
    assert!(d.sees("Not known") && !d.sees(" ms"));
    d.send(Event::new(Kind::CardMemory, 24 * 1024, 3 * 1024, 0));
    d.send(Event::new(Kind::OurMemory, 90 * 1024, 0, 0));
    for whole in [1000, 3000] {
        d.send(Event::new(Kind::Frame, whole, 500, 400));
    }
    d.wait(1000);
    assert!(d.sees("2.00 ms") && d.sees("0.50 ms") && d.sees("0.40 ms"));
    assert!(d.sees("3.0 of 24.0 GB") && d.sees("90 MB"));
}

// ---- Around the apps ----

#[test]
fn the_start_menu_finds_files_and_opens_them() {
    let mut d = with_files(&["budget.txt"]);
    d.title_click(d.active, 0);
    d.key(key::SUPER);
    d.type_text("BUDG");
    assert!(d.sees("budget.txt") && d.found_count == 1);
    d.press("budget.txt");
    assert_eq!((d.popup, d.window(d.active).app), (Popup::None, App::Editor));
    d.title_click(d.active, 0);
    // A folder opens in Files.
    d.key(key::SUPER);
    d.type_text("Pictur");
    // Photos is found as well, and comes first.
    assert!(d.sees("Photos"));
    d.press("Pictures");
    assert!(d.sees(r"C:\Users\me\Pictures"));
    // Things in the bin are not found.
    d.press("Home");
    d.press("budget.txt");
    d.key(key::DELETE);
    d.key(key::SUPER);
    d.type_text("budg");
    assert!(d.sees("Nothing found. Try another word."));
}

/// A folder that is closed to us hides what is in it, and nothing else.
#[test]
fn a_closed_folder_does_not_stop_the_search() {
    let mut d = Desk::new(1600, 900);
    d.start_services();
    d.open_app(App::Terminal);
    d.enter("mkdir /tmp/closed; echo 1 > /tmp/closed/plan-a.txt; chmod 000 /tmp/closed");
    d.enter("echo 1 > /tmp/plan-b.txt; clear");
    d.key(key::SUPER);
    d.type_text("plan-");
    assert!(d.sees("plan-b.txt") && !d.sees("plan-a.txt"));
}

#[test]
fn the_recycle_bin_is_on_the_desktop() {
    let mut d = with_files(&["old.txt"]);
    d.press("old.txt");
    d.key(key::DELETE);
    d.title_click(d.active, 0);
    d.on(Hand::Right, "Recycle Bin");
    d.press("Empty the bin");
    assert!(d.sees("Empty the Recycle Bin?"));
    d.press("Delete");
    assert!(d.sees("The Recycle Bin is empty"));
}

#[test]
fn right_click_menus_only_offer_what_can_be_done() {
    let mut d = with_files(&["a.txt"]);
    d.on(Hand::Right, "a.txt");
    assert!(d.popup == Popup::Menu && d.sees("Copy as path"));
    let copies = (0..d.menu_count()).map(|i| d.menu_item(i).name(&d).bytes().to_vec());
    assert!(!copies.collect::<Vec<_>>().contains(&b"Paste".to_vec()), "nothing was copied");
    d.press("Copy as path");
    d.open_app(App::Editor);
    ctrl(&mut d, b'V');
    assert!(d.sees(r"C:\Users\me\a.txt"));
}

#[test]
fn opening_a_thirteenth_window_says_why_not() {
    let mut d = Desk::new(1600, 900);
    for _ in 0..13 {
        d.open_app(App::Calculator);
    }
    assert!(d.sees("Twelve windows is the most. Close one first."));
    for _ in 0..10 {
        d.wait(600);
    }
    assert!(!d.sees("Twelve windows"));
    assert_ne!(d.active, NONE);
}

#[test]
fn files_written_before_the_time_is_known_get_a_date() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Files);
    assert!(!d.sees("1970"));
    d.wait(1);
    assert!(d.sees("18/12/2026"));
}
