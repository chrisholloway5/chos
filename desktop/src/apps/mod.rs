//! The programs.
//!
//! # Adding one
//!
//! Every program in `docs/programs.md` that can be built now has its number, name, icon and
//! file already, so nothing in this file needs to change. To build one:
//!
//! 1. Open its file, such as `paint.rs`, and take out `const BUILT: bool = false;`. From then
//!    on it is in the start menu and in the search. Until then nobody can see it.
//! 2. Put what it remembers in its `State`, and choose `Memory`: `State` for one that all
//!    its windows share, `[State; WINDOWS]` for one each. All zero bytes must be valid.
//! 3. Fill in the functions of [`Program`] that it needs. Each has a sensible answer already.
//!    Start with `parts`: the list of everything in the window that can be used or read. The
//!    usual controls need nothing else, because the list also draws them, finds what the
//!    mouse is on and tells the Tab key where to go. Then `press` and `set` say what happens.
//! 4. `settings.rs` has one of each control, and is the one to copy from. `tasks.rs` has a
//!    table that sorts. `pictures.rs` keeps pictures and turns them into files and back.
//! 5. Add a script to `desktop/scripts` that uses it, and the things to do with it at random
//!    to `storm.rs`. `tests/describe.rs` fails if anything in it has no name.
//!
//! A program that is not on the list gets the next number in [`App`], a line in `with!`, in
//! [`Apps`] and in [`App::ALL`], and a file. The compiler points out what is missing.
//!
//! # The rules that keep the desktop working
//!
//! - All zero bytes must be a valid start. `start` is called for each new window, and
//!   the memory can still hold what a closed window left behind.
//! - Change memory in place. Copies of anything large do not fit on a GPU thread.
//! - Every loop must end soon. One GPU thread is about 1,000 times slower than a
//!   processor, and Windows resets a card that seems stuck. Long work goes in small steps in
//!   `work`, and work on a whole picture in a job, see `pictures.rs`.
//! - Where something is must be worked out in one place only, for `parts` and `draw` both.
//! - A window that waits costs nothing: `draw` only runs when something changed, and `wake`
//!   only when the window asked for it with `state.wake_in`.

pub mod about;
pub mod archive;
pub mod calculator;
pub mod calendar;
pub mod cards;
pub mod characters;
pub mod clock;
pub mod editor;
pub mod folders;
pub mod graphs;
pub mod info;
pub mod keyboard;
pub mod log;
pub mod magnifier;
pub mod mines;
pub mod notes;
pub mod options;
pub mod paint;
pub mod photos;
pub mod run;
pub mod schedule;
pub mod screenshot;
pub mod security;
pub mod services;
pub mod settings;
pub mod startup;
pub mod storage;
pub mod tasks;
pub mod terminal;
pub mod users;

use chos_shell::accounts::ADMINS;
use chos_shell::files::{ADMIN, Files, Id, Who};
use chos_shell::system::{ASK_CLOSE, ASK_NOTHING, ASK_STOP, System, TELL_ASKED, TELL_READY};
use chos_shell::text::{Text, same_word};

use crate::clipboard::Clipboard;
use crate::control::{Label, OFF, ON, Part, Ui, Widget};
use crate::draw::Painter;
use crate::event::key;
use crate::geom::{Rect, limit, max};
use crate::guard;
use crate::icon::{self, Icon};
use crate::jobs::{self, Jobs};
use crate::orders;
use crate::place::Action;
use crate::prefs;
use crate::state::{ALT, CTRL, NONE, SHIFT, Spot, State, Target, WINDOWS};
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
    Security = 7,
    Paint = 8,
    Photos = 9,
    Clock = 10,
    Calendar = 11,
    Notes = 12,
    Screenshot = 13,
    Characters = 14,
    Magnifier = 15,
    Keyboard = 16,
    Cards = 17,
    Mines = 18,
    Run = 19,
    Services = 20,
    Log = 21,
    Info = 22,
    Graphs = 23,
    Startup = 24,
    Schedule = 25,
    Users = 26,
    Options = 27,
    Storage = 28,
    Archive = 29,
}

/// The headings in the start menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Group {
    Everyday = 0,
    Pictures = 1,
    Games = 2,
    Ease = 3,
    System = 4,
}

impl Group {
    pub const fn name(self) -> Words {
        match self {
            Group::Everyday => words!("Everyday"),
            Group::Pictures => words!("Pictures"),
            Group::Games => words!("Games"),
            Group::Ease => words!("Ease of use"),
            Group::System => words!("System"),
        }
    }
}

/// The person at the keyboard. There is only one account so far.
pub const ME: Who = Who { user: 1000, group: 1000 };
pub const MY_NAME: Words = Words::new("me");

/// Room for the title of any window.
pub type Title = Text<112>;

/// Runs `$body` with `$P` standing for the program. Each arm is compiled for its own
/// program, so there are no tables of functions, which the GPU cannot use.
macro_rules! with {
    ($app:expr, $P:ident => $body:expr) => {
        match $app {
            App::Files => {
                type $P = $crate::apps::folders::This;
                $body
            }
            App::Terminal => {
                type $P = $crate::apps::terminal::This;
                $body
            }
            App::Editor => {
                type $P = $crate::apps::editor::This;
                $body
            }
            App::Calculator => {
                type $P = $crate::apps::calculator::This;
                $body
            }
            App::Tasks => {
                type $P = $crate::apps::tasks::This;
                $body
            }
            App::Settings => {
                type $P = $crate::apps::settings::This;
                $body
            }
            App::About => {
                type $P = $crate::apps::about::This;
                $body
            }
            App::Security => {
                type $P = $crate::apps::security::This;
                $body
            }
            App::Paint => {
                type $P = $crate::apps::paint::This;
                $body
            }
            App::Photos => {
                type $P = $crate::apps::photos::This;
                $body
            }
            App::Clock => {
                type $P = $crate::apps::clock::This;
                $body
            }
            App::Calendar => {
                type $P = $crate::apps::calendar::This;
                $body
            }
            App::Notes => {
                type $P = $crate::apps::notes::This;
                $body
            }
            App::Screenshot => {
                type $P = $crate::apps::screenshot::This;
                $body
            }
            App::Characters => {
                type $P = $crate::apps::characters::This;
                $body
            }
            App::Magnifier => {
                type $P = $crate::apps::magnifier::This;
                $body
            }
            App::Keyboard => {
                type $P = $crate::apps::keyboard::This;
                $body
            }
            App::Cards => {
                type $P = $crate::apps::cards::This;
                $body
            }
            App::Mines => {
                type $P = $crate::apps::mines::This;
                $body
            }
            App::Run => {
                type $P = $crate::apps::run::This;
                $body
            }
            App::Services => {
                type $P = $crate::apps::services::This;
                $body
            }
            App::Log => {
                type $P = $crate::apps::log::This;
                $body
            }
            App::Info => {
                type $P = $crate::apps::info::This;
                $body
            }
            App::Graphs => {
                type $P = $crate::apps::graphs::This;
                $body
            }
            App::Startup => {
                type $P = $crate::apps::startup::This;
                $body
            }
            App::Schedule => {
                type $P = $crate::apps::schedule::This;
                $body
            }
            App::Users => {
                type $P = $crate::apps::users::This;
                $body
            }
            App::Options => {
                type $P = $crate::apps::options::This;
                $body
            }
            App::Storage => {
                type $P = $crate::apps::storage::This;
                $body
            }
            App::Archive => {
                type $P = $crate::apps::archive::This;
                $body
            }
        }
    };
}

/// What the programs remember.
#[repr(C)]
pub struct Apps {
    /// What the command line knows about the desktop.
    pub system: System,
    /// [`Files::changes`] when the windows last looked.
    seen: u64,
    pub home: Id,
    /// The part that the left button went down on inside the window, or zero. A program can
    /// set it to zero while it handles the press, and then nothing happens on release.
    pub pressed: u32,
    pub clipboard: Clipboard,
    /// Services and scheduled tasks.
    pub jobs: Jobs,
    pub folders: folders::Memory,
    pub terminals: terminal::Memory,
    pub editors: editor::Memory,
    pub calculators: calculator::Memory,
    pub tasks: tasks::Memory,
    pub settings: settings::Memory,
    pub about: about::Memory,
    pub security: security::Memory,
    pub paint: paint::Memory,
    pub photos: photos::Memory,
    pub clock: clock::Memory,
    pub calendar: calendar::Memory,
    pub notes: notes::Memory,
    pub screenshot: screenshot::Memory,
    pub characters: characters::Memory,
    pub magnifier: magnifier::Memory,
    pub keyboard: keyboard::Memory,
    pub cards: cards::Memory,
    pub mines: mines::Memory,
    pub run: run::Memory,
    pub services: services::Memory,
    pub log: log::Memory,
    pub info: info::Memory,
    pub graphs: graphs::Memory,
    pub startup: startup::Memory,
    pub schedule: schedule::Memory,
    pub users: users::Memory,
    pub options: options::Memory,
    pub storage: storage::Memory,
    pub archive: archive::Memory,
    /// The one file tree that all programs share. Last, because it ends with the contents of
    /// all files, which are far larger than everything else.
    pub files: Files,
}

/// What happened to a program.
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
    /// The part that the mouse is on, or zero. While the button is down, the one that it went
    /// down on.
    pub part: u32,
}

/// What a program is and does. Only the first few have to be filled in.
///
/// `slot` is the window, a position in [`State::windows`].
pub trait Program {
    const APP: App;
    const NAME: Words;
    /// Other words that find it in the start menu, in small letters.
    const WORDS: Words;
    const GROUP: Group;
    const ICON: Icon;
    /// Size of a new window at 100%.
    const SIZE: [i32; 2];
    /// The smallest size a window may have, at 100%.
    const SMALLEST: [i32; 2];
    /// False while it is not ready. Then nobody can see it or open it.
    const BUILT: bool = true;
    /// Bytes that each window has to itself, or that the program has if it is `SINGLE`.
    const MEMORY: usize = 0;
    /// True if there is never more than one window of it.
    const SINGLE: bool = false;
    /// True if it has an icon on the desktop.
    const ON_DESKTOP: bool = false;
    /// True if it is on the taskbar from the start, also when it is not running.
    const ON_BAR: bool = false;
    /// True if it is on the first page of the start menu from the start.
    const ON_START: bool = false;
    /// True if the whole inside is one page that moves when it is scrolled. Then `body` is
    /// that page everywhere, and Page Up and Page Down scroll it.
    const PAGE: bool = false;
    /// True if it can show a blinking typing mark.
    const BLINKS: bool = false;
    /// True if its windows stay on top of the others from the start.
    const ON_TOP: bool = false;
    /// False if typing goes on in the window that was in use, also after a click in this one.
    const TAKES_KEYS: bool = true;
    /// The part that has the keyboard when no other does, such as the text of an editor.
    const FIRST: u32 = 0;
    /// The endings of the files it opens, in small letters, such as `bmp png`.
    const OPENS: Words = Words::new("");

    /// A window opened.
    fn start(_state: &mut State, _slot: u32) {}

    /// The words on the title bar.
    fn title(_state: &State, _slot: u32, out: &mut Title) {
        out.add(Self::NAME.bytes());
    }

    /// Lists everything in the window that can be used or read, from front to back, and in
    /// the order in which the Tab key goes through it. `body` is the inside of the window.
    fn parts(_state: &State, _slot: u32, _body: Rect, _ui: &mut Ui) {}

    /// Draws the inside of the window. If this is left out, the parts are drawn.
    fn draw(state: &State, slot: u32, body: Rect, p: &mut Painter) {
        paint_parts::<Self>(state, slot, body, p);
    }

    /// A button, tab, option or column heading was pressed, with the mouse or the keyboard.
    fn press(_state: &mut State, _slot: u32, _id: u32) {}

    /// A check box or switch (0 or 1), a slider, a number box or a drop-down (the number of
    /// the choice) got another value.
    fn set(_state: &mut State, _slot: u32, _id: u32, _value: i32) {}

    /// How many choices a drop-down has.
    fn options(_state: &State, _slot: u32, _id: u32) -> u32 {
        0
    }

    /// The words of one of them.
    fn option(_state: &State, _slot: u32, _id: u32, _number: u32, _out: &mut Label) {}

    /// Everything else that happens in the window: typing, rows of a list, dragging.
    fn event(_state: &mut State, _slot: u32, _input: &Input) {}

    /// The wheel was turned by `turn`, 120 for one notch, with the pointer at `x` and `top` of
    /// `input`. Returns false if the window should scroll.
    fn wheel(_state: &mut State, _slot: u32, _input: &Input, _turn: i32) -> bool {
        false
    }

    /// True if the Tab key means something of its own now. F6 always goes from part to part.
    fn takes_tab(_state: &State, _slot: u32) -> bool {
        false
    }

    /// The part of the window that moves when it is scrolled.
    fn view(_state: &State, _slot: u32, body: Rect) -> Rect {
        body
    }

    /// How tall everything in the `view` is, in pixels. If it is more than fits, the window
    /// gets a scroll bar.
    fn height(_state: &State, _slot: u32) -> i32 {
        0
    }

    /// True if there is text at this place on the screen that can be selected.
    fn is_text(_state: &State, _slot: u32, _x: i32, _y: i32) -> bool {
        false
    }

    /// The window may have another size now.
    fn sized(_state: &mut State, _slot: u32) {}

    /// The window was scrolled.
    fn scrolled(_state: &mut State, _slot: u32) {}

    /// True while it has work to do. Then `work` is called at every tick, and must do only a
    /// little each time.
    fn is_busy(_state: &State, _slot: u32) -> bool {
        false
    }

    fn work(_state: &mut State, _slot: u32) {}

    /// The time that it asked for with `state.wake_in` has come. It must set
    /// `state.changed` if there is something new to see.
    fn wake(_state: &mut State, _slot: u32) {}

    /// What its menu offers at the place that was just clicked.
    fn menu(_state: &State, _slot: u32) -> &'static [Action] {
        &[]
    }

    /// True if this can be done now. What cannot be done is grey, or not in the menu.
    fn can(_state: &State, _slot: u32, _action: Action) -> bool {
        false
    }

    fn perform(_state: &mut State, _slot: u32, _action: Action) {}

    /// True if the window can close at once. If not, it now shows a question and closes the
    /// window itself after the answer.
    fn may_close(_state: &mut State, _slot: u32) -> bool {
        true
    }

    /// True if closing the window would lose work.
    fn is_unsaved(_state: &State, _slot: u32) -> bool {
        false
    }

    /// True while a question is open that everything else in the window waits for. All keys
    /// then go to the program.
    fn is_asking(_state: &State, _slot: u32) -> bool {
        false
    }

    /// True if the title bar is dark as well as the rest of the window, because a question is
    /// open in front of it.
    fn dims(state: &State, slot: u32) -> bool {
        Self::is_asking(state, slot)
    }

    /// True while shutting down waits for an answer in this window.
    fn delays(state: &State, slot: u32) -> bool {
        Self::is_asking(state, slot)
    }

    /// The window is about to close.
    fn closed(_state: &mut State, _slot: u32) {}

    /// Some files changed.
    fn refresh(_state: &mut State, _slot: u32) {}

    /// Opens a file with one of its endings, in a new window or the one that has it.
    fn open_file(_state: &mut State, _id: Id) {}

    /// Its part of [`State::check`].
    fn check(_state: &State, _slot: u32) -> Result<(), &'static str> {
        Ok(())
    }
}

pub const COUNT: u32 = App::ALL.len() as u32;

impl App {
    /// In the order of their numbers.
    pub const ALL: [App; 30] = [
        App::Files,
        App::Terminal,
        App::Editor,
        App::Calculator,
        App::Tasks,
        App::Settings,
        App::About,
        App::Security,
        App::Paint,
        App::Photos,
        App::Clock,
        App::Calendar,
        App::Notes,
        App::Screenshot,
        App::Characters,
        App::Magnifier,
        App::Keyboard,
        App::Cards,
        App::Mines,
        App::Run,
        App::Services,
        App::Log,
        App::Info,
        App::Graphs,
        App::Startup,
        App::Schedule,
        App::Users,
        App::Options,
        App::Storage,
        App::Archive,
    ];

    /// Sorted by group and then by name, for the list of all programs.
    pub const SORTED: [App; App::ALL.len()] = {
        let mut sorted = App::ALL;
        let mut i = 1;
        while i < sorted.len() {
            let mut at = i;
            while at > 0 && sorted[at].comes_before(sorted[at - 1]) {
                let other = sorted[at - 1];
                sorted[at - 1] = sorted[at];
                sorted[at] = other;
                at -= 1;
            }
            i += 1;
        }
        sorted
    };

    const fn comes_before(self, other: App) -> bool {
        let (a, b) = (self.group() as u32, other.group() as u32);
        if a != b {
            return a < b;
        }
        let (a, b) = (self.name().bytes(), other.name().bytes());
        let mut i = 0;
        while i < a.len() && i < b.len() {
            if a[i] != b[i] {
                return a[i] < b[i];
            }
            i += 1;
        }
        a.len() < b.len()
    }

    pub const fn name(self) -> Words {
        with!(self, P => P::NAME)
    }

    /// Other words that find the program in the start menu, in small letters.
    pub const fn words(self) -> Words {
        with!(self, P => P::WORDS)
    }

    pub const fn group(self) -> Group {
        with!(self, P => P::GROUP)
    }

    /// False if it is not ready. Then it must not show up anywhere.
    pub const fn is_built(self) -> bool {
        with!(self, P => P::BUILT)
    }

    pub const fn single(self) -> bool {
        with!(self, P => P::SINGLE)
    }

    pub const fn on_desktop(self) -> bool {
        with!(self, P => P::BUILT && P::ON_DESKTOP)
    }

    pub const fn on_bar(self) -> bool {
        with!(self, P => P::BUILT && P::ON_BAR)
    }

    pub const fn on_start(self) -> bool {
        with!(self, P => P::BUILT && P::ON_START)
    }

    pub const fn on_top(self) -> bool {
        with!(self, P => P::ON_TOP)
    }

    pub const fn takes_keys(self) -> bool {
        with!(self, P => P::TAKES_KEYS)
    }

    /// Size of a new window at 100%.
    pub const fn size(self) -> [i32; 2] {
        with!(self, P => P::SIZE)
    }

    /// The smallest size a window may have, at 100%.
    pub const fn smallest(self) -> [i32; 2] {
        with!(self, P => P::SMALLEST)
    }

    /// Memory that each window has to itself, in bytes.
    pub const fn memory(self) -> usize {
        with!(self, P => P::MEMORY)
    }

    /// True if Page Up and Page Down scroll the window. The other programs use these keys
    /// for something of their own.
    pub const fn pages(self) -> bool {
        with!(self, P => P::PAGE)
    }

    /// True if the program can show a blinking typing mark.
    pub const fn blinks(self) -> bool {
        with!(self, P => P::BLINKS)
    }

    const fn icon(self) -> Icon {
        with!(self, P => P::ICON)
    }

    const fn first(self) -> u32 {
        with!(self, P => P::FIRST)
    }

    const fn opens(self) -> Words {
        with!(self, P => P::OPENS)
    }

    pub const fn same(self, other: App) -> bool {
        self as u32 == other as u32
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
    // The person who uses the PC looks after it too.
    let accounts = &mut apps.files.accounts;
    if let (Some(me), Some(admins)) = (accounts.user_row(ME.user), accounts.group_row(ADMINS)) {
        let _ = accounts.join(me, admins);
    }
    apps.seen = apps.files.changes;
    apps.system.machine.set(b"nvptx64");
    tasks::list(state);
    guard::start(state);
}

/// Called when a window of the program opens, before anything else.
pub fn start(state: &mut State, slot: u32) {
    with!(state.window(slot).app, P => P::start(state, slot));
}

/// The words on the title bar of a window.
pub fn title(state: &State, slot: u32, out: &mut Title) {
    with!(state.window(slot).app, P => P::title(state, slot, out));
}

/// The inside of a window, or the whole page that it shows a part of.
fn page(state: &State, slot: u32, body: Rect) -> Rect {
    let window = state.window(slot);
    if window.app.pages() {
        Rect { y: body.y - window.scroll, h: max(height(state, slot), body.h), ..body }
    } else {
        body
    }
}

/// Draws the inside of a window, which is at `body`.
pub fn draw(state: &State, slot: u32, body: Rect, p: &mut Painter) {
    let body = page(state, slot, body);
    with!(state.window(slot).app, P => apart::draw::<P>(state, slot, body, p));
}

/// Draws the parts of a program that look the same everywhere. Its own drawing can call this
/// for the controls, and mark what it draws itself with [`crate::control::OWN`].
pub fn paint_parts<P: Program + ?Sized>(state: &State, slot: u32, body: Rect, p: &mut Painter) {
    let mut ui = Ui::paint(p, state.pressed_in(slot));
    ui.slot = slot;
    P::parts(state, slot, body, &mut ui);
}

/// The part of a window that moves when it is scrolled, as a place on the screen.
pub fn view(state: &State, slot: u32) -> Rect {
    let body = state.body(slot);
    with!(state.window(slot).app, P => P::view(state, slot, body))
}

/// How tall everything in the [`view`] is, in pixels.
pub fn height(state: &State, slot: u32) -> i32 {
    with!(state.window(slot).app, P => P::height(state, slot))
}

/// True if there is text at this place on the screen that can be selected.
pub fn is_text(state: &State, slot: u32, x: i32, y: i32) -> bool {
    with!(state.window(slot).app, P => P::is_text(state, slot, x, y))
}

/// The window may have another size now.
pub fn sized(state: &mut State, slot: u32) {
    with!(state.window(slot).app, P => P::sized(state, slot));
}

/// The window was scrolled.
pub fn scrolled(state: &mut State, slot: u32) {
    with!(state.window(slot).app, P => P::scrolled(state, slot));
}

/// Some time went by. Commands in the terminals do their work here.
pub fn tick(state: &mut State) {
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.is_due(slot) {
            state.window_mut(slot).wake = 0;
            with!(state.window(slot).app, P => P::wake(state, slot));
        }
        if state.window(slot).open != 0 && is_working(state, slot) {
            with!(state.window(slot).app, P => apart::work::<P>(state, slot));
        }
        slot += 1;
    }
}

/// True if the program in this window has work to do.
pub fn is_working(state: &State, slot: u32) -> bool {
    with!(state.window(slot).app, P => P::is_busy(state, slot))
}

/// True if any program has work to do, so more ticks are wanted soon.
pub fn is_busy(state: &State) -> bool {
    if state.is_reading() || state.apps.jobs.is_busy() {
        return true;
    }
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.window(slot).open != 0 && is_working(state, slot) {
            return true;
        }
        slot += 1;
    }
    false
}

/// The large jobs of each program, kept apart from those of the others. Without this, the
/// compiler puts all programs into one function. Separate functions can be translated for the
/// card at the same time, and that keeps building quick however many programs there are.
mod apart {
    use super::*;

    #[inline(never)]
    pub fn draw<P: Program>(state: &State, slot: u32, body: Rect, p: &mut Painter) {
        P::draw(state, slot, body, p);
    }

    #[inline(never)]
    pub fn parts<P: Program>(state: &State, slot: u32, body: Rect, ui: &mut Ui) {
        P::parts(state, slot, body, ui);
    }

    #[inline(never)]
    pub fn event<P: Program>(state: &mut State, slot: u32, input: &Input) {
        P::event(state, slot, input);
    }

    #[inline(never)]
    pub fn press<P: Program>(state: &mut State, slot: u32, id: u32) {
        P::press(state, slot, id);
    }

    #[inline(never)]
    pub fn perform<P: Program>(state: &mut State, slot: u32, action: Action) {
        P::perform(state, slot, action);
    }

    #[inline(never)]
    pub fn work<P: Program>(state: &mut State, slot: u32) {
        P::work(state, slot);
    }

    #[inline(never)]
    pub fn refresh<P: Program>(state: &mut State, slot: u32) {
        P::refresh(state, slot);
    }

    #[inline(never)]
    pub fn open_file<P: Program>(state: &mut State, id: Id) {
        P::open_file(state, id);
    }
}

// ---- What is in a window ----

/// Goes through everything inside a window.
pub fn parts(state: &State, slot: u32, ui: &mut Ui) {
    let body = state.body(slot);
    ui.slot = slot;
    let page = page(state, slot, body);
    let moves = state.window(slot).app.pages();
    let old = ui.narrow(body, moves);
    with!(state.window(slot).app, P => apart::parts::<P>(state, slot, page, ui));
    ui.widen(old, moves);
}

/// The part at a place on the screen, if it is inside this window.
pub fn part_at(state: &State, slot: u32, x: i32, y: i32) -> Part {
    let mut ui = Ui::find(x, y);
    parts(state, slot, &mut ui);
    ui.answer().unwrap_or(Part::NONE)
}

/// The part with this number, or [`Part::NONE`] if it is not there now.
pub fn part(state: &State, slot: u32, id: u32) -> Part {
    let mut ui = Ui::place(Target { spot: Spot::Part, index: slot, edges: id });
    parts(state, slot, &mut ui);
    ui.answer().unwrap_or(Part::NONE)
}

/// The part that the keyboard is on, or [`Part::NONE`] if it is on the program as a whole.
pub fn focused(state: &State, slot: u32) -> Part {
    let focus = state.window(slot).focus;
    if focus == 0 { Part::NONE } else { part(state, slot, focus) }
}

/// Passes something that happened to a window on to its program.
pub fn event(state: &mut State, slot: u32, input: &Input) {
    let body = state.body(slot);
    let (x, y) = (body.x + input.x, body.y + input.top);
    match input.act {
        Act::Press => {
            let part = part_at(state, slot, x, y);
            let off = part.is(OFF);
            state.apps.pressed = if off { 0 } else { part.id() };
            let keep = part.widget.keeps_focus() && !off;
            state.window_mut(slot).focus = if keep { part.id() } else { 0 };
            if matches!(part.widget, Widget::Slider) && !off {
                slide(state, slot, &part, x);
            } else {
                // A button does its work when the mouse comes up on it, but a program may
                // want to know before that that the mouse went somewhere else.
                pass_on(state, slot, &Input { part: part.id(), ..*input });
            }
        }
        Act::Drag => {
            let part = held_part(state, slot);
            if matches!(part.widget, Widget::Slider) {
                slide(state, slot, &part, x);
            } else if !part.widget.presses() {
                pass_on(state, slot, &Input { part: part.id(), ..*input });
            }
        }
        Act::Release => {
            let part = held_part(state, slot);
            if part.widget.presses() {
                if part_at(state, slot, x, y).id() == part.id() {
                    press(state, slot, &part, x);
                }
            } else if !matches!(part.widget, Widget::Slider) {
                pass_on(state, slot, &Input { part: part.id(), ..*input });
            }
        }
        Act::Menu => {
            let part = part_at(state, slot, x, y);
            state.window_mut(slot).focus = 0;
            pass_on(state, slot, &Input { part: part.id(), ..*input });
        }
        Act::Key | Act::Char => {
            if !with_focus(state, slot, input) {
                pass_on(state, slot, input);
            }
        }
    }
}

/// The wheel was turned over a window. Returns false if the window should scroll.
pub fn wheel(state: &mut State, slot: u32, input: &Input, turn: i32) -> bool {
    let body = state.body(slot);
    let part = part_at(state, slot, body.x + input.x, body.y + input.top);
    let input = Input { part: part.id(), ..*input };
    with!(state.window(slot).app, P => P::wheel(state, slot, &input, turn))
}

fn held_part(state: &State, slot: u32) -> Part {
    let id = state.apps.pressed;
    if id == 0 { Part::NONE } else { part(state, slot, id) }
}

fn pass_on(state: &mut State, slot: u32, input: &Input) {
    with!(state.window(slot).app, P => apart::event::<P>(state, slot, input));
}

/// Does what a click on this part does.
fn press(state: &mut State, slot: u32, part: &Part, x: i32) {
    match part.widget {
        Widget::CheckBox | Widget::Switch => set(state, slot, part.id(), !part.is(ON) as i32),
        Widget::Number => {
            let by = part.nudge(state.scale(), x);
            adjust(state, slot, part, part.value[0] + by);
        }
        Widget::Choice => state.open_list(part.on, part.area, part.value[0]),
        _ => {
            let id = part.id();
            with!(state.window(slot).app, P => apart::press::<P>(state, slot, id));
        }
    }
}

/// Gives a control another value.
pub fn set(state: &mut State, slot: u32, id: u32, value: i32) {
    if state.window(slot).open != 0 {
        with!(state.window(slot).app, P => P::set(state, slot, id, value));
    }
}

fn adjust(state: &mut State, slot: u32, part: &Part, value: i32) {
    let value = limit(value, part.value[1], part.value[2]);
    if value != part.value[0] {
        set(state, slot, part.id(), value);
    }
}

fn slide(state: &mut State, slot: u32, part: &Part, x: i32) {
    adjust(state, slot, part, part.slide(state.scale(), x));
}

/// How many choices a drop-down has. `on` is the drop-down.
pub fn options(state: &State, on: &Target) -> u32 {
    with!(state.window(on.index).app, P => P::options(state, on.index, on.edges))
}

/// The words of one of them.
pub fn option(state: &State, on: &Target, number: u32, out: &mut Label) {
    with!(state.window(on.index).app, P => P::option(state, on.index, on.edges, number, out));
}

/// True while a question is open that everything else in the window waits for.
pub fn is_asking(state: &State, slot: u32) -> bool {
    with!(state.window(slot).app, P => P::is_asking(state, slot))
}

/// True if the title bar waits too, and is dark.
pub fn dims(state: &State, slot: u32) -> bool {
    with!(state.window(slot).app, P => P::dims(state, slot))
}

/// Moves the keyboard from part to part, and works the part that it is on. Returns false if
/// the key is for the program.
fn with_focus(state: &mut State, slot: u32, input: &Input) -> bool {
    const SPACE: u32 = b' ' as u32;
    if is_asking(state, slot) {
        return false;
    }
    let (is_key, code) = (matches!(input.act, Act::Key), input.code);
    let tab = is_key && code == key::TAB && state.held & (CTRL | ALT) == 0;
    let takes_tab = with!(state.window(slot).app, P => P::takes_tab(state, slot));
    if tab && !takes_tab || is_key && code == key::F6 {
        walk(state, slot);
        return true;
    }
    let part = focused(state, slot);
    if part.id() == 0 {
        state.window_mut(slot).focus = 0;
        return false;
    }
    if is_key && code == key::ESCAPE && !part.widget.takes_typing() {
        state.window_mut(slot).focus = 0;
        return true;
    }
    if part.widget.presses() && !matches!(part.widget, Widget::Number) && !part.is(OFF) {
        // A space counts when it is typed, or else it would be typed into what this opens.
        if if is_key { code == key::ENTER } else { code == SPACE } {
            press(state, slot, &part, part.area.x);
            return true;
        }
        if is_key && code == SPACE {
            return true;
        }
    }
    if is_key && state.held & (CTRL | ALT) == 0 && with_arrows(state, slot, &part, code) {
        return true;
    }
    if !part.widget.takes_typing() {
        // Any other key goes back to what the window is about.
        state.window_mut(slot).focus = 0;
    }
    false
}

/// Goes to the next part where the keyboard can be, or back with Shift.
fn walk(state: &mut State, slot: u32) {
    let first = state.window(slot).app.first();
    let now = state.window(slot).focus;
    let from = if now == 0 { first } else { now };
    let from = Target { spot: Spot::Part, index: slot, edges: from };
    let mut ui = Ui::walk(from, state.held & SHIFT != 0);
    parts(state, slot, &mut ui);
    let next = ui.answer().unwrap_or(Part::NONE);
    state.window_mut(slot).focus = if next.id() == first { 0 } else { next.id() };
    show(state, slot, &next);
}

/// The arrow keys on sliders, number boxes, drop-downs, tabs and options.
fn with_arrows(state: &mut State, slot: u32, part: &Part, code: u32) -> bool {
    let more = matches!(code, key::RIGHT | key::UP | key::PAGE_UP);
    let less = matches!(code, key::LEFT | key::DOWN | key::PAGE_DOWN);
    let far = matches!(code, key::PAGE_UP | key::PAGE_DOWN);
    let [now, low, high, step] = part.value;
    if part.widget.adjusts() {
        let by = if far { step * 5 } else { step };
        let to = match code {
            key::HOME => low,
            key::END => high,
            _ if more => now + by,
            _ if less => now - by,
            _ => return false,
        };
        adjust(state, slot, part, to);
        return true;
    }
    if !more && !less || far {
        return false;
    }
    // In a list, the next one is to the right or below.
    let on = matches!(code, key::RIGHT | key::DOWN);
    match part.widget {
        Widget::Choice => {
            let last = options(state, &part.on) as i32 - 1;
            let to = limit(now + if on { 1 } else { -1 }, 0, max(last, 0));
            if to != now {
                set(state, slot, part.id(), to);
            }
            true
        }
        Widget::Tab | Widget::Option => {
            let id = if on { part.id() + 1 } else { part.id() - 1 };
            let next = self::part(state, slot, id);
            if next.widget as u32 == part.widget as u32 && !next.is(OFF) {
                state.window_mut(slot).focus = id;
                press(state, slot, &next, next.area.x);
                show(state, slot, &next);
            }
            true
        }
        _ => false,
    }
}

/// Scrolls until a part can be seen, if it moves at all.
fn show(state: &mut State, slot: u32, part: &Part) {
    if part.moves != 0 && !matches!(part.widget, Widget::List | Widget::Document) {
        let y = part.area.y - view(state, slot).y + state.window(slot).scroll;
        let room = state.px(20);
        state.scroll_to(slot, Rect::new(0, y - room, 1, part.area.h + 2 * room));
    }
}

// ---- Menus ----

/// What the menu of a program offers at the place that was just clicked.
pub fn menu(state: &State, slot: u32) -> &'static [Action] {
    with!(state.window(slot).app, P => P::menu(state, slot))
}

/// True if this can be done now.
pub fn can(state: &State, slot: u32, action: Action) -> bool {
    with!(state.window(slot).app, P => P::can(state, slot, action))
}

pub fn perform(state: &mut State, slot: u32, action: Action) {
    if state.window(slot).open != 0 && can(state, slot, action) {
        with!(state.window(slot).app, P => apart::perform::<P>(state, slot, action));
    }
}

// ---- Opening and closing ----

/// The part of a name after its last dot.
fn ending(name: &[u8]) -> &[u8] {
    let mut i = name.len();
    while i > 0 {
        i -= 1;
        if name[i] == b'.' {
            return &name[i + 1..];
        }
    }
    &name[..0]
}

/// True if a list of words has this one.
fn has_word(list: &[u8], word: &[u8]) -> bool {
    let (mut start, mut i) = (0, 0);
    while i <= list.len() {
        if i == list.len() || list[i] == b' ' {
            if i > start && same_word(&list[start..i], word) {
                return true;
            }
            start = i + 1;
        }
        i += 1;
    }
    false
}

/// The program that opens a file with this name.
pub fn opener(name: &[u8]) -> App {
    let ending = ending(name);
    let mut i = 0;
    while i < COUNT as usize {
        let app = App::ALL[i];
        if app.is_built() && has_word(app.opens().bytes(), ending) {
            return app;
        }
        i += 1;
    }
    App::Editor
}

/// The small picture next to the name of a file or a folder, the same in every list.
pub fn thing_icon(name: &[u8], folder: bool) -> Icon {
    if folder {
        return Icon::YellowFolder;
    }
    match opener(name) {
        App::Archive => Icon::Zip,
        App::Photos => Icon::Photos,
        _ => Icon::Paper,
    }
}

/// Opens a folder in Files, or a file in the program for it.
pub fn open_thing(state: &mut State, id: Id) {
    if !state.apps.files.is_there(id) {
        state.notice(b"That file or folder is gone.");
    } else if state.apps.files.is_folder(id) {
        let slot = state.open_window(App::Files);
        if slot != NONE {
            folders::show(state, slot, id);
        }
    } else {
        with!(opener(state.apps.files.name(id)), P => apart::open_file::<P>(state, id));
    }
}

pub fn open_bin(state: &mut State) {
    let slot = state.open_window(App::Files);
    if slot != NONE {
        folders::show(state, slot, Id::NONE);
    }
}

/// True if the window can close at once. If not, the program now shows a question and
/// closes the window itself after the answer.
pub fn may_close(state: &mut State, slot: u32) -> bool {
    let can = with!(state.window(slot).app, P => P::may_close(state, slot));
    if !can {
        // The question may stand in place of something that was scrolled.
        state.settle_scroll(slot);
    }
    can
}

/// The window is about to close.
pub fn closed(state: &mut State, slot: u32) {
    with!(state.window(slot).app, P => P::closed(state, slot));
}

/// True if closing the window would lose work.
pub fn is_unsaved(state: &State, slot: u32) -> bool {
    with!(state.window(slot).app, P => P::is_unsaved(state, slot))
}

// ---- Keeping everything in step ----

/// Shutting down waits for the answer to a question. Whoever goes on with something else
/// instead has changed their mind, and an answer much later must not shut down the PC.
fn stay_if_left(state: &mut State) {
    let slot = state.active;
    if slot == NONE || !with!(state.window(slot).app, P => P::delays(state, slot)) {
        state.leaving = 0;
    }
}

/// Called after every event: passes on what one program changed to the others.
pub fn after(state: &mut State) {
    let open = state.apps.system.open;
    if open.exists() {
        state.apps.system.open = Id::NONE;
        open_thing(state, open);
    }
    answer_kill(state);
    answer_terminal(state);
    prefs::sync(state);
    if state.apps.files.changes != state.apps.seen {
        state.apps.seen = state.apps.files.changes;
        state.changed = 1;
        state.search_files();
        state.settle_start();
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            if state.window(slot).open != 0 {
                with!(state.window(slot).app, P => apart::refresh::<P>(state, slot));
                state.settle_scroll(slot);
            }
            slot += 1;
        }
    }
    screenshot::settle(state);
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

/// Does what `notify`, `describe` and commands such as `systemctl` asked for in a
/// terminal.
fn answer_terminal(state: &mut State) {
    if !state.apps.system.notify.is_empty() {
        let mut text = Text::<120>::new();
        text.set(state.apps.system.notify.bytes());
        state.apps.system.notify.clear();
        state.notify(App::Terminal, words!("Message from Terminal").bytes(), text.bytes());
    }
    if state.apps.system.tell == TELL_ASKED {
        state.describe();
        state.apps.system.tell = TELL_READY;
    }
    orders::answer(state);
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

/// The programs' part of [`State::check`].
pub fn check(state: &State) -> Result<(), &'static str> {
    state.apps.clipboard.check()?;
    jobs::check(state)?;
    guard::check_all(state)?;
    tasks::check_list(state)?;
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.window(slot).open != 0 {
            if !state.window(slot).app.is_built() {
                return Err("a program that is not ready is open");
            }
            with!(state.window(slot).app, P => P::check(state, slot))?;
        }
        slot += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_program_has_its_own_number_name_and_words() {
        let names: std::collections::BTreeSet<_> =
            App::ALL.iter().map(|app| app.name().bytes()).collect();
        assert_eq!(names.len(), App::ALL.len());
        for (i, app) in App::ALL.into_iter().enumerate() {
            assert_eq!(app as usize, i);
            with!(app, P => assert_eq!(P::APP, app));
            assert!(app.words().bytes().iter().all(|b| !b.is_ascii_uppercase()), "{app:?}");
            let (size, least) = (app.size(), app.smallest());
            assert!(size[0] >= least[0] && size[1] >= least[1], "{app:?}");
        }
    }

    #[test]
    fn the_sorted_list_has_every_program_once() {
        let mut all: Vec<_> = App::SORTED.iter().map(|&app| app as u32).collect();
        all.sort();
        assert_eq!(all, (0..COUNT).collect::<Vec<_>>());
        for pair in App::SORTED.windows(2) {
            let key = |app: App| (app.group() as u32, app.name().bytes());
            assert!(key(pair[0]) < key(pair[1]), "{pair:?}");
        }
    }

    #[test]
    fn files_open_in_the_program_for_them() {
        assert_eq!(opener(b"notes.txt"), App::Editor);
        assert_eq!(opener(b"no ending"), App::Editor);
        assert!(has_word(b"bmp png", b"PNG") && has_word(b"bmp png", b"bmp"));
        assert!(!has_word(b"bmp png", b"pn") && !has_word(b"", b""));
    }
}
