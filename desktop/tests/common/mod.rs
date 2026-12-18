//! A desktop with hands: short ways to do what a person would do.
#![allow(dead_code)] // Each test file uses a part of this.

pub mod screen;
pub mod script;

use std::alloc::{Layout, alloc_zeroed};
use std::ops::{Deref, DerefMut};

use chos_desktop::apps::{self, App, ME};
use chos_desktop::control::{Piece, Widget};
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::font::{self, Font};
use chos_desktop::geom::Rect;
use chos_desktop::layout::layout;
use chos_desktop::list::List;
use chos_desktop::state::{NONE, Popup, Spot, State};
use chos_shell::files::Id;
pub use script::Hand;

/// Memory too large for the stack, all zero bytes.
pub fn zeroed<T>() -> Box<T> {
    // SAFETY: only used for `State` and `List`, for which zero bytes are valid.
    unsafe { Box::from_raw(alloc_zeroed(Layout::new::<T>()).cast()) }
}

/// 18 December 2026, 05:10:52 UTC.
pub const NOW: i32 = 1_797_570_652;

pub struct Desk {
    state: Box<State>,
    list: Box<List>,
    ms: u32,
    /// How many seconds the clock went on. It stands still unless a test wants otherwise.
    ahead: i32,
}

impl Deref for Desk {
    type Target = State;
    fn deref(&self) -> &State {
        &self.state
    }
}

impl DerefMut for Desk {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

pub fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.w / 2, r.y + r.h / 2)
}

impl Desk {
    pub fn new(width: i32, height: i32) -> Desk {
        let mut desk = Desk { state: zeroed(), list: zeroed(), ms: 0, ahead: 0 };
        desk.state.start(width, height, &Font::new(font::file()));
        desk.state.check().unwrap();
        desk
    }

    pub fn send(&mut self, event: Event) {
        screen::event(&mut self.state, &mut self.list, &event);
        self.state.check().unwrap_or_else(|e| panic!("after {event:?}: {e}"));
    }

    pub fn wait(&mut self, ms: u32) {
        self.ms += ms;
        let now = NOW + self.ahead;
        self.send(Event::new(Kind::Tick, self.ms, now, 60));
    }

    /// Lets seconds go by, also on the clock.
    pub fn later(&mut self, seconds: u32) {
        for _ in 0..seconds {
            self.ahead += 1;
            self.wait(1000);
        }
    }

    /// As after a few days of sleep.
    pub fn days_later(&mut self, days: i32) {
        self.ahead += days * 86_400;
        self.later(5);
    }

    /// The clock jumps ahead, as after a short sleep.
    pub fn minutes_later(&mut self, minutes: i32) {
        self.ahead += minutes * 60;
        self.later(2);
    }

    /// Lets the services start, which takes a few moments after the power goes on.
    pub fn start_services(&mut self) {
        for _ in 0..200 {
            self.wait(10);
        }
        assert!(!self.state.apps.jobs.is_starting());
    }

    /// Saves a picture of the screen, if somebody asked for that.
    pub fn capture(&mut self) {
        self.send(Event::new(Kind::Captured, 0, 0, 0));
    }

    pub fn go(&mut self, (x, y): (i32, i32)) {
        self.send(Event::new(Kind::Move, 0, x, y));
    }

    pub fn down(&mut self) {
        self.send(Event::new(Kind::Down, 0, self.pointer_x, self.pointer_y));
    }

    pub fn up(&mut self) {
        self.send(Event::new(Kind::Up, 0, self.pointer_x, self.pointer_y));
    }

    /// Clicks, and waits long enough that the next click is not a double one.
    pub fn click(&mut self, at: (i32, i32)) {
        self.go(at);
        self.down();
        self.up();
        self.wait(600);
    }

    pub fn double_click(&mut self, at: (i32, i32)) {
        self.go(at);
        for _ in 0..2 {
            self.down();
            self.up();
            self.wait(100);
        }
        self.wait(600);
    }

    pub fn right_click(&mut self, at: (i32, i32)) {
        self.go(at);
        for kind in [Kind::Down, Kind::Up] {
            self.send(Event::new(kind, 1, at.0, at.1));
        }
        self.wait(600);
    }

    /// Presses at one place, moves to another in steps, and lets go.
    pub fn drag(&mut self, from: (i32, i32), to: (i32, i32)) {
        self.go(from);
        self.down();
        for i in 1..=8 {
            self.go((from.0 + (to.0 - from.0) * i / 8, from.1 + (to.1 - from.1) * i / 8));
        }
        self.up();
        self.wait(600);
    }

    pub fn hold(&mut self, code: u32) {
        self.send(Event::new(Kind::KeyDown, code, 0, 0));
    }

    pub fn release(&mut self, code: u32) {
        self.send(Event::new(Kind::KeyUp, code, 0, 0));
    }

    pub fn key(&mut self, code: u32) {
        self.hold(code);
        self.release(code);
    }

    /// A key together with one that is held down, such as Alt.
    pub fn with(&mut self, held: u32, code: u32) {
        self.hold(held);
        self.key(code);
        self.release(held);
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.send(Event::new(Kind::Char, c as u32, 0, 0));
        }
    }

    pub fn wheel(&mut self, notches: i32) {
        self.send(Event::new(Kind::Wheel, 0, 0, notches * 120));
    }

    /// Opens an app and returns its window.
    pub fn open_app(&mut self, app: App) -> u32 {
        self.state.open(app);
        self.go((self.pointer_x, self.pointer_y));
        // Some never get the keyboard, so they are not the one in use.
        let its = |&slot: &u32| slot != NONE && self.window(slot).app == app;
        if app.takes_keys() { self.active } else { *self.order.iter().rfind(|s| its(s)).unwrap() }
    }

    /// The middle of a window's title bar.
    pub fn grip(&self, slot: u32) -> (i32, i32) {
        centre(self.title(slot))
    }

    /// The same, but not on one of its buttons in a small window.
    pub fn title_middle(&self, slot: u32) -> (i32, i32) {
        let title = self.title(slot);
        (title.x + (self.title_button(slot, 2).x - title.x) / 2, title.y + title.h / 2)
    }

    pub fn area(&self, slot: u32) -> Rect {
        self.window(slot).area
    }

    /// Presses a title bar button: 0 is close, 1 maximise, 2 minimise.
    pub fn title_click(&mut self, slot: u32, button: i32) {
        self.click(centre(self.title_button(slot, button)));
    }

    /// Clicks an app's button on the taskbar.
    pub fn task_click(&mut self, app: App) {
        self.click(centre(self.task_button(app)));
    }

    /// The middle of the first part of this kind in the window in use.
    pub fn look_for(&self, kind: Widget) -> (i32, i32) {
        let body = self.body(self.active);
        for y in (body.y..body.bottom()).step_by(4) {
            for x in (body.x..body.right()).step_by(4) {
                let part = apps::part_at(&self.state, self.active, x, y);
                if part.widget == kind {
                    return centre(part.area);
                }
            }
        }
        panic!("there is no {kind:?}");
    }

    /// What the screen shows now.
    pub fn look_at(&mut self) -> &List {
        layout(&self.state, &Font::new(font::file()), &mut self.list);
        assert_eq!(self.list.lost, 0);
        &self.list
    }

    /// The last picture from [`Desk::look_at`], for tests that try out changes in it.
    pub fn list(&mut self) -> &mut List {
        &mut self.list
    }

    /// The colours on the screen, without the pointer if a picture of it was asked for.
    pub fn colours_shown(&mut self) -> Vec<u32> {
        self.look_at();
        screen::colour(&self.list, &self.state.pixels)
    }

    /// True if these words are somewhere on the screen.
    pub fn sees(&mut self, words: &str) -> bool {
        script::sees(self.look_at(), words)
    }

    /// Uses the mouse on the words, wherever they are.
    pub fn on(&mut self, hand: Hand, words: &str) {
        let place = script::find(self.look_at(), words).unwrap();
        for event in script::mouse(hand, place) {
            self.send(event);
        }
        self.wait(600);
    }

    /// Goes on with the Tab key until the keyboard is on a part of this kind that shows these
    /// words.
    #[track_caller]
    pub fn tab_to(&mut self, kind: Widget, words: &str) {
        for _ in 0..40 {
            self.key(key::TAB);
            let part = apps::focused(&self.state, self.state.active);
            if part.widget == kind {
                let places = script::all(self.look_at(), words);
                if words.is_empty() || places.iter().any(|&(x, y)| part.area.contains(x, y)) {
                    return;
                }
            }
        }
        panic!("the Tab key does not come to {words:?}");
    }

    pub fn press(&mut self, words: &str) {
        self.on(Hand::Click, words);
    }

    pub fn enter(&mut self, text: &str) {
        self.type_text(text);
        self.key(key::ENTER);
        // Long commands go on while time passes.
        for _ in 0..200 {
            self.wait(10);
        }
    }

    /// What is in a file, by its full path.
    pub fn file(&self, path: &str) -> Option<Vec<u8>> {
        let files = &self.state.apps.files;
        let id = files.find(ME, Id::TOP, path.as_bytes()).ok()?;
        let mut bytes = vec![0; files.info(id).unwrap().size as usize];
        let len = files.read(ME, id, 0, &mut bytes).unwrap();
        assert_eq!(len, bytes.len());
        Some(bytes)
    }

    pub fn shows_popup(&self, popup: Popup) -> bool {
        self.popup == popup
    }

    pub fn spot(&self) -> Spot {
        self.hit(self.pointer_x, self.pointer_y).spot
    }
}

/// The whole screen in words.
pub fn tell(d: &Desk) -> String {
    let mut all = Vec::new();
    loop {
        let mut piece = Piece::after(all.len());
        let counts = d.describe_piece(&mut piece);
        all.extend_from_slice(piece.text.bytes());
        if all.len() >= piece.total {
            let all = String::from_utf8(all).unwrap();
            assert_eq!(counts.nameless, 0, "something has no name:\n{all}");
            assert_eq!(counts.parts as usize, all.lines().count());
            assert!(!all.contains(": ,") && !all.contains(": \n"), "an empty name:\n{all}");
            return all;
        }
    }
}

/// The programs that are ready. Nobody can see the others.
pub fn built() -> Vec<App> {
    App::ALL.into_iter().filter(|app| app.is_built()).collect()
}

pub const ALT: u32 = key::ALT;
