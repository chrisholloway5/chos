//! Chooses a file to open, or a folder and a name to save under. It fills the window of
//! the app that asks.

use chos_shell::files::{Files, Id, NAME_MAX, PATH_TEXT, Style};
use chos_shell::text::{Text, find_byte};

use crate::apps::{Act, Input};
use crate::clipboard::Clipboard;
use crate::control::{CHOSEN, MAIN, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::geom::{Rect, Scale, max, min};
use crate::icon::{self, Icon};
use crate::listing::Listing;
use crate::metrics::Metrics;
use crate::state::{ALT, NONE, SHIFT};
use crate::theme::Role;
use crate::words;
use crate::words::Words;

#[repr(C)]
pub struct Picker {
    list: Listing,
    /// The highlighted row, or [`NONE`].
    row: u32,
    /// 1 to choose a name to save under.
    saving: u32,
    field: Field,
    message: Text<120>,
}

/// What came out of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Outcome {
    Nothing = 0,
    Cancelled = 1,
    /// The answer is [`Picker::folder`] and [`Picker::name`].
    Chosen = 2,
}

// The numbers of its parts.
const UP: u32 = 0xb001;
const YES: u32 = 0xb002;
const NO: u32 = 0xb003;
const FIELD: u32 = 0xb004;
const PATH: u32 = 0xb005;
const LIST: u32 = 0xb006;
const MESSAGE: u32 = 0xb007;
/// The rows of the list come after this.
const FILES: u32 = 0x1_0000;

const ROW: i32 = 30;

struct Plan {
    up: Rect,
    path: Rect,
    list: Rect,
    field: Rect,
    yes: Rect,
    no: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let pad = scale.px(10);
    let (top, foot) = (scale.px(46), scale.px(52));
    let up = Rect::new(body.x + pad, body.y + scale.px(7), scale.px(32), scale.px(32));
    let path_x = up.right() + scale.px(8);
    let h = scale.px(32);
    let y = body.bottom() - foot + (foot - h) / 2;
    let w = min(scale.px(92), (body.w - 4 * pad) / 4);
    let no = Rect::new(body.right() - pad - w, y, w, h);
    let yes = no.moved(-w - scale.px(8), 0);
    Plan {
        up,
        path: Rect { x: path_x, w: body.right() - pad - path_x, ..up },
        list: Rect::new(body.x, body.y + top, body.w, max(body.h - top - foot, 0)),
        field: Rect::new(body.x + pad, y, yes.x - body.x - 2 * pad, h),
        yes,
        no,
    }
}

impl Picker {
    pub fn view(&self, scale: Scale, body: Rect) -> Rect {
        plan(scale, body).list
    }

    pub fn height(&self, scale: Scale) -> i32 {
        self.list.count as i32 * scale.px(ROW)
    }

    /// Where the name is typed.
    pub fn field(&self, scale: Scale, body: Rect) -> Rect {
        plan(scale, body).field
    }

    /// Starts in a folder. `name` is the first suggestion.
    pub fn open(&mut self, files: &Files, folder: Id, home: Id, saving: bool, name: &[u8]) {
        self.saving = saving as u32;
        self.message.clear();
        self.field.set(name);
        // Select the part before the dot, which is what people want to change.
        let dot = find_byte(name, b'.');
        self.field.select(0, dot);
        self.list.bin = 0;
        self.look(files, if files.is_there(folder) { folder } else { home });
    }

    fn look(&mut self, files: &Files, folder: Id) {
        self.list.folder = folder;
        self.row = NONE;
        self.refresh(files);
    }

    /// Looks at the folder again, because the files changed.
    pub fn refresh(&mut self, files: &Files) {
        if let Err(error) = self.list.refresh(files) {
            self.list.folder = Id::TOP;
            let _ = self.list.refresh(files);
            self.message.set(error.text());
        }
        if self.row >= self.list.count {
            self.row = NONE;
        }
    }

    pub fn folder(&self) -> Id {
        self.list.folder
    }

    pub fn name(&self) -> &[u8] {
        self.field.bytes()
    }

    /// Shows why the choice did not work out.
    pub fn complain(&mut self, text: &[u8]) {
        self.message.set(text);
    }

    /// Goes into a folder, which the choice turned out to be.
    pub fn enter(&mut self, files: &Files, folder: Id) {
        if self.saving == 0 {
            self.field.set(&[]);
        }
        self.look(files, folder);
    }

    fn choose(&mut self, files: &Files, row: u32) {
        self.row = row;
        let id = self.list.row(row);
        if id.exists() && !files.is_folder(id) {
            self.field.set(files.name(id));
        }
    }

    /// The highlighted row if the keyboard moved it, so that it can be scrolled to.
    pub fn cursor(&self, scale: Scale) -> Rect {
        let h = scale.px(ROW);
        Rect::new(0, self.row as i32 * h, 1, h)
    }

    pub fn has_cursor(&self) -> bool {
        self.row != NONE
    }

    fn agree(&mut self, files: &Files) -> Outcome {
        self.message.clear();
        let id = self.list.row(self.row);
        if files.is_folder(id) {
            self.enter(files, id);
            return Outcome::Nothing;
        }
        if self.field.bytes().is_empty() {
            self.message.set(b"Type a name first.");
            return Outcome::Nothing;
        }
        Outcome::Chosen
    }

    /// One of its buttons was pressed.
    pub fn press(&mut self, files: &Files, id: u32) -> Outcome {
        match id {
            UP => self.go_up(files),
            YES => return self.agree(files),
            NO => return Outcome::Cancelled,
            _ => {}
        }
        Outcome::Nothing
    }

    /// Everything else. `body` is the inside of the window, starting at 0, 0.
    #[allow(clippy::too_many_arguments)]
    pub fn event(
        &mut self,
        scale: Scale,
        metrics: &Metrics,
        body: Rect,
        files: &Files,
        clipboard: &mut Clipboard,
        held: u32,
        input: &Input,
    ) -> Outcome {
        let field = plan(scale, body).field;
        match input.act {
            Act::Press if input.part == FIELD => {
                self.row = NONE;
                self.field.press(metrics, scale, field, input.x, held & SHIFT != 0);
            }
            Act::Press if input.part == LIST => self.choose(files, NONE),
            Act::Press if input.part >= FILES => {
                self.choose(files, input.part - FILES);
                if input.code == 1 {
                    return self.agree(files);
                }
            }
            Act::Drag if input.part == FIELD => {
                self.field.press(metrics, scale, field, input.x, true);
            }
            Act::Press | Act::Drag | Act::Release | Act::Menu => {}
            Act::Char => {
                self.row = NONE;
                self.field.typed(input.code);
            }
            Act::Key => match input.code {
                key::ENTER => return self.agree(files),
                key::ESCAPE => return Outcome::Cancelled,
                key::UP if held & ALT != 0 => self.go_up(files),
                key::UP | key::DOWN if self.list.count > 0 => {
                    let last = self.list.count - 1;
                    let row = match self.row {
                        NONE => 0,
                        row if input.code == key::UP => row.saturating_sub(1),
                        row if row < last => row + 1,
                        _ => last,
                    };
                    self.choose(files, row);
                }
                code => self.field.key(code, held, clipboard),
            },
        }
        Outcome::Nothing
    }

    /// The name of the button that agrees.
    fn yes(&self) -> Words {
        if self.saving != 0 { words!("Save") } else { words!("Open") }
    }

    fn row_place(list: Rect, scale: Scale, scroll: i32, row: u32) -> Rect {
        let h = scale.px(ROW);
        let y = list.y - scroll + row as i32 * h;
        Rect::new(list.x + scale.px(6), y, list.w - scale.px(22), h).inset(1)
    }

    /// While it is open, these are the only parts of the window.
    pub fn parts(&self, scale: Scale, body: Rect, files: &Files, scroll: i32, ui: &mut Ui) {
        let plan = plan(scale, body);
        ui.add(Part::new(Widget::Tool, UP, plan.up).icon(Icon::Up), words!("Up one folder"));
        let mut path = Text::<PATH_TEXT>::new();
        if ui.reads() && files.path(self.list.folder, Style::Windows, &mut path).is_err() {
            path.clear();
        }
        ui.add_with(Part::new(Widget::Note, PATH, plan.path).with(OWN), b"Folder", path.bytes());
        if ui.open(Part::new(Widget::List, LIST, plan.list), words!("Files")) {
            let old = ui.narrow(plan.list, true);
            let mut row = (scroll / scale.px(ROW)) as u32;
            while row < self.list.count && !ui.is_done() {
                let place = Picker::row_place(plan.list, scale, scroll, row);
                if place.y >= plan.list.bottom() {
                    break;
                }
                let id = self.list.row(row);
                let kind: &[u8] = if files.is_folder(id) { b"folder" } else { b"file" };
                let part = Part::new(Widget::Row, FILES + row, place)
                    .when(self.row == row, CHOSEN)
                    .with(OWN);
                ui.add_with(part, files.windows_name(id), kind);
                row += 1;
            }
            ui.widen(old, true);
            ui.close();
        }
        if !self.message.is_empty() {
            let strip = Picker::strip(scale, plan.list);
            ui.add(Part::new(Widget::Note, MESSAGE, strip).with(OWN), self.message.bytes());
        }
        let field = Part::new(Widget::Field, FIELD, plan.field).with(OWN);
        ui.add_with(field, b"Name", self.field.bytes());
        ui.add(Part::new(Widget::Button, YES, plan.yes).with(MAIN), self.yes());
        ui.add(Part::new(Widget::Button, NO, plan.no), words!("Cancel"));
    }

    fn go_up(&mut self, files: &Files) {
        let up = files.parent(self.list.folder).unwrap_or(Id::TOP);
        self.look(files, up);
    }

    /// The place of the message: at the bottom of the list, over whatever is there.
    fn strip(scale: Scale, list: Rect) -> Rect {
        Rect { y: list.bottom() - scale.px(30), h: scale.px(30), ..list }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        p: &mut Painter,
        metrics: &Metrics,
        files: &Files,
        body: Rect,
        scroll: i32,
        mark: bool,
        pressed: u32,
    ) {
        p.fill(body, 0, p.colour(Role::Page));
        let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
        let plan = plan(p.scale, body);
        let mut path = Text::<PATH_TEXT>::new();
        if files.path(self.list.folder, Style::Windows, &mut path).is_err() {
            path.clear();
        }
        p.text(Face::Strong, plan.path, Align::Left, path.bytes(), text);
        let line = p.colour(Role::Outline);
        p.fill(Rect { h: 1, ..plan.list }, 0, line);
        p.fill(Rect { y: plan.list.bottom(), h: 1, ..plan.list }, 0, line);

        let old = p.narrow(plan.list);
        let mut row = (scroll / p.px(ROW)) as u32;
        while row < self.list.count {
            let back = Picker::row_place(plan.list, p.scale, scroll, row);
            let place = Rect { x: plan.list.x + 1, w: plan.list.w - 2, ..back };
            if place.y >= plan.list.bottom() {
                break;
            }
            let id = self.list.row(row);
            p.row(back, self.row == row, true);
            let size = p.px(16);
            let picture = Rect::new(place.x + p.px(16), place.y + (place.h - size) / 2, size, size);
            if files.is_folder(id) {
                icon::picture(p, Icon::YellowFolder, picture);
            } else {
                icon::picture(p, Icon::Paper, picture);
            }
            let left = picture.right() + p.px(8);
            let name = Rect { x: left, w: back.right() - left - p.px(8), ..place };
            p.text(Face::Body, name, Align::Left, files.windows_name(id), text);
            row += 1;
        }
        if self.list.count == 0 {
            let place = Rect { y: plan.list.y + p.px(20), h: p.px(30), ..plan.list };
            p.text(Face::Body, place, Align::Middle, words!("This folder is empty"), quiet);
        }
        if !self.message.is_empty() {
            let strip = Picker::strip(p.scale, plan.list);
            p.fill(strip, 0, p.colour(Role::Menu));
            let inside = Rect { x: strip.x + p.px(16), w: strip.w - p.px(32), ..strip };
            p.text(Face::Body, inside, Align::Left, self.message.bytes(), text);
        }
        p.widen(old);

        self.field.draw(p, metrics, plan.field, mark);
        let scale = p.scale;
        self.parts(scale, body, files, scroll, &mut Ui::paint(p, pressed));
    }

    pub fn check(&self) -> Result<(), &'static str> {
        if self.row != NONE && self.row >= self.list.count {
            return Err("an unknown file is highlighted");
        }
        self.field.check()
    }
}

/// The name a file gets if it was typed without an ending.
pub fn with_ending(name: &[u8], out: &mut Text<PATH_TEXT>) {
    add_ending(name, b".txt", out);
}

/// The same with another ending, which has three letters.
pub fn add_ending(name: &[u8], ending: &[u8], out: &mut Text<PATH_TEXT>) {
    out.set(name);
    let start = chos_shell::text::name_start(name);
    let last = &name[start..];
    if !last.is_empty() && find_byte(last, b'.') == last.len() && last.len() + 4 <= NAME_MAX {
        out.add(ending);
    }
}
