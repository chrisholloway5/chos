//! Opening, closing, stacking and moving windows.

use crate::apps::{self, App};
use crate::geom::{Rect, SCALES, limit, max, min};
use crate::state::{
    BOTTOM, Drag, Hold, LEFT, NONE, Popup, RIGHT, Snap, Spot, State, TOP, Target, WINDOWS, Window,
};

impl State {
    /// Opens an app. Comes back to its window instead if it only has one.
    pub fn open(&mut self, app: App) {
        self.popup = Popup::None;
        if app.single() && self.windows_of(app) > 0 {
            self.focus_app(app);
        } else if self.open_window(app) == NONE {
            // There is no room for another, so show one that is already there.
            self.focus_app(app);
        }
    }

    /// Opens a new window and returns its place, or [`NONE`] if there are too many.
    pub fn open_window(&mut self, app: App) -> u32 {
        let mut slot = 0;
        while slot < WINDOWS && self.windows[slot].open != 0 {
            slot += 1;
        }
        if slot == WINDOWS {
            self.notice(b"Twelve windows is the most. Close one first.");
            return NONE;
        }
        let work = self.work();
        let [w, h] = app.size();
        let (w, h) = (min(self.px(w), work.w), min(self.px(h), work.h));
        // Each new window sits a little lower, so it does not hide the last one.
        let step = self.px(28) * (self.count as i32 % 6) - self.px(40);
        let wanted = work.middle(w, h).moved(step, step);
        let area =
            Rect { x: limit(wanted.x, 0, work.w - w), y: limit(wanted.y, 0, work.h - h), ..wanted };
        let area = self.keep_reachable(app, area);
        let slot = slot as u32;
        let (id, snap) = (self.next_id, Snap::Free);
        self.next_id += 1;
        *self.window_mut(slot) =
            Window { open: 1, id, app, minimised: 0, snap, area, free: area, scroll: 0 };
        self.order[self.count as usize] = slot;
        self.count += 1;
        self.active = slot;
        self.icon = NONE;
        apps::start(self, slot);
        self.settle_scroll(slot);
        slot
    }

    /// The window with this number in the task list, or [`NONE`].
    pub fn window_with(&self, id: u32) -> u32 {
        let mut slot = 0;
        while slot < WINDOWS {
            if self.windows[slot].open != 0 && self.windows[slot].id == id {
                return slot as u32;
            }
            slot += 1;
        }
        NONE
    }

    /// Closes a window, or lets it ask first what to do with unsaved work.
    pub fn ask_close(&mut self, slot: u32) {
        if self.window(slot).open != 0 && apps::may_close(self, slot) {
            self.close(slot);
        }
    }

    /// Shuts down. If there is unsaved work, asks about that first. Called again
    /// after each answer.
    pub fn leave(&mut self) {
        self.leaving = 1;
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            if self.window(slot).open != 0 && apps::is_unsaved(self, slot) {
                self.focus(slot);
                apps::may_close(self, slot);
                return;
            }
            slot += 1;
        }
        self.quit = 1;
    }

    /// Closes a window at once. What was not saved is lost.
    pub fn close(&mut self, slot: u32) {
        if self.window(slot).open == 0 {
            return;
        }
        self.window_mut(slot).open = 0;
        self.put_away &= !(1 << slot);
        self.take_from_order(slot);
        self.count -= 1;
        self.order[self.count as usize] = NONE;
        self.let_go(slot);
        if matches!(self.popup, Popup::Menu)
            && matches!(self.menu_for.spot, Spot::Body | Spot::Title)
            && self.menu_for.index == slot
        {
            self.popup = Popup::None;
        }
        if matches!(self.popup, Popup::Switcher) {
            // The list just became shorter.
            self.popup = Popup::None;
        }
        self.focus_top();
    }

    /// Takes a window out of the order and closes the gap. The last place is then
    /// free.
    fn take_from_order(&mut self, slot: u32) {
        let (mut from, mut to) = (0, 0);
        while from < self.count as usize {
            let other = self.order[from];
            if other != slot {
                self.order[to] = other;
                to += 1;
            }
            from += 1;
        }
    }

    /// Forgets a drag of this window.
    fn let_go(&mut self, slot: u32) {
        if self.drag.window == slot {
            self.drag.hold = Hold::None;
            self.drag.preview = Snap::Free;
        }
    }

    /// Brings a window to the front and gives it the keyboard.
    pub fn focus(&mut self, slot: u32) {
        if self.window(slot).open == 0 {
            return;
        }
        self.window_mut(slot).minimised = 0;
        self.put_away &= !(1 << slot);
        self.take_from_order(slot);
        self.order[self.count as usize - 1] = slot;
        self.active = slot;
        self.icon = NONE;
    }

    /// Gives the keyboard to the front window, if there is one.
    pub fn focus_top(&mut self) {
        self.active = NONE;
        let mut i = self.count as usize;
        while i > 0 {
            i -= 1;
            if self.shows(self.order[i]) {
                self.active = self.order[i];
                return;
            }
        }
    }

    /// The front or back window of an app, or [`NONE`].
    fn find_window(&self, app: App, from_front: bool) -> u32 {
        let mut i = 0;
        while i < self.count {
            let at = if from_front { self.count - 1 - i } else { i };
            let slot = self.order[at as usize];
            if self.window(slot).app as u32 == app as u32 {
                return slot;
            }
            i += 1;
        }
        NONE
    }

    fn focus_app(&mut self, app: App) {
        let slot = self.find_window(app, true);
        if slot != NONE {
            self.focus(slot);
        }
    }

    /// What a click on a taskbar button does.
    pub fn press_task(&mut self, app: App) {
        let count = self.windows_of(app);
        let in_front = self.active != NONE && self.window(self.active).app as u32 == app as u32;
        if count == 0 {
            self.open(app);
        } else if !in_front {
            self.focus_app(app);
        } else if count == 1 {
            self.minimise(self.active);
        } else {
            // Go through all its windows, one click at a time.
            let back = self.find_window(app, false);
            self.focus(back);
        }
    }

    pub fn close_app(&mut self, app: App) {
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            if self.window(slot).app as u32 == app as u32 {
                self.ask_close(slot);
            }
            slot += 1;
        }
    }

    pub fn minimise(&mut self, slot: u32) {
        if self.window(slot).open != 0 {
            self.window_mut(slot).minimised = 1;
            self.let_go(slot);
            self.focus_top();
        }
    }

    /// Puts every window away, or brings back the ones it put away before.
    pub fn show_desktop(&mut self) {
        let mut shown = 0u32;
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            if self.shows(slot) {
                shown |= 1 << slot;
            }
            slot += 1;
        }
        let bring_back = shown == 0;
        let changing = if bring_back { self.put_away } else { shown };
        let mut slot = 0;
        while slot < WINDOWS as u32 {
            if changing & 1 << slot != 0 {
                self.window_mut(slot).minimised = !bring_back as u32;
                self.let_go(slot);
            }
            slot += 1;
        }
        self.put_away = if bring_back { 0 } else { shown };
        self.focus_top();
    }

    pub fn snap(&mut self, slot: u32, snap: Snap) {
        if self.window(slot).open == 0 {
            return;
        }
        let area = if snap as u32 == Snap::Free as u32 {
            self.window(slot).free
        } else {
            self.snap_area(snap)
        };
        let window = self.window_mut(slot);
        if window.snap as u32 == Snap::Free as u32 {
            window.free = window.area;
        }
        window.snap = snap;
        window.area = area;
        self.settle();
    }

    pub fn toggle_full(&mut self, slot: u32) {
        let full = self.window(slot).snap as u32 == Snap::Full as u32;
        self.snap(slot, if full { Snap::Free } else { Snap::Full });
    }

    /// Shows everything at another size. Windows grow or shrink with their
    /// contents.
    pub fn set_scale(&mut self, step: u32) {
        let old = self.scale().percent();
        self.look.scale = step;
        let new = SCALES[step as usize];
        let grow = |r: Rect| Rect { w: r.w * new / old, h: r.h * new / old, ..r };
        let mut slot = 0;
        while slot < WINDOWS {
            let window = &mut self.windows[slot];
            window.area = grow(window.area);
            window.free = grow(window.free);
            window.scroll = window.scroll * new / old;
            slot += 1;
        }
        self.gather();
    }

    /// Scrolls just far enough to show `part` of what is in a window's view.
    pub fn scroll_to(&mut self, slot: u32, part: Rect) {
        let shown = apps::view(self, slot).h;
        let window = self.window_mut(slot);
        window.scroll = min(max(window.scroll, part.bottom() - shown), part.y);
        self.settle_scroll(slot);
    }

    /// Scrolls the start menu just far enough to show the highlighted item.
    pub fn show_choice(&mut self) {
        if self.choice != NONE {
            let row = self.choice / self.start_columns();
            self.start_first = min(
                max(self.start_first as i32, row as i32 + 1 - self.start_rows() as i32),
                row as i32,
            ) as u32;
        }
    }

    /// Scrolls the start menu by some rows.
    pub fn scroll_start(&mut self, rows: i32) {
        let all = self.start_count().div_ceil(self.start_columns());
        let end = all as i32 - self.start_rows() as i32;
        self.start_first = limit(self.start_first as i32 + rows, 0, end) as u32;
    }

    // ---- Dragging ----

    pub fn begin_drag(&mut self, hold: Hold, target: &Target) {
        let window = *self.window(target.index);
        self.drag = Drag {
            hold,
            window: target.index,
            edges: target.edges,
            moving: 0,
            from_x: self.pointer_x,
            from_y: self.pointer_y,
            start: window.area,
            start_snap: window.snap,
            start_scroll: window.scroll,
            preview: Snap::Free,
        };
    }

    /// Where a window would go if it were let go at this place.
    fn snap_at(&self, x: i32, y: i32) -> Snap {
        let work = self.work();
        let near = self.px(6);
        let (high, low) = (y < work.h / 4, y >= work.h * 3 / 4);
        if x < near {
            if high {
                Snap::TopLeft
            } else if low {
                Snap::BottomLeft
            } else {
                Snap::Left
            }
        } else if x >= work.w - near {
            if high {
                Snap::TopRight
            } else if low {
                Snap::BottomRight
            } else {
                Snap::Right
            }
        } else if y < near {
            Snap::Full
        } else {
            Snap::Free
        }
    }

    /// Follows the pointer with whatever is being dragged.
    pub fn drag_on(&mut self) {
        let drag = self.drag;
        let (dx, dy) = (self.pointer_x - drag.from_x, self.pointer_y - drag.from_y);
        if drag.moving == 0 {
            let enough = self.px(4);
            if matches!(drag.hold, Hold::Move) && dx.abs() < enough && dy.abs() < enough {
                return;
            }
            self.drag.moving = 1;
        }
        let slot = drag.window;
        match drag.hold {
            Hold::None | Hold::App => {}
            Hold::Move => {
                let mut start = drag.start;
                if drag.start_snap as u32 != Snap::Free as u32 {
                    // Pull it free, keeping the same part of its title bar under the
                    // pointer.
                    let free = self.window(slot).free;
                    let held = (drag.from_x - start.x) * free.w / max(start.w, 1);
                    start = Rect { x: drag.from_x - held, w: free.w, h: free.h, ..start };
                }
                let app = self.window(slot).app;
                let area = self.keep_reachable(app, start.moved(dx, dy));
                let window = self.window_mut(slot);
                window.snap = Snap::Free;
                window.area = area;
                window.free = area;
                self.settle_scroll(slot);
                self.drag.preview = self.snap_at(self.pointer_x, self.pointer_y);
            }
            Hold::Resize => {
                let area = self.resized(slot, dx, dy);
                let window = self.window_mut(slot);
                window.area = area;
                window.free = area;
                self.settle_scroll(slot);
            }
            Hold::Scroll => {
                let room = max(self.scroll_track(slot).h - self.scroll_thumb(slot).h, 1);
                let moved = dy as i64 * self.scroll_end(slot) as i64 / room as i64;
                self.window_mut(slot).scroll = drag.start_scroll + moved as i32;
                self.settle_scroll(slot);
            }
        }
    }

    fn resized(&self, slot: u32, dx: i32, dy: i32) -> Rect {
        let start = self.drag.start;
        let edges = self.drag.edges;
        let app = self.window(slot).app;
        let work = self.work();
        let [min_w, min_h] = self.smallest(app);
        let mut area = start;
        if edges & LEFT != 0 {
            area.w = limit(start.w - dx, min_w, work.w);
            area.x = start.right() - area.w;
        } else if edges & RIGHT != 0 {
            area.w = limit(start.w + dx, min_w, work.w);
        }
        if edges & TOP != 0 {
            // The title bar stops at the top of the screen.
            let most = min(start.bottom(), work.h);
            area.h = limit(start.h - dy, min_h, most);
            area.y = start.bottom() - area.h;
        } else if edges & BOTTOM != 0 {
            area.h = limit(start.h + dy, min_h, work.h);
        }
        self.keep_reachable(app, area)
    }

    /// The left button came up.
    pub fn end_drag(&mut self) {
        let drag = self.drag;
        self.drag.hold = Hold::None;
        self.drag.preview = Snap::Free;
        if matches!(drag.hold, Hold::Move) && drag.preview as u32 != Snap::Free as u32 {
            // Later it should come back to where it was before this drag.
            if drag.start_snap as u32 == Snap::Free as u32 {
                let app = self.window(drag.window).app;
                let back = self.keep_reachable(app, drag.start);
                self.window_mut(drag.window).area = back;
            }
            self.snap(drag.window, drag.preview);
        }
    }

    /// Puts a window that is being moved or resized back where it was.
    pub fn cancel_drag(&mut self) {
        let drag = self.drag;
        self.drag.hold = Hold::None;
        self.drag.preview = Snap::Free;
        if matches!(drag.hold, Hold::Move | Hold::Resize) {
            let window = self.window_mut(drag.window);
            window.snap = drag.start_snap;
            window.area = drag.start;
            if drag.start_snap as u32 == Snap::Free as u32 {
                window.free = drag.start;
            }
            self.settle();
        }
    }

    /// The area to highlight while a window is dragged to an edge. Empty if it
    /// would stay free.
    pub fn preview(&self) -> Rect {
        if self.drag.preview as u32 == Snap::Free as u32 {
            Rect::default()
        } else {
            self.snap_area(self.drag.preview).inset(self.px(8))
        }
    }
}
