//! Where everything is. Both drawing and clicking ask these functions, so what
//! you see is always what you hit.

use crate::apps::{self, App, ME};
use crate::control::{OFF, Part, Ui, Widget};
use crate::geom::{Rect, limit, max, min};
use crate::icon::Icon;
use crate::state::{BOTTOM, LEFT, NONE, Popup, RIGHT, Snap, Spot, State, TOP, Target, WINDOWS};
use crate::words;
use crate::words::Words;

/// The icons on the desktop: some of the apps, then the Recycle Bin.
pub const ICONS: u32 = {
    let (mut count, mut i) = (1, 0);
    while i < App::ALL.len() {
        count += App::ALL[i].on_desktop() as u32;
        i += 1;
    }
    count
};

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
    PinToBar = 39,
    UnpinFromBar = 40,
    PinToStart = 41,
    UnpinFromStart = 42,
    KeepOnTop = 43,
    StopOnTop = 44,
    SaveScreen = 45,
    HangPicture = 46,
    // For games.
    NewGame = 60,
    SameGame = 61,
    Finish = 62,
    // For ZIP files.
    Pack = 63,
    Unpack = 64,
    // For services and tasks.
    StartService = 65,
    StopService = 66,
    RestartService = 67,
    ShowLog = 68,
    RunNow = 69,
    Edit = 70,
    TurnOn = 71,
    TurnOff = 72,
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
            Action::PinToBar => words!("Pin to the taskbar"),
            Action::UnpinFromBar => words!("Unpin from the taskbar"),
            Action::PinToStart => words!("Pin to Start"),
            Action::UnpinFromStart => words!("Unpin from Start"),
            Action::KeepOnTop => words!("Keep on top"),
            Action::StopOnTop => words!("Stop keeping on top"),
            Action::SaveScreen => words!("Save a picture of the screen"),
            Action::HangPicture => words!("Use as wallpaper"),
            Action::NewGame => words!("New game"),
            Action::SameGame => words!("Start again"),
            Action::Finish => words!("Finish"),
            Action::Pack => words!("Pack into a ZIP file"),
            Action::Unpack => words!("Unpack"),
            Action::StartService => words!("Start"),
            Action::StopService => words!("Stop"),
            Action::RestartService => words!("Restart"),
            Action::ShowLog => words!("Show its log"),
            Action::RunNow => words!("Run now"),
            Action::Edit => words!("Edit"),
            Action::TurnOn => words!("Turn on"),
            Action::TurnOff => words!("Turn off"),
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
            Action::Rename => Icon::Rename,
            // The same as in Paint.
            Action::SaveAs => Icon::Download,
            Action::CopyPath => Icon::Link,
            Action::TerminalHere => Icon::Prompt,
            Action::Save => Icon::Save,
            Action::PinToBar | Action::PinToStart | Action::KeepOnTop => Icon::Pin,
            Action::UnpinFromBar | Action::UnpinFromStart | Action::StopOnTop => Icon::Unpin,
            Action::SaveScreen => Icon::Camera,
            Action::HangPicture => Icon::Picture,
            Action::NewGame => Icon::Plus,
            Action::SameGame => Icon::Back,
            Action::Finish => Icon::Tick,
            Action::Pack | Action::Unpack => Icon::ZipLine,
            Action::StartService | Action::RunNow | Action::TurnOn => Icon::Right,
            Action::StopService | Action::TurnOff => Icon::Stop,
            Action::RestartService => Icon::Redo,
            Action::ShowLog => Icon::Page,
            Action::Edit => Icon::Rename,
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
            Action::NewGame => words!("F2"),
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
            Action::PinToBar | Action::UnpinFromBar => 7,
            Action::PinToStart | Action::UnpinFromStart => 7,
            Action::KeepOnTop | Action::StopOnTop => 8,
            Action::SaveScreen | Action::HangPicture => 9,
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

/// Lists such a row of buttons. Each has the number of its place, counted from `first`.
/// What cannot be done now is grey.
pub fn tools(state: &State, slot: u32, row: Rect, tools: &[Action], first: u32, ui: &mut Ui) {
    let mut i = 0;
    while i < tools.len() as u32 {
        let action = tools[i as usize];
        let place = tool(state, row, tools, i);
        let part = Part::new(Widget::Tool, first + i, place)
            .when(!apps::can(state, slot, action), OFF)
            .icon(action.icon(state));
        ui.add(part, action.name(state));
        i += 1;
    }
}

/// True if `text` contains `wanted`. Capitals make no difference.
pub fn finds(text: &[u8], wanted: &[u8]) -> bool {
    look_for(text, wanted, false)
}

/// The same, but only at the start of a word.
pub fn starts_word(text: &[u8], wanted: &[u8]) -> bool {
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

    /// How wide the taskbar may get, and how wide one button is.
    fn bar_room(&self) -> [i32; 2] {
        // Stop before the clock and what is next to it.
        [self.theme_button().x - self.px(8), self.px(44)]
    }

    /// How many programs have a button of their own.
    pub fn bar_shown(&self) -> u32 {
        let [room, step] = self.bar_room();
        // The start button comes first.
        let fit = max(room / step - 1, 1);
        let count = self.bar_apps.count as i32;
        if count <= fit { count as u32 } else { max(fit - 1, 0) as u32 }
    }

    /// True if some programs had no room, so there is a button for them.
    pub fn bar_is_full(&self) -> bool {
        self.bar_shown() < self.bar_apps.count
    }

    /// A button on the taskbar. Number 0 is the start button, then come the programs, and
    /// then the button for those that have no room.
    pub fn bar_button(&self, number: u32) -> Rect {
        let bar = self.bar();
        let [room, step] = self.bar_room();
        let count = 1 + self.bar_shown() as i32 + self.bar_is_full() as i32;
        let left = max(min((bar.w - step * count) / 2, room - step * count), 0);
        Rect::new(left + number as i32 * step, bar.y, step, bar.h)
    }

    /// The button of a program. Empty if it has none.
    pub fn task_button(&self, app: App) -> Rect {
        let place = self.bar_apps.find(app);
        if place < self.bar_shown() { self.bar_button(place + 1) } else { Rect::default() }
    }

    /// The button for the programs that have no room. Empty if all have.
    pub fn overflow(&self) -> Rect {
        if self.bar_is_full() { self.bar_button(self.bar_shown() + 1) } else { Rect::default() }
    }

    /// How many places on the taskbar the keyboard can go to.
    pub fn bar_stops(&self) -> u32 {
        1 + self.bar_shown() + self.bar_is_full() as u32 + 3
    }

    /// What is at one of these places.
    pub fn bar_stop(&self, place: u32) -> Target {
        let shown = self.bar_shown();
        if place == 0 {
            return Target::new(Spot::Start, 0);
        }
        if place <= shown {
            return match self.bar_apps.app(place - 1) {
                Some(app) => Target::new(Spot::Task, app as u32),
                None => Target::NONE,
            };
        }
        let rest = place - shown - self.bar_is_full() as u32;
        let spot = match rest {
            0 => Spot::Overflow,
            1 => Spot::Theme,
            2 => Spot::Clock,
            _ => Spot::ShowDesktop,
        };
        Target::new(spot, 0)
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

    /// The program of an icon. `None` for the Recycle Bin.
    pub fn icon_app(&self, number: u32) -> Option<App> {
        let (mut left, mut i) = (number, 0);
        while i < App::ALL.len() {
            if App::ALL[i].on_desktop() {
                if left == 0 {
                    return Some(App::ALL[i]);
                }
                left -= 1;
            }
            i += 1;
        }
        None
    }

    pub fn icon_cell(&self, number: u32) -> Rect {
        let (w, h) = (self.px(92), self.px(92));
        let rows = max((self.work().h - self.px(8)) / h, 1);
        let number = number as i32;
        Rect::new(self.px(8) + number / rows * w, self.px(8) + number % rows * h, w, h)
            .inset(self.px(2))
    }

    // ---- Menus ----

    /// Opens a menu at a place on the screen, about `about`. A menu without items stays
    /// closed.
    pub fn open_menu(&mut self, about: Target, x: i32, y: i32) {
        self.menu_for = about;
        self.menu_x = x;
        self.menu_y = y;
        self.menu_count = 0;
        self.choice = NONE;
        let items: &[Action] = match about.spot {
            Spot::Icon if about.index == ICONS - 1 => {
                if self.apps.files.first_in_bin(ME).exists() {
                    &[Action::OpenIcon, Action::EmptyBin]
                } else {
                    &[Action::OpenIcon]
                }
            }
            Spot::Icon => &[Action::OpenIcon],
            Spot::Task => {
                let app = App::ALL[about.index as usize];
                match (self.windows_of(app) > 0, self.is_pinned(app)) {
                    (true, true) => {
                        &[Action::NewWindow, Action::UnpinFromBar, Action::CloseWindows]
                    }
                    (true, false) => &[Action::NewWindow, Action::PinToBar, Action::CloseWindows],
                    (false, _) => &[Action::NewWindow, Action::UnpinFromBar],
                }
            }
            // `index` is the number of the app here.
            Spot::StartItem => {
                let app = App::ALL[about.index as usize];
                match (self.start_pins.has(app), self.is_pinned(app)) {
                    (true, true) => {
                        &[Action::NewWindow, Action::UnpinFromStart, Action::UnpinFromBar]
                    }
                    (true, false) => &[Action::NewWindow, Action::UnpinFromStart, Action::PinToBar],
                    (false, true) => &[Action::NewWindow, Action::PinToStart, Action::UnpinFromBar],
                    (false, false) => &[Action::NewWindow, Action::PinToStart, Action::PinToBar],
                }
            }
            Spot::Title => {
                let window = self.window(about.index);
                match (window.snap as u32 == Snap::Free as u32, window.top != 0) {
                    (true, false) => {
                        &[Action::Minimise, Action::Maximise, Action::KeepOnTop, Action::Close]
                    }
                    (true, true) => {
                        &[Action::Minimise, Action::Maximise, Action::StopOnTop, Action::Close]
                    }
                    (false, false) => {
                        &[Action::Restore, Action::Minimise, Action::KeepOnTop, Action::Close]
                    }
                    (false, true) => {
                        &[Action::Restore, Action::Minimise, Action::StopOnTop, Action::Close]
                    }
                }
            }
            Spot::Bar => &[Action::OpenTasks, Action::ShowDesktop, Action::OpenSettings],
            Spot::Body => apps::menu(self, about.index),
            _ => &[
                Action::NextWallpaper,
                Action::SwitchTheme,
                Action::ShowDesktop,
                Action::SaveScreen,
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
    pub fn edges(&self, slot: u32, x: i32, y: i32) -> u32 {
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
}
