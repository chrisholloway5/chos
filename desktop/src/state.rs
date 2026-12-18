//! Everything the desktop remembers, in one block of memory.
//!
//! There are no pointers, no gaps and no unused bits with a meaning, so the same
//! events always give exactly the same bytes, on the GPU and on the processor.

use core::mem::offset_of;

use chos_shell::files::{self, Id};
use chos_shell::text::Text;

use crate::apps::{self, App};
use crate::chance::Chance;
use crate::font::Font;
use crate::geom::{Rect, SCALES, Scale, limit, max, min};
use crate::guard;
use crate::machine;
use crate::metrics::Metrics;
use crate::notices::Notes;
use crate::pictures::{self, Pictures};
use crate::place::{Action, ICONS, MENU};
use crate::png;
use crate::prefs;
use crate::shelf::Shelf;
use crate::start::FOUND;
use crate::theme::{ACCENTS, Look, TINTS};

/// The most windows that can be open at once.
pub const WINDOWS: usize = 12;
/// "No window" or "no item", where a number is expected.
pub const NONE: u32 = u32::MAX;
pub const SEARCH: usize = 32;
pub const NAME: usize = 64;

/// The limits of a picture. Smaller ones could not hold a window at 150%.
pub const SCREEN_MIN: [i32; 2] = [640, 480];
pub const SCREEN_MAX: [i32; 2] = [3840, 2160];

/// Where a window sits, when it is not floating freely.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Snap {
    Free = 0,
    Full = 1,
    Left = 2,
    Right = 3,
    TopLeft = 4,
    TopRight = 5,
    BottomLeft = 6,
    BottomRight = 7,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Window {
    pub open: u32,
    /// Its number in the task list. Never used again for another window.
    pub id: u32,
    pub app: App,
    pub minimised: u32,
    pub snap: Snap,
    /// Where it is now.
    pub area: Rect,
    /// Where it goes when it is freed from a snap.
    pub free: Rect,
    /// How far its contents are scrolled down, in pixels.
    pub scroll: i32,
    /// The part that the keyboard is on, or zero for the program as a whole.
    pub focus: u32,
    /// When the program wants to be woken, or zero. See [`State::wake_in`].
    pub wake: u32,
    /// 1 if it stays on top of the others.
    pub top: u32,
}

/// What is open on top of the windows. Only one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Popup {
    None = 0,
    Start = 1,
    Menu = 2,
    Switcher = 3,
    /// A list to choose from: the choices of a drop-down, or the programs that have no room
    /// on the taskbar. `menu_for` says which.
    List = 4,
    /// The notifications, which open from the clock.
    Notes = 5,
    /// The keyboard is on the taskbar.
    Bar = 6,
    /// Choosing what to take a picture of, see `apps/screenshot`.
    Snip = 7,
}

/// The kinds of thing the pointer can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Spot {
    Nothing = 0,
    Desktop = 1,
    /// `index` counts the icons.
    Icon = 2,
    Bar = 3,
    Start = 4,
    /// `index` is the number of the app.
    Task = 5,
    Theme = 6,
    ShowDesktop = 7,
    StartPanel = 8,
    /// `index` counts the apps shown.
    StartItem = 9,
    Power = 10,
    MenuPanel = 11,
    MenuItem = 12,
    SwitcherPanel = 13,
    SwitcherItem = 14,
    /// From here on, `index` is the window.
    Title = 15,
    Minimise = 16,
    Maximise = 17,
    Close = 18,
    /// `edges` says which edges follow the pointer.
    Edge = 19,
    ScrollBar = 20,
    Body = 21,
    /// Something inside a window. `edges` is the number its program gave it.
    Part = 22,
    /// The button that changes between the pinned programs and all of them.
    StartAll = 23,
    ListPanel = 24,
    ListItem = 25,
    NotesPanel = 26,
    /// `index` counts the notifications, with the newest first.
    Note = 27,
    NotesClear = 28,
    NotesQuiet = 29,
    /// The button for the programs that have no room on the taskbar.
    Overflow = 30,
    Clock = 31,
    /// The message above the taskbar.
    Toast = 32,
    /// Something on the screen while [`Popup::Snip`] is open. `edges` is its number.
    Snip = 33,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Target {
    pub spot: Spot,
    pub index: u32,
    pub edges: u32,
}

pub const LEFT: u32 = 1;
pub const RIGHT: u32 = 2;
pub const TOP: u32 = 4;
pub const BOTTOM: u32 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Hold {
    None = 0,
    Move = 1,
    Resize = 2,
    Scroll = 3,
    /// The app inside the window follows the pointer.
    App = 4,
}

/// What the held left button is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Drag {
    pub hold: Hold,
    pub window: u32,
    pub edges: u32,
    /// 1 once the pointer has moved far enough that it was not just a click.
    pub moving: u32,
    /// Where the button went down.
    pub from_x: i32,
    pub from_y: i32,
    /// The window, and how it was snapped, when the button went down.
    pub start: Rect,
    pub start_snap: Snap,
    pub start_scroll: i32,
    /// Where the window will go when the button is released.
    pub preview: Snap,
}

/// The last press of the left button, to recognise a double click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Click {
    pub target: Target,
    pub ms: u32,
    pub x: i32,
    pub y: i32,
}

/// Things the processor found out about the PC. Nothing is guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Facts {
    /// Zero until it is known.
    pub card_mib: u32,
    /// Memory in use on the whole card, by every program. Zero until it is known.
    pub used_mib: u32,
    /// Memory on the card that this desktop has set aside for itself.
    pub ours_kib: u32,
    pub card_name_len: u32,
    pub card_name: [u8; NAME],
}

/// The days of the week and the months are written out in these orders.
pub const DATE_FORMS: u32 = 3;
/// The limits of how long a double click may take, in milliseconds.
pub const DOUBLE_MS: [i32; 2] = [200, 900];
/// The limits of how long a notification stays, in seconds.
pub const TOAST_SECONDS: [i32; 2] = [2, 30];

/// What the owner chose in Settings, apart from the [`Look`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Habits {
    /// How soon a second press must follow to count as a double click.
    pub double_ms: u32,
    /// How long a notification stays on the screen.
    pub toast_seconds: u32,
    /// 0 for `Fri 18 Dec`, 1 for `18/12/2026`, 2 for `2026-12-18`.
    pub date_form: u32,
    /// 1 for a clock with am and pm.
    pub half_days: u32,
    /// 1 if notifications go to the list without showing up first.
    pub quiet: u32,
    /// 1 if the right button of the mouse does what the left one does for others.
    pub swap_buttons: u32,
    /// How far the wheel scrolls, in percent.
    pub wheel_speed: u32,
    /// 1 if the page goes the same way as the wheel.
    pub wheel_back: u32,
    /// 0 for the time zone of the PC that chos runs on, or one that [`prefs::ahead`] knows.
    pub zone: u32,
    /// A position in [`prefs::POINTERS`].
    pub pointer: u32,
    /// 1 if nothing moves by itself.
    pub still: u32,
    /// 1 if the start menu finds programs only.
    pub hide_files: u32,
}

#[repr(C)]
pub struct State {
    pub screen_w: i32,
    pub screen_h: i32,
    pub look: Look,
    pub habits: Habits,
    /// Milliseconds since the start.
    pub ms: u32,
    /// Minutes since 1970 on the local clock. Zero until it is known.
    pub minutes: u32,
    /// The number for the next window.
    pub next_id: u32,
    /// 1 when the picture on screen no longer matches this state.
    pub changed: u32,
    /// 1 when the owner asked to shut down, and nothing is in the way any more.
    pub quit: u32,
    /// 1 while shutting down waits for questions about unsaved work.
    pub leaving: u32,

    pub pointer_x: i32,
    pub pointer_y: i32,
    /// Which of Ctrl, Shift, Alt and the Windows key are down.
    pub held: u32,
    /// 1 while the Windows key is down and nothing else has been used with it.
    pub super_alone: u32,
    /// 1 if the last thing used was the keyboard, so the focus should be shown.
    pub by_keyboard: u32,
    /// The mouse buttons that are down: 1 for the left one, 2 for the right one.
    pub buttons: u32,
    /// What the left button went down on. It only counts if it comes up there too.
    pub pressed: Target,
    pub drag: Drag,
    pub click: Click,

    pub windows: [Window; WINDOWS],
    /// The open windows from back to front.
    pub order: [u32; WINDOWS],
    pub count: u32,
    /// The window the keyboard goes to, or [`NONE`].
    pub active: u32,
    /// Windows that "show desktop" put away, one bit each.
    pub put_away: u32,
    /// The selected desktop icon, or [`NONE`]. The last one is the Recycle Bin.
    pub icon: u32,

    /// The programs on the taskbar: the pinned ones, and those that run.
    pub bar_apps: Shelf,
    /// The programs that stay there when they do not run, one bit each.
    pub bar_pins: u64,
    /// The programs on the first page of the start menu.
    pub start_pins: Shelf,
    /// The programs that the start menu shows now.
    pub start_list: Shelf,
    /// 1 while the start menu shows all programs.
    pub start_all: u32,

    pub popup: Popup,
    /// The highlighted item of the popup, or [`NONE`].
    pub choice: u32,
    pub menu_x: i32,
    pub menu_y: i32,
    /// What the menu is about.
    pub menu_for: Target,
    pub menu_list: [Action; MENU],
    pub menu_count: u32,
    /// What a list belongs to: it opens below this, or above it.
    pub list_from: Rect,
    /// The choice that was in use when the list opened, or [`NONE`].
    pub list_now: u32,
    /// The first row shown of a list or of the notifications.
    pub list_first: u32,
    pub search: [u8; SEARCH],
    pub search_len: u32,
    /// The files and folders that the search found.
    pub found: [Id; FOUND],
    pub found_count: u32,
    /// The first row shown in the start menu.
    pub start_first: u32,

    /// A short message in the corner, and when it appeared.
    pub notice: Text<120>,
    pub notice_ms: u32,
    /// Above the message, if it is a notification. `notice_app` is then the number of the
    /// program plus one.
    pub notice_title: Text<64>,
    pub notice_app: u32,
    pub notes: Notes,
    /// The file with the settings, and what can be undone.
    pub prefs: prefs::Memory,
    pub guard: guard::Memory,
    pub machine: machine::Memory,
    /// What an on-screen keyboard typed, to be handled next.
    pub sent: [Sent; SENT],
    pub sent_count: u32,

    /// Where games take their random numbers from.
    pub chance: Chance,
    pub facts: Facts,
    pub metrics: Metrics,
    pub pictures: Pictures,
    /// Ends with the contents of all files.
    pub apps: apps::Apps,
    /// The firewall itself.
    pub walls: guard::Walls,
    /// The colours of the pictures. Nothing else is this large.
    pub pixels: pictures::Store,
    /// Nothing in here has to last.
    pub scratch: png::Scratch,
}

/// The most keys that can wait.
pub const SENT: usize = 8;

/// A key pressed by a program, as in [`crate::event::Event`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Sent {
    /// 1 for a character, 2 for a key.
    pub kind: u32,
    pub code: u32,
}

pub const CTRL: u32 = 1;
pub const SHIFT: u32 = 2;
pub const ALT: u32 = 4;
pub const SUPER: u32 = 8;

impl Target {
    pub const NONE: Target = Target { spot: Spot::Nothing, index: 0, edges: 0 };

    pub const fn new(spot: Spot, index: u32) -> Self {
        Target { spot, index, edges: 0 }
    }

    pub const fn is(&self, spot: Spot, index: u32) -> bool {
        self.spot as u32 == spot as u32 && self.index == index
    }

    pub const fn same(&self, other: &Target) -> bool {
        self.is(other.spot, other.index) && self.edges == other.edges
    }
}

impl State {
    /// Sets up a fresh desktop in memory that is all zero bytes, which is a valid
    /// `State` because every list of choices has a zeroth one.
    pub fn start(&mut self, width: i32, height: i32, font: &Font) {
        self.screen_w = limit(width, SCREEN_MIN[0], SCREEN_MAX[0]);
        self.screen_h = limit(height, SCREEN_MIN[1], SCREEN_MAX[1]);
        self.pointer_x = self.screen_w / 2;
        self.pointer_y = self.screen_h / 2;
        self.active = NONE;
        self.icon = NONE;
        self.choice = NONE;
        self.changed = 1;
        let mut i = 0;
        while i < WINDOWS {
            self.order[i] = NONE;
            i += 1;
        }
        self.metrics.start(font);
        self.habits.double_ms = 500;
        self.habits.toast_seconds = 5;
        self.habits.wheel_speed = 100;
        prefs::start(self);
        let mut i = 0;
        while i < apps::COUNT {
            let app = App::ALL[i as usize];
            if app.on_bar() {
                self.bar_apps.add(app);
                self.bar_pins |= 1 << i;
            }
            if app.on_start() {
                self.start_pins.add(app);
            }
            i += 1;
        }
        // Number 1 is the desktop itself.
        self.next_id = 2;
        apps::power_on(self);
    }

    /// Where the contents of the files start in the state. They and the pictures after them
    /// are very large, so tests look at the used parts of them only.
    pub const CONTENTS: usize =
        offset_of!(State, apps) + offset_of!(apps::Apps, files) + files::CONTENTS;

    /// Every byte before those, so that tests can compare the GPU with the processor.
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the memory was all zero at the start, so no byte is undefined.
        unsafe { core::slice::from_raw_parts((self as *const State).cast(), State::CONTENTS) }
    }

    pub fn scale(&self) -> Scale {
        Scale { step: self.look.scale }
    }

    pub fn px(&self, size: i32) -> i32 {
        self.scale().px(size)
    }

    /// The screen without the taskbar. Windows live here.
    pub fn work(&self) -> Rect {
        Rect::new(0, 0, self.screen_w, self.screen_h - self.px(48))
    }

    pub fn window(&self, slot: u32) -> &Window {
        &self.windows[slot as usize]
    }

    pub fn window_mut(&mut self, slot: u32) -> &mut Window {
        &mut self.windows[slot as usize]
    }

    /// True if the window is open and not minimised.
    pub fn shows(&self, slot: u32) -> bool {
        let window = self.window(slot);
        window.open != 0 && window.minimised == 0
    }

    /// True if a window of this program is not minimised.
    pub fn shows_app(&self, app: App) -> bool {
        let mut slot = 0;
        while slot < WINDOWS as u32 && !(self.shows(slot) && self.window(slot).app.same(app)) {
            slot += 1;
        }
        slot < WINDOWS as u32
    }

    /// The smallest size a window may have.
    pub fn smallest(&self, app: App) -> [i32; 2] {
        let work = self.work();
        let [w, h] = app.smallest();
        [min(self.px(w), work.w), min(self.px(h), work.h)]
    }

    /// The area of a snapped window. `Free` has none, and gives the whole area.
    pub fn snap_area(&self, snap: Snap) -> Rect {
        let Rect { w, h, .. } = self.work();
        let (half_w, half_h) = (w / 2, h / 2);
        match snap {
            Snap::Free | Snap::Full => Rect::new(0, 0, w, h),
            Snap::Left => Rect::new(0, 0, half_w, h),
            Snap::Right => Rect::new(half_w, 0, w - half_w, h),
            Snap::TopLeft => Rect::new(0, 0, half_w, half_h),
            Snap::TopRight => Rect::new(half_w, 0, w - half_w, half_h),
            Snap::BottomLeft => Rect::new(0, half_h, half_w, h - half_h),
            Snap::BottomRight => Rect::new(half_w, half_h, w - half_w, h - half_h),
        }
    }

    /// Makes a free window's area one that can always be reached: not too small or
    /// too large, and with enough of its title bar on screen to grab.
    pub fn keep_reachable(&self, app: App, area: Rect) -> Rect {
        let work = self.work();
        let [min_w, min_h] = self.smallest(app);
        let w = limit(area.w, min_w, work.w);
        let h = limit(area.h, min_h, work.h);
        let grip = self.px(60);
        let buttons = 3 * self.px(46);
        Rect {
            x: limit(area.x, grip + buttons - w, work.w - grip),
            y: limit(area.y, 0, work.h - self.px(32)),
            w,
            h,
        }
    }

    /// Brings every free window fully onto the screen, after the screen or the size of
    /// everything changed. Moving one partly off the screen is up to the owner.
    pub fn gather(&mut self) {
        let work = self.work();
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            let window = *self.window(slot);
            if window.open != 0 {
                let inside = |area: Rect| {
                    let area = self.keep_reachable(window.app, area);
                    let x = limit(area.x, 0, max(work.w - area.w, 0));
                    Rect { x, y: limit(area.y, 0, max(work.h - area.h, 0)), ..area }
                };
                let free = inside(window.free);
                let area = inside(window.area);
                let window = self.window_mut(slot);
                window.free = free;
                window.area = area;
            }
            slot += 1;
        }
        self.settle();
    }

    /// Puts every window where it belongs after something changed.
    pub fn settle(&mut self) {
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            let window = *self.window(slot);
            if window.open != 0 {
                let free = self.keep_reachable(window.app, window.free);
                let area = match window.snap {
                    Snap::Free => self.keep_reachable(window.app, window.area),
                    snap => self.snap_area(snap),
                };
                let window = self.window_mut(slot);
                window.free = free;
                window.area = area;
                self.settle_scroll(slot);
            }
            slot += 1;
        }
        self.pointer_x = limit(self.pointer_x, 0, self.screen_w - 1);
        self.pointer_y = limit(self.pointer_y, 0, self.screen_h - 1);
    }

    /// How far a window can be scrolled.
    pub fn scroll_end(&self, slot: u32) -> i32 {
        max(apps::height(self, slot) - apps::view(self, slot).h, 0)
    }

    pub fn settle_scroll(&mut self, slot: u32) {
        apps::sized(self, slot);
        let end = self.scroll_end(slot);
        let window = self.window_mut(slot);
        window.scroll = limit(window.scroll, 0, end);
        apps::scrolled(self, slot);
    }

    /// The inside of a window, under its title bar.
    pub fn body(&self, slot: u32) -> Rect {
        let area = self.window(slot).area;
        let title = self.px(32);
        Rect::new(area.x, area.y + title, area.w, area.h - title)
    }

    /// Checks everything that must always be true, for the tests.
    pub fn check(&self) -> Result<(), &'static str> {
        fn must(ok: bool, what: &'static str) -> Result<(), &'static str> {
            if ok { Ok(()) } else { Err(what) }
        }
        must(
            self.screen_w >= SCREEN_MIN[0]
                && self.screen_h >= SCREEN_MIN[1]
                && self.screen_w <= SCREEN_MAX[0]
                && self.screen_h <= SCREEN_MAX[1],
            "the screen has an impossible size",
        )?;
        let look = &self.look;
        must(
            look.dark < 2
                && look.accent < ACCENTS.len() as u32
                && look.tint < TINTS.len() as u32
                && look.scale < SCALES.len() as u32,
            "the look is unknown",
        )?;
        must(
            Rect::new(0, 0, self.screen_w, self.screen_h).contains(self.pointer_x, self.pointer_y),
            "the pointer is off the screen",
        )?;
        must(self.count as usize <= WINDOWS, "too many windows")?;
        must(self.search_len as usize <= SEARCH, "the search is too long")?;
        must(self.facts.card_name_len as usize <= NAME, "the card's name is too long")?;

        prefs::check(self)?;

        let mut in_order = 0u32;
        // The front window that can have the keyboard, below the ones on top and among them.
        let mut front = [NONE; 2];
        let mut last_top = 0;
        let mut i = 0;
        while i < WINDOWS {
            let slot = self.order[i];
            if i < self.count as usize {
                must((slot as usize) < WINDOWS, "the order names an unknown window")?;
                must(in_order & 1 << slot == 0, "a window is in the order twice")?;
                must(self.window(slot).open != 0, "a closed window is in the order")?;
                in_order |= 1 << slot;
                let window = self.window(slot);
                must(window.top >= last_top && window.top < 2, "a window hides one on top")?;
                last_top = window.top;
                if self.shows(slot) && window.app.takes_keys() {
                    front[last_top as usize] = slot;
                }
            } else {
                must(slot == NONE, "there is something after the end of the order")?;
            }
            i += 1;
        }
        must(
            self.active == NONE || self.active == front[0] || self.active == front[1],
            "the active window is not the one in front",
        )?;

        let work = self.work();
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            let window = self.window(slot);
            if window.open != 0 {
                must(in_order & 1 << slot != 0, "an open window is missing from the order")?;
                must(window.id < self.next_id, "a window has a number from the future")?;
                must(
                    self.keep_reachable(window.app, window.free) == window.free,
                    "a window would come back out of reach",
                )?;
                // A second way of saying what `keep_reachable` promises.
                let title = Rect { h: self.px(32), ..window.area };
                let grip = Rect { w: title.w - 3 * self.px(46), ..title }.meet(&work);
                must(grip.w >= self.px(60) && grip.h == title.h, "a title bar is out of reach")?;
                must(
                    window.area.w <= work.w && window.area.h <= work.h,
                    "a window is larger than the screen",
                )?;
                match window.snap {
                    Snap::Free => must(
                        self.keep_reachable(window.app, window.area) == window.area,
                        "a window is out of reach",
                    )?,
                    snap => must(
                        window.area == self.snap_area(snap),
                        "a snapped window is in the wrong place",
                    )?,
                }
                must(
                    window.scroll >= 0 && window.scroll <= self.scroll_end(slot),
                    "a window is scrolled too far",
                )?;
            }
            slot += 1;
        }
        if self.drag.hold as u32 != Hold::None as u32 {
            must((self.drag.window as usize) < WINDOWS, "an unknown window is being dragged")?;
            must(self.shows(self.drag.window), "a hidden window is being dragged")?;
        }
        let items = match self.popup {
            Popup::Switcher => self.count,
            Popup::Menu => self.menu_count,
            Popup::Start => self.start_stops(),
            Popup::List => self.list_count(),
            Popup::Notes => self.notes_stops(),
            Popup::Bar => self.bar_stops(),
            Popup::None | Popup::Snip => u32::MAX,
        };
        must(self.choice == NONE || self.choice < items, "an unknown item is highlighted")?;
        must(self.menu_count as usize <= MENU, "the menu is too long")?;
        must(self.found_count as usize <= FOUND, "too many files were found")?;
        apps::screenshot::check(self)?;
        must(self.icon == NONE || self.icon < ICONS, "an unknown icon is selected")?;
        must(self.sent_count as usize <= SENT, "too many keys are waiting")?;
        self.check_shelves()?;
        self.notes.check()?;
        self.check_pictures()?;
        apps::check(self)
    }
}
