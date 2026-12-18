//! Turns the state into a list of shapes, from back to front. It decides nothing:
//! the same state always gives the same picture.

use crate::apps::{self, App, ME, MY_NAME, Title};
use crate::control::{self, Label};
use crate::dates;
use chos_shell::files::{PATH_TEXT, Style};
use chos_shell::text::Text;

use crate::draw::{AWAY, Align, Painter};
use crate::font::{Face, Font};
use crate::geom::{Rect, max, min};
use crate::icon::{self, Control, Icon, WEIGHT};
use crate::jobs;
use crate::list::List;
use crate::pictures::PICTURES;
use crate::place::{Action, ICONS};
use crate::state::{
    BOTTOM, Hold, LEFT, NONE, Popup, RIGHT, Snap, Spot, State, TOP, Target, WINDOWS,
};
use crate::theme::{CLOSE, Role, WHITE, fade};
use crate::tile;
use crate::words;

/// How far a picture has got. One picture can be more work than fits in one start of the
/// GPU, so it is made in parts. All zero bytes means that the next one is still to begin.
#[repr(C)]
pub struct Progress {
    /// The next part: 0 for the desktop, then each window, then what is on top of them.
    part: u32,
    /// What is under the pointer.
    on: Target,
    /// Which shapes belong to each window, for the small copies in the switcher.
    drawn: [[u32; 2]; WINDOWS],
}

impl Progress {
    pub const START: Progress = Progress { part: 0, on: Target::NONE, drawn: [[0; 2]; WINDOWS] };
}

/// Draws the whole screen into `list`.
pub fn layout(state: &State, font: &Font, list: &mut List) {
    let mut progress = Progress::START;
    while !layout_part(state, font, list, &mut progress) {}
}

/// Draws the next part of the screen. Returns true after the last one, and is then ready
/// for another picture. The state must not change in between.
pub fn layout_part(state: &State, font: &Font, list: &mut List, progress: &mut Progress) -> bool {
    let part = progress.part;
    if part == 0 {
        list.clear(state.screen_w, state.screen_h, state.look);
        progress.on = hovered(state);
        let mut i = 0;
        while i < PICTURES {
            let size = state.picture(i as u32);
            list.pictures[i] = [size.w, size.h];
            i += 1;
        }
    }
    let on = progress.on;
    let mut painter = Painter::new(list, font);
    let p = &mut painter;
    if matches!(state.popup, Popup::Snip) {
        // Everything else is under a picture of itself.
        apps::screenshot::snip::draw(state, p);
        return true;
    }
    // After the windows come the things on top, and then each window in the switcher.
    let switching = matches!(state.popup, Popup::Switcher);
    let last = state.count + 1 + if switching { state.count } else { 0 };
    if part == 0 {
        p.wallpaper();
        let size = state.picture(state.wallpaper());
        if size.w > 0 {
            // As small as possible without leaving a gap.
            let (w, h) = (state.screen_w, state.screen_h);
            let wide = max(w, (size.w * h + size.h - 1) / size.h);
            let high = max(h, (size.h * w + size.w - 1) / size.w);
            p.picture(Rect::new(0, 0, w, h).middle(wide, high), 0, state.wallpaper());
        }
        cover(state, 0, p);
        icons(state, &on, p);
    } else if part <= state.count {
        let slot = state.order[part as usize - 1];
        progress.drawn[slot as usize] = [0; 2];
        if state.shows(slot) && !state.floats(slot) {
            progress.drawn[slot as usize] = layered(state, slot, part, switching, &on, p);
        }
    } else if part == state.count + 1 {
        bar(state, &on, p);
        if !matches!(state.popup, Popup::Notes) {
            notice(state, &on, p);
        }
        match state.popup {
            Popup::None | Popup::Snip => hint(state, &on, p),
            Popup::Bar => {
                let on = state.bar_stop(state.choice);
                focus_ring(state.bar_place(&on).inset(p.px(2)), p);
                hint(state, &on, p);
            }
            Popup::List => choices(state, p),
            Popup::Notes => notes(state, &on, p),
            Popup::Start => start(state, &on, p),
            Popup::Menu => menu(state, p),
            Popup::Switcher => panel(state.switcher(), p.px(10), p),
        }
        let mut i = 0;
        while i < state.count {
            let slot = state.order[i as usize];
            if state.floats(slot) {
                window(state, slot, &on, p);
            }
            i += 1;
        }
    } else {
        switch_item(state, part - state.count - 2, &progress.drawn, p);
    }
    if part == last {
        apps::magnifier::aim(state, p);
        pointer(state, p);
    }
    progress.part = if part == last { 0 } else { part + 1 };
    part == last
}

/// Draws a window, without what the ones from place `next` in the order will hide. Returns
/// which shapes it is made of, or nothing if some were left out.
fn layered(
    state: &State,
    slot: u32,
    next: u32,
    switching: bool,
    on: &Target,
    p: &mut Painter,
) -> [u32; 2] {
    // The small copies in the switcher need all of a window. Many large windows full of
    // text are too much for that, and the ones in front must not lose theirs.
    let whole = switching && p.has_room(letters(state, slot, p));
    if !whole {
        cover(state, next, p);
    }
    // The highlight for snapping goes behind the window being dragged.
    if state.drag.window == slot {
        preview(state, p);
    }
    let first = p.count();
    window(state, slot, on, p);
    if whole { [first, p.count()] } else { [0; 2] }
}

/// How many letters a window can have: full of text, and some for titles and buttons.
fn letters(state: &State, slot: u32, p: &Painter) -> i32 {
    let area = state.window(slot).area;
    let [w, h] = state.metrics.cell(p.scale);
    (area.w / w + 1) * (area.h / h + 1) + 2000
}

/// Tells the painter which windows come later, from place `from` in the order. What
/// they hide completely does not need to be drawn.
fn cover(state: &State, from: u32, p: &mut Painter) {
    p.forget_covers();
    let mut i = from;
    while i < state.count {
        let slot = state.order[i as usize];
        // The magnifier looks through itself.
        if state.shows(slot) && !matches!(state.window(slot).app, App::Magnifier) {
            let window = state.window(slot);
            let area = window.area;
            // The round corners show a little of what is behind.
            let round = if window.snap as u32 == Snap::Free as u32 { p.px(8) } else { 0 };
            p.cover(Rect { y: area.y + round, h: area.h - 2 * round, ..area });
        }
        i += 1;
    }
}

/// What to show as being under the pointer. While a button is held, only the
/// thing it went down on counts.
fn hovered(state: &State) -> Target {
    let held = !matches!(state.pressed.spot, Spot::Nothing);
    if !matches!(state.drag.hold, Hold::None) {
        return state.pressed;
    }
    let on = state.hit(state.pointer_x, state.pointer_y);
    if held && !on.same(&state.pressed) { Target::NONE } else { on }
}

/// The soft highlight behind something that can be clicked.
fn highlight(state: &State, on: &Target, what: Target, area: Rect, p: &mut Painter) {
    if on.same(&what) {
        let role = if state.pressed.same(&what) { Role::Press } else { Role::Hover };
        p.fill(area, p.px(5), p.colour(role));
    }
}

/// Shows where the keyboard is.
fn focus_ring(area: Rect, p: &mut Painter) {
    p.mark_at(area);
    p.outline(area, p.px(6), p.px(2) as f32, p.colour(Role::Text));
}

// ---- The desktop ----

fn icons(state: &State, on: &Target, p: &mut Painter) {
    let mut i = 0;
    while i < ICONS {
        let app = state.icon_app(i);
        let name = match app {
            Some(app) => app.name(),
            None => words!("Recycle Bin"),
        };
        let cell = state.icon_cell(i);
        let selected = state.icon == i;
        if selected {
            p.fill(cell, p.px(5), 0x40ffffff);
            p.outline(cell, p.px(5), 1.0, 0x66ffffff);
        } else if on.is(Spot::Icon, i) {
            p.fill(cell, p.px(5), 0x26ffffff);
        }
        let size = p.px(48);
        let picture = Rect::new(cell.x + (cell.w - size) / 2, cell.y + p.px(8), size, size);
        if let Some(app) = app {
            apps::icon(p, app, picture);
        } else if state.apps.files.first_in_bin(ME).exists() {
            icon::picture(p, Icon::FullBin, picture);
        } else {
            icon::picture(p, Icon::EmptyBin, picture);
        }
        let place = Rect::new(cell.x + p.px(2), cell.y + p.px(60), cell.w - p.px(4), p.px(22));
        // White text needs something dark around it to be readable on any wallpaper.
        let wide = min(p.width(Face::Caption, name), place.w);
        p.shadow(place.middle(wide, p.px(6)), p.px(3), p.px(9), 0x48101828);
        const AROUND: [[i32; 2]; 5] = [[-1, 0], [1, 0], [0, -1], [0, 1], [1, 1]];
        let mut k = 0;
        while k < AROUND.len() {
            let [dx, dy] = AROUND[k];
            p.text(Face::Caption, place.moved(dx, dy), Align::Middle, name, 0x59081020);
            k += 1;
        }
        p.text(Face::Caption, place, Align::Middle, name, WHITE);
        i += 1;
    }
}

fn preview(state: &State, p: &mut Painter) {
    let area = state.preview();
    if area.w > 0 {
        p.fill(area, p.px(8), fade(p.look.accent(), 22));
        p.fill(area, p.px(8), 0x38ffffff);
        p.outline(area, p.px(8), p.px(2) as f32, fade(p.look.accent(), 80));
    }
}

// ---- Windows ----

fn window(state: &State, slot: u32, on: &Target, p: &mut Painter) {
    let first = p.count();
    let window = state.window(slot);
    let area = window.area;
    let active = state.active == slot;
    let free = window.snap as u32 == Snap::Free as u32;
    let full = window.snap as u32 == Snap::Full as u32;
    let round = if free { p.px(8) } else { 0 };
    // Terminal is dark in both themes, and its title bar belongs to it.
    let look = p.look;
    let terminal = matches!(window.app, App::Terminal);
    if terminal {
        p.look.dark = 1;
    }
    if !full {
        let (reach, down) = if active { (p.px(30), p.px(8)) } else { (p.px(16), p.px(3)) };
        p.shadow(area.moved(0, down), round, reach, p.colour(Role::Shadow));
    }
    if terminal {
        p.fill(
            area,
            round,
            if active { apps::terminal::TITLE } else { apps::terminal::TITLE_IDLE },
        );
    } else {
        p.glass(area, round, if active { Role::Glass } else { Role::GlassIdle });
    }

    let title = state.title(slot);
    let ink = p.colour(if active { Role::Text } else { Role::Quiet });
    let size = p.px(16);
    let picture = Rect::new(title.x + p.px(10), title.y + (title.h - size) / 2, size, size);
    apps::icon(p, window.app, picture);
    let left = picture.right() + p.px(8);
    let room = state.title_button(slot, 2).x - left - p.px(8);
    let name = Rect::new(left, title.y, max(room, 0), title.h);
    let mut words = Title::new();
    apps::title(state, slot, &mut words);
    p.text(Face::Caption, name, Align::Left, words.bytes(), ink);

    p.clip(area, round);
    let body = state.body(slot);
    p.fill(body, 0, p.colour(Role::Page));
    title_button(state, on, Target::new(Spot::Minimise, slot), 2, Control::Minimise, ink, p);
    let middle = if full { Control::Restore } else { Control::Maximise };
    title_button(state, on, Target::new(Spot::Maximise, slot), 1, middle, ink, p);
    title_button(state, on, Target::new(Spot::Close, slot), 0, Control::Close, ink, p);

    // The clip has round corners only where they match the window's own, so apps
    // can draw right up to the edge.
    p.clip_below(body.y);
    let held = matches!(state.drag.hold, Hold::App) && state.drag.window == slot;
    if held || on.is(Spot::Body, slot) {
        p.mouse = [state.pointer_x, state.pointer_y];
    }
    p.in_use = active;
    apps::draw(state, slot, body, p);
    p.in_use = true;
    p.mouse = AWAY;
    if active && state.by_keyboard != 0 && matches!(state.popup, Popup::None) {
        let part = apps::focused(state, slot);
        if part.id() != 0 && !part.widget.takes_typing() {
            focus_ring(part.area.inset(-p.px(2)), p);
        }
    }
    p.unclip();
    if apps::dims(state, slot) {
        // The rest of the window waits for the answer, and looks like it.
        p.clip(area, round);
        p.fill(title, 0, 0x4d000000);
        p.unclip();
    }

    let thumb = state.scroll_thumb(slot);
    if thumb.h > 0 {
        let held = matches!(state.drag.hold, Hold::Scroll) && state.drag.window == slot;
        // Thin while resting, wider while in use.
        let wide = held || on.is(Spot::ScrollBar, slot);
        let w = if wide { p.px(6) } else { p.px(3) };
        let line = Rect::new(thumb.right() - p.px(3) - w, thumb.y, w, thumb.h);
        p.fill(line, w / 2, fade(p.colour(Role::Quiet), if wide { 90 } else { 55 }));
    }
    if !full {
        p.outline(area, round, 1.0, p.colour(Role::Edge));
    }
    p.look = look;
    if matches!(window.app, App::Magnifier) {
        apps::magnifier::put_lens(state, slot, first, p);
    }
}

fn title_button(
    state: &State,
    on: &Target,
    what: Target,
    number: i32,
    mark: Control,
    ink: u32,
    p: &mut Painter,
) {
    let button = state.title_button(what.index, number);
    let mut ink = ink;
    if on.same(&what) {
        let pressed = state.pressed.same(&what);
        if matches!(mark, Control::Close) {
            p.fill(button, 0, if pressed { fade(CLOSE, 85) } else { CLOSE });
            ink = WHITE;
        } else {
            p.fill(button, 0, p.colour(if pressed { Role::Press } else { Role::Hover }));
        }
    }
    icon::control(p, mark, button, ink);
}

// ---- The taskbar ----

fn bar(state: &State, on: &Target, p: &mut Painter) {
    let bar = state.bar();
    p.glass(bar, 0, Role::Glass);
    p.fill(Rect { h: 1, ..bar }, 0, fade(p.colour(Role::Edge), 50));

    let button = state.bar_button(0).middle(min(p.px(40), state.bar_button(0).w), p.px(40));
    let open = matches!(state.popup, Popup::Start);
    if open {
        p.fill(button, p.px(5), p.colour(Role::Hover));
    }
    highlight(state, on, Target::new(Spot::Start, 0), button, p);
    let size = p.px(28);
    p.icon(Icon::Mark, button.middle(size, size), 3.4, p.look.accent());

    let mut i = 0;
    while i < state.bar_shown() {
        task(state, i, on, p);
        i += 1;
    }
    let more = state.overflow();
    if more.w > 0 {
        let button = more.middle(p.px(40), p.px(40));
        highlight(state, on, Target::new(Spot::Overflow, 0), button, p);
        let size = p.px(18);
        p.icon(Icon::More, button.middle(size, size), WEIGHT, p.colour(Role::Text));
    }

    let theme = state.theme_button();
    highlight(state, on, Target::new(Spot::Theme, 0), theme, p);
    let picture = if state.look.dark != 0 { Icon::Sun } else { Icon::Moon };
    let size = p.px(18);
    p.icon(picture, theme.middle(size, size), WEIGHT, p.colour(Role::Text));
    clock(state, on, p);

    let corner = state.corner();
    if on.is(Spot::ShowDesktop, 0) {
        let line = corner.middle(max(p.px(1), 1), p.px(18));
        p.fill(line, 0, p.colour(Role::Quiet));
    }
}

fn task(state: &State, number: u32, on: &Target, p: &mut Painter) {
    let Some(app) = state.bar_apps.app(number) else { return };
    let place = state.bar_button(number + 1);
    let button = place.middle(min(p.px(40), place.w), p.px(40));
    let count = state.windows_of(app);
    let active = state.active != NONE && state.window(state.active).app as u32 == app as u32;
    if active {
        p.fill(button, p.px(5), p.colour(Role::Hover));
    }
    highlight(state, on, Target::new(Spot::Task, app as u32), button, p);
    let size = p.px(26);
    apps::icon(p, app, button.middle(size, size));
    // The mark that shows an app is running: long for the one in use.
    if count > 0 {
        let w = if active { p.px(16) } else { p.px(6) };
        let mark = Rect::new(button.x + (button.w - w) / 2, button.bottom() - p.px(3), w, p.px(3));
        let colour = if active { p.look.accent() } else { p.colour(Role::Quiet) };
        p.fill(mark, p.px(1), colour);
    }
}

/// The name of a button on the taskbar, while the pointer is on it.
fn hint(state: &State, on: &Target, p: &mut Painter) {
    let (button, name) = match on.spot {
        Spot::Start => (state.bar_button(0), words!("Start")),
        Spot::Task => (state.bar_place(on), App::ALL[on.index as usize].name()),
        Spot::Overflow => (state.overflow(), words!("More programs")),
        Spot::Clock => (state.clock(), words!("Notifications")),
        Spot::Theme => (state.theme_button(), Action::SwitchTheme.name(state)),
        Spot::ShowDesktop => (state.corner(), Action::ShowDesktop.name(state)),
        _ => return,
    };
    let (w, h) = (p.width(Face::Caption, name) + p.px(20), p.px(30));
    let x = button.x + (button.w - w) / 2;
    let x = max(min(x, state.screen_w - w - p.px(6)), p.px(6));
    let area = Rect::new(x, state.bar().y - h - p.px(8), w, h);
    panel(area, p.px(5), p);
    p.text(Face::Caption, area, Align::Middle, name, p.colour(Role::Text));
}

fn clock(state: &State, on: &Target, p: &mut Painter) {
    let place = state.clock();
    let back = Rect { h: p.px(40), y: place.y + (place.h - p.px(40)) / 2, ..place };
    if matches!(state.popup, Popup::Notes) {
        p.fill(back, p.px(5), p.colour(Role::Hover));
    }
    highlight(state, on, Target::new(Spot::Clock, 0), back, p);
    if state.notes.unread > 0 {
        let size = p.px(7);
        let dot = Rect::new(place.x + p.px(4), place.y + p.px(12), size, size);
        p.fill(dot, size / 2, p.look.accent());
    }
    if state.minutes == 0 {
        // Better no time than a wrong one.
        let size = p.px(18);
        p.icon(Icon::Bell, place.middle(size, size), WEIGHT, p.colour(Role::Text));
        return;
    }
    let mut time = Label::new();
    dates::time(state.minutes, state.habits.half_days != 0, &mut time);
    let mut date = Label::new();
    dates::short(state.minutes, state.habits.date_form, &mut date);

    let place = Rect { w: place.w - p.px(8), ..place };
    let half = p.px(17);
    let top = Rect::new(place.x, place.y + p.px(7), place.w, half);
    let ink = p.colour(Role::Text);
    p.text(Face::Caption, top, Align::Right, time.bytes(), ink);
    p.text(Face::Caption, top.moved(0, half), Align::Right, date.bytes(), ink);
}

// ---- Things on top of the windows ----

/// The background of the start menu, menus and the switcher.
fn panel(area: Rect, round: i32, p: &mut Painter) {
    p.shadow(area.moved(0, p.px(6)), round, p.px(26), p.colour(Role::Shadow));
    p.fill(area, round, p.colour(Role::Menu));
    p.outline(area, round, 1.0, p.colour(Role::Edge));
}

fn start(state: &State, on: &Target, p: &mut Painter) {
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let whole = state.start_panel();
    p.shadow(whole.moved(0, p.px(8)), p.px(10), p.px(34), p.colour(Role::Shadow));
    p.glass(whole, p.px(10), Role::Glass);
    p.outline(whole, p.px(10), 1.0, p.colour(Role::Edge));

    let search = state.start_search();
    let wanted = &state.search[..state.search_len as usize];
    p.fill(search, p.px(6), p.colour(Role::Control));
    p.outline(search, p.px(6), 1.0, p.colour(Role::Outline));
    // The line under the box shows that typing goes here.
    let line =
        Rect::new(search.x + p.px(4), search.bottom() - p.px(2), search.w - p.px(8), p.px(2));
    p.fill(line, p.px(1), p.look.accent());
    let size = p.px(16);
    let glass = Rect::new(search.x + p.px(12), search.y + (search.h - size) / 2, size, size);
    p.icon(Icon::Search, glass, WEIGHT, quiet);
    let left = glass.right() + p.px(10);
    let typing = Rect::new(left, search.y, search.right() - left - p.px(12), search.h);
    let hidden = state.habits.hide_files != 0;
    let files = !hidden && state.apps.jobs.is_on(jobs::SEARCH);
    if wanted.is_empty() {
        p.text(
            Face::Body,
            typing.moved(p.px(4), 0),
            Align::Left,
            if files { words!("Type to find apps and files") } else { words!("Type to find apps") },
            quiet,
        );
    } else {
        p.text(Face::Body, typing, Align::Left, wanted, text);
    }
    let x = min(typing.x + p.width(Face::Body, wanted), typing.right());
    let mark = Rect::new(x, search.y + p.px(9), max(p.px(1), 1), p.px(18));
    p.mark_at(mark);
    if state.caret_on() {
        p.fill(mark, 0, text);
    }

    let name = if !wanted.is_empty() {
        words!("Results")
    } else if state.start_all != 0 {
        words!("All programs")
    } else {
        words!("Pinned")
    };
    p.text(Face::Strong, state.start_heading(), Align::Left, name, text);
    let toggle = state.start_toggle();
    if toggle.w > 0 {
        highlight(state, on, Target::new(Spot::StartAll, 0), toggle, p);
        p.text(Face::Body, toggle, Align::Middle, state.start_toggle_name(), p.look.accent());
    }

    let foot = state.start_foot();
    p.clip(Rect { h: whole.h - foot.h, ..whole }, 0);
    let count = state.start_count();
    let mut i = 0;
    while i < count {
        let cell = state.start_item(i);
        if let Some(group) = state.start_group(i) {
            let row = state.start_group_row(i);
            let row = Rect { x: row.x + p.px(12), ..row };
            p.text(Face::Caption, row, Align::Left, group.name(), quiet);
        }
        if cell.w > 0 {
            if state.choice == i {
                // The pointer moves this highlight as well as the keyboard.
                if wanted.is_empty() {
                    p.mark_at(cell);
                }
                let pressed = state.pressed.is(Spot::StartItem, i);
                p.fill(cell, p.px(6), p.colour(if pressed { Role::Press } else { Role::Hover }));
                if !wanted.is_empty() {
                    // Enter opens this one.
                    let mark = Rect { x: cell.x, w: p.px(3), ..cell.middle(p.px(3), p.px(16)) };
                    p.fill(mark, p.px(1), p.look.accent());
                } else if state.by_keyboard != 0 {
                    focus_ring(cell, p);
                }
            }
            if state.start_tiles() {
                start_tile(state, i, cell, p);
            } else {
                start_row(state, i, cell, p);
            }
        }
        i += 1;
    }
    if count == 0 {
        let place = Rect { h: p.px(40), ..state.start_space() }.moved(p.px(4), 0);
        let line = if wanted.is_empty() {
            words!("Nothing is pinned. Right-click a program to pin it.")
        } else if files {
            words!("Nothing found. Try another word.")
        } else if hidden {
            words!("No program found. Settings, Privacy can turn on finding files.")
        } else {
            words!("No program found. Files are not searched: the service search is stopped.")
        };
        p.text(Face::Body, place, Align::Left, line, quiet);
    }
    let mark = state.start_mark();
    if mark.w > 0 {
        p.fill(mark, mark.w / 2, fade(quiet, 55));
    }
    p.unclip();

    p.fill(Rect { x: foot.x + 1, w: foot.w - 2, h: 1, ..foot }, 0, p.colour(Role::Edge));
    // Who is using the PC.
    let size = p.px(32);
    let badge = Rect::new(search.x, foot.y + (foot.h - size) / 2, size, size);
    p.fill(badge, size / 2, p.look.accent());
    let first = [MY_NAME.bytes()[0].to_ascii_uppercase()];
    p.text(Face::Strong, badge, Align::Middle, first, p.look.on_accent());
    let left = badge.right() + p.px(12);
    let label = Rect::new(left, foot.y + p.px(11), search.w / 2, p.px(22));
    p.text(Face::Body, label, Align::Left, MY_NAME, text);
    // Until there is a drive, nobody should find this out afterwards.
    let warning = words!("Shutting down erases all files");
    p.text(Face::Caption, label.moved(0, p.px(21)), Align::Left, warning, quiet);
    let power = state.power();
    highlight(state, on, Target::new(Spot::Power, 0), power, p);
    let size = p.px(18);
    let mark = Rect::new(power.x + p.px(12), power.y + (power.h - size) / 2, size, size);
    p.icon(Icon::Power, mark, WEIGHT, text);
    let left = mark.right() + p.px(8);
    let name = Rect::new(left, power.y, power.right() - left, power.h);
    p.text(Face::Body, name, Align::Left, words!("Shut down"), text);
    if state.by_keyboard != 0 && state.choice != NONE && state.choice >= count {
        let at = state.start_stop(state.choice);
        let place = if matches!(at.spot, Spot::StartAll) { toggle } else { power };
        focus_ring(place, p);
    }
}

/// An app in the start menu.
fn start_tile(state: &State, number: u32, cell: Rect, p: &mut Painter) {
    if let Some(app) = state.start_app(number) {
        let size = p.px(40);
        let x = cell.x + (cell.w - size) / 2;
        apps::icon(p, app, Rect::new(x, cell.y + p.px(12), size, size));
        let name = Rect::new(cell.x + p.px(2), cell.y + p.px(58), cell.w - p.px(4), p.px(22));
        p.text(Face::Caption, name, Align::Middle, app.name(), p.colour(Role::Text));
    }
}

/// Something the search found: an app, or a file and the folder it is in.
fn start_row(state: &State, number: u32, cell: Rect, p: &mut Painter) {
    let size = p.px(24);
    let picture = Rect::new(cell.x + p.px(10), cell.y + (cell.h - size) / 2, size, size);
    let left = picture.right() + p.px(12);
    let room = Rect { x: left, w: cell.right() - left - p.px(10), ..cell };
    let files = &state.apps.files;
    let mut about = Text::<PATH_TEXT>::new();
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let name = if let Some(app) = state.start_app(number) {
        apps::icon(p, app, picture);
        if state.search_len > 0 {
            about.add(b"App");
        }
        app.name().bytes()
    } else {
        let id = state.start_file(number);
        icon::picture(p, apps::thing_icon(files.name(id), files.is_folder(id)), picture);
        if let Ok(folder) = files.parent(id) {
            let _ = files.path(folder, Style::Windows, &mut about);
        }
        files.windows_name(id)
    };
    let half = room.w / 2;
    p.text(Face::Body, Rect { w: half, ..room }, Align::Left, name, text);
    let rest = Rect { x: room.x + half + p.px(8), w: room.w - half - p.px(8), ..room };
    p.text(Face::Caption, rest, Align::Right, about.bytes(), quiet);
}

/// A short message above the taskbar, or a notification that just came in.
fn notice(state: &State, on: &Target, p: &mut Painter) {
    let area = state.toast();
    if area.w == 0 {
        return;
    }
    panel(area, p.px(8), p);
    let text = p.colour(Role::Text);
    let pad = p.px(16);
    if state.notice_app == 0 {
        let inside = Rect { x: area.x + pad, w: area.w - p.px(30), ..area };
        p.text(Face::Body, inside, Align::Left, state.notice.bytes(), text);
        return;
    }
    highlight(state, on, Target::new(Spot::Toast, 0), area, p);
    let app = App::ALL[state.notice_app as usize - 1];
    note(app, state.notice_title.bytes(), state.notice.bytes(), &[], area, p);
}

/// What a notification says, next to the icon of its program.
fn note(app: App, title: &[u8], text: &[u8], time: &[u8], area: Rect, p: &mut Painter) {
    let pad = p.px(14);
    let size = p.px(32);
    apps::icon(p, app, Rect::new(area.x + pad, area.y + (area.h - size) / 2, size, size));
    let x = area.x + pad + size + p.px(12);
    let w = area.right() - x - pad;
    let (head, line) = (p.px(22), p.px(19));
    let lines = max(tile::lines(p, Face::Body, w, LINES, text), 1);
    let top = Rect::new(x, area.y + (area.h - head - lines * line) / 2, w, head);
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let side = if time.is_empty() { 0 } else { p.width(Face::Caption, time) + p.px(10) };
    p.text(Face::Strong, Rect { w: w - side, ..top }, Align::Left, title, ink);
    p.text(Face::Caption, top, Align::Right, time, quiet);
    let first = Rect { y: top.bottom(), h: line, ..top };
    tile::wrapped(p, Face::Body, first, LINES, text, quiet);
}

/// The most lines for the text of a notification.
const LINES: i32 = 3;

fn notes(state: &State, on: &Target, p: &mut Painter) {
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    panel(state.notes_panel(), p.px(10), p);
    let mut date = Label::new();
    if state.minutes > 0 {
        dates::long(state.minutes, &mut date);
    } else {
        date.add(b"The date is not known");
    }
    p.text(Face::Strong, state.notes_date(), Align::Left, date.bytes(), text);
    p.text(Face::Body, state.notes_heading(), Align::Left, words!("Notifications"), quiet);
    let clear = state.notes_clear();
    if clear.w > 0 {
        highlight(state, on, Target::new(Spot::NotesClear, 0), clear, p);
        p.text(Face::Body, clear, Align::Middle, words!("Clear all"), p.look.accent());
    }
    let mut i = 0;
    while let Some(item) = state.notes.get(i) {
        let row = state.note_row(i);
        if row.w > 0 {
            p.fill(row, p.px(8), p.colour(Role::Card));
            if state.choice == i {
                p.fill(row, p.px(8), p.colour(Role::Hover));
                p.mark_at(row);
            }
            p.outline(row, p.px(8), 1.0, p.colour(Role::Outline));
            let mut time = Label::new();
            if item.minutes > 0 {
                dates::time(item.minutes, state.habits.half_days != 0, &mut time);
            }
            note(item.app, item.title.bytes(), item.text.bytes(), time.bytes(), row, p);
        }
        i += 1;
    }
    if i == 0 {
        let space = state.notes_space();
        let place = Rect { h: p.px(60), y: space.y + space.h / 3, ..space };
        p.text(Face::Body, place, Align::Middle, words!("No notifications"), quiet);
    }
    let foot = state.notes_quiet();
    p.fill(Rect { x: foot.x + 1, w: foot.w - 2, h: 1, ..foot }, 0, p.colour(Role::Edge));
    let inside = Rect { x: foot.x + p.px(20), w: foot.w - p.px(40), ..foot };
    p.text(Face::Body, inside, Align::Left, words!("Do not disturb"), text);
    let (w, h) = (p.px(40), p.px(20));
    let pill = Rect::new(inside.right() - w, foot.y + (foot.h - h) / 2, w, h);
    let lit = on.is(Spot::NotesQuiet, 0);
    control::switch(p, pill, state.habits.quiet != 0, lit, 100);
    if state.by_keyboard != 0 && state.choice != NONE {
        let at = state.notes_stop(state.choice);
        focus_ring(
            match at.spot {
                Spot::Note => state.note_row(at.index),
                Spot::NotesClear => clear,
                _ => pill.inset(-p.px(4)),
            },
            p,
        );
    }
}

/// The list of a drop-down, or the programs that have no room on the taskbar.
fn choices(state: &State, p: &mut Painter) {
    panel(state.list_panel(), p.px(8), p);
    let text = p.colour(Role::Text);
    let mut i = 0;
    while i < state.list_count() {
        let row = state.list_row(i);
        if row.w > 0 {
            if state.choice == i {
                p.fill(row.inset(1), p.px(5), p.colour(Role::Hover));
                p.mark_at(row);
            }
            let mut left = row.x + p.px(12);
            if let Some(app) = state.list_app(i) {
                let size = p.px(20);
                apps::icon(p, app, Rect::new(left, row.y + (row.h - size) / 2, size, size));
                left += size + p.px(10);
            } else if state.list_now == i {
                let mark = Rect { x: row.x, w: p.px(3), ..row.middle(p.px(3), p.px(16)) };
                p.fill(mark, p.px(1), p.look.accent());
            }
            let mut name = Label::new();
            state.list_text(i, &mut name);
            let place = Rect { x: left, w: row.right() - left - p.px(8), ..row };
            p.text(Face::Body, place, Align::Left, name.bytes(), text);
        }
        i += 1;
    }
}

fn menu(state: &State, p: &mut Painter) {
    panel(state.menu(), p.px(8), p);
    let mut i = 0;
    while i < state.menu_count() {
        let row = state.menu_row(i);
        let action = state.menu_item(i);
        if state.menu_line(i) {
            let menu = state.menu();
            let y = row.y - p.px(5);
            p.fill(Rect::new(menu.x + 1, y, menu.w - 2, 1), 0, p.colour(Role::Outline));
        }
        if state.choice == i {
            let on = Target::new(Spot::MenuItem, i);
            let role = if state.pressed.same(&on) { Role::Press } else { Role::Hover };
            p.fill(row.inset(1), p.px(5), p.colour(role));
            p.mark_at(row);
        }
        let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
        let size = p.px(16);
        let mark = Rect::new(row.x + p.px(12), row.y + (row.h - size) / 2, size, size);
        p.icon(action.icon(state), mark, WEIGHT, text);
        let left = mark.right() + p.px(12);
        let name = Rect { x: left, w: row.right() - left - p.px(12), ..row };
        p.text(Face::Body, name, Align::Left, action.name(state), text);
        p.text(Face::Caption, name, Align::Right, action.keys(), quiet);
        i += 1;
    }
}

/// One window in the switcher.
fn switch_item(state: &State, number: u32, drawn: &[[u32; 2]; WINDOWS], p: &mut Painter) {
    let cell = state.switch_item(number);
    if cell.w == 0 {
        return;
    }
    let slot = state.switch_window(number);
    if state.choice == number {
        p.fill(cell, p.px(8), p.colour(Role::Hover));
        p.outline(cell, p.px(8), p.px(3) as f32, p.look.accent());
        p.mark_at(cell);
    }
    let size = p.px(16);
    let picture = Rect::new(cell.x + p.px(14), cell.y + p.px(12), size, size);
    apps::icon(p, state.window(slot).app, picture);
    let left = picture.right() + p.px(8);
    let name = Rect { x: left, w: cell.right() - left - p.px(12), ..picture };
    let mut words = Title::new();
    apps::title(state, slot, &mut words);
    p.text(Face::Caption, name, Align::Left, words.bytes(), p.colour(Role::Text));
    small_window(state, slot, drawn[slot as usize], state.switch_view(cell, slot), p);
}

/// A live copy of a window, as small as `view`. If the whole window is on the screen,
/// `drawn` says which shapes it is made of.
fn small_window(state: &State, slot: u32, drawn: [u32; 2], view: Rect, p: &mut Painter) {
    let area = state.window(slot).area;
    let whole = drawn[1] > 0 && area.meet(&Rect::new(0, 0, state.screen_w, state.screen_h)) == area;
    if whole && p.has_room(0) {
        p.shrink(area, view);
        p.repeat(drawn);
        p.grow();
    } else if p.has_room(letters(state, slot, p)) {
        p.shrink(area, view);
        window(state, slot, &Target::NONE, p);
        p.grow();
    } else {
        let size = min(p.px(64), view.h);
        apps::icon(p, state.window(slot).app, view.middle(size, size));
    }
    p.outline(view, p.px(2), 1.0, p.colour(Role::Edge));
}

// ---- The mouse pointer ----

fn pointer(state: &State, p: &mut Painter) {
    if state.pictures.wants_screen != 0 {
        // The next picture is for a file, where nobody wants a pointer.
        return;
    }
    let on = hovered(state);
    if matches!(on.spot, Spot::Edge) {
        resize_pointer(state, on.edges, p);
    } else if is_on_text(state, &on) {
        text_pointer(state, p);
    } else {
        p.arrow(state.pointer_x, state.pointer_y, state.pointer_size());
    }
}

/// True if a click here would put the typing mark between two letters.
fn is_on_text(state: &State, on: &Target) -> bool {
    let (x, y) = (state.pointer_x, state.pointer_y);
    match on.spot {
        Spot::StartPanel => state.start_search().contains(x, y),
        Spot::Body => apps::is_text(state, on.index, x, y),
        _ => false,
    }
}

/// The upright bar that shows between which letters a click lands.
fn text_pointer(state: &State, p: &mut Painter) {
    let (x, y) = (state.pointer_x, state.pointer_y);
    let big = |size: i32| p.px(size * state.pointer_size()) / 100;
    let (half, arm, thin) = (big(8), big(3), max(big(1), 1));
    let bar = Rect::new(x, y - half, thin, 2 * half);
    let top = Rect::new(x - arm, bar.y - thin, 2 * arm + thin, thin);
    let bottom = Rect { y: bar.bottom(), ..top };
    // A light edge keeps it visible on dark text and dark pages.
    let parts = [bar, top, bottom];
    let mut i = 0;
    while i < 6 {
        let part = parts[i % 3];
        if i < 3 {
            p.fill(part.inset(-1), 0, 0xd0ffffff);
        } else {
            p.fill(part, 0, 0xff15181d);
        }
        i += 1;
    }
}

/// A line with an arrow head at both ends, along the way the edge can move.
fn resize_pointer(state: &State, edges: u32, p: &mut Painter) {
    let (dx, dy) = match edges {
        LEFT | RIGHT => (1.0, 0.0),
        TOP | BOTTOM => (0.0, 1.0),
        e if e == LEFT | TOP || e == RIGHT | BOTTOM => (0.707, 0.707),
        _ => (0.707, -0.707),
    };
    let size = (p.scale.percent() * state.pointer_size()) as f32 / 10_000.0;
    let (x, y) = (state.pointer_x as f32 + 0.5, state.pointer_y as f32 + 0.5);
    let at = |along: f32, aside: f32| {
        [x + (along * dx - aside * dy) * size, y + (along * dy + aside * dx) * size]
    };
    // First the dark edge, then the white middle.
    let mut pass = 0;
    while pass < 2 {
        let (width, colour) = if pass == 0 { (4.2, 0xff15181d) } else { (1.9, WHITE) };
        let mut line = |a: [f32; 2], b: [f32; 2]| {
            p.line([a[0], a[1], b[0], b[1]], width * size, colour);
        };
        line(at(-9.0, 0.0), at(9.0, 0.0));
        line(at(-9.0, 0.0), at(-5.0, 4.0));
        line(at(-9.0, 0.0), at(-5.0, -4.0));
        line(at(9.0, 0.0), at(5.0, 4.0));
        line(at(9.0, 0.0), at(5.0, -4.0));
        pass += 1;
    }
}
