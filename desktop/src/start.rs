//! The start menu: pinned programs, all programs in groups, and the search.

use chos_shell::files::{Files, Id};

use crate::apps::{self, App, Group, ME};
use crate::geom::{Rect, limit, max, min};
use crate::jobs;
use crate::place::{finds, starts_word};
use crate::state::{NONE, Popup, Spot, State, Target};

/// Columns of pinned programs.
pub const COLUMNS: u32 = 5;
/// The most files that a search shows.
pub const FOUND: usize = 6;

impl State {
    pub fn open_start(&mut self) {
        self.cancel_drag();
        self.popup = Popup::Start;
        self.search_len = 0;
        self.found_count = 0;
        self.show_start(false);
    }

    /// Changes between the pinned programs and all of them.
    pub fn show_start(&mut self, all: bool) {
        self.start_all = all as u32;
        self.start_first = 0;
        self.choice = NONE;
        self.fill_start();
    }

    fn wanted(&self) -> &[u8] {
        &self.search[..self.search_len as usize]
    }

    /// Looks for what was typed, and highlights what Enter will open.
    pub fn search_changed(&mut self) {
        self.fill_start();
        self.search_files();
        self.start_first = 0;
        self.choice = if self.search_len > 0 && self.start_count() > 0 { 0 } else { NONE };
    }

    /// Makes the list of programs to show.
    fn fill_start(&mut self) {
        self.start_list.clear();
        let searching = self.search_len > 0;
        if !searching && self.start_all == 0 {
            self.start_list = self.start_pins;
            return;
        }
        // Names that start with what was typed come before all others.
        let mut pass = if searching { 0 } else { 1 };
        while pass < 2 {
            let mut i = 0;
            while i < apps::COUNT as usize {
                let app = App::SORTED[i];
                i += 1;
                if !app.is_built() {
                    continue;
                }
                let (name, wanted) = (app.name().bytes(), self.wanted());
                let fits = if pass == 0 {
                    name.len() >= wanted.len() && finds(&name[..wanted.len()], wanted)
                } else {
                    finds(name, wanted) || starts_word(app.words().bytes(), wanted)
                };
                if fits {
                    self.start_list.add(app);
                }
            }
            pass += 1;
        }
    }

    /// The app in one place of the start menu. `None` after the last.
    pub fn start_app(&self, place: u32) -> Option<App> {
        self.start_list.app(place)
    }

    /// The file or folder in one place of the search results, which come after the
    /// apps. [`Id::NONE`] if there is none.
    pub fn start_file(&self, place: u32) -> Id {
        let number = place.wrapping_sub(self.start_list.count);
        if number < self.found_count { self.found[number as usize] } else { Id::NONE }
    }

    /// How many programs and files it shows.
    pub fn start_count(&self) -> u32 {
        self.start_list.count + self.found_count
    }

    /// How many places the keyboard can go to: the two buttons come after the rest.
    pub fn start_stops(&self) -> u32 {
        self.start_count() + if self.search_len > 0 { 1 } else { 2 }
    }

    /// What is at one of these places.
    pub fn start_stop(&self, place: u32) -> Target {
        if place < self.start_count() {
            Target::new(Spot::StartItem, place)
        } else if place + 1 < self.start_stops() {
            Target::new(Spot::StartAll, 0)
        } else {
            Target::new(Spot::Power, 0)
        }
    }

    /// Looks for files with names that contain what was typed. Called when the search
    /// changes and when the files do, so that drawing does not need to look again.
    pub fn search_files(&mut self) {
        self.found_count = 0;
        let off = !self.apps.jobs.is_on(jobs::SEARCH) || self.habits.hide_files != 0;
        if off || self.search_len == 0 || !matches!(self.popup, Popup::Start) {
            return;
        }
        let files: &Files = &self.apps.files;
        let mut at = Id::TOP;
        while at.exists() && (self.found_count as usize) < FOUND {
            let name = files.name(at);
            if !name.is_empty() && finds(name, &self.search[..self.search_len as usize]) {
                self.found[self.found_count as usize] = at;
                self.found_count += 1;
            }
            at = match files.walk(ME, Id::TOP, at, true) {
                Ok(next) => next,
                // A folder that is closed to us. There is more after it.
                Err(_) => files.walk(ME, Id::TOP, at, false).unwrap_or(Id::NONE),
            };
        }
    }

    /// Keeps the highlight and the scrolling of the start menu on something that is
    /// there, after the files changed.
    pub fn settle_start(&mut self) {
        if matches!(self.popup, Popup::Start) {
            if self.choice != NONE && self.choice >= self.start_stops() {
                self.choice = NONE;
            }
            self.scroll_start(0);
        }
    }

    // ---- Where things are ----

    /// True if the programs stand next to each other with large icons.
    pub fn start_tiles(&self) -> bool {
        self.search_len == 0 && self.start_all == 0
    }

    pub fn start_columns(&self) -> u32 {
        if self.start_tiles() { COLUMNS } else { 1 }
    }

    fn start_step(&self) -> i32 {
        self.px(if self.start_tiles() { 96 } else { 40 })
    }

    /// The group whose name stands above this place, if one does.
    pub fn start_group(&self, place: u32) -> Option<Group> {
        if self.start_all == 0 || self.search_len > 0 {
            return None;
        }
        let group = self.start_app(place)?.group();
        let same = match self.start_app(place.wrapping_sub(1)) {
            Some(before) => before.group() as u32 == group as u32,
            None => false,
        };
        if same { None } else { Some(group) }
    }

    /// The line that a place is on, counting the names of the groups.
    fn start_line(&self, place: u32) -> u32 {
        let mut line = place / self.start_columns();
        if self.start_all != 0 && self.search_len == 0 {
            let mut i = 0;
            while i <= place {
                line += self.start_group(i).is_some() as u32;
                i += 1;
            }
        }
        line
    }

    fn start_lines(&self) -> u32 {
        let count = self.start_count();
        if count == 0 { 0 } else { self.start_line(count - 1) + 1 }
    }

    /// Scrolls just far enough to show the highlighted item.
    pub fn show_choice(&mut self) {
        if self.choice < self.start_count() {
            let line = self.start_line(self.choice) as i32;
            // The name of its group should be seen as well.
            let top = line - self.start_group(self.choice).is_some() as i32;
            let first = max(self.start_first as i32, line + 1 - self.start_rows() as i32);
            self.start_first = min(first, top) as u32;
        }
    }

    /// Scrolls by some lines.
    pub fn scroll_start(&mut self, lines: i32) {
        let end = max(self.start_lines() as i32 - self.start_rows() as i32, 0);
        self.start_first = limit(self.start_first as i32 + lines, 0, end) as u32;
    }

    /// Where the apps and the results are shown.
    pub fn start_space(&self) -> Rect {
        let panel = self.start_panel();
        let top = panel.y + self.px(60 + 44);
        let pad = self.px(20);
        let h = max(self.start_foot().y - self.px(4) - top, 0);
        Rect::new(panel.x + pad, top, panel.w - 2 * pad, h)
    }

    /// How many lines can be seen at once.
    pub fn start_rows(&self) -> u32 {
        max(self.start_space().h / self.start_step(), 1) as u32
    }

    /// The mark beside the programs that shows how far they are scrolled. Empty if all fit.
    pub fn start_mark(&self) -> Rect {
        let (all, shown) = (self.start_lines() as i32, self.start_rows() as i32);
        let space = self.start_space();
        if all <= shown {
            return Rect::default();
        }
        let w = self.px(3);
        let y = space.y + space.h * self.start_first as i32 / all;
        Rect::new(self.start_panel().right() - self.px(6) - w, y, w, space.h * shown / all)
    }

    pub fn start_panel(&self) -> Rect {
        let work = self.work();
        let w = min(self.px(540), work.w - self.px(16));
        let h = min(self.px(60 + 44 + 4 + 64 + 292), work.h - self.px(24));
        Rect::new((work.w - w) / 2, work.bottom() - self.px(12) - h, w, h)
    }

    pub fn start_search(&self) -> Rect {
        let panel = self.start_panel();
        let pad = self.px(24);
        Rect::new(panel.x + pad, panel.y + pad, panel.w - 2 * pad, self.px(36))
    }

    /// The line under the search that says what is shown.
    pub fn start_heading(&self) -> Rect {
        let search = self.start_search();
        Rect::new(search.x, search.bottom() + self.px(12), search.w, self.px(28))
    }

    /// The button that shows all programs. Empty during a search.
    pub fn start_toggle(&self) -> Rect {
        let heading = self.start_heading();
        if self.search_len > 0 {
            return Rect::default();
        }
        let w = self.px(132);
        Rect { x: heading.right() - w, w, ..heading }
    }

    fn start_row(&self, line: i32) -> Rect {
        let space = self.start_space();
        let at = line - self.start_first as i32;
        if at < 0 || at >= self.start_rows() as i32 {
            return Rect::default();
        }
        let h = self.start_step();
        Rect::new(space.x, space.y + at * h, space.w, h)
    }

    /// Empty if the item has been scrolled out of sight.
    pub fn start_item(&self, place: u32) -> Rect {
        let columns = self.start_columns();
        let row = self.start_row(self.start_line(place) as i32);
        if row.w == 0 {
            return row;
        }
        let w = row.w / columns as i32;
        let x = row.x + (place % columns) as i32 * w;
        Rect { x, w, ..row }.inset(self.px(2))
    }

    /// Where the name of the group above a place goes. Empty if it is out of sight.
    pub fn start_group_row(&self, place: u32) -> Rect {
        self.start_row(self.start_line(place) as i32 - 1)
    }

    /// The strip at the bottom of the start menu.
    pub fn start_foot(&self) -> Rect {
        let panel = self.start_panel();
        let h = self.px(64);
        Rect::new(panel.x, panel.bottom() - h, panel.w, h)
    }

    pub fn power(&self) -> Rect {
        let foot = self.start_foot();
        let (w, h) = (self.px(122), self.px(40));
        Rect::new(foot.right() - self.px(20) - w, foot.y + (foot.h - h) / 2, w, h)
    }
}
