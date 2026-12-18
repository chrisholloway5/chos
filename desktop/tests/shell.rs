//! The start menu, menus, desktop icons, scrolling and Settings.

mod common;

use chos_desktop::apps::{App, Group};
use chos_desktop::event::key;
use chos_desktop::geom::Rect;
use chos_desktop::place::Action;
use chos_desktop::state::{NONE, Popup, Snap};
use common::{Desk, built, centre};

fn start_button(d: &Desk) -> (i32, i32) {
    centre(d.bar_button(0))
}

/// How many programs the first page of the start menu has from the start.
fn pinned() -> u32 {
    built().into_iter().filter(|app| app.on_start()).count() as u32
}

/// Chooses a menu item by what it does.
fn choose(d: &mut Desk, action: Action) {
    let number = (0..d.menu_count()).find(|&i| d.menu_item(i) == action);
    let number = number.unwrap_or_else(|| panic!("{action:?} is not in the menu"));
    d.click(centre(d.menu_row(number)));
    assert_eq!(d.popup, Popup::None);
}

#[test]
fn the_start_menu_opens_and_closes_in_every_way() {
    let mut d = Desk::new(1600, 900);
    d.click(start_button(&d));
    assert_eq!(d.popup, Popup::Start);
    d.click(start_button(&d));
    assert_eq!(d.popup, Popup::None);

    d.key(key::SUPER);
    assert_eq!(d.popup, Popup::Start);
    d.key(key::SUPER);
    assert_eq!(d.popup, Popup::None);

    d.with(key::CTRL, key::ESCAPE);
    assert_eq!(d.popup, Popup::Start);
    d.key(key::ESCAPE);
    assert_eq!(d.popup, Popup::None);

    d.key(key::SUPER);
    d.click((200, 500));
    assert_eq!(d.popup, Popup::None);
}

#[test]
fn the_start_menu_opens_apps() {
    let mut d = Desk::new(1600, 900);
    d.click(start_button(&d));
    d.click(centre(d.start_item(1)));
    assert_eq!((d.popup, d.window(d.active).app), (Popup::None, App::ALL[1]));
}

#[test]
fn the_start_menu_has_a_list_of_all_programs() {
    let mut d = Desk::new(1600, 900);
    d.key(key::SUPER);
    assert_eq!(d.start_count(), pinned());
    d.press("All programs");
    assert_eq!(d.start_count(), built().len() as u32);
    // It is sorted by group and then by name, and has nothing in it that is not ready.
    let listed: Vec<_> = (0..d.start_count()).map(|i| d.start_app(i).unwrap()).collect();
    let key = |app: &App| (app.group() as u32, app.name().bytes().to_ascii_lowercase());
    assert!(listed.is_sorted_by_key(key));
    // Each group that has programs has a heading, and no other has.
    let groups = [Group::Everyday, Group::Pictures, Group::Games, Group::Ease, Group::System];
    let mut seen = [false; 5];
    d.go(centre(d.start_item(1)));
    for _ in 0..40 {
        for (group, seen) in groups.into_iter().zip(&mut seen) {
            // "Pictures" is also the name of a folder, but none is in the list.
            *seen |= d.sees(std::str::from_utf8(group.name().bytes()).unwrap());
        }
        d.wheel(1);
    }
    assert_eq!(seen, groups.map(|g| listed.iter().any(|app| app.group() == g)));
    for _ in 0..40 {
        if !d.sees("About this PC") {
            d.wheel(-1);
        }
    }
    d.press("About this PC");
    assert_eq!((d.popup, d.window(d.active).app), (Popup::None, App::About));
    d.key(key::SUPER);
    assert_eq!(d.start_count(), pinned(), "it opens with the pinned ones again");
}

/// Random events open the programs like this too, so it must work for each.
#[test]
fn a_program_opens_when_its_name_is_typed() {
    for app in common::built() {
        let mut d = Desk::new(1600, 900);
        d.key(key::SUPER);
        d.type_text(std::str::from_utf8(app.name().bytes()).unwrap());
        d.key(key::ENTER);
        assert_eq!(d.windows_of(app), 1, "{app:?}");
    }
}

#[test]
fn typing_in_the_start_menu_finds_apps() {
    let mut d = Desk::new(1600, 900);
    d.key(key::SUPER);
    assert_eq!(d.start_count(), pinned());
    // Capitals do not matter, and "graphics" is only in the hidden words.
    d.type_text("GRAPHics");
    assert_eq!((d.start_count(), d.start_app(0)), (1, Some(App::About)));
    d.key(key::ENTER);
    assert_eq!(d.window(d.active).app, App::About);

    d.key(key::SUPER);
    assert_eq!(d.search_len, 0, "the last search is gone");
    d.type_text("zebra");
    assert_eq!(d.start_count(), 0);
    let before = d.count;
    d.key(key::ENTER);
    assert_eq!((d.popup, d.count), (Popup::Start, before));
    for _ in 0..5 {
        d.key(key::BACKSPACE);
    }
    assert_eq!(d.start_count(), pinned());
    // A letter of two bytes goes away in one piece.
    d.type_text("aé");
    assert_eq!(d.search_len, 3);
    d.key(key::BACKSPACE);
    assert_eq!(d.search_len, 1);
    d.type_text(&"w".repeat(100));
    assert!(d.search_len <= 32);
}

#[test]
fn arrows_move_through_the_start_menu() {
    let mut d = Desk::new(1600, 900);
    d.key(key::SUPER);
    d.key(key::ENTER);
    assert_eq!(d.popup, Popup::Start, "nothing is highlighted yet");
    for expected in [0, 1, 2] {
        d.key(key::RIGHT);
        assert_eq!(d.choice, expected);
    }
    d.key(key::LEFT);
    d.key(key::ENTER);
    assert_eq!(d.window(d.active).app, App::ALL[1]);
}

#[test]
fn shut_down_asks_the_program_to_end() {
    let mut d = Desk::new(1600, 900);
    d.key(key::SUPER);
    d.click(centre(d.power()));
    assert_eq!(d.quit, 1);
}

#[test]
fn desktop_icons_select_and_open() {
    let mut d = Desk::new(1600, 900);
    d.click(centre(d.icon_cell(1)));
    assert_eq!((d.icon, d.count), (1, 0));
    d.double_click(centre(d.icon_cell(1)));
    assert_eq!((d.count, d.window(d.active).app), (1, App::ALL[1]));

    let mut d = Desk::new(1600, 900);
    d.key(key::DOWN);
    d.key(key::DOWN);
    d.key(key::UP);
    assert_eq!(d.icon, 0);
    d.key(key::ENTER);
    assert_eq!(d.window(d.active).app, App::ALL[0]);
}

#[test]
fn the_desktop_menu_does_what_it_says() {
    let mut d = Desk::new(1600, 900);
    let empty = (1500, 500);
    let look = d.look;
    d.right_click(empty);
    assert_eq!(d.popup, Popup::Menu);
    choose(&mut d, Action::SwitchTheme);
    assert_eq!(d.look.dark, 1 - look.dark);
    d.right_click(empty);
    choose(&mut d, Action::NextWallpaper);
    assert_eq!(d.look.tint, look.tint + 1);
    d.right_click(empty);
    choose(&mut d, Action::OpenAbout);
    assert_eq!(d.window(d.active).app, App::About);
    d.right_click(empty);
    choose(&mut d, Action::ShowDesktop);
    assert_eq!(d.active, NONE);
    d.right_click(empty);
    d.key(key::ESCAPE);
    assert_eq!(d.popup, Popup::None);
}

#[test]
fn other_menus_fit_what_was_clicked() {
    let mut d = Desk::new(1600, 900);
    d.right_click(centre(d.icon_cell(1)));
    choose(&mut d, Action::OpenIcon);
    let first = d.active;
    assert_eq!(d.window(first).app, App::ALL[1]);

    d.right_click(centre(d.bar_button(2)));
    choose(&mut d, Action::NewWindow);
    assert_eq!(d.windows_of(App::ALL[1]), 2);

    d.right_click(d.grip(first));
    assert_eq!(d.active, first);
    choose(&mut d, Action::Maximise);
    assert_eq!(d.window(first).snap, Snap::Full);
    d.right_click(d.grip(first));
    choose(&mut d, Action::Restore);
    assert_eq!(d.window(first).snap, Snap::Free);

    d.right_click(centre(d.bar_button(2)));
    choose(&mut d, Action::CloseWindows);
    assert_eq!(d.count, 0);
}

#[test]
fn menus_stay_on_the_screen_and_work_with_the_keyboard() {
    let mut d = Desk::new(1600, 900);
    let screen = Rect::new(0, 0, 1600, 900);
    for corner in [(1599, 840), (1599, 5), (400, 840), (400, 5)] {
        d.right_click(corner);
        assert_eq!(d.menu().meet(&screen), d.menu());
    }
    // Up from nowhere goes to the last item, then down goes round to the first.
    d.key(key::UP);
    assert_eq!(d.menu_item(d.choice), Action::OpenAbout);
    d.key(key::DOWN);
    let tint = d.look.tint;
    d.key(key::ENTER);
    assert_eq!((d.popup, d.look.tint), (Popup::None, tint + 1));
}

#[test]
fn the_theme_button_works() {
    let mut d = Desk::new(1600, 900);
    d.click(centre(d.theme_button()));
    assert_eq!(d.look.dark, 1);
    d.click(centre(d.theme_button()));
    assert_eq!(d.look.dark, 0);
}

/// Tries the whole page, like a person who does not know where to click.
#[test]
fn every_choice_in_settings_can_be_reached_with_the_mouse() {
    let mut d = Desk::new(1600, 1000);
    let slot = d.open_app(App::Settings);
    let mut seen = std::collections::HashSet::new();
    let body = d.body(slot);
    for y in (0..body.h).step_by(12) {
        for x in (0..body.w).step_by(12) {
            // The size changes where everything is, and other tabs show other things, so put
            // them back each time.
            d.set_scale(0);
            let first = d.body(slot);
            d.go((first.x + 80, first.y + 36));
            d.down();
            d.up();
            d.go((d.body(slot).x + x, d.body(slot).y + y));
            d.down();
            d.up();
            // The button for all settings opens a window of its own.
            while d.active != slot {
                let other = d.active;
                d.title_click(other, 0);
            }
            let look = d.look;
            seen.insert(("dark", look.dark));
            seen.insert(("accent", look.accent));
            seen.insert(("tint", look.tint));
            seen.insert(("scale", look.scale));
        }
    }
    assert_eq!(seen.len(), 2 + 8 + 6 + 3);
}

#[test]
fn settings_works_with_the_keyboard() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Settings);
    // The tabs come first.
    d.key(key::TAB);
    d.key(key::TAB);
    d.key(key::RIGHT);
    d.key(key::TAB);
    d.key(key::RIGHT);
    d.key(key::RIGHT);
    d.key(key::TAB);
    d.key(key::RIGHT);
    d.key(key::TAB);
    d.key(key::RIGHT);
    let look = d.look;
    assert_eq!([look.dark, look.accent, look.scale, look.tint], [1, 2, 1, 1]);
    // Shift+Tab goes back, and the ends do not wrap round.
    d.with(key::SHIFT, key::TAB);
    for _ in 0..5 {
        d.key(key::LEFT);
    }
    assert_eq!(d.look.scale, 0);
}

#[test]
fn a_larger_size_makes_windows_larger_too() {
    let mut d = Desk::new(2560, 1440);
    let slot = d.open_app(App::About);
    let before = d.area(slot);
    d.set_scale(2);
    assert_eq!((d.area(slot).w, d.area(slot).h), (before.w * 3 / 2, before.h * 3 / 2));
    d.set_scale(0);
    assert_eq!((d.area(slot).w, d.area(slot).h), (before.w, before.h));
}

#[test]
fn contents_that_do_not_fit_can_be_scrolled() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::Settings);
    assert_eq!(d.scroll_end(slot), 0);
    assert_eq!(d.scroll_thumb(slot).h, 0, "no scroll bar when everything fits");
    let area = d.area(slot);
    d.drag((area.x + 200, area.bottom() + 2), (area.x + 200, area.y + 250));
    let end = d.scroll_end(slot);
    assert!(end > 0);

    d.go(centre(d.body(slot)));
    d.wheel(1);
    assert_eq!(d.window(slot).scroll, 96);
    d.wheel(50);
    assert_eq!(d.window(slot).scroll, end);
    d.wheel(-50);
    assert_eq!(d.window(slot).scroll, 0);

    let (x, y) = centre(d.scroll_thumb(slot));
    d.drag((x, y), (x, y + 2000));
    assert_eq!(d.window(slot).scroll, end);
    d.key(key::PAGE_UP);
    d.key(key::PAGE_UP);
    assert_eq!(d.window(slot).scroll, 0);

    // The last button comes into view when the keyboard gets there. Below it there
    // is only the empty edge of the page.
    for _ in 0..6 {
        d.key(key::TAB);
    }
    assert!(d.window(slot).scroll >= end - 24);
}
