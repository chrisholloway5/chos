//! Everything on the screen that can be used or read, in one list: what it is, what it is
//! called, where it is and how it is set.
//!
//! The list is never stored. [`State::parts`](crate::state::State::parts) and the `parts`
//! of each program go through it from front to back and tell a [`Ui`] about each thing. What
//! the `Ui` then does depends on who asks:
//!
//! - the mouse asks what is at a place ([`Ui::find`]),
//! - the Tab key asks what comes next ([`Ui::walk`]),
//! - a program asks where one of its parts is ([`Ui::place`]),
//! - a reader asks for all of it in words ([`Ui::tell`]),
//! - and a program can let it draw the usual controls ([`Ui::paint`]).
//!
//! They all go through the same list, so they cannot disagree.

use chos_shell::text::Text;

use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max};
use crate::icon::{Icon, WEIGHT};
use crate::state::{Spot, State, Target};
use crate::theme::{Role, fade};
use crate::words;
use crate::words::Words;

/// A piece of the description of the screen. All of it at once is too much for one GPU
/// thread, so it is written down one piece after another.
pub struct Piece {
    /// How much comes before this piece.
    skip: usize,
    /// How much was written in all, also what does not fit in this piece.
    pub total: usize,
    pub text: Text<2048>,
}

impl Piece {
    pub const fn after(skip: usize) -> Piece {
        Piece { skip, total: 0, text: Text::new() }
    }

    fn add(&mut self, text: &[u8]) {
        let mut i = 0;
        while i < text.len() {
            if self.total >= self.skip && self.text.room() > 0 {
                self.text.push(text[i]);
            }
            self.total += 1;
            i += 1;
        }
    }
}

/// Room for one short text, such as the name of a choice.
pub type Label = Text<64>;

/// The kinds of thing there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Widget {
    Desktop = 0,
    /// These hold other things.
    Window = 1,
    Panel = 2,
    Menu = 3,
    List = 4,
    /// A row in a list or a table.
    Row = 5,
    Button = 6,
    Icon = 7,
    MenuItem = 8,
    TitleBar = 9,
    ScrollBar = 10,
    /// One line to type in.
    Field = 11,
    /// A whole page to type in, or something like it.
    Document = 12,
    Tab = 13,
    CheckBox = 14,
    Switch = 15,
    Slider = 16,
    /// A number with a button on either side to make it smaller or larger.
    Number = 17,
    /// A box that opens a list to choose from.
    Choice = 18,
    /// The head of a column, which sorts by it.
    Heading = 19,
    /// Something to read.
    Note = 20,
    /// Something to look at or draw on.
    Picture = 21,
    /// One of a few that stand together, of which one is chosen. The arrow keys go on to the
    /// next, which must have the next number.
    Option = 22,
    /// A button in a row of them at the top of a window.
    Tool = 23,
    /// A few words that answer a press, such as a name that opens something.
    Link = 24,
}

impl Widget {
    pub const fn name(self) -> Words {
        match self {
            Widget::Desktop => words!("desktop"),
            Widget::Window => words!("window"),
            Widget::Panel => words!("panel"),
            Widget::Menu => words!("menu"),
            Widget::List => words!("list"),
            Widget::Row => words!("row"),
            Widget::Button => words!("button"),
            Widget::Icon => words!("icon"),
            Widget::MenuItem => words!("menu item"),
            Widget::TitleBar => words!("title bar"),
            Widget::ScrollBar => words!("scroll bar"),
            Widget::Field => words!("text box"),
            Widget::Document => words!("text"),
            Widget::Tab => words!("tab"),
            Widget::CheckBox => words!("check box"),
            Widget::Switch => words!("switch"),
            Widget::Slider => words!("slider"),
            Widget::Number => words!("number box"),
            Widget::Choice => words!("drop-down"),
            Widget::Heading => words!("column"),
            Widget::Note => words!("note"),
            Widget::Picture => words!("picture"),
            Widget::Option => words!("option"),
            Widget::Tool | Widget::Link => words!("button"),
        }
    }

    /// True if a click, Enter or Space does something at once.
    pub const fn presses(self) -> bool {
        matches!(
            self,
            Widget::Button
                | Widget::Tab
                | Widget::CheckBox
                | Widget::Switch
                | Widget::Choice
                | Widget::Heading
                | Widget::Number
                | Widget::Option
                | Widget::Tool
                | Widget::Link
        )
    }

    /// True if the arrow keys make it smaller or larger.
    pub const fn adjusts(self) -> bool {
        matches!(self, Widget::Slider | Widget::Number)
    }

    /// True if the keyboard stays here after a click.
    pub const fn keeps_focus(self) -> bool {
        self.adjusts()
            || matches!(
                self,
                Widget::Tab
                    | Widget::CheckBox
                    | Widget::Switch
                    | Widget::Choice
                    | Widget::Option
                    | Widget::Picture
            )
    }

    /// True if what is typed goes here.
    pub const fn takes_typing(self) -> bool {
        matches!(self, Widget::Field | Widget::Document)
    }

    /// True if the Tab key stops here.
    const fn stops(self) -> bool {
        self.presses()
            || self.adjusts()
            || matches!(self, Widget::Field | Widget::Document | Widget::List | Widget::Picture)
    }
}

// What can be true of a part, one bit each.

/// It is the one chosen out of several.
pub const CHOSEN: u32 = 1;
/// A check box or switch that is on.
pub const ON: u32 = 2;
/// It cannot be used now.
pub const OFF: u32 = 4;
/// It has opened something.
pub const OPEN: u32 = 8;
/// The Tab key passes over it, because the keyboard reaches it in another way.
pub const PASS: u32 = 16;
/// The button that Enter presses.
pub const MAIN: u32 = 32;
/// The program draws this one itself, also where [`Ui::paint`] draws the others.
pub const OWN: u32 = 64;
/// A heading that sorts from the end to the start.
pub const DOWN: u32 = 128;
/// A heading over a column of numbers, which stand on the right.
pub const RIGHT: u32 = 256;

/// One thing on the screen.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Part {
    pub on: Target,
    pub widget: Widget,
    pub area: Rect,
    pub state: u32,
    /// For a slider or number box: the value, the smallest, the largest, and one step.
    pub value: [i32; 4],
    pub icon: Option<Icon>,
    /// 1 if it moves when the window is scrolled.
    pub moves: u32,
}

impl Part {
    pub const NONE: Part = Part::at(Target::NONE, Widget::Desktop, Rect::new(0, 0, 0, 0));

    /// Something inside the window of a program. `id` is a number that the program chooses.
    /// It must not be zero, and only one part of the window may have it.
    pub const fn new(widget: Widget, id: u32, area: Rect) -> Part {
        Part::at(Target { spot: Spot::Part, index: 0, edges: id }, widget, area)
    }

    /// Something outside the programs.
    pub const fn at(on: Target, widget: Widget, area: Rect) -> Part {
        Part { on, widget, area, state: 0, value: [0; 4], icon: None, moves: 0 }
    }

    /// The number that its program gave it.
    pub const fn id(&self) -> u32 {
        self.on.edges
    }

    /// Adds these bits if `on` is true.
    pub const fn when(self, on: bool, bits: u32) -> Part {
        Part { state: if on { self.state | bits } else { self.state }, ..self }
    }

    pub const fn with(self, bits: u32) -> Part {
        Part { state: self.state | bits, ..self }
    }

    pub const fn icon(self, icon: Icon) -> Part {
        Part { icon: Some(icon), ..self }
    }

    pub const fn value(self, now: i32, low: i32, high: i32, step: i32) -> Part {
        Part { value: [now, low, high, step], ..self }
    }

    pub const fn is(&self, bits: u32) -> bool {
        self.state & bits != 0
    }

    /// The value that a press at `x` on a slider means.
    pub fn slide(&self, scale: Scale, x: i32) -> i32 {
        let [_, low, high, step] = self.value;
        let track = slider_track(scale, self.area);
        let step = max(step, 1);
        let steps = (high - low) / step;
        let along = limit(x - track.x, 0, track.w) as i64;
        let near = (along * steps as i64 + track.w as i64 / 2) / max(track.w, 1) as i64;
        low + near as i32 * step
    }

    /// What a press at `x` on a number box adds to it.
    pub fn nudge(&self, scale: Scale, x: i32) -> i32 {
        let side = scale.px(NUDGE);
        if x < self.area.x + side {
            -self.value[3]
        } else if x >= self.area.right() - side {
            self.value[3]
        } else {
            0
        }
    }
}

/// How wide the two ends of a number box are, at 100%.
const NUDGE: i32 = 32;

fn slider_track(scale: Scale, area: Rect) -> Rect {
    area.inset(scale.px(8)).middle(area.w - 2 * scale.px(8), scale.px(4))
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Mode {
    Find = 0,
    Place = 1,
    Walk = 2,
    Tell = 3,
    Paint = 4,
}

/// Goes through the list with one question in mind.
pub struct Ui<'a, 'p> {
    mode: Mode,
    /// The window that is being gone through.
    pub slot: u32,
    x: i32,
    y: i32,
    /// Only what is in here can be hit or painted.
    clip: Rect,
    moving: u32,
    /// The part to look for, or to walk on from.
    want: Target,
    back: bool,
    passed: bool,
    found: Part,
    has: bool,
    first: Part,
    has_first: bool,
    last: Part,
    done: bool,
    depth: u32,
    /// How many parts there were, and how many of them had no name.
    pub count: u32,
    pub nameless: u32,
    out: Option<&'a mut Piece>,
    painter: Option<&'a mut Painter<'p>>,
    /// The part that the mouse went down on.
    pressed: u32,
}

/// Further than any screen.
const ALL: Rect = Rect::new(-(1 << 24), -(1 << 24), 1 << 25, 1 << 25);

impl<'a, 'p> Ui<'a, 'p> {
    fn new(mode: Mode) -> Self {
        Ui {
            mode,
            slot: 0,
            x: 0,
            y: 0,
            clip: ALL,
            moving: 0,
            want: Target::NONE,
            back: false,
            passed: false,
            found: Part::NONE,
            has: false,
            first: Part::NONE,
            has_first: false,
            last: Part::NONE,
            done: false,
            depth: 0,
            count: 0,
            nameless: 0,
            out: None,
            painter: None,
            pressed: 0,
        }
    }

    /// Looks for what is at a place.
    pub fn find(x: i32, y: i32) -> Self {
        Ui { x, y, ..Ui::new(Mode::Find) }
    }

    /// Looks for one part.
    pub fn place(want: Target) -> Self {
        Ui { want, ..Ui::new(Mode::Place) }
    }

    /// Looks for the next place where the Tab key stops, or the one before. After the last
    /// one comes the first.
    pub fn walk(from: Target, back: bool) -> Self {
        Ui { want: from, back, ..Ui::new(Mode::Walk) }
    }

    /// Writes everything down, one line for each part. See [`State::describe`].
    pub fn tell(out: &'a mut Piece) -> Self {
        Ui { out: Some(out), ..Ui::new(Mode::Tell) }
    }

    /// Draws the parts that look the same everywhere.
    pub fn paint(painter: &'a mut Painter<'p>, pressed: u32) -> Self {
        Ui { painter: Some(painter), pressed, ..Ui::new(Mode::Paint) }
    }

    /// What was found, if anything.
    pub fn answer(&self) -> Option<Part> {
        if matches!(self.mode, Mode::Walk) && !self.has {
            if !self.has_first {
                return None;
            }
            return Some(if self.back { self.last } else { self.first });
        }
        if self.has { Some(self.found) } else { None }
    }

    /// True once there is nothing more to look for, so that long lists can stop early.
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// True if the edges of windows matter, which nobody reads or tabs to.
    pub fn finds(&self) -> bool {
        matches!(self.mode, Mode::Find) && !self.done
    }

    /// The place that [`Ui::find`] looks at.
    pub fn at(&self) -> [i32; 2] {
        [self.x, self.y]
    }

    /// True if somebody will read the names. If not, there is no need to work them out.
    pub fn reads(&self) -> bool {
        matches!(self.mode, Mode::Tell | Mode::Paint)
    }

    /// Takes this as the answer at once.
    pub fn take(&mut self, on: Target, area: Rect) {
        self.found = Part::at(on, Widget::Window, area);
        self.has = true;
        self.done = true;
    }

    /// From now on, only what is in `view` can be hit or seen. `moves` says that it moves
    /// when the window is scrolled. Give back the answer to [`Ui::widen`].
    pub fn narrow(&mut self, view: Rect, moves: bool) -> Rect {
        let old = self.clip;
        self.clip = old.meet(&view);
        self.moving += moves as u32;
        old
    }

    pub fn widen(&mut self, old: Rect, moves: bool) {
        self.clip = old;
        self.moving -= moves as u32;
    }

    /// Something that holds other parts, which follow until [`Ui::close`]. Returns false if
    /// they can be left out, and then there is no `close`.
    pub fn open(&mut self, part: Part, name: impl AsRef<[u8]>) -> bool {
        if self.done {
            return false;
        }
        let part = self.placed(part);
        match self.mode {
            Mode::Walk if part.widget.stops() && !part.is(OFF | PASS) => self.step(part),
            Mode::Find => {
                if !part.area.meet(&self.clip).contains(self.x, self.y) {
                    return false;
                }
                self.found = part;
                self.has = true;
            }
            Mode::Place if part.on.same(&self.want) => {
                self.found = part;
                self.has = true;
                self.done = true;
                return false;
            }
            Mode::Tell => {
                self.write(&part, name.as_ref(), &[]);
                self.depth += 1;
            }
            _ => {}
        }
        true
    }

    pub fn close(&mut self) {
        match self.mode {
            // The place is in here. If it is on nothing else, then it is on this itself.
            Mode::Find => self.done = true,
            Mode::Tell => self.depth -= 1,
            _ => {}
        }
    }

    pub fn add(&mut self, part: Part, name: impl AsRef<[u8]>) {
        self.add_with(part, name.as_ref(), &[]);
    }

    /// `text` is what is in it now, such as the words in a text box.
    pub fn add_with(&mut self, part: Part, name: &[u8], text: &[u8]) {
        if self.done {
            return;
        }
        let part = self.placed(part);
        match self.mode {
            Mode::Find => {
                if part.area.meet(&self.clip).contains(self.x, self.y) {
                    self.found = part;
                    self.has = true;
                    self.done = true;
                }
            }
            Mode::Place => {
                if part.on.same(&self.want) {
                    self.found = part;
                    self.has = true;
                    self.done = true;
                }
            }
            Mode::Walk => {
                if part.widget.stops() && !part.is(OFF | PASS) && part.area.w > 0 {
                    self.step(part);
                }
            }
            Mode::Tell => self.write(&part, name, text),
            Mode::Paint => {
                let seen = part.area.meet(&self.clip);
                let pressed = self.pressed != 0 && self.pressed == part.id();
                if seen.w > 0
                    && seen.h > 0
                    && !part.is(OWN)
                    && let Some(p) = &mut self.painter
                {
                    let old = p.narrow(self.clip);
                    paint(p, &part, name, text, pressed);
                    p.widen(old);
                }
            }
        }
    }

    /// Adds what the program need not know: its window, and whether this part moves.
    fn placed(&self, mut part: Part) -> Part {
        if matches!(part.on.spot, Spot::Part) {
            part.on.index = self.slot;
        }
        part.moves = (self.moving > 0) as u32;
        part
    }

    fn step(&mut self, part: Part) {
        if part.on.same(&self.want) {
            self.passed = true;
            if self.back && self.has_first {
                self.found = self.last;
                self.has = true;
                self.done = true;
            }
            if !self.has_first {
                self.first = part;
                self.has_first = true;
            }
            self.last = part;
            return;
        }
        if self.passed && !self.back {
            self.found = part;
            self.has = true;
            self.done = true;
            return;
        }
        if !self.has_first {
            self.first = part;
            self.has_first = true;
        }
        self.last = part;
    }

    /// One line, such as `button: Save, not available`.
    fn write(&mut self, part: &Part, name: &[u8], text: &[u8]) {
        self.count += 1;
        if name.is_empty() {
            self.nameless += 1;
        }
        let depth = self.depth;
        let Some(out) = &mut self.out else { return };
        let mut i = 0;
        while i < depth {
            out.add(b"  ");
            i += 1;
        }
        out.add(part.widget.name().bytes());
        out.add(b": ");
        out.add(name);
        if !text.is_empty() {
            out.add(b", ");
            out.add(text);
        } else if part.widget.adjusts() || matches!(part.widget, Widget::ScrollBar) {
            out.add(b", ");
            out.add(signed(part.value[0]).bytes());
        }
        if part.widget.adjusts() {
            out.add(b", from ");
            out.add(signed(part.value[1]).bytes());
            out.add(b" to ");
            out.add(signed(part.value[2]).bytes());
        }
        if matches!(part.widget, Widget::CheckBox | Widget::Switch) {
            out.add(if part.is(ON) { b", on" } else { b", off" });
        }
        if part.is(CHOSEN) {
            out.add(match part.widget {
                Widget::Window => b", in use".as_slice(),
                Widget::Heading if part.is(DOWN) => b", sorted downwards",
                Widget::Heading => b", sorted",
                _ => b", chosen",
            });
        }
        if part.is(OPEN) {
            out.add(b", open");
        }
        if part.is(OFF) {
            out.add(b", not available now");
        }
        out.add(b"\n");
    }
}

fn signed(value: i32) -> Text<12> {
    let mut out = Text::new();
    if value < 0 {
        out.push(b'-');
    }
    out.number(value.unsigned_abs() as u64);
    out
}

impl State {
    /// Everything on the screen in words, one piece at a time. `piece` is cut off in the
    /// middle of a line if it is full.
    pub fn describe_piece(&self, piece: &mut Piece) -> Counts {
        let mut ui = Ui::tell(piece);
        self.parts(&mut ui);
        Counts { parts: ui.count, nameless: ui.nameless }
    }

    /// Puts the whole screen in words for the Terminal, as far as there is room.
    pub fn describe(&mut self) {
        self.apps.system.told.clear();
        loop {
            let mut piece = Piece::after(self.apps.system.told.len());
            self.describe_piece(&mut piece);
            self.apps.system.told.add(piece.text.bytes());
            let done = self.apps.system.told.len();
            if done >= piece.total || self.apps.system.told.room() == 0 {
                return;
            }
        }
    }
}

/// How many parts there were, and how many of them had no name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    pub parts: u32,
    pub nameless: u32,
}

// ---- How the usual controls look ----

fn paint(p: &mut Painter, part: &Part, name: &[u8], text: &[u8], pressed: bool) {
    let off = part.is(OFF);
    let strength = if off { 45 } else { 100 };
    let (ink, quiet) =
        (fade(p.colour(Role::Text), strength), fade(p.colour(Role::Quiet), strength));
    let area = part.area;
    let lit = p.over(&area) && !off;
    match part.widget {
        Widget::Button => {
            let main = part.is(MAIN) && !off;
            let label: &[u8] = if part.icon.is_some() { &[] } else { name };
            if part.is(CHOSEN) {
                p.fill(area, p.px(5), p.colour(Role::Chosen));
            }
            let plain = part.icon.is_some() && !main;
            if off {
                if !plain {
                    p.fill(area, p.px(5), fade(p.colour(Role::Control), 60));
                    p.outline(area, p.px(5), 1.0, p.colour(Role::Outline));
                }
                p.text(Face::Body, area.inset(p.px(4)), Align::Middle, label, ink);
            } else if plain {
                // Buttons with only an icon have no box of their own until the mouse is there.
                p.hover(area, p.px(5), pressed);
            } else {
                p.button(area, label, main, pressed);
            }
            if let Some(icon) = part.icon {
                let size = p.px(18);
                let ink = if main { p.look.on_accent() } else { ink };
                p.icon(icon, area.middle(size, size), WEIGHT, ink);
            }
        }
        Widget::Tool => {
            if !off {
                p.hover(area, p.px(5), pressed);
            }
            // Without room for the name, there is only the icon.
            let label: &[u8] = if area.w > p.px(36) { name } else { &[] };
            p.labelled(area, part.icon.unwrap_or(Icon::Mark), label, ink);
        }
        Widget::Link => {
            p.hover(area, p.px(5), pressed);
            p.text(Face::Body, area.inset(p.px(4)), Align::Middle, name, p.look.accent());
        }
        Widget::Option => {
            let chosen = part.is(CHOSEN);
            if chosen {
                p.fill(area, p.px(5), p.look.accent());
            } else {
                p.hover(area, p.px(5), pressed);
            }
            let ink = if chosen { p.look.on_accent() } else { ink };
            p.text(Face::Body, area, Align::Middle, name, ink);
        }
        Widget::Tab => {
            p.hover(area, p.px(5), pressed);
            let chosen = part.is(CHOSEN);
            let (face, colour) = if chosen { (Face::Strong, ink) } else { (Face::Body, quiet) };
            p.text(face, area, Align::Middle, name, colour);
            if chosen {
                let w = area.w - 2 * p.px(12);
                let line = Rect::new(area.x + p.px(12), area.bottom() - p.px(3), w, p.px(3));
                p.fill(line, p.px(1), p.look.accent());
            }
        }
        Widget::CheckBox => {
            let size = p.px(20);
            let tick = Rect::new(area.x, area.y + (area.h - size) / 2, size, size);
            let on = part.is(ON);
            tick_box(p, tick, on, strength);
            if lit {
                p.fill(tick, p.px(4), p.colour(if pressed { Role::Press } else { Role::Hover }));
            }
            let x = tick.right() + p.px(10);
            let label = Rect { x, w: area.right() - x, ..area };
            p.text(Face::Body, label, Align::Left, name, ink);
        }
        Widget::Switch => {
            let (w, h) = (p.px(40), p.px(20));
            let pill = Rect::new(area.right() - w, area.y + (area.h - h) / 2, w, h);
            switch(p, pill, part.is(ON), lit, strength);
            let word = if part.is(ON) { words!("On") } else { words!("Off") };
            let label = Rect { w: area.w - w - p.px(12), ..area };
            p.text(Face::Body, label, Align::Right, word, ink);
        }
        Widget::Slider => {
            let track = slider_track(p.scale, area);
            let [now, low, high, _] = part.value;
            let along = limit(now, low, high) - low;
            let at = (track.w as i64 * along as i64 / max(high - low, 1) as i64) as i32;
            let accent = fade(p.look.accent(), strength);
            p.fill(track, p.px(2), p.colour(Role::Outline));
            p.fill(Rect { w: at, ..track }, p.px(2), accent);
            let size = p.px(if lit { 20 } else { 18 });
            let y = area.y + (area.h - size) / 2;
            let knob = Rect::new(track.x + at - size / 2, y, size, size);
            p.fill(knob, size / 2, p.colour(Role::Control));
            p.outline(knob, size / 2, 1.0, p.colour(Role::Edge));
            let dot = knob.middle(size * 5 / 9, size * 5 / 9);
            p.fill(dot, dot.w / 2, accent);
        }
        Widget::Number => {
            let round = p.px(5);
            p.fill(area, round, p.colour(Role::Control));
            p.outline(area, round, 1.0, p.colour(Role::Outline));
            let side = p.px(NUDGE);
            let ends = [Rect { w: side, ..area }, Rect { x: area.right() - side, w: side, ..area }];
            let mut i = 0;
            while i < 2 {
                let end = [part.value[1], part.value[2]][i];
                let can = !off && part.value[0] != end;
                if can {
                    p.hover(ends[i].inset(p.px(2)), p.px(4), pressed);
                }
                let mark = ends[i].middle(p.px(14), p.px(14));
                let icon = if i == 0 { Icon::Minus } else { Icon::Plus };
                p.icon(icon, mark, WEIGHT, fade(ink, if can { 100 } else { 40 }));
                i += 1;
            }
            let mut value = Label::new();
            if text.is_empty() {
                value.add(signed(part.value[0]).bytes());
            } else {
                value.add(text);
            }
            let middle = Rect { x: area.x + side, w: area.w - 2 * side, ..area };
            p.text(Face::Body, middle, Align::Middle, value.bytes(), ink);
        }
        Widget::Choice => {
            let round = p.px(5);
            p.fill(area, round, p.colour(Role::Control));
            p.outline(area, round, 1.0, p.colour(Role::Outline));
            p.hover(area, round, pressed || part.is(OPEN));
            let size = p.px(14);
            let x = area.right() - size - p.px(10);
            let mark = Rect::new(x, area.y + (area.h - size) / 2, size, size);
            p.icon(Icon::Down, mark, WEIGHT, quiet);
            let left = area.x + p.px(12);
            let label = Rect { x: left, w: mark.x - left - p.px(6), ..area };
            p.text(Face::Body, label, Align::Left, text, ink);
        }
        Widget::Heading => {
            p.hover(area, p.px(4), pressed);
            let align = if part.is(RIGHT) { Align::Right } else { Align::Left };
            p.text(Face::Caption, area, align, name, quiet);
            if part.is(CHOSEN) {
                // The arrow stands on the side of the name that has room.
                let (size, gap) = (p.px(12), p.px(4));
                let wide = p.width(Face::Caption, name) + gap;
                let right = part.is(RIGHT);
                let x = if right { area.right() - wide - size } else { area.x + wide };
                let mark = Rect::new(x, area.y + (area.h - size) / 2, size, size);
                let icon = if part.is(DOWN) { Icon::Down } else { Icon::Higher };
                p.icon(icon, mark, WEIGHT, quiet);
            }
        }
        Widget::Row => {
            p.row(area, part.is(CHOSEN), true);
            let inside = Rect { x: area.x + p.px(12), w: area.w - p.px(24), ..area };
            p.text(Face::Body, inside, Align::Left, name, ink);
            p.text(Face::Body, inside, Align::Right, text, quiet);
        }
        Widget::Note => p.text(Face::Body, area, Align::Left, name, ink),
        _ => {}
    }
}

fn tick_box(p: &mut Painter, area: Rect, on: bool, strength: u32) {
    let round = p.px(4);
    if on {
        p.fill(area, round, fade(p.look.accent(), strength));
        p.icon(Icon::Tick, area.inset(p.px(3)), 3.0, p.look.on_accent());
    } else {
        p.fill(area, round, p.colour(Role::Control));
        p.outline(area, round, p.px(1) as f32, fade(p.colour(Role::Quiet), strength));
    }
}

/// The pill with a knob that shows whether something is on.
pub fn switch(p: &mut Painter, area: Rect, on: bool, lit: bool, strength: u32) {
    let round = area.h / 2;
    let size = area.h - 2 * p.px(if lit { 3 } else { 4 });
    let y = area.y + (area.h - size) / 2;
    let gap = (area.h - size) / 2;
    if on {
        p.fill(area, round, fade(p.look.accent(), strength));
        let knob = Rect::new(area.right() - gap - size, y, size, size);
        p.fill(knob, size / 2, p.look.on_accent());
    } else {
        p.fill(area, round, p.colour(Role::Control));
        p.outline(area, round, p.px(1) as f32, fade(p.colour(Role::Quiet), strength));
        let knob = Rect::new(area.x + gap, y, size, size);
        p.fill(knob, size / 2, fade(p.colour(Role::Quiet), strength));
    }
}
