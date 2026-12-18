//! A row of programs in an order that the owner chose, such as the one on the taskbar.

use crate::apps::{self, App};
use crate::state::{NONE, State};

/// Each program at most once. All zero bytes means that it is empty.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Shelf {
    apps: [App; App::ALL.len()],
    pub count: u32,
}

impl Shelf {
    pub fn app(&self, number: u32) -> Option<App> {
        if number < self.count { Some(self.apps[number as usize]) } else { None }
    }

    /// The place of a program, or [`NONE`].
    pub fn find(&self, app: App) -> u32 {
        let mut i = 0;
        while i < self.count {
            if self.apps[i as usize].same(app) {
                return i;
            }
            i += 1;
        }
        NONE
    }

    pub fn has(&self, app: App) -> bool {
        self.find(app) != NONE
    }

    /// Adds a program at the end, unless it is there already.
    pub fn add(&mut self, app: App) {
        if !self.has(app) {
            self.apps[self.count as usize] = app;
            self.count += 1;
        }
    }

    pub fn remove(&mut self, app: App) {
        let mut at = self.find(app);
        if at == NONE {
            return;
        }
        self.count -= 1;
        while at < self.count {
            self.apps[at as usize] = self.apps[at as usize + 1];
            at += 1;
        }
        // Nothing is left behind, so that the same choices always give the same bytes.
        self.apps[self.count as usize] = App::ALL[0];
    }

    pub fn clear(&mut self) {
        while self.count > 0 {
            self.count -= 1;
            self.apps[self.count as usize] = App::ALL[0];
        }
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let mut i = 0;
        while i < self.count {
            let app = self.apps[i as usize];
            if !app.is_built() {
                return Err("a program that is not ready can be seen");
            }
            if self.find(app) != i {
                return Err("a program is on a shelf twice");
            }
            i += 1;
        }
        Ok(())
    }
}

impl State {
    pub fn is_pinned(&self, app: App) -> bool {
        self.bar_pins & 1 << app as u32 != 0
    }

    /// Keeps a program on the taskbar while it does not run, or no longer.
    pub fn pin(&mut self, app: App, on: bool) {
        if on {
            self.bar_pins |= 1 << app as u32;
        } else {
            self.bar_pins &= !(1 << app as u32);
        }
        self.settle_bar(app);
    }

    /// Puts a program on the taskbar or takes it away, after it was opened, closed or pinned.
    pub fn settle_bar(&mut self, app: App) {
        if self.is_pinned(app) || self.windows_of(app) > 0 {
            self.bar_apps.add(app);
        } else {
            self.bar_apps.remove(app);
        }
    }

    pub fn check_shelves(&self) -> Result<(), &'static str> {
        self.bar_apps.check()?;
        self.start_pins.check()?;
        self.start_list.check()?;
        let mut i = 0;
        while i < apps::COUNT {
            let app = App::ALL[i as usize];
            let wanted = self.is_pinned(app) || self.windows_of(app) > 0;
            if wanted != self.bar_apps.has(app) {
                return Err("the taskbar does not match the windows");
            }
            i += 1;
        }
        Ok(())
    }
}
