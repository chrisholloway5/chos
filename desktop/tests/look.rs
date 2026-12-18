//! What a person sees: readable text, whole icons, menus, names and small copies.

mod common;

use chos_desktop::apps::App;
use chos_desktop::art::Icon;
use chos_desktop::event::key;
use chos_desktop::font::{self, Font};
use chos_desktop::geom::Rect;
use chos_desktop::list::{Bin, CROWDED, Form, List, Shape};
use chos_desktop::pictures::Store;
use chos_desktop::shade::shade;
use chos_desktop::state::{NONE, Popup, Spot, WINDOWS};
use chos_desktop::theme::{ACCENTS, TINTS};
use common::{Desk, built, centre, zeroed};

/// Colours single pixels of a picture, by going through every shape.
struct Eye {
    font: Font<'static>,
    all: Vec<Bin>,
    store: Box<Store>,
}

impl Eye {
    fn new() -> Eye {
        let all = vec![Bin { count: CROWDED, ..Bin::EMPTY }; 60 * 34];
        Eye { font: Font::new(font::file()), all, store: zeroed() }
    }

    fn see(&self, list: &List, x: i32, y: i32) -> u32 {
        shade(list, &self.store, &self.all, &self.font, x, y) & 0xff_ffff
    }
}

/// How bright a colour is, as defined by the WCAG accessibility guidelines.
fn light(colour: u32) -> f64 {
    let part = |shift: u32, weight: f64| {
        let v = (colour >> shift & 0xff) as f64 / 255.0;
        weight * if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    part(16, 0.2126) + part(8, 0.7152) + part(0, 0.0722) + 0.05
}

fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (light(a), light(b));
    if a > b { a / b } else { b / a }
}

/// Compares every text in a picture with what is really behind its letters, and returns
/// how many texts that were. Text that is switched off is fainter on purpose.
fn check_text(eye: &Eye, list: &mut List, what: &str) -> usize {
    let mut texts = 0;
    for i in 0..list.count as usize {
        let shape = list.shapes[i];
        if !matches!(shape.form, Form::Text | Form::Mono) || shape.colour >> 24 != 255 {
            continue;
        }
        let place = shape.bounds().meet(&Rect::new(0, 0, list.width, list.height));
        let spots: Vec<(i32, i32)> = (place.y..place.bottom())
            .step_by(2)
            .flat_map(|y| (place.x..place.right()).step_by(3).map(move |x| (x, y)))
            .collect();
        // A colour that nothing else has shows where the letters are solid and in front.
        const PROBE: u32 = 0xff01fe02;
        list.shapes[i].colour = PROBE;
        let solid = |&(x, y): &(i32, i32)| eye.see(list, x, y) == PROBE & 0xff_ffff;
        let spots: Vec<(i32, i32)> = spots.into_iter().filter(solid).collect();
        list.shapes[i].count = 0;
        let behind = spots.iter().map(|&(x, y)| contrast(shape.colour, eye.see(list, x, y)));
        let worst = behind.fold(f64::MAX, f64::min);
        list.shapes[i] = shape;
        if worst < f64::MAX {
            texts += 1;
            let letters: Vec<u8> = list.codes[shape.first as usize..][..shape.count as usize]
                .iter()
                .map(|&c| if c < 95 { b' ' + c } else { b'?' })
                .collect();
            let letters = String::from_utf8(letters).unwrap();
            assert!(worst >= 4.5, "{what}: {letters:?} has a contrast of only {worst:.2}");
        }
    }
    texts
}

/// Chosen rows, menus, glass and desktop names, on every wallpaper and in every accent.
#[test]
fn all_text_on_the_screen_is_readable() {
    let eye = Eye::new();
    let mut texts = 0;
    for dark in 0..2 {
        for tint in 0..TINTS.len() as u32 {
            for accent in 0..ACCENTS.len() as u32 {
                // Every accent on one wallpaper, and one accent on the others.
                if tint > 0 && accent > 0 {
                    continue;
                }
                let what = format!("dark {dark}, wallpaper {tint}, accent {accent}");
                let mut d = Desk::new(1100, 800);
                (d.look.dark, d.look.tint, d.look.accent) = (dark, tint, accent);
                d.wait(1000);
                let mut look = |d: &mut Desk, part: &str| {
                    d.look_at();
                    let list = d.list();
                    texts += check_text(&eye, list, &format!("{what}, {part}"));
                };
                look(&mut d, "desktop");
                d.key(key::SUPER);
                look(&mut d, "start menu");
                d.type_text("s");
                look(&mut d, "search");
                d.key(key::ESCAPE);
                d.open_app(App::Files);
                d.key(key::DOWN);
                look(&mut d, "a chosen file");
                d.right_click((1000, 700));
                look(&mut d, "menu");
                d.key(key::ESCAPE);
                for app in [App::Tasks, App::Terminal] {
                    d.open_app(app);
                    d.key(key::DOWN);
                    look(&mut d, &format!("{app:?}"));
                }
            }
        }
    }
    assert!(texts > 1800, "only {texts} texts were looked at");
}

/// One icon alone on a plain background.
fn icon(list: &mut List, icon: Icon, size: f32) {
    list.clear(128, 128, Desk::new(700, 500).look);
    let area = [0.0, 0.0, 128.0, 128.0];
    let mut shape: Shape = *zeroed();
    shape.form = Form::Fill;
    (shape.colour, shape.colour2) = (0xffffffff, 0xffffffff);
    shape.area = area;
    shape.clip = [0, 0, 128, 128];
    list.push(&shape);
    shape.form = Form::Icon;
    (shape.colour, shape.colour2) = (0xff000000, 0xff000000);
    shape.width = 1.75;
    shape.set = icon as u32;
    shape.area = [16.0, 16.0, 16.0 + size, 16.0 + size];
    list.push(&shape);
}

#[test]
fn icons_are_whole_at_every_size() {
    let eye = Eye::new();
    let mut list = zeroed::<List>();
    for &one in Icon::ALL {
        for size in [16, 20, 24, 48, 96] {
            icon(&mut list, one, size as f32);
            let mut inked = 0;
            for (x, y) in (0..128 * 128).map(|i| (i % 128, i / 128)) {
                let seen = eye.see(&list, x, y) != 0xffffff;
                let inside = (16..16 + size).contains(&x) && (16..16 + size).contains(&y);
                assert!(inside || !seen, "{one:?} at {size} leaves its place at {x},{y}");
                inked += seen as i32;
            }
            assert!(inked * 40 > size * size, "{one:?} at {size} has only {inked} pixels");
        }
    }
    // The ring of the magnifier is closed: every direction from its middle meets ink.
    icon(&mut list, Icon::Search, 96.0);
    let (middle, radius) = (16.0 + 10.5 * 4.0, 6.2 * 4.0);
    for step in 0..360 {
        let (sin, cos) = (step as f32).to_radians().sin_cos();
        let (x, y) = (middle + cos * radius, middle + sin * radius);
        assert_eq!(eye.see(&list, x as i32, y as i32), 0, "a gap at {step} degrees");
    }
}

#[test]
fn menu_rows_and_lines_are_where_they_look() {
    let mut d = Desk::new(1600, 900);
    d.open_app(App::Files);
    d.key(key::DOWN);
    for scale in 0..3 {
        d.look.scale = scale;
        d.right_click((1580, 400));
        let menu = d.menu();
        let mut lines = 0;
        let mut bottom = menu.y;
        for i in 0..d.menu_count() {
            let row = d.menu_row(i);
            assert!(row.y >= bottom && menu.meet(&row) == row, "row {i} at scale {scale}");
            if d.menu_line(i) {
                lines += 1;
                // The line itself belongs to no row.
                d.go((row.x + 20, row.y - 4));
                assert_ne!(d.spot(), Spot::MenuItem);
            }
            for y in [row.y, row.bottom() - 1] {
                d.go((row.x + 20, y));
                assert_eq!((d.spot(), d.choice), (Spot::MenuItem, i));
            }
            bottom = row.bottom();
        }
        assert!(lines >= 2 && bottom <= menu.bottom());
        d.key(key::ESCAPE);
    }
}

#[test]
fn menus_say_which_keys_do_the_same() {
    let mut d = Desk::new(1600, 900);
    d.right_click((1500, 500));
    assert!(d.sees("Win+D") && d.sees("Win+I"));
    d.key(key::ESCAPE);
    // And those keys really do it.
    d.with(key::SUPER, b'I' as u32);
    assert_eq!(d.window(d.active).app, App::Settings);
    d.with(key::SUPER, b'D' as u32);
    assert_eq!(d.active, NONE);
}

#[test]
fn small_copies_of_all_windows_fit_in_the_switcher() {
    for (width, height) in [(1920, 1080), (2560, 1440), (1280, 800)] {
        let mut d = Desk::new(width, height);
        for i in 0..WINDOWS {
            d.open_app(built()[i % built().len()]);
        }
        let count = d.count;
        assert!(count >= 10);
        d.hold(key::ALT);
        d.key(key::TAB);
        assert!(d.shows_popup(Popup::Switcher));
        for choice in 0..count {
            let mut shown = 0;
            for place in 0..count {
                let cell = d.switch_item(place);
                if cell.w == 0 {
                    continue; // In a row that does not fit on the screen.
                }
                shown += 1;
                let view = d.switch_view(cell, d.switch_window(place));
                assert_eq!(cell.meet(&view), view, "place {place}");
                // `look_at` also checks that nothing was lost.
                let list = d.look_at();
                let tiny = |s: &&Shape| {
                    let part = s.bounds().meet(&cell);
                    s.form == Form::Tiny && part.w > 0 && part.h > 0
                };
                let inside = |s: &Shape| view.meet(&s.bounds()) == s.bounds();
                let letters = list.shapes[..list.count as usize].iter().filter(tiny);
                let letters: Vec<&Shape> = letters.collect();
                assert!(!letters.is_empty(), "nothing to read in place {place}");
                assert!(letters.iter().all(|s| inside(s)), "place {place} spills over");
            }
            assert!(shown > 0 && d.switch_item(d.choice).w > 0, "choice {choice} not shown");
            d.key(key::TAB);
        }
    }
}

/// A window that hangs off the screen is still whole in its small copy.
#[test]
fn a_small_copy_also_shows_what_is_off_the_screen() {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::About);
    let title = d.title(slot);
    d.drag((title.x + 60, title.y + 8), (1590, title.y + 8));
    assert!(d.area(slot).right() > 1800);
    assert!(!d.sees("Only passes on input"));
    d.hold(key::ALT);
    d.key(key::TAB);
    let view = d.switch_view(d.switch_item(0), slot);
    let list = d.look_at();
    let tiny = list.shapes[..list.count as usize].iter().filter(|s| s.form == Form::Tiny);
    let right = tiny.map(|s| s.area[2] as i32).max().unwrap();
    assert!(right > view.x + view.w / 2 && right <= view.right());
}

#[test]
fn names_appear_over_the_taskbar() {
    let mut d = Desk::new(1600, 900);
    // The names are also on the desktop, so only count the ones near the taskbar.
    let hint = |d: &mut Desk, words: &str| {
        let bar = d.bar();
        let place = common::script::find(d.look_at(), words);
        place.is_ok_and(|(_, y)| y > bar.y - 60 && y < bar.y)
    };
    for app in built() {
        // A program that is not pinned has a button while it is open.
        let pinned = d.is_pinned(app);
        if !pinned {
            d.open_app(app);
        }
        let name = String::from_utf8(app.name().bytes().to_vec()).unwrap();
        d.go((800, 300));
        assert!(!hint(&mut d, &name), "{name} is there without the pointer");
        d.go(centre(d.task_button(app)));
        assert!(hint(&mut d, &name), "{name} is missing");
        if !pinned {
            d.close_app(app);
        }
    }
    // Not on top of an open menu.
    let last = centre(d.bar_button(1));
    d.right_click(last);
    assert_eq!(d.popup, Popup::Menu);
    assert!(!hint(&mut d, "Files"));
}

#[test]
fn only_the_keyboard_shows_a_focus_frame() {
    let mut d = Desk::new(1600, 900);
    d.key(key::SUPER);
    d.key(key::DOWN);
    assert_eq!(d.by_keyboard, 1);
    let frames = |d: &mut Desk| {
        let text = 0xff1a1c20;
        let list = d.look_at();
        let shapes = &list.shapes[..list.count as usize];
        shapes.iter().filter(|s| s.form == Form::Outline && s.colour == text).count()
    };
    assert_eq!(frames(&mut d), 1);
    d.go(centre(d.start_item(2)));
    assert_eq!((d.choice, frames(&mut d)), (2, 0));
}

#[test]
fn the_pointer_is_a_bar_over_text_only() {
    let mut d = Desk::new(1600, 900);
    let arrow = |d: &mut Desk| {
        let list = d.look_at();
        list.shapes[..list.count as usize].iter().any(|s| s.form == Form::Arrow)
    };
    assert!(arrow(&mut d));
    let slot = d.open_app(App::Editor);
    let body = d.body(slot);
    d.go((body.x + body.w / 2, body.y + body.h / 2));
    assert!(!arrow(&mut d));
    d.go(centre(d.title(slot)));
    assert!(arrow(&mut d));
}

/// The bin on the desktop looks different once something is in it.
#[test]
fn the_bin_shows_whether_it_is_empty() {
    let mut d = Desk::new(1600, 900);
    let shows = |d: &mut Desk, icon: Icon| {
        let list = d.look_at();
        let mut shapes = list.shapes[..list.count as usize].iter();
        shapes.any(|s| s.form == Form::Icon && s.set == icon as u32)
    };
    assert!(shows(&mut d, Icon::EmptyBin) && !shows(&mut d, Icon::FullBin));
    d.open_app(App::Files);
    d.key(key::DOWN);
    d.key(key::DELETE);
    assert!(shows(&mut d, Icon::FullBin) && !shows(&mut d, Icon::EmptyBin));
}

/// Where this text begins, from back to front. Only plain letters.
fn begins(list: &List, words: &str) -> Vec<i32> {
    let codes: Vec<u8> = words.bytes().map(|b| b - b' ').collect();
    list.shapes[..list.count as usize]
        .iter()
        .filter(|s| s.form == Form::Text && s.count as usize == codes.len())
        .filter(|s| list.codes[s.first as usize..][..codes.len()] == codes)
        .map(|s| s.area[0] as i32)
        .collect()
}

#[test]
fn the_head_of_a_column_is_right_above_its_words() {
    for (app, head, word) in
        [(App::Services, "Name", "notifications"), (App::Schedule, "Name", "recycle-bin")]
    {
        let mut d = Desk::new(1600, 900);
        d.start_services();
        d.open_app(app);
        let list = d.look_at();
        let (heads, words) = (begins(&list, head), begins(&list, word));
        assert!(!heads.is_empty() && !words.is_empty(), "{app:?}: {heads:?} {words:?}");
        assert_eq!(heads[0], words[0], "{app:?}");
    }
}
