//! Everything on the screen in one list, from front to back. What the mouse hits and what a
//! reader says both come from here, so they are always the same.

use chos_shell::files::Style;
use chos_shell::text::Text;

use crate::apps::{self, App, ME, Title};
use crate::control::{CHOSEN, Label, ON, OPEN, Part, Ui, Widget};
use crate::dates;
use crate::geom::Rect;
use crate::place::{Action, ICONS};
use crate::state::{NONE, Popup, Snap, Spot, State, Target};
use crate::words;

impl State {
    /// What is at a place on the screen.
    pub fn hit(&self, x: i32, y: i32) -> Target {
        let mut ui = Ui::find(x, y);
        self.parts(&mut ui);
        match ui.answer() {
            Some(part) => part.on,
            None => Target::NONE,
        }
    }

    /// Goes through everything on the screen.
    pub fn parts(&self, ui: &mut Ui) {
        let screen = Rect::new(0, 0, self.screen_w, self.screen_h);
        let desktop = Part::at(Target::new(Spot::Desktop, 0), Widget::Desktop, screen);
        if !ui.open(desktop, words!("chos")) {
            return;
        }
        let mut i = self.count;
        while i > 0 && !ui.is_done() {
            i -= 1;
            if self.floats(self.order[i as usize]) {
                self.window_parts(self.order[i as usize], ui);
            }
        }
        match self.popup {
            Popup::Snip => {
                // Nothing else can be used or seen.
                apps::screenshot::snip::parts(self, ui);
                return ui.close();
            }
            Popup::None | Popup::Bar => {}
            Popup::Start => self.start_parts(ui),
            Popup::Menu => self.menu_parts(ui),
            Popup::Switcher => self.switcher_parts(ui),
            Popup::List => self.list_parts(ui),
            Popup::Notes => self.notes_parts(ui),
        }
        if !matches!(self.popup, Popup::Notes) {
            self.toast_part(ui);
        }
        self.bar_parts(ui);
        let mut i = self.count;
        while i > 0 && !ui.is_done() {
            i -= 1;
            let slot = self.order[i as usize];
            if self.shows(slot) && !self.floats(slot) {
                self.window_parts(slot, ui);
            }
        }
        let mut i = 0;
        while i < ICONS {
            let on = Target::new(Spot::Icon, i);
            let name = match self.icon_app(i) {
                Some(app) => app.name(),
                None => words!("Recycle Bin"),
            };
            let state: &[u8] = if i + 1 < ICONS {
                b""
            } else if self.apps.files.first_in_bin(ME).exists() {
                b"not empty"
            } else {
                b"empty"
            };
            let part = Part::at(on, Widget::Icon, self.icon_cell(i));
            ui.add_with(part.when(self.icon == i, CHOSEN), name.bytes(), state);
            i += 1;
        }
        ui.close();
    }

    // ---- The taskbar ----

    fn bar_parts(&self, ui: &mut Ui) {
        let bar = Part::at(Target::new(Spot::Bar, 0), Widget::Panel, self.bar());
        if !ui.open(bar, words!("Taskbar")) {
            return;
        }
        let mut i = 0;
        while i < self.bar_stops() {
            let on = self.bar_stop(i);
            let part = Part::at(on, Widget::Button, self.bar_place(&on));
            match on.spot {
                Spot::Start => {
                    let open = matches!(self.popup, Popup::Start);
                    ui.add(part.when(open, OPEN), words!("Start"));
                }
                Spot::Task => {
                    let app = App::ALL[on.index as usize];
                    let active = self.active != NONE && self.window(self.active).app.same(app);
                    let mut about = Label::new();
                    if ui.reads() {
                        match self.windows_of(app) {
                            0 => about.add(b"not running"),
                            1 => about.add(b"1 window"),
                            count => {
                                about.number(count as u64);
                                about.add(b" windows");
                            }
                        }
                    }
                    ui.add_with(part.when(active, CHOSEN), app.name().bytes(), about.bytes());
                }
                Spot::Overflow => {
                    let open = matches!(self.popup, Popup::List)
                        && matches!(self.menu_for.spot, Spot::Overflow);
                    ui.add(part.when(open, OPEN), words!("More programs"));
                }
                Spot::Theme => ui.add(part, Action::SwitchTheme.name(self)),
                Spot::Clock => {
                    let mut about = Label::new();
                    if ui.reads() {
                        self.clock_words(&mut about);
                    }
                    let open = matches!(self.popup, Popup::Notes);
                    ui.add_with(part.when(open, OPEN), b"Clock and notifications", about.bytes());
                }
                _ => ui.add(part, Action::ShowDesktop.name(self)),
            }
            i += 1;
        }
        ui.close();
    }

    /// Where something on the taskbar is.
    pub fn bar_place(&self, on: &Target) -> Rect {
        match on.spot {
            Spot::Start => self.bar_button(0),
            Spot::Task => self.task_button(App::ALL[on.index as usize]),
            Spot::Overflow => self.overflow(),
            Spot::Theme => self.theme_button(),
            Spot::Clock => self.clock(),
            _ => self.corner(),
        }
    }

    /// The time and the date, and how many notifications are new.
    fn clock_words(&self, out: &mut Label) {
        if self.minutes > 0 {
            dates::time(self.minutes, self.habits.half_days != 0, out);
            out.add(b" on ");
            dates::short(self.minutes, self.habits.date_form, out);
        } else {
            out.add(b"the time is not known");
        }
        if self.notes.unread > 0 {
            out.add(b", ");
            out.number(self.notes.unread as u64);
            out.add(b" new");
        }
    }

    // ---- What opens on top ----

    fn start_parts(&self, ui: &mut Ui) {
        let panel = Part::at(Target::new(Spot::StartPanel, 0), Widget::Panel, self.start_panel());
        if !ui.open(panel, words!("Start menu")) {
            return;
        }
        if !ui.finds() {
            let search = Part::new(Widget::Field, 1, self.start_search());
            let typed = &self.search[..self.search_len as usize];
            ui.add_with(search, b"Search for apps and files", typed);
        }
        let toggle = self.start_toggle();
        if toggle.w > 0 {
            let part = Part::at(Target::new(Spot::StartAll, 0), Widget::Button, toggle);
            ui.add(part, self.start_toggle_name());
        }
        let mut i = 0;
        while i < self.start_count() && !ui.is_done() {
            let cell = self.start_item(i);
            if cell.w > 0 {
                let part = Part::at(Target::new(Spot::StartItem, i), Widget::Row, cell)
                    .when(self.choice == i, CHOSEN);
                if let Some(app) = self.start_app(i) {
                    ui.add_with(part, app.name().bytes(), app.group().name().bytes());
                } else {
                    let files = &self.apps.files;
                    let mut about = Text::new();
                    if ui.reads()
                        && let Ok(folder) = files.parent(self.start_file(i))
                    {
                        let _ = files.path(folder, Style::Windows, &mut about);
                    }
                    ui.add_with(part, files.windows_name(self.start_file(i)), about.bytes());
                }
            }
            i += 1;
        }
        let power = Part::at(Target::new(Spot::Power, 0), Widget::Button, self.power());
        ui.add_with(power, b"Shut down", b"erases all files");
        ui.close();
    }

    pub fn start_toggle_name(&self) -> words::Words {
        if self.start_all != 0 { words!("Pinned") } else { words!("All programs") }
    }

    fn menu_parts(&self, ui: &mut Ui) {
        let panel = Part::at(Target::new(Spot::MenuPanel, 0), Widget::Menu, self.menu());
        if !ui.open(panel, words!("Menu")) {
            return;
        }
        let mut i = 0;
        while i < self.menu_count() {
            let part = Part::at(Target::new(Spot::MenuItem, i), Widget::MenuItem, self.menu_row(i));
            let action = self.menu_item(i);
            let name = action.name(self).bytes();
            ui.add_with(part.when(self.choice == i, CHOSEN), name, action.keys().bytes());
            i += 1;
        }
        ui.close();
    }

    fn switcher_parts(&self, ui: &mut Ui) {
        let on = Target::new(Spot::SwitcherPanel, 0);
        if !ui.open(Part::at(on, Widget::Panel, self.switcher()), words!("Switch windows")) {
            return;
        }
        let mut i = 0;
        while i < self.count {
            let on = Target::new(Spot::SwitcherItem, i);
            let mut name = Title::new();
            if ui.reads() {
                apps::title(self, self.switch_window(i), &mut name);
            }
            let part = Part::at(on, Widget::Row, self.switch_item(i));
            ui.add(part.when(self.choice == i, CHOSEN), name.bytes());
            i += 1;
        }
        ui.close();
    }

    fn list_parts(&self, ui: &mut Ui) {
        let panel = Part::at(Target::new(Spot::ListPanel, 0), Widget::List, self.list_panel());
        if !ui.open(panel, words!("Choices")) {
            return;
        }
        let mut i = 0;
        while i < self.list_count() {
            let row = self.list_row(i);
            if row.w > 0 {
                let mut name = Label::new();
                if ui.reads() {
                    self.list_text(i, &mut name);
                }
                let part = Part::at(Target::new(Spot::ListItem, i), Widget::Row, row);
                ui.add(part.when(self.choice == i, CHOSEN), name.bytes());
            }
            i += 1;
        }
        ui.close();
    }

    fn notes_parts(&self, ui: &mut Ui) {
        let panel = Part::at(Target::new(Spot::NotesPanel, 0), Widget::Panel, self.notes_panel());
        if !ui.open(panel, words!("Notifications")) {
            return;
        }
        let clear = self.notes_clear();
        if clear.w > 0 {
            let part = Part::at(Target::new(Spot::NotesClear, 0), Widget::Button, clear);
            ui.add(part, words!("Clear all"));
        }
        let mut i = 0;
        while let Some(note) = self.notes.get(i) {
            let row = self.note_row(i);
            if row.w > 0 {
                let part = Part::at(Target::new(Spot::Note, i), Widget::Row, row);
                let part = part.when(self.choice == i, CHOSEN);
                ui.add_with(part, note.title.bytes(), note.text.bytes());
            }
            i += 1;
        }
        let quiet = Part::at(Target::new(Spot::NotesQuiet, 0), Widget::Switch, self.notes_quiet());
        ui.add(quiet.when(self.habits.quiet != 0, ON), words!("Do not disturb"));
        ui.close();
    }

    fn toast_part(&self, ui: &mut Ui) {
        let area = self.toast();
        if area.w == 0 {
            return;
        }
        if self.notice_app != 0 {
            let part = Part::at(Target::new(Spot::Toast, 0), Widget::Button, area);
            ui.add_with(part, self.notice_title.bytes(), self.notice.bytes());
        } else {
            let part = Part::at(Target::new(Spot::Toast, 0), Widget::Note, area);
            ui.add(part, self.notice.bytes());
        }
    }

    // ---- Windows ----

    fn window_parts(&self, slot: u32, ui: &mut Ui) {
        let window = self.window(slot);
        if ui.finds() {
            // The edges reach a little out of the window.
            let [x, y] = ui.at();
            let edges = self.edges(slot, x, y);
            if edges != 0 {
                return ui.take(Target { spot: Spot::Edge, index: slot, edges }, window.area);
            }
        }
        let mut name = Title::new();
        if ui.reads() {
            apps::title(self, slot, &mut name);
        }
        let at = |spot: Spot, widget: Widget, area: Rect| {
            Part::at(Target::new(spot, slot), widget, area)
        };
        let whole = at(Spot::Body, Widget::Window, window.area);
        if !ui.open(whole.when(self.active == slot, CHOSEN), name.bytes()) {
            return;
        }
        let full = window.snap as u32 != Snap::Free as u32;
        let button = |number: i32| self.title_button(slot, number);
        ui.add(at(Spot::Close, Widget::Button, button(0)), words!("Close"));
        let middle = if full { words!("Restore") } else { words!("Maximise") };
        ui.add(at(Spot::Maximise, Widget::Button, button(1)), middle);
        ui.add(at(Spot::Minimise, Widget::Button, button(2)), words!("Minimise"));
        let on_top: &[u8] = if window.top != 0 { b"on top of other windows" } else { b"" };
        ui.add_with(at(Spot::Title, Widget::TitleBar, self.title(slot)), name.bytes(), on_top);
        let thumb = self.scroll_thumb(slot);
        if thumb.h > 0 {
            let part = at(Spot::ScrollBar, Widget::ScrollBar, thumb);
            ui.add(part.value(window.scroll, 0, self.scroll_end(slot), 1), words!("Scroll"));
        }
        // The mouse belongs to the program from here on, which looks for itself.
        if !ui.finds() {
            apps::parts(self, slot, ui);
        }
        ui.close();
    }
}
