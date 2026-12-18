//! Messages to the owner. A short answer to something just done is a [`State::notice`]. News
//! from a program is a notification ([`State::notify`]): it shows up above the taskbar for a
//! while, and stays in a list that opens from the clock.

use chos_shell::text::Text;

use crate::apps::App;
use crate::geom::{Rect, limit, max, min};
use crate::jobs;
use crate::state::{NONE, Popup, Spot, State, Target};

/// The most that are kept. The oldest goes first.
pub const NOTES: usize = 16;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Note {
    pub app: App,
    /// When it came, as in [`State::minutes`].
    pub minutes: u32,
    pub title: Text<64>,
    pub text: Text<120>,
}

/// The oldest comes first. All zero bytes means that there are none.
#[repr(C)]
pub struct Notes {
    list: [Note; NOTES],
    pub count: u32,
    /// How many came since the list was last open.
    pub unread: u32,
}

impl Notes {
    /// The newest is number 0.
    pub fn get(&self, number: u32) -> Option<&Note> {
        if number < self.count {
            Some(&self.list[(self.count - 1 - number) as usize])
        } else {
            None
        }
    }

    fn remove(&mut self, number: u32) {
        if number < self.count {
            let mut at = (self.count - 1 - number) as usize;
            self.count -= 1;
            // The newest ones are the unread ones.
            self.unread -= (number < self.unread) as u32;
            while at < self.count as usize {
                self.list[at] = self.list[at + 1];
                at += 1;
            }
        }
    }

    pub fn check(&self) -> Result<(), &'static str> {
        if self.count as usize > NOTES || self.unread > self.count {
            return Err("too many notifications");
        }
        Ok(())
    }
}

/// The height of a notification at 100%: its title, and three lines that hold the longest text.
const NOTE_H: i32 = 92;

impl State {
    /// Shows a short message for a while.
    pub fn notice(&mut self, text: &[u8]) {
        self.notice.set(text);
        self.notice_title.clear();
        self.notice_app = 0;
        self.notice_ms = self.ms;
    }

    /// Adds a notification from a program, and shows it unless the owner wants quiet.
    pub fn notify(&mut self, app: App, title: &[u8], text: &[u8]) {
        if !self.apps.jobs.is_on(jobs::NOTIFICATIONS) {
            // Not in the list then, but nobody should miss it without knowing.
            return self.notice(b"A message was not shown: the service notifications is stopped.");
        }
        if self.notes.count as usize == NOTES {
            self.notes.remove(NOTES as u32 - 1);
        }
        let minutes = self.minutes;
        let note = &mut self.notes.list[self.notes.count as usize];
        note.app = app;
        note.minutes = minutes;
        note.title.set(title);
        note.text.set(text);
        self.notes.count += 1;
        self.notes.unread += 1;
        if self.habits.quiet == 0 {
            self.notice(text);
            self.notice_title.set(title);
            self.notice_app = app as u32 + 1;
        }
        self.changed = 1;
    }

    /// How long the message above the taskbar stays, in milliseconds.
    pub fn notice_time(&self) -> u32 {
        if self.notice_app != 0 { self.habits.toast_seconds * 1000 } else { 5000 }
    }

    pub fn hide_notice(&mut self) {
        self.notice.clear();
        self.notice_title.clear();
        self.notice_app = 0;
    }

    /// Where that message is. Empty if there is none.
    pub fn toast(&self) -> Rect {
        if self.notice.is_empty() {
            return Rect::default();
        }
        let work = self.work();
        let pad = self.px(16);
        if self.notice_app != 0 {
            let w = min(self.px(340), work.w - 2 * pad);
            let h = self.px(NOTE_H);
            return Rect::new(work.right() - pad - w, work.bottom() - pad - h, w, h);
        }
        let wide = self.metrics.width(self.scale(), self.notice.bytes()) + 2 * pad;
        let (w, h) = (min(wide, work.w - 2 * pad), self.px(44));
        Rect::new(work.right() - pad - w, work.bottom() - pad - h, w, h)
    }

    // ---- The list ----

    pub fn toggle_notes(&mut self) {
        if matches!(self.popup, Popup::Notes) {
            self.popup = Popup::None;
            return;
        }
        self.cancel_drag();
        self.popup = Popup::Notes;
        self.choice = NONE;
        self.list_first = 0;
        self.notes.unread = 0;
        self.hide_notice();
    }

    pub fn clear_notes(&mut self) {
        self.notes.count = 0;
        self.notes.unread = 0;
        self.list_first = 0;
        self.choice = NONE;
    }

    /// Opens the program that a notification is from, and takes it off the list.
    pub fn open_note(&mut self, number: u32) {
        if let Some(note) = self.notes.get(number) {
            let app = note.app;
            self.notes.remove(number);
            self.open(app);
        }
    }

    /// The places the keyboard can go to: the notifications, the button that clears them, and
    /// the switch.
    pub fn notes_stops(&self) -> u32 {
        if self.notes.count > 0 { self.notes.count + 2 } else { 1 }
    }

    pub fn notes_stop(&self, place: u32) -> Target {
        if place < self.notes.count {
            Target::new(Spot::Note, place)
        } else if place + 1 < self.notes_stops() {
            Target::new(Spot::NotesClear, 0)
        } else {
            Target::new(Spot::NotesQuiet, 0)
        }
    }

    pub fn notes_panel(&self) -> Rect {
        let work = self.work();
        let w = min(self.px(380), work.w - self.px(16));
        let h = min(self.px(480), work.h - self.px(24));
        Rect::new(work.right() - self.px(12) - w, work.bottom() - self.px(12) - h, w, h)
    }

    /// The line with the date.
    pub fn notes_date(&self) -> Rect {
        let panel = self.notes_panel();
        let pad = self.px(20);
        Rect::new(panel.x + pad, panel.y + self.px(14), panel.w - 2 * pad, self.px(30))
    }

    /// The line above the list.
    pub fn notes_heading(&self) -> Rect {
        let date = self.notes_date();
        Rect { y: date.bottom() + self.px(8), h: self.px(28), ..date }
    }

    /// Empty if there is nothing to clear.
    pub fn notes_clear(&self) -> Rect {
        let heading = self.notes_heading();
        let w = if self.notes.count > 0 { self.px(84) } else { 0 };
        Rect { x: heading.right() - w, w, ..heading }
    }

    /// The line with the switch at the bottom.
    pub fn notes_quiet(&self) -> Rect {
        let panel = self.notes_panel();
        let h = self.px(52);
        Rect::new(panel.x, panel.bottom() - h, panel.w, h)
    }

    pub fn notes_space(&self) -> Rect {
        let (heading, foot) = (self.notes_heading(), self.notes_quiet());
        let top = heading.bottom() + self.px(6);
        let pad = self.px(12);
        Rect::new(foot.x + pad, top, foot.w - 2 * pad, max(foot.y - top, 0))
    }

    fn notes_rows(&self) -> i32 {
        max(self.notes_space().h / self.px(NOTE_H), 1)
    }

    /// Empty if it has been scrolled out of sight.
    pub fn note_row(&self, number: u32) -> Rect {
        let (space, h) = (self.notes_space(), self.px(NOTE_H));
        let row = number as i32 - self.list_first as i32;
        if row < 0 || row >= self.notes_rows() {
            return Rect::default();
        }
        Rect::new(space.x, space.y + row * h, space.w, h).inset(self.px(3))
    }

    pub fn scroll_notes(&mut self, rows: i32) {
        let end = max(self.notes.count as i32 - self.notes_rows(), 0);
        self.list_first = limit(self.list_first as i32 + rows, 0, end) as u32;
    }

    pub fn show_note(&mut self) {
        if self.choice < self.notes.count {
            let row = self.choice as i32;
            let first = max(self.list_first as i32, row + 1 - self.notes_rows());
            self.list_first = min(first, row) as u32;
        }
    }
}
