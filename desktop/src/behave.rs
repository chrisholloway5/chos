//! What happens when something happens. [`event`] makes every decision the
//! desktop makes.

use crate::apps::{self, Act, App, Input};
use crate::event::{Event, Kind, key};
use crate::geom::limit;
use crate::guard;
use crate::jobs;
use crate::machine;
use crate::place::{Action, ICONS};
use crate::prefs;
use crate::state::{
    ALT, CTRL, Click, Hold, NAME, NONE, Popup, SCREEN_MAX, SCREEN_MIN, SEARCH, SENT, SHIFT, SUPER,
    Sent, Snap, Spot, State, Target, WINDOWS,
};
use crate::theme::TINTS;

/// How long the typing mark stays on, and then off.
const BLINK_MS: u32 = 530;

/// Changes the desktop in answer to one event. Any event is safe, in any order.
pub fn event(state: &mut State, e: &Event) {
    // Time passing and measurements do not always change the picture.
    let quiet = matches!(
        e.kind,
        Kind::Tick
            | Kind::Frame
            | Kind::CardMemory
            | Kind::OurMemory
            | Kind::CardName
            | Kind::Captured
            | Kind::Seed
            | Kind::Machine
            | Kind::MachineText
    );
    handle(state, e);
    handle_sent(state);
    apps::after(state);
    if !quiet {
        state.changed = 1;
    }
    if state.changed != 0 {
        // What happened in one window may have made the list in another shorter.
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            let window = state.window(slot);
            if window.open != 0 && window.scroll > state.scroll_end(slot) {
                state.settle_scroll(slot);
            }
            slot += 1;
        }
    }
}

/// Handles what a program typed, as if it came from the keyboard.
fn handle_sent(state: &mut State) {
    let mut i = 0;
    // What these keys do may send more, but only so much at a time.
    while i < state.sent_count && i < SENT as u32 {
        let sent = state.sent[i as usize];
        i += 1;
        if sent.kind == 1 {
            typed(state, sent.code);
        } else {
            key_down(state, sent.code);
            key_up(state, sent.code);
        }
        state.changed = 1;
    }
    while state.sent_count > 0 {
        state.sent_count -= 1;
        state.sent[state.sent_count as usize] = Sent { kind: 0, code: 0 };
    }
}

fn handle(state: &mut State, e: &Event) {
    if matches!(state.popup, Popup::Snip) && apps::screenshot::snip::event(state, e) {
        return;
    }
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
            let which = button(state, e.code);
            state.buttons |= held(which);
            state.by_keyboard = 0;
            state.super_alone = 0;
            if which == 0 {
                left_down(state);
            }
        }
        Kind::Up => {
            move_to(state, e.x, e.y);
            // What the click does may swap the buttons.
            let which = button(state, e.code);
            match which {
                0 => left_up(state),
                1 => right_up(state),
                _ => {}
            }
            state.buttons &= !held(which);
        }
        Kind::Wheel => wheel(state, e.y),
        Kind::KeyDown => key_down(state, e.code),
        Kind::KeyUp => key_up(state, e.code),
        Kind::Char => typed(state, e.code),
        Kind::Captured => state.screen_is_ready(),
        Kind::Screen => {
            state.cancel_drag();
            if matches!(state.popup, Popup::Bar | Popup::List | Popup::Snip) {
                // What these are about may have moved, or have no room any more.
                state.popup = Popup::None;
            }
            state.screen_w = limit(e.x, SCREEN_MIN[0], SCREEN_MAX[0]);
            state.screen_h = limit(e.y, SCREEN_MIN[1], SCREEN_MAX[1]);
            state.gather();
        }
        Kind::Away => {
            state.held = 0;
            state.buttons = 0;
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
        Kind::Machine => machine::number_came(state, e),
        Kind::MachineText => machine::text_came(state, e),
        Kind::Frame => apps::tasks::measured(state, e),
        Kind::Seed => state.chance.stir(e.code as u64 | (e.x as u32 as u64) << 32),
    }
}

/// Which button it is to the owner: 0 for the one that chooses, 1 for the one with the menu.
fn button(state: &State, code: u32) -> u32 {
    if state.habits.swap_buttons != 0 && code < 2 { 1 - code } else { code }
}

/// Its place in [`State::buttons`], or zero for one that nothing here uses.
fn held(which: u32) -> u32 {
    if which < 2 { 1 << which } else { 0 }
}

fn tick(state: &mut State, e: &Event) {
    let old = state.ms;
    state.ms = e.code;
    // `x` is zero until the processor knows the time.
    let seconds = e.x as u32;
    let zone = match prefs::ahead(state.habits.zone, seconds as u64) {
        Some(zone) => zone,
        None => limit(e.y, -24 * 60, 24 * 60),
    };
    let local = (seconds / 60) as i64 + zone as i64;
    let minutes = if seconds > 0 && local > 0 { local as u32 } else { 0 };
    let blinks = matches!(state.popup, Popup::Start)
        || state.active != NONE && state.window(state.active).app.blinks();
    let blinked = old / BLINK_MS != e.code / BLINK_MS && blinks && state.habits.still == 0;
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
    let shown = e.code.wrapping_sub(state.notice_ms);
    if !state.notice.is_empty() && shown > state.notice_time() {
        state.hide_notice();
        state.changed = 1;
    }
    guard::tick(state);
    apps::tasks::tick(state, old, e.code);
    state.read_on();
    apps::clock::tick(state, old);
    apps::calendar::tick(state);
    jobs::tick(state);
    apps::graphs::tick(state, old, e.code);
    apps::tick(state);
}

impl State {
    /// True while the blinking typing mark is visible.
    pub fn caret_on(&self) -> bool {
        self.habits.still != 0 || (self.ms / BLINK_MS) & 1 == 0
    }

    /// Types a character in the window that has the keyboard, for an on-screen keyboard.
    pub fn send_char(&mut self, code: u32) {
        self.send(Sent { kind: 1, code });
    }

    /// Presses a key from [`key`] there. Ctrl, Shift, Alt and the Windows key are held down by
    /// changing `held`.
    pub fn send_key(&mut self, code: u32) {
        self.send(Sent { kind: 2, code });
    }

    fn send(&mut self, sent: Sent) {
        if (self.sent_count as usize) < SENT {
            self.sent[self.sent_count as usize] = sent;
            self.sent_count += 1;
        }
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
    let old = [state.pointer_x, state.pointer_y];
    state.pointer_x = limit(x, 0, state.screen_w - 1);
    state.pointer_y = limit(y, 0, state.screen_h - 1);
    if old != [state.pointer_x, state.pointer_y] {
        apps::magnifier::follow(state, false);
    }
    if matches!(state.popup, Popup::Menu | Popup::Start | Popup::List | Popup::Notes) {
        let on = state.hit(state.pointer_x, state.pointer_y);
        if matches!(on.spot, Spot::MenuItem | Spot::StartItem | Spot::ListItem | Spot::Note) {
            state.choice = on.index;
            // The highlight now follows the mouse, so it needs no frame.
            state.by_keyboard = 0;
        }
    }
}

/// Where the pointer is in a window, in the way that programs are told.
fn pointing(state: &State, slot: u32, act: Act, code: u32) -> Input {
    let body = state.body(slot);
    let x = state.pointer_x - body.x;
    let top = state.pointer_y - body.y;
    Input { act, code, x, y: top + state.window(slot).scroll, top, part: 0 }
}

fn tell_app(state: &mut State, slot: u32, act: Act, code: u32) {
    let input = pointing(state, slot, act, code);
    apps::event(state, slot, &input);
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
            | Spot::StartAll
            | Spot::ListPanel
            | Spot::ListItem
            | Spot::NotesPanel
            | Spot::Note
            | Spot::NotesClear
            | Spot::NotesQuiet
    );
    // These close what they opened themselves, when the button comes up.
    let toggles = match state.popup {
        Popup::Start => matches!(on.spot, Spot::Start),
        Popup::Notes => matches!(on.spot, Spot::Clock),
        Popup::List => {
            matches!(on.spot, Spot::Overflow) && matches!(state.menu_for.spot, Spot::Overflow)
        }
        _ => false,
    };
    // The keys of an on-screen keyboard are for what is open.
    let is_window = matches!(
        on.spot,
        Spot::Body
            | Spot::Title
            | Spot::Edge
            | Spot::ScrollBar
            | Spot::Minimise
            | Spot::Maximise
            | Spot::Close
    );
    let floats = is_window && state.floats(on.index);
    if !in_popup && !toggles && !floats {
        state.popup = Popup::None;
    }
    state.pressed = on;

    let last = state.click;
    let near = state.px(4);
    let double = last.target.same(&on)
        && state.ms.wrapping_sub(last.ms) < state.habits.double_ms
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
        Spot::Overflow => {
            if matches!(state.popup, Popup::List) {
                state.popup = Popup::None;
            } else {
                let area = state.overflow();
                state.open_list(Target::new(Spot::Overflow, 0), area, -1);
            }
        }
        Spot::Clock => state.toggle_notes(),
        Spot::Toast => {
            let app = state.notice_app;
            state.hide_notice();
            if app != 0 {
                // The newest is the one that was shown.
                state.open_note(0);
            }
        }
        Spot::StartAll => state.show_start(state.start_all == 0),
        Spot::ListItem => state.choose(on.index),
        Spot::Note => state.open_note(on.index),
        Spot::NotesClear => state.clear_notes(),
        Spot::NotesQuiet => state.habits.quiet ^= 1,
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
            state.leaving = 1;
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
    match state.icon_app(number) {
        Some(app) => state.open(app),
        None => apps::open_bin(state),
    }
}

fn perform(state: &mut State, action: Action) {
    let about = state.menu_for.index;
    match action {
        Action::None => {}
        Action::OpenIcon => open_icon(state, about),
        Action::NewWindow => state.open(App::ALL[about as usize]),
        Action::CloseWindows => state.close_app(App::ALL[about as usize]),
        Action::PinToBar => state.pin(App::ALL[about as usize], true),
        Action::UnpinFromBar => state.pin(App::ALL[about as usize], false),
        Action::PinToStart => state.start_pins.add(App::ALL[about as usize]),
        Action::UnpinFromStart => state.start_pins.remove(App::ALL[about as usize]),
        Action::KeepOnTop => state.keep_on_top(about, true),
        Action::StopOnTop => state.keep_on_top(about, false),
        Action::Restore => state.snap(about, Snap::Free),
        Action::Minimise => state.minimise(about),
        Action::Maximise => state.snap(about, Snap::Full),
        Action::Close => state.ask_close(about),
        Action::ShowDesktop => state.show_desktop(),
        Action::SwitchTheme => state.look.dark ^= 1,
        Action::NextWallpaper => {
            state.look.tint = (state.look.tint + 1) % TINTS.len() as u32;
            state.drop_wallpaper();
        }
        Action::SaveScreen => state.save_screen(),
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
        state.open_start();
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
            state.open_menu(on, state.pointer_x, state.pointer_y);
        }
        Spot::StartItem => start_item_menu(state, on.index, state.pointer_x, state.pointer_y),
        Spot::MenuPanel | Spot::MenuItem => {}
        Spot::StartPanel | Spot::ListPanel | Spot::ListItem | Spot::NotesPanel | Spot::Note => {}
        _ => state.popup = Popup::None,
    }
}

/// The menu of a program in the start menu.
fn start_item_menu(state: &mut State, place: u32, x: i32, y: i32) {
    if let Some(app) = state.start_app(place) {
        // The start menu closes, so the menu remembers the program instead of the place.
        state.open_menu(Target::new(Spot::StartItem, app as u32), x, y);
    }
}

fn wheel(state: &mut State, turn: i32) {
    let on = state.hit(state.pointer_x, state.pointer_y);
    let turn = limit(turn, -1200, 1200) * if state.habits.wheel_back != 0 { -1 } else { 1 };
    if matches!(on.spot, Spot::Body | Spot::ScrollBar) && matches!(state.drag.hold, Hold::None) {
        let input = pointing(state, on.index, Act::Drag, 0);
        if !apps::wheel(state, on.index, &input, turn) {
            let far = turn * state.px(96) * state.habits.wheel_speed as i32 / (120 * 100);
            state.window_mut(on.index).scroll += far;
        }
        state.settle_scroll(on.index);
    } else if matches!(on.spot, Spot::StartPanel | Spot::StartItem) {
        state.scroll_start(turn.signum());
        // The mouse is on another item now.
        move_to(state, state.pointer_x, state.pointer_y);
    } else if matches!(on.spot, Spot::ListPanel | Spot::ListItem) {
        state.scroll_list(turn.signum());
        move_to(state, state.pointer_x, state.pointer_y);
    } else if matches!(on.spot, Spot::NotesPanel | Spot::Note) {
        state.scroll_notes(turn.signum());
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
    apps::magnifier::follow(state, true);
    if held & ALT != 0 && code == key::F4 {
        state.popup = Popup::None;
        if state.active != NONE {
            state.ask_close(state.active);
        }
        return;
    }
    if held & ALT != 0 && code == key::F2 {
        state.open(App::Run);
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
    if code == key::PRINT {
        if held & ALT != 0 {
            apps::screenshot::take_active(state);
        } else {
            apps::screenshot::take(state, apps::screenshot::WHOLE);
        }
        return;
    }
    if code == key::MENU || held & SHIFT != 0 && code == key::F10 {
        menu_by_key(state);
        return;
    }
    if held & ALT != 0 && code == b' ' as u32 {
        let slot = state.active;
        if slot != NONE && matches!(state.popup, Popup::None) {
            let title = state.title(slot);
            state.open_menu(Target::new(Spot::Title, slot), title.x + state.px(8), title.bottom());
            state.choice = 0;
        }
        return;
    }
    match state.popup {
        Popup::Start => start_key(state, code),
        Popup::Menu => menu_key(state, code),
        Popup::Switcher | Popup::Snip => {}
        Popup::List => list_key(state, code),
        Popup::Notes => notes_key(state, code),
        Popup::Bar => bar_key(state, code),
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
    if state.held & SUPER != 0 {
        apps::magnifier::put_away(state);
    } else if state.held & CTRL != 0 && state.held & SHIFT != 0 {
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
        // Windows that stay on top come before the one in use.
        while state.active != NONE && state.switch_window(state.choice) != state.active {
            state.choice += 1;
        }
    }
    let step = if back { last } else { 1 };
    state.choice = (state.choice + step) % state.count;
}

fn with_super(state: &mut State, code: u32) {
    const S: u32 = b'S' as u32;
    const PLUS: u32 = b'+' as u32;
    const EQUALS: u32 = b'=' as u32;
    const MINUS: u32 = b'-' as u32;
    const D: u32 = b'D' as u32;
    const E: u32 = b'E' as u32;
    const I: u32 = b'I' as u32;
    const N: u32 = b'N' as u32;
    const R: u32 = b'R' as u32;
    const T: u32 = b'T' as u32;
    const ONE: u32 = b'1' as u32;
    const NINE: u32 = b'9' as u32;
    if code == key::PRINT {
        state.save_screen();
        return;
    }
    if code == PLUS || code == EQUALS || code == MINUS {
        return apps::magnifier::nudge(state, if code == MINUS { -1 } else { 1 });
    }
    if code == S && state.held & SHIFT != 0 {
        apps::screenshot::take(state, apps::screenshot::AREA);
        return;
    }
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
    if code == R {
        state.open(App::Run);
        return;
    }
    if code == N {
        state.toggle_notes();
        return;
    }
    if code == T {
        if matches!(state.popup, Popup::Bar) {
            state.choice = (state.choice + 1) % state.bar_stops();
        } else {
            state.cancel_drag();
            state.popup = Popup::Bar;
            // The first program, after the start button.
            state.choice = 1;
        }
        return;
    }
    if (ONE..=NINE).contains(&code) {
        if let Some(app) = state.bar_apps.app(code - ONE) {
            state.popup = Popup::None;
            state.press_task(app);
        }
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
    let count = state.start_stops();
    let columns = state.start_columns() as i32;
    let by = match code {
        key::LEFT => -1,
        key::RIGHT => 1,
        key::UP => -columns,
        key::DOWN => columns,
        key::ENTER => {
            if state.choice != NONE {
                let on = state.start_stop(state.choice);
                activate(state, &on);
            }
            return;
        }
        key::TAB if state.held & SHIFT != 0 => -1,
        key::BACKSPACE => {
            // Take away a whole character, however many bytes it has.
            while state.search_len > 0 {
                state.search_len -= 1;
                if state.search[state.search_len as usize] & 0xc0 != 0x80 {
                    break;
                }
            }
            state.search_changed();
            return;
        }
        key::TAB => 1,
        _ => return,
    };
    state.choice = step_choice(state.choice, count, by);
    state.show_choice();
}

/// Goes through a list that comes round at the end.
fn turn_choice(choice: u32, count: u32, back: bool) -> u32 {
    let last = count - 1;
    if back {
        if choice == 0 || choice > last { last } else { choice - 1 }
    } else if choice >= last {
        0
    } else {
        choice + 1
    }
}

fn list_key(state: &mut State, code: u32) {
    let count = state.list_count();
    if count == 0 {
        state.popup = Popup::None;
        return;
    }
    match code {
        key::UP | key::DOWN => state.choice = turn_choice(state.choice, count, code == key::UP),
        key::HOME => state.choice = 0,
        key::END => state.choice = count - 1,
        key::ENTER if state.choice != NONE => {
            activate(state, &Target::new(Spot::ListItem, state.choice));
            return;
        }
        key::TAB => state.popup = Popup::None,
        _ => return,
    }
    state.show_list_choice();
}

fn notes_key(state: &mut State, code: u32) {
    let back = code == key::UP || code == key::TAB && state.held & SHIFT != 0;
    match code {
        key::UP | key::DOWN | key::TAB => {
            state.choice = turn_choice(state.choice, state.notes_stops(), back);
            state.show_note();
        }
        key::ENTER if state.choice != NONE => {
            let on = state.notes_stop(state.choice);
            activate(state, &on);
        }
        _ => {}
    }
}

/// The keyboard is on the taskbar.
fn bar_key(state: &mut State, code: u32) {
    let back = code == key::LEFT || code == key::TAB && state.held & SHIFT != 0;
    match code {
        key::LEFT | key::RIGHT | key::TAB => {
            state.choice = turn_choice(state.choice, state.bar_stops(), back);
        }
        key::ENTER => {
            let on = state.bar_stop(state.choice);
            state.popup = Popup::None;
            activate(state, &on);
        }
        _ => {}
    }
}

/// Opens the menu of what the keyboard is on.
fn menu_by_key(state: &mut State) {
    match state.popup {
        Popup::Start => {
            if state.choice < state.start_count() {
                let cell = state.start_item(state.choice);
                start_item_menu(state, state.choice, cell.x + cell.w / 2, cell.y + cell.h / 2);
            }
        }
        Popup::Bar => {
            let on = state.bar_stop(state.choice);
            if matches!(on.spot, Spot::Task) {
                let place = state.bar_place(&on);
                state.open_menu(on, place.x, place.y);
            }
        }
        Popup::None if state.active != NONE => {
            let slot = state.active;
            let part = apps::focused(state, slot);
            let area = if part.id() == 0 { state.body(slot) } else { part.area };
            let (x, y) = (area.x + state.px(24), area.y + state.px(24));
            state.open_menu(Target::new(Spot::Body, slot), x, y);
        }
        Popup::None if state.icon != NONE => {
            let cell = state.icon_cell(state.icon);
            let (x, y) = (cell.x + cell.w / 2, cell.y + cell.h / 2);
            state.open_menu(Target::new(Spot::Icon, state.icon), x, y);
        }
        Popup::None => {
            let (x, y) = (state.screen_w / 2, state.screen_h / 2);
            state.open_menu(Target::new(Spot::Desktop, 0), x, y);
        }
        _ => {}
    }
    if matches!(state.popup, Popup::Menu) {
        state.choice = 0;
    }
}

fn menu_key(state: &mut State, code: u32) {
    match code {
        // Going past either end comes out at the other.
        key::UP | key::DOWN | key::TAB => {
            state.choice = turn_choice(state.choice, state.menu_count(), code == key::UP);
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
    if state.window(slot).open == 0 || !state.window(slot).app.pages() {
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
    apps::magnifier::follow(state, true);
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
            state.search_changed();
        }
    } else if code == ' ' as u32 && state.choice != NONE && !matches!(state.popup, Popup::None) {
        // A space presses what the keyboard is on, like Enter.
        match state.popup {
            Popup::List => list_key(state, key::ENTER),
            Popup::Notes => notes_key(state, key::ENTER),
            Popup::Bar => bar_key(state, key::ENTER),
            Popup::Menu => menu_key(state, key::ENTER),
            _ => {}
        }
    } else if matches!(state.popup, Popup::None) && state.active != NONE {
        tell_app(state, state.active, Act::Char, code);
    }
}
