//! The apps. To add one:
//!
//! 1. Write `src/apps/yours.rs` with `draw` and `event`, like `calculator.rs`. If it
//!    can scroll, it also needs `height`, like `settings.rs`.
//! 2. Give it a number in [`App`] and fill in each `match` in this file. The
//!    compiler points out any you miss.
//! 3. If it has something to remember, add it to [`Apps`]. An app that can have
//!    several windows keeps one for each: `[yours::State; WINDOWS]`.
//!
//! The rules that keep the desktop working:
//!
//! - All zero bytes must be a valid start. `start` is called for each new window, and
//!   the memory can still hold what a closed window left behind.
//! - Change memory in place. Copies of anything large do not fit on a GPU thread.
//! - Every loop must end soon. One GPU thread is about 1,000 times slower than a
//!   processor, and Windows resets a card that seems stuck.
//! - `draw` and `event` must agree on where things are, so let both ask the same
//!   function, like `settings::control`.

pub mod about;
pub mod calculator;
pub mod editor;
pub mod folders;
pub mod settings;
pub mod tasks;
pub mod terminal;

use chos_shell::files::{ADMIN, Files, Id, Who};
use chos_shell::system::{ASK_CLOSE, ASK_NOTHING, ASK_STOP, System};
use chos_shell::text::Text;

use crate::clipboard::Clipboard;
use crate::draw::Painter;
use crate::geom::{Rect, max};
use crate::icon::{self, Icon};
use crate::place::Action;
use crate::state::{NONE, State, WINDOWS};
use crate::words;
use crate::words::Words;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum App {
    Files = 0,
    Terminal = 1,
    Editor = 2,
    Calculator = 3,
    Tasks = 4,
    Settings = 5,
    About = 6,
}

/// The person at the keyboard. There is only one account so far.
pub const ME: Who = Who { user: 1000, group: 1000 };
pub const MY_NAME: Words = Words::new("me");

/// Room for the title of any window.
pub type Title = Text<112>;

/// What the apps remember.
#[repr(C)]
pub struct Apps {
    /// The one file tree that all apps share.
    pub files: Files,
    /// What the command line knows about the desktop.
    pub system: System,
    /// [`Files::changes`] when the windows last looked.
    seen: u64,
    pub home: Id,
    /// What the left button went down on inside the window. Each app gives these
    /// numbers its own meaning. Zero for nothing.
    pub pressed: u32,
    pub clipboard: Clipboard,
    pub settings: settings::State,
    pub tasks: tasks::State,
    pub calculators: [calculator::State; WINDOWS],
    pub folders: [folders::State; WINDOWS],
    pub editors: [editor::State; WINDOWS],
    pub terminals: [chos_shell::terminal::Terminal; WINDOWS],
}

/// What happened to an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Act {
    /// The left button went down at `x`, `y`. `code` is 1 for a double click.
    Press = 0,
    /// The pointer moved with the button still down. It may be outside the window.
    Drag = 1,
    Release = 2,
    /// `code` is from [`crate::event::key`].
    Key = 3,
    /// `code` is the Unicode number of a typed character.
    Char = 4,
    /// The right button was clicked. The menu of the app opens next.
    Menu = 5,
}

/// Positions are in pixels from the top left corner of the inside of the window.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub act: Act,
    pub code: u32,
    pub x: i32,
    /// With scrolling counted in.
    pub y: i32,
    /// Without scrolling, for things that stay where they are.
    pub top: i32,
}

pub const COUNT: u32 = App::ALL.len() as u32;

impl App {
    /// In the order they appear on the desktop, taskbar and start menu.
    pub const ALL: [App; 7] = [
        App::Files,
        App::Terminal,
        App::Editor,
        App::Calculator,
        App::Tasks,
        App::Settings,
        App::About,
    ];

    pub const fn name(self) -> Words {
        match self {
            App::Files => words!("Files"),
            App::Terminal => words!("Terminal"),
            App::Editor => words!("Text Editor"),
            App::Calculator => words!("Calculator"),
            App::Tasks => words!("Task Manager"),
            App::Settings => words!("Settings"),
            App::About => words!("About this PC"),
        }
    }

    /// Other words that find the app in the start menu, in small letters.
    pub const fn words(self) -> Words {
        match self {
            App::Files => words!("explorer folders documents recycle bin"),
            App::Terminal => words!("command line prompt cmd powershell bash shell console"),
            App::Editor => words!("notepad write notes txt"),
            App::Calculator => words!("sums maths plus minus"),
            App::Tasks => words!("processes performance end stop programs speed"),
            App::Settings => {
                words!("options personalise theme dark light colour accent size wallpaper")
            }
            App::About => words!("system information version graphics card memory"),
        }
    }

    /// True if there is never more than one window of it.
    pub const fn single(self) -> bool {
        matches!(self, App::Settings | App::Tasks)
    }

    /// Size of a new window at 100%.
    pub const fn size(self) -> [i32; 2] {
        match self {
            App::Files => [880, 540],
            App::Terminal => [820, 480],
            App::Editor => [760, 540],
            App::Calculator => [320, 452],
            App::Tasks => [640, 540],
            App::Settings => [700, 492],
            App::About => [560, 528],
        }
    }

    /// The smallest size a window may have, at 100%.
    pub const fn smallest(self) -> [i32; 2] {
        match self {
            App::Files => [420, 260],
            App::Terminal => [320, 160],
            App::Editor => [400, 260],
            App::Calculator => [260, 272],
            App::Tasks => [420, 260],
            App::Settings => [560, 240],
            App::About => [400, 240],
        }
    }

    const fn icon(self) -> Icon {
        match self {
            App::Files => Icon::Files,
            App::Terminal => Icon::Terminal,
            App::Editor => Icon::Editor,
            App::Calculator => Icon::Calculator,
            App::Tasks => Icon::Tasks,
            App::Settings => Icon::Settings,
            App::About => Icon::Monitor,
        }
    }
}

pub fn icon(painter: &mut Painter, app: App, area: Rect) {
    icon::picture(painter, app.icon(), area);
}

/// Gets the file tree and the command line ready. Called once, when chos starts.
pub fn power_on(state: &mut State) {
    let apps = &mut state.apps;
    apps.files.start(0);
    apps.home = match apps.files.add_home(ME, MY_NAME.bytes()) {
        Ok(home) => home,
        Err(_) => Id::TOP,
    };
    apps.seen = apps.files.changes;
    apps.system.machine.set(b"nvptx64");
    tasks::list(state);
}

/// Called when a window of the app opens, before anything else.
pub fn start(state: &mut State, slot: u32) {
    match state.window(slot).app {
        App::Files => folders::start(state, slot),
        App::Terminal => terminal::start(state, slot),
        App::Editor => editor::start(state, slot),
        App::Calculator => calculator::start(state, slot),
        App::Tasks => tasks::start(state),
        App::Settings => settings::start(state),
        App::About => {}
    }
}

/// The words on the title bar of a window.
pub fn title(state: &State, slot: u32, out: &mut Title) {
    match state.window(slot).app {
        App::Files => folders::title(state, slot, out),
        App::Editor => editor::title(state, slot, out),
        app => out.add(app.name().bytes()),
    }
}

/// Draws the inside of a window, which is at `body`.
pub fn draw(state: &State, slot: u32, body: Rect, p: &mut Painter) {
    // Some apps are one page that moves as a whole when it is scrolled.
    let page =
        Rect { y: body.y - state.window(slot).scroll, h: max(height(state, slot), body.h), ..body };
    match state.window(slot).app {
        App::Files => folders::draw(state, slot, body, p),
        App::Terminal => terminal::draw(state, slot, body, p),
        App::Editor => editor::draw(state, slot, body, p),
        App::Calculator => calculator::draw(state, slot, body, p),
        App::Tasks => tasks::draw(state, slot, body, p),
        App::Settings => settings::draw(state, slot, page, p),
        App::About => about::draw(state, page, p),
    }
}

pub fn event(state: &mut State, slot: u32, input: &Input) {
    match state.window(slot).app {
        App::Files => folders::event(state, slot, input),
        App::Terminal => terminal::event(state, slot, input),
        App::Editor => editor::event(state, slot, input),
        App::Calculator => calculator::event(state, slot, input),
        App::Tasks => tasks::event(state, slot, input),
        App::Settings => settings::event(state, slot, input),
        App::About => {}
    }
}

/// The part of a window that moves when it is scrolled, as a place on the screen.
pub fn view(state: &State, slot: u32) -> Rect {
    let body = state.body(slot);
    match state.window(slot).app {
        App::Files => folders::view(state, body),
        App::Editor => editor::view(state, slot, body),
        App::Tasks => tasks::view(state, body),
        App::Terminal | App::Calculator | App::Settings | App::About => body,
    }
}

/// How tall everything in the [`view`] is, in pixels. If it is more than fits, the
/// window gets a scroll bar.
pub fn height(state: &State, slot: u32) -> i32 {
    let scale = state.scale();
    match state.window(slot).app {
        App::Files => folders::height(state, slot),
        App::Terminal => terminal::height(state, slot),
        App::Editor => editor::height(state, slot),
        App::Calculator => 0,
        App::Tasks => tasks::height(state),
        App::Settings => settings::height(scale),
        App::About => about::height(scale),
    }
}

/// True if Page Up and Page Down scroll the window. The other apps use these keys for
/// something of their own.
pub fn pages(app: App) -> bool {
    matches!(app, App::Settings | App::About)
}

/// True if the app can show a blinking typing mark.
pub fn blinks(app: App) -> bool {
    matches!(app, App::Files | App::Terminal | App::Editor)
}

/// True if there is text at this place on the screen that can be selected.
pub fn is_text(state: &State, slot: u32, x: i32, y: i32) -> bool {
    match state.window(slot).app {
        App::Files => folders::is_text(state, slot, x, y),
        App::Terminal => true,
        App::Editor => editor::is_text(state, slot, x, y),
        _ => false,
    }
}

/// The window may have another size now.
pub fn sized(state: &mut State, slot: u32) {
    if matches!(state.window(slot).app, App::Terminal) {
        terminal::sized(state, slot);
    }
}

/// The window was scrolled.
pub fn scrolled(state: &mut State, slot: u32) {
    match state.window(slot).app {
        App::Terminal => terminal::scrolled(state, slot),
        App::Editor => editor::scrolled(state, slot),
        _ => {}
    }
}

/// Some time went by. Commands in the terminals do their work here.
pub fn tick(state: &mut State) {
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.window(slot).open != 0 && matches!(state.window(slot).app, App::Terminal) {
            terminal::work(state, slot);
        }
        slot += 1;
    }
}

/// True if a command is running in a terminal, so more ticks are wanted soon.
pub fn is_busy(state: &State) -> bool {
    let mut slot = 0;
    while slot < WINDOWS {
        let window = &state.windows[slot];
        if window.open != 0
            && matches!(window.app, App::Terminal)
            && state.apps.terminals[slot].is_busy()
        {
            return true;
        }
        slot += 1;
    }
    false
}

// ---- Menus ----

/// What the menu of an app offers at the place that was just clicked.
pub fn menu(state: &State, slot: u32) -> &'static [Action] {
    match state.window(slot).app {
        App::Files => folders::menu(state, slot),
        App::Terminal => &terminal::MENU,
        App::Editor => editor::menu(state, slot),
        App::Calculator => &calculator::MENU,
        App::Tasks => tasks::menu(state),
        App::Settings | App::About => &[],
    }
}

/// True if this can be done now. What cannot be done is grey, or not in the menu.
pub fn can(state: &State, slot: u32, action: Action) -> bool {
    match state.window(slot).app {
        App::Files => folders::can(state, slot, action),
        App::Terminal => terminal::can(state, slot, action),
        App::Editor => editor::can(state, slot, action),
        App::Calculator => calculator::can(state, slot, action),
        App::Tasks => tasks::can(state, action),
        App::Settings | App::About => false,
    }
}

pub fn perform(state: &mut State, slot: u32, action: Action) {
    if state.window(slot).open == 0 || !can(state, slot, action) {
        return;
    }
    match state.window(slot).app {
        App::Files => folders::perform(state, slot, action),
        App::Terminal => terminal::perform(state, slot, action),
        App::Editor => editor::perform(state, slot, action),
        App::Calculator => calculator::perform(state, slot, action),
        App::Tasks => tasks::perform(state, action),
        App::Settings | App::About => {}
    }
}

// ---- Opening and closing ----

/// Opens a folder in Files, or a file in the editor.
pub fn open_thing(state: &mut State, id: Id) {
    if !state.apps.files.is_there(id) {
        state.notice(b"That file or folder is gone.");
    } else if state.apps.files.is_folder(id) {
        let slot = state.open_window(App::Files);
        if slot != NONE {
            folders::show(state, slot, id);
        }
    } else {
        editor::open_file(state, id);
    }
}

pub fn open_bin(state: &mut State) {
    let slot = state.open_window(App::Files);
    if slot != NONE {
        folders::show(state, slot, Id::NONE);
    }
}

/// True if the window can close at once. If not, the app now shows a question and
/// closes the window itself after the answer.
pub fn may_close(state: &mut State, slot: u32) -> bool {
    match state.window(slot).app {
        App::Editor => editor::may_close(state, slot),
        _ => true,
    }
}

/// True if closing the window would lose work.
pub fn is_unsaved(state: &State, slot: u32) -> bool {
    matches!(state.window(slot).app, App::Editor) && editor::is_unsaved(state, slot)
}

// ---- Keeping everything in step ----

/// Shutting down waits for the answer to a question. Whoever goes on with something else
/// instead has changed their mind, and an answer much later must not shut down the PC.
fn stay_if_left(state: &mut State) {
    let asking = state.active != NONE
        && matches!(state.window(state.active).app, App::Editor)
        && editor::is_asking(state, state.active);
    if !asking {
        state.leaving = 0;
    }
}

/// Called after every event: passes on what one app changed to the others.
pub fn after(state: &mut State) {
    let open = state.apps.system.open;
    if open.exists() {
        state.apps.system.open = Id::NONE;
        open_thing(state, open);
    }
    answer_kill(state);
    if state.apps.files.changes != state.apps.seen {
        state.apps.seen = state.apps.files.changes;
        state.changed = 1;
        state.search_files();
        state.settle_start();
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            if state.window(slot).open != 0 {
                match state.window(slot).app {
                    App::Files => folders::refresh(state, slot),
                    App::Editor => editor::refresh(state, slot),
                    _ => {}
                }
                state.settle_scroll(slot);
            }
            slot += 1;
        }
    }
    stay_if_left(state);
    tasks::list(state);
}

/// Does what `kill` asked for in a terminal.
fn answer_kill(state: &mut State) {
    let mut i = 0;
    while i < state.apps.system.count() {
        let task = &mut state.apps.system.tasks[i];
        let (id, ask) = (task.id, task.ask);
        task.ask = ASK_NOTHING;
        if ask == ASK_CLOSE || ask == ASK_STOP {
            let slot = state.window_with(id);
            if slot != NONE && ask == ASK_STOP {
                state.close(slot);
            } else if slot != NONE {
                state.ask_close(slot);
            }
        }
        i += 1;
    }
}

/// The time became known. Files made before that get the right date.
pub fn clock_is_known(state: &mut State) {
    const BOSS: Who = Who { user: ADMIN, group: ADMIN };
    let files = &mut state.apps.files;
    let mut at = Id::TOP;
    while at.exists() {
        if matches!(files.info(at), Ok(info) if info.changed == 0) {
            let _ = files.touch(BOSS, at);
        }
        at = files.walk(BOSS, Id::TOP, at, true).unwrap_or(Id::NONE);
    }
}

/// The apps' part of [`State::check`].
pub fn check(state: &State) -> Result<(), &'static str> {
    state.apps.clipboard.check()?;
    settings::check(&state.apps.settings)?;
    tasks::check(state)?;
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.window(slot).open != 0 {
            match state.window(slot).app {
                App::Files => folders::check(state, slot)?,
                App::Terminal => terminal::check(state, slot)?,
                App::Editor => editor::check(state, slot)?,
                _ => {}
            }
        }
        slot += 1;
    }
    Ok(())
}
