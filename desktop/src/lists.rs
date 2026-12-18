//! A list that opens from something to choose from it: the choices of a drop-down, or the
//! programs that have no room on the taskbar.

use crate::apps::{self, App};
use crate::control::Label;
use crate::geom::{Rect, limit, max, min};
use crate::state::{NONE, Popup, Spot, State, Target};

/// The height of one choice, at 100%.
const ROW: i32 = 34;
/// The most that can be seen at once.
const SEEN: i32 = 9;

impl State {
    /// Opens the list of a drop-down at `area`. `now` is the choice in use.
    pub fn open_list(&mut self, from: Target, area: Rect, now: i32) {
        self.cancel_drag();
        self.popup = Popup::List;
        self.menu_for = from;
        self.list_from = area;
        self.list_first = 0;
        self.list_now = if now < 0 { NONE } else { now as u32 };
        self.choice = self.list_now;
        if self.list_count() == 0 {
            self.popup = Popup::None;
        } else if self.choice != NONE && self.choice >= self.list_count() {
            self.choice = NONE;
            self.list_now = NONE;
        }
        self.show_list_choice();
    }

    pub fn list_count(&self) -> u32 {
        match self.menu_for.spot {
            Spot::Part => apps::options(self, &self.menu_for),
            Spot::Overflow => self.bar_apps.count - self.bar_shown(),
            _ => 0,
        }
    }

    /// The program in one place, if the list is about programs.
    pub fn list_app(&self, number: u32) -> Option<App> {
        match self.menu_for.spot {
            Spot::Overflow => self.bar_apps.app(self.bar_shown() + number),
            _ => None,
        }
    }

    pub fn list_text(&self, number: u32, out: &mut Label) {
        match self.list_app(number) {
            Some(app) => out.add(app.name().bytes()),
            None => apps::option(self, &self.menu_for, number, out),
        }
    }

    fn list_rows(&self) -> i32 {
        let room = (self.work().h - self.px(16)) / self.px(ROW);
        limit(self.list_count() as i32, 1, max(min(SEEN, room), 1))
    }

    /// Below what it belongs to if there is room, and above it if not.
    pub fn list_panel(&self) -> Rect {
        let from = self.list_from;
        let pad = self.px(4);
        let w = min(max(from.w, self.px(200)), self.screen_w);
        let h = self.list_rows() * self.px(ROW) + 2 * pad;
        let below = from.bottom() + pad;
        let y = if below + h <= self.work().bottom() { below } else { from.y - pad - h };
        let x = limit(from.x, 0, self.screen_w - w);
        Rect::new(x, limit(y, 0, max(self.screen_h - h, 0)), w, h)
    }

    /// Empty if it has been scrolled out of sight.
    pub fn list_row(&self, number: u32) -> Rect {
        let row = number as i32 - self.list_first as i32;
        if row < 0 || row >= self.list_rows() {
            return Rect::default();
        }
        let (panel, pad, h) = (self.list_panel(), self.px(4), self.px(ROW));
        Rect::new(panel.x + pad, panel.y + pad + row * h, panel.w - 2 * pad, h)
    }

    pub fn scroll_list(&mut self, rows: i32) {
        let end = self.list_count() as i32 - self.list_rows();
        self.list_first = limit(self.list_first as i32 + rows, 0, max(end, 0)) as u32;
    }

    pub fn show_list_choice(&mut self) {
        if self.choice != NONE {
            let row = self.choice as i32;
            let first = max(self.list_first as i32, row + 1 - self.list_rows());
            self.list_first = min(first, row) as u32;
        }
    }

    /// Takes one of the choices.
    pub fn choose(&mut self, number: u32) {
        let from = self.menu_for;
        self.popup = Popup::None;
        if let Some(app) = self.list_app(number) {
            self.press_task(app);
        } else if matches!(from.spot, Spot::Part) {
            apps::set(self, from.index, from.edges, number as i32);
        }
    }
}
