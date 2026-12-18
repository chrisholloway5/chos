//! What happens when something happens. [`event`] makes every decision the
//! desktop makes.

use crate::apps::{self, Act, App, Input};
use crate::event::{Event, Kind, key};
use crate::geom::limit;
use crate::place::{Action, ICONS};
use crate::state::{
    ALT, CTRL, Click, Hold, NAME, NONE, Popup, SCREEN_MAX, SCREEN_MIN, SEARCH, SHIFT, SUPER, Snap,
    Spot, State, Target, WINDOWS,
};
use crate::theme::TINTS;

/// How soon a second press must follow to count as a double click.
const DOUBLE_MS: u32 = 500;
/// How long the typing mark stays on, and then off.
const BLINK_MS: u32 = 530;
/// How long a short message stays.
const NOTICE_MS: u32 = 5000;

/// Changes the desktop in answer to one event. Any event is safe, in any order.
pub fn event(state: &mut State, e: &Event) {
    // Time passing and measurements do not always change the picture.
    let quiet = matches!(
        e.kind,
        Kind::Tick | Kind::Frame | Kind::CardMemory | Kind::OurMemory | Kind::CardName
    );
    handle(state, e);
    apps::after(state);
    if !quiet {
        state.changed = 1;
    }
}

fn handle(state: &mut State, e: &Event) {
    match e.kind {
        Kind::Tick => tick(state, e),
        Kind::Move => {
            move_to(state, e.x, e.y);
            if !matches!(state.drag.hold, Hold::None) {
                state.drag_on();
                if matches!(state.drag.hold, Hold::App) {
                    tell_app(state, state.drag.window, Act::Drag, 0);
                }
            }
        }
        Kind::Down => {
            move_to(state, e.x, e.y);
            state.by_keyboard = 0;
            state.super_alone = 0;
            if e.code == 0 {
                left_down(state);
            }
        }
        Kind::Up => {
            move_to(state, e.x, e.y);
            if e.code == 0 {
                left_up(state);
            } else if e.code == 1 {
                right_up(state);
            }
        }
        Kind::Wheel => wheel(state, e.y),
        Kind::KeyDown => key_down(state, e.code),
        Kind::KeyUp => key_up(state, e.code),
        Kind::Char => typed(state, e.code),
        Kind::Screen => {
            state.cancel_drag();
            state.screen_w = limit(e.x, SCREEN_MIN[0], SCREEN_MAX[0]);
            state.screen_h = limit(e.y, SCREEN_MIN[1], SCREEN_MAX[1]);
            state.gather();
        }
        Kind::Away => {
            state.held = 0;
            state.super_alone = 0;
            state.pressed = Target::NONE;
            state.cancel_drag();
            if matches!(state.popup, Popup::Switcher) {
                state.popup = Popup::None;
            }
        }
        Kind::CardMemory => {
            state.facts.card_mib = e.code;
            state.facts.used_mib = e.x as u32;
            state.apps.system.memory_total_kib = e.code as u64 * 1024;
            state.apps.system.memory_used_kib = e.x as u32 as u64 * 1024;
        }
        Kind::CardName => card_name(state, e),
        Kind::OurMemory => state.facts.ours_kib = e.code,
        Kind::Frame => apps::tasks::measured(state, e),
    }
}

fn tick(state: &mut State, e: &Event) {
    let old = state.ms;
    state.ms = e.code;
    // `x` is zero until the processor knows the time.
    let seconds = e.x as u32;
    let zone = limit(e.y, -24 * 60, 24 * 60);
    let local = (seconds / 60) as i64 + zone as i64;
    let minutes = if seconds > 0 && local > 0 { local as u32 } else { 0 };
    let blinks = matches!(state.popup, Popup::Start)
        || state.active != NONE && apps::blinks(state.window(state.active).app);
    let blinked = old / BLINK_MS != e.code / BLINK_MS && blinks;
    if minutes != state.minutes || old / 60_000 != e.code / 60_000 || blinked {
        state.changed = 1;
    }
    state.minutes = minutes;

    let known = state.apps.system.now != 0;
    state.apps.system.now = seconds as u64;
    state.apps.system.zone = zone;
    state.apps.files.now = seconds as u64;
    if !known && seconds != 0 {
        apps::clock_is_known(state);
    }
    if !state.notice.is_empty() && e.code.wrapping_sub(state.notice_ms) > NOTICE_MS {
        state.notice.clear();
        state.changed = 1;
    }
    apps::tasks::tick(state, old, e.code);
    apps::tick(state);
}

impl State {
    /// True while the blinking typing mark is visible.
    pub fn caret_on(&self) -> bool {
        (self.ms / BLINK_MS) & 1 == 0
    }
}

fn card_name(state: &mut State, e: &Event) {
    let bytes = (e.x as u32 as u64 | (e.y as u32 as u64) << 32).to_le_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let at = e.code as usize;
        if at < NAME && i < NAME - at && bytes[i] != 0 {
            state.facts.card_name[at + i] = bytes[i];
            if state.facts.card_name_len < (at + i + 1) as u32 {
                state.facts.card_name_len = (at + i + 1) as u32;
            }
        }
        i += 1;
    }
}

fn move_to(state: &mut State, x: i32, y: i32) {
    state.pointer_x = limit(x, 0, state.screen_w - 1);
    state.pointer_y = limit(y, 0, state.screen_h - 1);
    if matches!(state.popup, Popup::Menu | Popup::Start) {
        let on = state.hit(state.pointer_x, state.pointer_y);
        if matches!(on.spot, Spot::MenuItem | Spot::StartItem) {
            state.choice = on.index;
            // The highlight now follows the mouse, so it needs no frame.
            state.by_keyboard = 0;
        }
    }
}

fn tell_app(state: &mut State, slot: u32, act: Act, code: u32) {
    let body = state.body(slot);
    let x = state.pointer_x - body.x;
    let top = state.pointer_y - body.y;
    let y = top + state.window(slot).scroll;
    apps::event(state, slot, &Input { act, code, x, y, top });
    // The app may have changed how tall it is, or closed the window.
    if state.window(slot).open != 0 {
        state.settle_scroll(slot);
    }
}

fn left_down(state: &mut State) {
    // The last press never came up, perhaps because it ended outside our picture.
    if !matches!(state.drag.hold, Hold::None) {
        state.end_drag();
    }
    let on = state.hit(state.pointer_x, state.pointer_y);
    let in_popup = matches!(
        on.spot,
        Spot::StartPanel
            | Spot::StartItem
            | Spot::Power
            | Spot::MenuPanel
            | Spot::MenuItem
            | Spot::SwitcherPanel
            | Spot::SwitcherItem
    );
    // The start button closes the start menu itself, when the button comes up.
    let toggles = matches!(on.spot, Spot::Start) && matches!(state.popup, Popup::Start);
    if !in_popup && !toggles {
        state.popup = Popup::None;
    }
    state.pressed = on;

    let last = state.click;
    let near = state.px(4);
    let double = last.target.same(&on)
        && state.ms.wrapping_sub(last.ms) < DOUBLE_MS
        && (state.pointer_x - last.x).abs() <= near
        && (state.pointer_y - last.y).abs() <= near;
    state.click = Click { target: on, ms: state.ms, x: state.pointer_x, y: state.pointer_y };
    if double {
        // A third press starts again instead of counting as a second double click.
        state.click.target = Target::NONE;
    }

    let window = on.index;
    match on.spot {
        Spot::Title => {
            state.focus(window);
            if double {
                state.toggle_full(window);
                state.pressed = Target::NONE;
            } else {
                state.begin_drag(Hold::Move, &on);
            }
        }
        Spot::Edge => {
            state.focus(window);
            state.begin_drag(Hold::Resize, &on);
        }
        Spot::ScrollBar => {
            state.focus(window);
            state.begin_drag(Hold::Scroll, &on);
        }
        Spot::Body => {
            state.focus(window);
            state.begin_drag(Hold::App, &on);
            state.apps.pressed = 0;
            tell_app(state, window, Act::Press, double as u32);
        }
        Spot::Minimise | Spot::Maximise | Spot::Close => state.focus(window),
        Spot::Icon => {
            state.active = NONE;
            state.icon = on.index;
            if double {
                state.pressed = Target::NONE;
                open_icon(state, on.index);
            }
        }
        Spot::Desktop => {
            state.active = NONE;
            state.icon = NONE;
        }
        _ => {}
    }
}

fn left_up(state: &mut State) {
    let drag = state.drag;
    if !matches!(drag.hold, Hold::None) {
        state.end_drag();
        state.pressed = Target::NONE;
        if matches!(drag.hold, Hold::App) {
            tell_app(state, drag.window, Act::Release, 0);
            state.apps.pressed = 0;
        }
        return;
    }
    let pressed = state.pressed;
    state.pressed = Target::NONE;
    if state.hit(state.pointer_x, state.pointer_y).same(&pressed) {
        activate(state, &pressed);
    }
}

/// A button was pressed and released, or chosen with the keyboard.
fn activate(state: &mut State, on: &Target) {
    match on.spot {
        Spot::Start => toggle_start(state),
        Spot::Task => state.press_task(App::ALL[on.index as usize]),
        Spot::Theme => state.look.dark ^= 1,
        Spot::ShowDesktop => state.show_desktop(),
        Spot::StartItem => {
            if let Some(app) = state.start_app(on.index) {
                state.open(app);
            } else {
                let file = state.start_file(on.index);
                state.popup = Popup::None;
                apps::open_thing(state, file);
            }
        }
        Spot::Power => {
            state.popup = Popup::None;
            state.leave();
        }
        Spot::MenuItem => {
            let action = state.menu_item(on.index);
            state.popup = Popup::None;
            perform(state, action);
        }
        Spot::SwitcherItem => {
            state.popup = Popup::None;
            let slot = state.switch_window(on.index);
            if slot != NONE {
                state.focus(slot);
            }
        }
        Spot::Minimise => state.minimise(on.index),
        Spot::Maximise => state.toggle_full(on.index),
        Spot::Close => state.ask_close(on.index),
        _ => {}
    }
}

/// Opens what an icon on the desktop stands for.
fn open_icon(state: &mut State, number: u32) {
    if number < apps::COUNT {
        state.open(App::ALL[number as usize]);
    } else {
        apps::open_bin(state);
    }
}

fn perform(state: &mut State, action: Action) {
    let about = state.menu_for.index;
    match action {
        Action::None => {}
        Action::OpenIcon => open_icon(state, about),
        Action::NewWindow => state.open(App::ALL[about as usize]),
        Action::CloseWindows => state.close_app(App::ALL[about as usize]),
        Action::Restore => state.snap(about, Snap::Free),
        Action::Minimise => state.minimise(about),
        Action::Maximise => state.snap(about, Snap::Full),
        Action::Close => state.ask_close(about),
        Action::ShowDesktop => state.show_desktop(),
        Action::SwitchTheme => state.look.dark ^= 1,
        Action::NextWallpaper => state.look.tint = (state.look.tint + 1) % TINTS.len() as u32,
        Action::OpenSettings => state.open(App::Settings),
        Action::OpenAbout => state.open(App::About),
        Action::OpenTasks => state.open(App::Tasks),
        // Looking at what is in there comes first, because this cannot be undone.
        Action::EmptyBin if matches!(state.menu_for.spot, Spot::Icon) => {
            apps::open_bin(state);
            if state.active != NONE {
                tell_perform(state, state.active, action);
            }
        }
        _ => tell_perform(state, about, action),
    }
}

fn tell_perform(state: &mut State, slot: u32, action: Action) {
    if (slot as usize) < WINDOWS {
        apps::perform(state, slot, action);
        if state.window(slot).open != 0 {
            state.settle_scroll(slot);
        }
    }
}

fn toggle_start(state: &mut State) {
    if matches!(state.popup, Popup::Start) {
        state.popup = Popup::None;
    } else {
        state.cancel_drag();
        state.popup = Popup::Start;
        state.search_len = 0;
        state.found_count = 0;
        state.start_first = 0;
        state.choice = NONE;
    }
}

fn right_up(state: &mut State) {
    let on = state.hit(state.pointer_x, state.pointer_y);
    state.cancel_drag();
    match on.spot {
        Spot::Desktop | Spot::Icon | Spot::Task | Spot::Title | Spot::Bar | Spot::Body => {
            if matches!(on.spot, Spot::Title | Spot::Body) {
                state.focus(on.index);
            }
            if matches!(on.spot, Spot::Body) {
                // The app selects what was clicked, so that its menu is about that.
                state.popup = Popup::None;
                tell_app(state, on.index, Act::Menu, 0);
            }
            if matches!(on.spot, Spot::Icon) {
                state.active = NONE;
                state.icon = on.index;
            }
            state.open_menu(on);
        }
        Spot::MenuPanel | Spot::MenuItem => {}
        _ => state.popup = Popup::None,
    }
}

fn wheel(state: &mut State, turn: i32) {
    let on = state.hit(state.pointer_x, state.pointer_y);
    let turn = limit(turn, -1200, 1200);
    if matches!(on.spot, Spot::Body | Spot::ScrollBar) && matches!(state.drag.hold, Hold::None) {
        state.window_mut(on.index).scroll += turn * state.px(96) / 120;
        state.settle_scroll(on.index);
    } else if matches!(on.spot, Spot::StartPanel | Spot::StartItem) {
        state.scroll_start(turn.signum());
        // The mouse is on another item now.
        move_to(state, state.pointer_x, state.pointer_y);
    }
}

// ---- The keyboard ----

fn modifier(code: u32) -> u32 {
    match code {
        key::CTRL => CTRL,
        key::SHIFT => SHIFT,
        key::ALT => ALT,
        key::SUPER => SUPER,
        _ => 0,
    }
}

fn key_down(state: &mut State, code: u32) {
    let changed = modifier(code);
    if changed != 0 {
        if changed != SUPER {
            state.super_alone = 0;
        } else if state.held & SUPER == 0 {
            state.super_alone = 1;
        }
        state.held |= changed;
        return;
    }
    state.super_alone = 0;
    let held = state.held;
    if held & ALT != 0 && (code == key::TAB || code == b'`' as u32) {
        switch(state, held & SHIFT != 0);
        return;
    }
    state.by_keyboard = 1;
    if held & ALT != 0 && code == key::F4 {
        state.popup = Popup::None;
        if state.active != NONE {
            state.ask_close(state.active);
        }
        return;
    }
    if code == key::ESCAPE {
        escape(state);
        return;
    }
    if held & SUPER != 0 {
        with_super(state, code);
        return;
    }
    match state.popup {
        Popup::Start => start_key(state, code),
        Popup::Menu => menu_key(state, code),
        Popup::Switcher => {}
        Popup::None => {
            if state.active != NONE {
                window_key(state, code);
            } else {
                icon_key(state, code);
            }
        }
    }
}

fn escape(state: &mut State) {
    if state.held & CTRL != 0 && state.held & SHIFT != 0 {
        state.open(App::Tasks);
    } else if state.held & CTRL != 0 {
        toggle_start(state);
    } else if !matches!(state.popup, Popup::None) {
        state.popup = Popup::None;
    } else if matches!(state.drag.hold, Hold::Move | Hold::Resize) {
        state.cancel_drag();
        state.pressed = Target::NONE;
    } else if state.active != NONE {
        tell_app(state, state.active, Act::Key, key::ESCAPE);
    } else {
        state.icon = NONE;
    }
}

fn key_up(state: &mut State, code: u32) {
    let changed = modifier(code);
    state.held &= !changed;
    if changed == ALT && matches!(state.popup, Popup::Switcher) {
        activate(state, &Target::new(Spot::SwitcherItem, state.choice));
    }
    if changed == SUPER && state.super_alone != 0 {
        state.super_alone = 0;
        toggle_start(state);
    }
}

/// Alt+Tab, or Alt+` where the first is taken by the system we run under.
fn switch(state: &mut State, back: bool) {
    if state.count == 0 {
        return;
    }
    let last = state.count - 1;
    if !matches!(state.popup, Popup::Switcher) {
        state.cancel_drag();
        state.popup = Popup::Switcher;
        // The first step leaves the window in use. If there is none, it arrives at
        // the one used last.
        state.choice = if state.active == NONE && !back { last } else { 0 };
    }
    let step = if back { last } else { 1 };
    state.choice = (state.choice + step) % state.count;
}

fn with_super(state: &mut State, code: u32) {
    const D: u32 = b'D' as u32;
    const E: u32 = b'E' as u32;
    const I: u32 = b'I' as u32;
    if code == D {
        state.popup = Popup::None;
        state.show_desktop();
        return;
    }
    if code == E {
        state.open(App::Files);
        return;
    }
    if code == I {
        state.open(App::Settings);
        return;
    }
    let slot = state.active;
    if slot == NONE {
        return;
    }
    let now = state.window(slot).snap;
    let to = match code {
        key::LEFT => Snap::Left,
        key::RIGHT => Snap::Right,
        key::UP => match now {
            Snap::Left => Snap::TopLeft,
            Snap::Right => Snap::TopRight,
            Snap::BottomLeft => Snap::Left,
            Snap::BottomRight => Snap::Right,
            _ => Snap::Full,
        },
        key::DOWN => match now {
            Snap::Free => {
                state.minimise(slot);
                return;
            }
            Snap::Left => Snap::BottomLeft,
            Snap::Right => Snap::BottomRight,
            Snap::TopLeft => Snap::Left,
            Snap::TopRight => Snap::Right,
            _ => Snap::Free,
        },
        _ => return,
    };
    state.cancel_drag();
    state.snap(slot, to);
}

/// Moves a highlight through `count` items, `by` at a time.
fn step_choice(choice: u32, count: u32, by: i32) -> u32 {
    if count == 0 {
        return NONE;
    }
    if choice >= count {
        return if by < 0 { count - 1 } else { 0 };
    }
    let next = choice as i32 + by;
    if next < 0 || next >= count as i32 { choice } else { next as u32 }
}

fn start_key(state: &mut State, code: u32) {
    let count = state.start_count();
    let columns = state.start_columns() as i32;
    let by = match code {
        key::LEFT => -1,
        key::RIGHT | key::TAB => 1,
        key::UP => -columns,
        key::DOWN => columns,
        key::ENTER => {
            if state.choice != NONE {
                activate(state, &Target::new(Spot::StartItem, state.choice));
            }
            return;
        }
        key::BACKSPACE => {
            // Take away a whole character, however many bytes it has.
            while state.search_len > 0 {
                state.search_len -= 1;
                if state.search[state.search_len as usize] & 0xc0 != 0x80 {
                    break;
                }
            }
            search_changed(state);
            return;
        }
        _ => return,
    };
    state.choice = step_choice(state.choice, count, by);
    state.show_choice();
}

/// Looks for what was typed, and highlights what Enter will open.
fn search_changed(state: &mut State) {
    state.search_files();
    state.start_first = 0;
    state.choice = if state.search_len > 0 && state.start_count() > 0 { 0 } else { NONE };
}

fn menu_key(state: &mut State, code: u32) {
    let last = state.menu_count() - 1;
    match code {
        // Going past either end comes out at the other.
        key::UP => {
            state.choice =
                if state.choice == 0 || state.choice == NONE { last } else { state.choice - 1 };
        }
        key::DOWN | key::TAB => {
            state.choice =
                if state.choice == last || state.choice == NONE { 0 } else { state.choice + 1 };
        }
        key::ENTER if state.choice != NONE => {
            activate(state, &Target::new(Spot::MenuItem, state.choice));
        }
        _ => {}
    }
}

fn window_key(state: &mut State, code: u32) {
    let slot = state.active;
    tell_app(state, slot, Act::Key, code);
    if state.window(slot).open == 0 || !apps::pages(state.window(slot).app) {
        return;
    }
    // Contents that do not fit can always be read with these keys.
    let page = state.body(slot).h * 9 / 10;
    let by = match code {
        key::PAGE_UP => -page,
        key::PAGE_DOWN => page,
        _ => return,
    };
    state.window_mut(slot).scroll += by;
    state.settle_scroll(slot);
}

fn icon_key(state: &mut State, code: u32) {
    // Icons run down the screen, so one column holds this many.
    let mut rows = 1;
    while rows < ICONS && state.icon_cell(rows).x == state.icon_cell(0).x {
        rows += 1;
    }
    let by = match code {
        key::UP => -1,
        key::DOWN | key::TAB => 1,
        key::LEFT => -(rows as i32),
        key::RIGHT => rows as i32,
        key::ENTER => {
            if state.icon != NONE {
                open_icon(state, state.icon);
            }
            return;
        }
        _ => return,
    };
    state.icon = step_choice(state.icon, ICONS, by);
}

fn typed(state: &mut State, code: u32) {
    if state.held & (CTRL | ALT | SUPER) != 0 || code < ' ' as u32 || code == 0x7f {
        return;
    }
    let Some(c) = char::from_u32(code) else { return };
    if matches!(state.popup, Popup::Start) {
        let mut bytes = [0u8; 4];
        let len = c.encode_utf8(&mut bytes).len();
        let at = state.search_len as usize;
        if at + len <= SEARCH {
            let mut i = 0;
            while i < len {
                state.search[at + i] = bytes[i];
                i += 1;
            }
            state.search_len += len as u32;
            search_changed(state);
        }
    } else if matches!(state.popup, Popup::None) && state.active != NONE {
        tell_app(state, state.active, Act::Char, code);
    }
}
