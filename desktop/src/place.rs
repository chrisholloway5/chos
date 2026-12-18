//! Where everything is. Both drawing and clicking ask these functions, so what
//! you see is always what you hit.

use chos_shell::files::{Files, Id};

use crate::apps::{self, App, ME};
use crate::draw::Painter;
use crate::geom::{Rect, limit, max, min};
use crate::icon::Icon;
use crate::state::{BOTTOM, LEFT, NONE, Popup, RIGHT, Snap, Spot, State, TOP, Target, WINDOWS};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::Words;

/// Columns of apps in the start menu.
pub const COLUMNS: u32 = 5;
/// The most files that a search shows.
pub const FOUND: usize = 6;
/// The icons on the desktop: every app, then the Recycle Bin.
pub const ICONS: u32 = apps::COUNT + 1;

/// Things that can be chosen from a menu or a row of buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Action {
    None = 0,
    OpenIcon = 1,
    NewWindow = 2,
    CloseWindows = 3,
    Restore = 4,
    Minimise = 5,
    Maximise = 6,
    Close = 7,
    ShowDesktop = 8,
    SwitchTheme = 9,
    NextWallpaper = 10,
    OpenSettings = 11,
    OpenAbout = 12,
    OpenTasks = 13,
    EmptyBin = 14,
    // From here on, the app in the window carries it out. See `apps::perform`.
    Open = 15,
    Cut = 16,
    Copy = 17,
    Paste = 18,
    SelectAll = 19,
    Undo = 20,
    Redo = 21,
    Delete = 22,
    Back = 23,
    Forward = 24,
    Up = 25,
    NewFolder = 26,
    NewFile = 27,
    Rename = 28,
    CopyPath = 29,
    TerminalHere = 30,
    PutBack = 31,
    DeleteForGood = 32,
    New = 33,
    Save = 34,
    SaveAs = 35,
    Clear = 36,
    SwitchTo = 37,
    EndTask = 38,
}

/// The longest menu.
pub const MENU: usize = 12;

impl Action {
    pub const fn name(self, state: &State) -> Words {
        match self {
            Action::None => words!(""),
            Action::OpenIcon | Action::Open => words!("Open"),
            Action::NewWindow => words!("Open a window"),
            Action::CloseWindows => words!("Close all its windows"),
            Action::Restore => words!("Restore"),
            Action::Minimise => words!("Minimise"),
            Action::Maximise => words!("Maximise"),
            Action::Close => words!("Close"),
            Action::ShowDesktop => words!("Show the desktop"),
            Action::SwitchTheme if state.look.dark != 0 => words!("Use the light theme"),
            Action::SwitchTheme => words!("Use the dark theme"),
            Action::NextWallpaper => words!("Next wallpaper"),
            Action::OpenSettings => words!("Personalise"),
            Action::OpenAbout => words!("About this PC"),
            Action::OpenTasks => words!("Task Manager"),
            Action::EmptyBin => words!("Empty the bin"),
            Action::Cut => words!("Cut"),
            Action::Copy => words!("Copy"),
            Action::Paste => words!("Paste"),
            Action::SelectAll => words!("Select all"),
            Action::Undo => words!("Undo"),
            Action::Redo => words!("Redo"),
            Action::Delete => words!("Delete"),
            Action::Back => words!("Back"),
            Action::Forward => words!("Forward"),
            Action::Up => words!("Up one folder"),
            Action::NewFolder => words!("New folder"),
            Action::NewFile => words!("New file"),
            Action::Rename => words!("Rename"),
            Action::CopyPath => words!("Copy as path"),
            Action::TerminalHere => words!("Open in Terminal"),
            Action::PutBack => words!("Put back"),
            Action::DeleteForGood => words!("Delete for good"),
            Action::New => words!("New window"),
            Action::Save => words!("Save"),
            Action::SaveAs => words!("Save as"),
            Action::Clear => words!("Clear"),
            Action::SwitchTo => words!("Switch to"),
            Action::EndTask => words!("End task"),
        }
    }

    pub const fn icon(self, state: &State) -> Icon {
        match self {
            Action::None => Icon::Minus,
            Action::OpenIcon | Action::Open => Icon::Folder,
            Action::NewWindow => Icon::NewWindow,
            Action::CloseWindows | Action::Close | Action::Clear => Icon::Cross,
            Action::Restore | Action::SwitchTo => Icon::Window,
            Action::Minimise => Icon::Minus,
            Action::Maximise => Icon::Square,
            Action::ShowDesktop => Icon::Computer,
            Action::SwitchTheme if state.look.dark != 0 => Icon::Sun,
            Action::SwitchTheme => Icon::Moon,
            Action::NextWallpaper => Icon::Picture,
            Action::OpenSettings => Icon::Sliders,
            Action::OpenAbout => Icon::About,
            Action::OpenTasks => Icon::Chart,
            Action::Cut => Icon::Cut,
            Action::Copy => Icon::Copy,
            Action::Paste => Icon::Paste,
            Action::SelectAll => Icon::Select,
            Action::Undo | Action::PutBack => Icon::Undo,
            Action::Redo => Icon::Redo,
            Action::Delete | Action::EmptyBin => Icon::Bin,
            Action::DeleteForGood | Action::EndTask => Icon::Stop,
            Action::Back => Icon::Left,
            Action::Forward => Icon::Right,
            Action::Up => Icon::Up,
            Action::NewFolder => Icon::NewFolder,
            Action::NewFile | Action::New => Icon::NewPage,
            Action::Rename | Action::SaveAs => Icon::Rename,
            Action::CopyPath => Icon::Link,
            Action::TerminalHere => Icon::Prompt,
            Action::Save => Icon::Save,
        }
    }

    /// The keys that do the same, to show in menus. Empty if there are none.
    pub const fn keys(self) -> Words {
        match self {
            Action::OpenIcon | Action::Open | Action::SwitchTo => words!("Enter"),
            Action::Maximise => words!("Win+Up"),
            Action::Close => words!("Alt+F4"),
            Action::ShowDesktop => words!("Win+D"),
            Action::OpenSettings => words!("Win+I"),
            Action::OpenTasks => words!("Ctrl+Shift+Esc"),
            Action::Cut => words!("Ctrl+X"),
            Action::Copy => words!("Ctrl+C"),
            Action::Paste => words!("Ctrl+V"),
            Action::SelectAll => words!("Ctrl+A"),
            Action::Undo => words!("Ctrl+Z"),
            Action::Redo => words!("Ctrl+Y"),
            Action::Delete | Action::EndTask => words!("Del"),
            Action::DeleteForGood => words!("Shift+Del"),
            Action::Rename => words!("F2"),
            Action::NewFolder => words!("Ctrl+Shift+N"),
            Action::Clear => words!("Ctrl+L"),
            _ => words!(""),
        }
    }

    /// Actions of the same kind stand together in a menu, with a line around them.
    const fn kind(self) -> u32 {
        match self {
            Action::Cut | Action::Copy | Action::Paste | Action::SelectAll => 1,
            Action::Rename | Action::Delete | Action::PutBack | Action::DeleteForGood => 2,
            Action::CopyPath | Action::TerminalHere | Action::EmptyBin | Action::Clear => 3,
            Action::NextWallpaper | Action::SwitchTheme => 4,
            Action::OpenSettings | Action::OpenAbout => 5,
            Action::Close | Action::CloseWindows | Action::EndTask => 6,
            _ => 0,
        }
    }
}

/// A place in a row of buttons, each wide enough for its name. If they do not all
/// fit, they show only their icons.
pub fn tool(state: &State, row: Rect, tools: &[Action], number: u32) -> Rect {
    let scale = state.scale();
    let wide = |tool: Action| {
        let name = tool.name(state);
        scale.px(8 + 16 + 6 + 10) + state.metrics.width(scale, name.bytes())
    };
    let (mut all, mut i) = (0, 0);
    while i < tools.len() {
        all += wide(tools[i]);
        i += 1;
    }
    let named = all <= row.w;
    let (mut x, mut i) = (row.x, 0);
    loop {
        let w = if named { wide(tools[i as usize]) } else { scale.px(36) };
        if i == number {
            return Rect { x, w, ..row };
        }
        x += w;
        i += 1;
    }
}

/// Draws such a row. What cannot be done now is grey. Returns the action under the
/// mouse, whose name is worth showing somewhere if the buttons only have icons.
pub fn draw_tools(
    state: &State,
    slot: u32,
    row: Rect,
    tools: &[Action],
    pressed: u32,
    p: &mut Painter,
) -> Action {
    let mut under = Action::None;
    let mut i = 0;
    while i < tools.len() as u32 {
        let (action, place) = (tools[i as usize], tool(state, row, tools, i));
        let on = apps::can(state, slot, action);
        if p.over(&place) {
            under = action;
            if on {
                p.hover(place, p.px(5), pressed == i + 1);
            }
        }
        let ink = if on { p.colour(Role::Text) } else { fade(p.colour(Role::Quiet), 45) };
        let name = if place.w > p.px(36) { action.name(state) } else { words!("") };
        p.labelled(place, action.icon(state), name.bytes(), ink);
        i += 1;
    }
    under
}

/// The number of the button at a place, plus one, or zero.
pub fn tool_at(state: &State, row: Rect, tools: &[Action], x: i32, y: i32) -> u32 {
    let mut i = 0;
    while i < tools.len() as u32 {
        if tool(state, row, tools, i).contains(x, y) {
            return i + 1;
        }
        i += 1;
    }
    0
}

/// True if `text` contains `wanted`. Capitals make no difference.
pub fn finds(text: &[u8], wanted: &[u8]) -> bool {
    look_for(text, wanted, false)
}

/// The same, but only at the start of a word.
fn starts_word(text: &[u8], wanted: &[u8]) -> bool {
    look_for(text, wanted, true)
}

fn look_for(text: &[u8], wanted: &[u8], only_at_words: bool) -> bool {
    let mut from = 0;
    while from + wanted.len() <= text.len() {
        let mut i = 0;
        while i < wanted.len() && text[from + i].eq_ignore_ascii_case(&wanted[i]) {
            i += 1;
        }
        if i == wanted.len() && (!only_at_words || from == 0 || text[from - 1] == b' ') {
            return true;
        }
        from += 1;
    }
    false
}

impl State {
    // ---- The taskbar ----

    pub fn bar(&self) -> Rect {
        let h = self.px(48);
        Rect::new(0, self.screen_h - h, self.screen_w, h)
    }

    /// How many windows of an app are open.
    pub fn windows_of(&self, app: App) -> u32 {
        let (mut found, mut slot) = (0, 0);
        while slot < WINDOWS {
            let window = &self.windows[slot];
            if window.open != 0 && window.app as u32 == app as u32 {
                found += 1;
            }
            slot += 1;
        }
        found
    }

    /// A button on the taskbar. Number 0 is the start button, then the apps.
    pub fn bar_button(&self, number: u32) -> Rect {
        let bar = self.bar();
        let count = apps::COUNT as i32 + 1;
        // Make them narrower, and move them aside, rather than let them run into the
        // clock and what is next to it.
        let room = self.theme_button().x - self.px(8);
        let step = min(self.px(44), room / count);
        let left = min((bar.w - step * count) / 2, room - step * count);
        Rect::new(left + number as i32 * step, bar.y, step, bar.h)
    }

    /// The thin strip in the corner that shows the desktop.
    pub fn corner(&self) -> Rect {
        let bar = self.bar();
        let w = self.px(10);
        Rect::new(bar.right() - w, bar.y, w, bar.h)
    }

    pub fn clock(&self) -> Rect {
        let w = self.px(92);
        Rect::new(self.corner().x - w, self.bar().y, w, self.bar().h)
    }

    pub fn theme_button(&self) -> Rect {
        let (w, h) = (self.px(36), self.px(40));
        Rect::new(self.clock().x - w, self.bar().y + (self.bar().h - h) / 2, w, h)
    }

    // ---- The desktop ----

    pub fn icon_cell(&self, number: u32) -> Rect {
        let (w, h) = (self.px(92), self.px(92));
        let rows = max((self.work().h - self.px(8)) / h, 1);
        let number = number as i32;
        Rect::new(self.px(8) + number / rows * w, self.px(8) + number % rows * h, w, h)
            .inset(self.px(2))
    }

    // ---- The start menu ----

    fn wanted(&self) -> &[u8] {
        &self.search[..self.search_len as usize]
    }

    /// The app in one place of the start menu. `None` after the last.
    pub fn start_app(&self, place: u32) -> Option<App> {
        let wanted = self.wanted();
        let (mut found, mut i) = (0, 0);
        while i < apps::COUNT {
            let app = App::ALL[i as usize];
            if finds(app.name().bytes(), wanted) || starts_word(app.words().bytes(), wanted) {
                if found == place {
                    return Some(app);
                }
                found += 1;
            }
            i += 1;
        }
        None
    }

    fn start_apps(&self) -> u32 {
        let mut count = 0;
        while count < apps::COUNT && self.start_app(count).is_some() {
            count += 1;
        }
        count
    }

    /// The file or folder in one place of the search results, which come after the
    /// apps. [`Id::NONE`] if there is none.
    pub fn start_file(&self, place: u32) -> Id {
        let number = place.wrapping_sub(self.start_apps());
        if number < self.found_count { self.found[number as usize] } else { Id::NONE }
    }

    pub fn start_count(&self) -> u32 {
        self.start_apps() + self.found_count
    }

    /// Looks for files with names that contain what was typed. Called when the search
    /// changes and when the files do, so that drawing does not need to look again.
    pub fn search_files(&mut self) {
        self.found_count = 0;
        if self.search_len == 0 || !matches!(self.popup, Popup::Start) {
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
            at = files.walk(ME, Id::TOP, at, true).unwrap_or(Id::NONE);
        }
    }

    /// Keeps the highlight and the scrolling of the start menu on something that is
    /// there, after the files changed.
    pub fn settle_start(&mut self) {
        if matches!(self.popup, Popup::Start) {
            if self.choice != NONE && self.choice >= self.start_count() {
                self.choice = NONE;
            }
            self.scroll_start(0);
        }
    }

    /// Search results are a list, with one on each row.
    pub fn start_columns(&self) -> u32 {
        if self.search_len > 0 { 1 } else { COLUMNS }
    }

    fn start_step(&self) -> i32 {
        self.px(if self.search_len > 0 { 40 } else { 96 })
    }

    /// Where the apps and the results are shown.
    pub fn start_space(&self) -> Rect {
        let panel = self.start_panel();
        let top = panel.y + self.px(60 + 44);
        let pad = self.px(20);
        let h = max(self.start_foot().y - self.px(4) - top, 0);
        Rect::new(panel.x + pad, top, panel.w - 2 * pad, h)
    }

    /// How many rows can be seen at once.
    pub fn start_rows(&self) -> u32 {
        max(self.start_space().h / self.start_step(), 1) as u32
    }

    pub fn start_panel(&self) -> Rect {
        let work = self.work();
        let w = min(self.px(540), work.w - self.px(16));
        let h = min(self.px(60 + 44 + 4 + 64 + 200), work.h - self.px(24));
        Rect::new((work.w - w) / 2, work.bottom() - self.px(12) - h, w, h)
    }

    pub fn start_search(&self) -> Rect {
        let panel = self.start_panel();
        let pad = self.px(24);
        Rect::new(panel.x + pad, panel.y + pad, panel.w - 2 * pad, self.px(36))
    }

    /// Empty if the item has been scrolled out of sight.
    pub fn start_item(&self, place: u32) -> Rect {
        let space = self.start_space();
        let columns = self.start_columns();
        let (column, row) = ((place % columns) as i32, place / columns);
        if row < self.start_first || row >= self.start_first + self.start_rows() {
            return Rect::default();
        }
        let (w, h) = (space.w / columns as i32, self.start_step());
        let y = space.y + (row - self.start_first) as i32 * h;
        Rect::new(space.x + column * w, y, w, h).inset(self.px(2))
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

    // ---- Menus ----

    /// Opens a menu at the mouse, about `about`. A menu without items stays closed.
    pub fn open_menu(&mut self, about: Target) {
        self.menu_for = about;
        self.menu_x = self.pointer_x;
        self.menu_y = self.pointer_y;
        self.menu_count = 0;
        self.choice = NONE;
        let items: &[Action] = match about.spot {
            Spot::Icon if about.index == apps::COUNT => {
                if self.apps.files.first_in_bin(ME).exists() {
                    &[Action::OpenIcon, Action::EmptyBin]
                } else {
                    &[Action::OpenIcon]
                }
            }
            Spot::Icon => &[Action::OpenIcon],
            Spot::Task => {
                if self.windows_of(App::ALL[about.index as usize]) > 0 {
                    &[Action::NewWindow, Action::CloseWindows]
                } else {
                    &[Action::NewWindow]
                }
            }
            Spot::Title => {
                if self.window(about.index).snap as u32 == Snap::Free as u32 {
                    &[Action::Minimise, Action::Maximise, Action::Close]
                } else {
                    &[Action::Restore, Action::Minimise, Action::Close]
                }
            }
            Spot::Bar => &[Action::OpenTasks, Action::ShowDesktop, Action::OpenSettings],
            Spot::Body => apps::menu(self, about.index),
            _ => &[
                Action::NextWallpaper,
                Action::SwitchTheme,
                Action::ShowDesktop,
                Action::OpenSettings,
                Action::OpenAbout,
            ],
        };
        let mut i = 0;
        while i < items.len() && (self.menu_count as usize) < MENU {
            // An app only offers what can be done now.
            let on = !matches!(about.spot, Spot::Body) || apps::can(self, about.index, items[i]);
            if on {
                self.menu_list[self.menu_count as usize] = items[i];
                self.menu_count += 1;
            }
            i += 1;
        }
        self.popup = if self.menu_count > 0 { Popup::Menu } else { Popup::None };
    }

    pub fn menu_item(&self, number: u32) -> Action {
        if number < self.menu_count { self.menu_list[number as usize] } else { Action::None }
    }

    pub fn menu_count(&self) -> u32 {
        self.menu_count
    }

    /// True if a line goes above this item, because it starts another kind.
    pub fn menu_line(&self, number: u32) -> bool {
        number > 0 && self.menu_item(number).kind() != self.menu_item(number - 1).kind()
    }

    /// How far down an item starts. The number after the last gives the whole height.
    fn menu_drop(&self, number: u32) -> i32 {
        let (mut down, mut i) = (number as i32 * self.px(32), 1);
        while i <= number && i < self.menu_count {
            down += if self.menu_line(i) { self.px(9) } else { 0 };
            i += 1;
        }
        down
    }

    pub fn menu(&self) -> Rect {
        let w = self.px(268);
        let h = self.menu_drop(self.menu_count) + 2 * self.px(4);
        // Open towards the side that has room.
        let x = if self.menu_x + w > self.screen_w { self.menu_x - w } else { self.menu_x };
        let y = if self.menu_y + h > self.screen_h { self.menu_y - h } else { self.menu_y };
        Rect::new(limit(x, 0, self.screen_w - w), limit(y, 0, self.screen_h - h), w, h)
    }

    pub fn menu_row(&self, number: u32) -> Rect {
        let pad = self.px(4);
        let menu = self.menu();
        let y = menu.y + pad + self.menu_drop(number);
        Rect::new(menu.x + pad, y, menu.w - 2 * pad, self.px(32))
    }

    // ---- Switching windows with the keyboard ----

    /// The window in one place of the switcher. The last used comes first.
    pub fn switch_window(&self, place: u32) -> u32 {
        if place < self.count { self.order[(self.count - 1 - place) as usize] } else { NONE }
    }

    /// The size of one place in the switcher.
    fn switch_size(&self) -> [i32; 2] {
        [self.px(264), self.px(206)]
    }

    /// How the switcher is laid out: columns, rows that fit, and the first row.
    fn switch_grid(&self) -> [i32; 3] {
        let work = self.work();
        let [w, h] = self.switch_size();
        let columns = limit((work.w - self.px(64)) / w, 1, max(self.count as i32, 1));
        let rows = (self.count as i32 + columns - 1) / columns;
        let shown = limit((work.h - self.px(64)) / h, 1, max(rows, 1));
        let chosen = if self.choice == NONE { 0 } else { self.choice as i32 / columns };
        [columns, shown, max(chosen + 1 - shown, 0)]
    }

    pub fn switcher(&self) -> Rect {
        let [columns, rows, _] = self.switch_grid();
        let pad = self.px(12);
        let [w, h] = self.switch_size();
        self.work().middle(columns * w + 2 * pad, rows * h + 2 * pad)
    }

    /// Empty if the item has been scrolled out of sight.
    pub fn switch_item(&self, place: u32) -> Rect {
        let [columns, rows, first] = self.switch_grid();
        let (column, row) = (place as i32 % columns, place as i32 / columns - first);
        if row < 0 || row >= rows {
            return Rect::default();
        }
        let panel = self.switcher();
        let pad = self.px(12);
        let [w, h] = self.switch_size();
        Rect::new(panel.x + pad + column * w, panel.y + pad + row * h, w, h).inset(self.px(4))
    }

    /// Where the small copy of a window goes in its place in the switcher: as large as
    /// fits under the name, in the form of the window.
    pub fn switch_view(&self, cell: Rect, slot: u32) -> Rect {
        let top = self.px(40);
        let pad = self.px(12);
        let room = Rect::new(cell.x + pad, cell.y + top, cell.w - 2 * pad, cell.h - top - pad);
        let area = self.window(slot).area;
        if area.w * room.h > area.h * room.w {
            room.middle(room.w, max(room.w * area.h / area.w, 1))
        } else {
            room.middle(max(room.h * area.w / area.h, 1), room.h)
        }
    }

    // ---- Windows ----

    pub fn title(&self, slot: u32) -> Rect {
        Rect { h: self.px(32), ..self.window(slot).area }
    }

    /// A button on the title bar, counted from the right: close is 0.
    pub fn title_button(&self, slot: u32, number: i32) -> Rect {
        let title = self.title(slot);
        let w = self.px(46);
        Rect::new(title.right() - (number + 1) * w, title.y, w, title.h)
    }

    /// The strip the scroll bar moves in.
    pub fn scroll_track(&self, slot: u32) -> Rect {
        let view = apps::view(self, slot);
        let w = self.px(12);
        // Stay clear of the round corner, if this ends at the bottom of the window.
        let low = if view.bottom() == self.body(slot).bottom() { 12 } else { 4 };
        Rect::new(view.right() - w, view.y + self.px(2), w, view.h - self.px(low))
    }

    /// The scroll bar, or an empty rectangle if everything fits.
    pub fn scroll_thumb(&self, slot: u32) -> Rect {
        let end = self.scroll_end(slot);
        let track = self.scroll_track(slot);
        if end == 0 || track.h < 1 {
            return Rect::default();
        }
        let shown = apps::view(self, slot).h as i64;
        let h = max((track.h as i64 * shown / (shown + end as i64)) as i32, self.px(24));
        let room = max(track.h - h, 0) as i64;
        let y = room * self.window(slot).scroll as i64 / end as i64;
        Rect { y: track.y + y as i32, h: min(h, track.h), ..track }
    }

    /// Which edges of a window the pointer can pull on. Zero for none.
    fn edges(&self, slot: u32, x: i32, y: i32) -> u32 {
        let window = self.window(slot);
        // The grip is mostly outside the window, so it does not cover the contents.
        let (out, within, corner) = (self.px(6), self.px(2), self.px(14));
        let area = window.area;
        if window.snap as u32 != Snap::Free as u32
            || !area.inset(-out).contains(x, y)
            || area.inset(within).contains(x, y)
        {
            return 0;
        }
        let mut edges = 0;
        let beside = x < area.x + within || x >= area.right() - within;
        // Near a corner both edges follow.
        let (wide, high) = if beside { (within, corner) } else { (corner, within) };
        if x < area.x + wide {
            edges |= LEFT;
        } else if x >= area.right() - wide {
            edges |= RIGHT;
        }
        if y < area.y + high {
            edges |= TOP;
        } else if y >= area.bottom() - high {
            edges |= BOTTOM;
        }
        edges
    }

    fn hit_window(&self, slot: u32, x: i32, y: i32) -> Target {
        let edges = self.edges(slot, x, y);
        if edges != 0 {
            return Target { spot: Spot::Edge, index: slot, edges };
        }
        if !self.window(slot).area.contains(x, y) {
            return Target::NONE;
        }
        if self.title(slot).contains(x, y) {
            const SPOTS: [Spot; 3] = [Spot::Close, Spot::Maximise, Spot::Minimise];
            let mut i = 0;
            while i < 3 {
                if self.title_button(slot, i).contains(x, y) {
                    return Target::new(SPOTS[i as usize], slot);
                }
                i += 1;
            }
            return Target::new(Spot::Title, slot);
        }
        if self.scroll_thumb(slot).contains(x, y) {
            return Target::new(Spot::ScrollBar, slot);
        }
        Target::new(Spot::Body, slot)
    }

    fn hit_popup(&self, x: i32, y: i32) -> Target {
        let (panel, inside, item, count) = match self.popup {
            Popup::None => return Target::NONE,
            Popup::Start => {
                (self.start_panel(), Spot::StartPanel, Spot::StartItem, self.start_count())
            }
            Popup::Menu => (self.menu(), Spot::MenuPanel, Spot::MenuItem, self.menu_count()),
            Popup::Switcher => {
                (self.switcher(), Spot::SwitcherPanel, Spot::SwitcherItem, self.count)
            }
        };
        if !panel.contains(x, y) {
            return Target::NONE;
        }
        if matches!(self.popup, Popup::Start) && self.power().contains(x, y) {
            return Target::new(Spot::Power, 0);
        }
        let mut i = 0;
        while i < count {
            let place = match self.popup {
                Popup::Start => self.start_item(i),
                Popup::Menu => self.menu_row(i),
                _ => self.switch_item(i),
            };
            if place.contains(x, y) {
                return Target::new(item, i);
            }
            i += 1;
        }
        Target::new(inside, 0)
    }

    /// What is at a place on the screen, looking from front to back.
    pub fn hit(&self, x: i32, y: i32) -> Target {
        let popup = self.hit_popup(x, y);
        if !matches!(popup.spot, Spot::Nothing) {
            return popup;
        }
        if self.bar().contains(x, y) {
            if self.corner().contains(x, y) {
                return Target::new(Spot::ShowDesktop, 0);
            }
            if self.theme_button().contains(x, y) {
                return Target::new(Spot::Theme, 0);
            }
            if self.bar_button(0).contains(x, y) {
                return Target::new(Spot::Start, 0);
            }
            let mut i = 0;
            while i < apps::COUNT {
                if self.bar_button(i + 1).contains(x, y) {
                    return Target::new(Spot::Task, i);
                }
                i += 1;
            }
            return Target::new(Spot::Bar, 0);
        }
        let mut i = self.count;
        while i > 0 {
            i -= 1;
            let slot = self.order[i as usize];
            if self.shows(slot) {
                let found = self.hit_window(slot, x, y);
                if !matches!(found.spot, Spot::Nothing) {
                    return found;
                }
            }
        }
        let mut i = 0;
        while i < ICONS {
            if self.icon_cell(i).contains(x, y) {
                return Target::new(Spot::Icon, i);
            }
            i += 1;
        }
        Target::new(Spot::Desktop, 0)
    }
}
