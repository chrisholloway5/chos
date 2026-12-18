//! The Run box: what a line opens, and the two ways to get there.

mod common;

use chos_desktop::apps::App;
use chos_desktop::event::key;
use chos_desktop::state::{NONE, Popup};
use chos_shell::files::FILE;
use common::Desk;

fn in_use(d: &Desk) -> App {
    d.window(d.active).app
}

#[test]
fn it_opens_with_either_key_and_closes_with_escape() {
    let mut d = Desk::new(1600, 900);
    d.with(key::SUPER, b'R' as u32);
    assert_eq!(in_use(&d), App::Run);
    assert_eq!(d.popup, Popup::None);
    d.key(key::ESCAPE);
    assert_eq!(d.active, NONE);
    d.with(key::ALT, key::F2);
    assert_eq!(in_use(&d), App::Run);
    // There is only ever one.
    d.with(key::ALT, key::F2);
    assert_eq!(d.count, 1);
    d.press("Cancel");
    assert_eq!(d.count, 0);
    // Also while the start menu is open.
    d.key(key::SUPER);
    d.with(key::ALT, key::F2);
    assert_eq!((in_use(&d), d.popup), (App::Run, Popup::None));
}

#[test]
fn a_line_opens_a_program_a_folder_a_file_or_a_command() {
    let mut d = Desk::new(1600, 900);
    let home = d.apps.home;
    let mut file = |name: &[u8], text: &[u8]| {
        let files = &mut d.apps.files;
        let id = files.create(chos_desktop::apps::ME, home, name, FILE).unwrap();
        files.write(chos_desktop::apps::ME, id, 0, text).unwrap();
    };
    file(b"plan.txt", b"buy milk");
    for (line, says, app, sees) in [
        ("calc", "Opens Calculator", App::Calculator, "Calculator"),
        ("  MINE FINDER ", "Opens Mine Finder", App::Mines, "New game"),
        ("plan.txt", "Opens the file plan.txt", App::Editor, "buy milk"),
        ("~/plan.txt", "Opens the file plan.txt", App::Editor, "buy milk"),
        ("Documents", "Opens the folder Documents", App::Files, "Documents"),
        ("~", "Opens the folder me", App::Files, "plan.txt"),
        ("/", r"Opens the folder C:\", App::Files, "Users"),
        (r"C:\Users", "Opens the folder Users", App::Files, "me"),
        ("cat plan.txt", "Runs in the Terminal", App::Terminal, "buy milk"),
    ] {
        d.with(key::ALT, key::F2);
        d.type_text(line);
        assert!(d.sees(says), "{line}: {}", common::script::read_out(d.look_at()));
        d.key(key::ENTER);
        d.wait(100);
        assert_eq!(in_use(&d), app, "{line}");
        assert!(d.sees(sees), "{line}: {}", common::script::read_out(d.look_at()));
        d.with(key::ALT, key::F4);
        assert_eq!(d.count, 0, "{line}");
    }
}

#[test]
fn an_unknown_name_is_said_to_be_one_and_earlier_lines_come_back() {
    let mut d = Desk::new(1600, 900);
    d.with(key::ALT, key::F2);
    d.type_text("nosuchthing");
    assert!(!d.sees("Nothing here has that name."));
    d.press("Run");
    assert_eq!(in_use(&d), App::Run);
    assert!(d.sees("Nothing here has that name."));
    // The same for an empty line, without anything bad.
    d.with(key::CTRL, b'A' as u32);
    d.key(key::BACKSPACE);
    d.key(key::ENTER);
    assert_eq!(in_use(&d), App::Run);
    for line in ["calculator", "about", "pwd"] {
        d.with(key::CTRL, b'A' as u32);
        d.type_text(line);
        d.key(key::ENTER);
        d.with(key::ALT, key::F4);
        d.with(key::ALT, key::F2);
    }
    // The last line is there at once, and the arrow keys go through the others.
    assert!(d.sees("pwd"));
    d.key(key::UP);
    d.key(key::UP);
    assert!(d.sees("about") && !d.sees("pwd"));
    d.key(key::UP);
    assert!(d.sees("calculator"));
    d.key(key::UP);
    assert!(d.sees("calculator"), "there is nothing before it");
    d.key(key::DOWN);
    d.key(key::DOWN);
    assert!(d.sees("pwd"));
    // The same with the mouse.
    let arrow = common::centre(chos_desktop::apps::part(&d, d.active, 2).area);
    d.click(arrow);
    assert_eq!((d.popup, d.list_count()), (Popup::List, 3));
    d.press("calculator");
    d.press("Run");
    assert_eq!(in_use(&d), App::Calculator);
    // A line that was used again is there once, as the newest.
    d.with(key::ALT, key::F4);
    d.with(key::ALT, key::F2);
    assert!(d.sees("calculator"));
    d.key(key::UP);
    d.key(key::UP);
    assert!(d.sees("pwd"));
    let arrow = common::centre(chos_desktop::apps::part(&d, d.active, 2).area);
    d.click(arrow);
    assert_eq!((d.popup, d.list_count()), (Popup::List, 3));
}
