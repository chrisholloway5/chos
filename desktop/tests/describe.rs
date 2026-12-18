//! Everything on the screen has a name, and the mouse, the Tab key and the description agree
//! about what there is.

mod common;

use chos_desktop::apps::{self, App, ME};
use chos_desktop::control::Widget;
use chos_desktop::event::key;
use chos_desktop::guard::{self, Change, Draft};
use chos_desktop::list::Form;
use chos_desktop::machine;
use chos_desktop::state::{NONE, Popup, Spot};
use chos_shell::files::FILE;
use common::{Desk, built, centre, tell};

/// Every way the desktop can look that matters here, with what it is called.
fn sights(scale: u32) -> Vec<(String, Desk)> {
    let mut all = Vec::new();
    let desk = || {
        let mut d = Desk::new(1600, 1000);
        d.set_scale(scale);
        d
    };
    for app in built() {
        for small in [false, true] {
            let mut d = desk();
            let slot = d.open_app(app);
            if small {
                let least = app.smallest().map(|n| d.scale().px(n));
                let area = d.area(slot);
                d.drag((area.right() - 2, area.bottom() - 2), (area.x + 1, area.y + 1));
                assert_eq!([d.area(slot).w, d.area(slot).h], least, "{app:?}");
            }
            all.push((format!("{app:?}, small {small}"), d));
        }
    }
    for tab in [
        "Screen",
        "Mouse and keyboard",
        "Time and language",
        "Notifications",
        "Accounts",
        "Start-up",
        "Accessibility",
        "Privacy",
        "About",
    ] {
        let mut d = desk();
        d.open_app(App::Settings);
        d.press(tab);
        all.push((format!("settings, {tab}"), d));
    }
    for tab in ["Alarms", "Timer", "Stopwatch"] {
        let mut d = desk();
        d.open_app(App::Clock);
        d.press("Add a city");
        d.press("Athens");
        d.press(tab);
        if tab == "Alarms" {
            d.press("New alarm");
            all.push(("a new alarm".into(), d));
            d = desk();
            d.open_app(App::Clock);
            d.press(tab);
            d.press("New alarm");
            d.press("Save");
        }
        all.push((format!("clock, {tab}"), d));
    }
    for view in ["Month", "Week", "Day"] {
        let mut d = desk();
        d.wait(10);
        d.open_app(App::Calendar);
        for whole in [false, false, true] {
            d.press("New event");
            d.type_text("Tea");
            if whole {
                d.press("Whole day");
                d.press("Never");
                d.press("Weekly");
                if view == "Day" {
                    all.push(("a new event".into(), d));
                    d = desk();
                    d.open_app(App::Calendar);
                    break;
                }
            }
            d.press("Save");
        }
        d.press(view);
        all.push((format!("calendar, {view}"), d));
    }
    let mut d = desk();
    d.open_app(App::Files);
    d.with(key::CTRL, b'A' as u32);
    d.key(key::MENU);
    d.press("Pack into a ZIP file");
    all.push(("packing".into(), d));
    let mut d = desk();
    d.open_app(App::Files);
    d.with(key::CTRL, b'A' as u32);
    d.key(key::MENU);
    d.press("Pack into a ZIP file");
    while apps::is_busy(&d) {
        d.wait(10);
    }
    d.press("Unpack all");
    while apps::is_busy(&d) {
        d.wait(10);
    }
    all.push(("a ZIP file".into(), d));
    let mut d = desk();
    d.open_app(App::Notes);
    d.type_text("Milk and tea");
    d.wait(700);
    all.push(("a note".into(), d));
    for tab in ["Rules", "Log", "Try it"] {
        let mut d = desk();
        guard::apply(&mut d, &Change::add(Draft::PLAIN)).unwrap();
        d.open_app(App::Security);
        d.press("Try it");
        d.press("Practise");
        d.press(tab);
        all.push((format!("security, {tab}"), d));
    }
    let mut d = desk();
    d.open_app(App::Security);
    d.press("Rules");
    d.press("New rule");
    all.push(("making a rule".into(), d));
    let mut d = desk();
    d.open_app(App::Security);
    d.press("Try it");
    d.press("Practise");
    all.push(("a question of the firewall".into(), d));

    let mut d = desk();
    let home = d.apps.home;
    let files = &mut d.apps.files;
    let old = files.create(ME, home, b"old.txt", FILE).unwrap();
    files.create(ME, home, b"new.txt", FILE).unwrap();
    files.recycle(ME, old).unwrap();
    d.wait(10);
    d.open_app(App::Storage);
    d.press("Largest files");
    d.press("C:\\Users\\me\\new.txt");
    all.push(("the largest files".into(), d));
    let mut d = desk();
    let files = &mut d.apps.files;
    let old = files.create(ME, home, b"old.txt", FILE).unwrap();
    files.recycle(ME, old).unwrap();
    d.open_app(App::Storage);
    d.press("Empty the bin");
    all.push(("emptying the bin".into(), d));
    let mut d = desk();
    d.send(machine::number_event(machine::CARD_BUSY, 500));
    d.wait(2000);
    d.open_app(App::Graphs);
    all.push(("a graph".into(), d));

    let mut d = desk();
    d.open_app(App::Editor);
    d.type_text("not saved");
    d.with(key::ALT, key::F4);
    all.push(("a question".into(), d));
    let mut d = desk();
    d.open_app(App::Editor);
    d.with(key::CTRL, b'O' as u32);
    all.push(("choosing a file".into(), d));
    let mut d = desk();
    d.open_app(App::Editor);
    d.with(key::CTRL, b'S' as u32);
    all.push(("saving a file".into(), d));

    let mut d = desk();
    d.open_app(App::Photos);
    d.with(key::CTRL, b'O' as u32);
    all.push(("choosing a picture".into(), d));
    let mut d = desk();
    d.open_app(App::Paint);
    d.wait(20);
    d.press("New size");
    all.push(("another size for a drawing".into(), d));
    for what in ["Area", "One window"] {
        let mut d = desk();
        d.open_app(App::Calculator);
        d.open_app(App::Screenshot);
        d.press(what);
        d.press("New");
        d.capture();
        d.by_keyboard = 0;
        assert_eq!(d.popup, Popup::Snip);
        all.push((format!("a screenshot, {what}"), d));
    }
    let mut d = desk();
    d.open_app(App::Screenshot);
    d.press("Whole screen");
    d.press("New");
    d.capture();
    all.push(("a finished screenshot".into(), d));

    let mut d = desk();
    d.key(key::SUPER);
    all.push(("the start menu".into(), d));
    let mut d = desk();
    d.key(key::SUPER);
    d.press("All programs");
    all.push(("all programs".into(), d));
    let mut d = desk();
    d.key(key::SUPER);
    d.type_text("e");
    all.push(("a search".into(), d));
    let mut d = desk();
    d.right_click((900, 300));
    all.push(("a menu".into(), d));
    let mut d = desk();
    d.open_app(App::Files);
    d.open_app(App::Editor);
    d.hold(key::ALT);
    d.key(key::TAB);
    all.push(("the switcher".into(), d));
    let mut d = desk();
    d.notify(App::About, b"One", b"The first");
    d.notify(App::Files, b"Two", b"");
    d.go((20, 500));
    d.wait(10);
    all.push(("a notification".into(), d));
    let mut d = desk();
    d.notify(App::About, b"One", b"The first");
    d.notify(App::Files, b"Two", b"");
    d.click(centre(d.clock()));
    assert_eq!(d.popup, Popup::Notes);
    all.push(("the list of notifications".into(), d));
    let mut d = desk();
    d.open_app(App::Settings);
    d.press("Time and language");
    let choice = d.look_for(Widget::Choice);
    d.click(choice);
    assert_eq!(d.popup, Popup::List);
    all.push(("a drop-down".into(), d));
    all
}

#[test]
fn everything_has_a_name() {
    for scale in 0..3 {
        for (what, mut d) in sights(scale) {
            let all = tell(&d);
            // While choosing what to take a picture of, there is little else.
            let few = d.popup == Popup::Snip;
            assert!(all.lines().count() > if few { 7 } else { 8 }, "{what}: {all}");
            d.look_at();
        }
    }
}

/// Moves the mouse over the whole screen. Where something lights up under it, or looks like
/// something to press, there must be something in the list that a click does something to.
#[test]
fn whatever_lights_up_is_in_the_list() {
    for (what, mut d) in sights(0) {
        let mut lit = 0;
        for y in (3..d.screen_h).step_by(11) {
            for x in (3..d.screen_w).step_by(13) {
                d.pointer_x = x;
                d.pointer_y = y;
                let on = d.hit(x, y);
                // A press here does something, or there is only something to read.
                let passive = match on.spot {
                    Spot::Body => matches!(
                        apps::part_at(&d, on.index, x, y).widget,
                        Widget::Desktop | Widget::Note | Widget::Panel | Widget::List
                    ),
                    Spot::Desktop
                    | Spot::Title
                    | Spot::StartPanel
                    | Spot::MenuPanel
                    | Spot::ListPanel
                    | Spot::NotesPanel
                    | Spot::SwitcherPanel => true,
                    _ => false,
                };
                let there = shapes(&mut d);
                d.pointer_x = d.screen_w - 1;
                d.pointer_y = 0;
                let away = shapes(&mut d);
                if there != away {
                    lit += 1;
                    let more: Vec<_> = there.iter().filter(|s| !away.contains(s)).collect();
                    assert!(!passive, "{what}: {on:?} lights up at {x},{y}: {more:x?}");
                }
            }
        }
        let few = d.popup == Popup::Snip;
        assert!(lit > if few { 60 } else { 100 }, "{what}: {lit}");
    }
}

fn shapes(d: &mut Desk) -> Vec<[u32; 8]> {
    let list = d.look_at();
    let all = &list.shapes[..list.count as usize];
    all.iter()
        // The pointer itself is also a picture on the screen, in colours of its own.
        .filter(|s| s.form != Form::Arrow && ![0xd0ffffff, 0xff15181d].contains(&s.colour))
        .map(|s| {
            let [a, b, c, e] = s.area.map(|n| n.to_bits());
            [s.form as u32, s.colour, s.set, s.width.to_bits(), a, b, c, e]
        })
        .collect()
}

/// In every window, the part that the mouse finds is the part that has its number.
#[test]
fn no_two_parts_have_the_same_number() {
    for (what, d) in sights(1) {
        let slot = d.active;
        if slot == NONE {
            continue;
        }
        let body = d.body(slot);
        for y in (body.y..body.bottom()).step_by(5) {
            for x in (body.x..body.right()).step_by(7) {
                let found = apps::part_at(&d, slot, x, y);
                if found.id() != 0 {
                    let same = apps::part(&d, slot, found.id());
                    assert_eq!(
                        (found.area, found.widget),
                        (same.area, same.widget),
                        "{what}: number {:#x} is there twice",
                        found.id()
                    );
                }
            }
        }
    }
}

/// F6 goes through everything and comes back, and what it is on can be seen.
#[test]
fn the_keyboard_gets_everywhere() {
    for scale in [0, 2] {
        for app in built() {
            let mut d = Desk::new(1600, 1000);
            d.set_scale(scale);
            let slot = d.open_app(app);
            let mut round = Vec::new();
            for _ in 0..80 {
                d.key(key::F6);
                let focus = d.window(slot).focus;
                if round.contains(&focus) {
                    break;
                }
                round.push(focus);
                let part = apps::focused(&d, slot);
                if focus != 0 {
                    let seen = part.area.meet(&d.body(slot));
                    assert!(seen.w > 0 && seen.h > 0, "{app:?}: {part:?} is out of sight");
                }
            }
            assert_eq!(d.window(slot).focus, round[0], "{app:?} goes round: {round:?}");
            // Back the other way.
            let mut back = Vec::new();
            for _ in 0..round.len() {
                d.with(key::SHIFT, key::F6);
                back.push(d.window(slot).focus);
            }
            back.reverse();
            assert_eq!(back, round, "{app:?}");
        }
    }
}

/// The taskbar, its names and the mouse agree, also when not everything fits.
#[test]
fn the_taskbar_says_what_it_does() {
    for width in [640, 800, 1600] {
        let mut d = Desk::new(width, 900);
        d.open_app(App::About);
        for place in 0..d.bar_stops() {
            let on = d.bar_stop(place);
            let area = d.bar_place(&on);
            assert!(area.w > 0 && area.h > 0, "{on:?}");
            assert!(d.hit(centre(area).0, centre(area).1).same(&on), "{on:?} at {width}");
        }
    }
}

#[test]
fn the_terminal_reads_the_screen_out() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Calculator);
    let slot = d.open_app(App::Terminal);
    d.title_click(slot, 1);
    d.enter("describe > screen.txt");
    let text = String::from_utf8(d.file("/Users/me/screen.txt").unwrap()).unwrap();
    for line in
        ["window: Terminal, in use", "window: Calculator", "button: Equals", "icon: Recycle Bin"]
    {
        assert!(text.contains(line), "{line:?} is not in:\n{text}");
    }
    assert!(text.lines().count() > 40);
    d.enter("describe | grep Equals");
    assert!(d.sees("button: Equals"));
}

#[test]
fn words_say_how_things_are_set() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Settings);
    let all = tell(&d);
    for line in
        ["tab: Personalise, chosen", "option: Light, Theme, chosen", "option: Dark, Theme\n"]
    {
        assert!(all.contains(line), "{line:?} is not in:\n{all}");
    }
    d.press("Notifications");
    assert!(tell(&d).contains("switch: Show notifications, on"));
    assert!(tell(&d).contains("number box: Time on the screen, 5 seconds, from 2 to 30"));
}

/// Nothing is drawn where the description says that there is nothing.
#[test]
fn a_tab_stop_has_a_frame() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Settings);
    let frames = |d: &mut Desk| {
        let text = 0xff1a1c20;
        let list = d.look_at();
        let shapes = &list.shapes[..list.count as usize];
        shapes.iter().filter(|s| s.form == Form::Outline && s.colour == text).count()
    };
    // The button that makes a window large is a square as well.
    let before = frames(&mut d);
    d.key(key::TAB);
    assert_eq!(frames(&mut d), before + 1);
}
