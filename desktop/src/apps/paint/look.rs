//! Where everything in Paint is, and what it looks like.

use chos_shell::text::Text;

use super::*;
use crate::ask::Ask;
use crate::control::{CHOSEN, MAIN, OFF, ON, OPEN as OPENED, OWN, PASS, Part, Widget};
use crate::draw::{AWAY, Align};
use crate::font::{Face, set_number};
use crate::geom::Scale;
use crate::icon::WEIGHT;
use crate::theme::Role;
use crate::toolbar::{self, Tool as Button};

/// The room around the canvas, at 100%.
pub const MARGIN: i32 = 16;

// ---- The tools ----

pub struct ToolInfo {
    icon: Icon,
    name: Words,
    /// The letter that chooses it.
    pub key: u8,
    /// What to do with it.
    hint: Words,
}

pub fn tool(number: u32) -> ToolInfo {
    let (icon, name, key, hint) = match number {
        SELECT => (
            Icon::Select,
            words!("Select (S)"),
            b's',
            words!("Drag to select a part. Drag what is selected to move it."),
        ),
        PENCIL => (
            Icon::Rename,
            words!("Pencil (P)"),
            b'p',
            words!("Drag to draw a sharp line, pixel by pixel."),
        ),
        BRUSH => (Icon::Brush, words!("Brush (B)"), b'b', words!("Drag to draw a smooth line.")),
        ERASER => (
            Icon::Eraser,
            words!("Eraser (E)"),
            b'e',
            words!("Drag to draw with the second colour."),
        ),
        BUCKET => (
            Icon::Bucket,
            words!("Fill (F)"),
            b'f',
            words!("Click on a colour to fill everything around it that looks like it."),
        ),
        DROPPER => (
            Icon::Dropper,
            words!("Pick a colour (K)"),
            b'k',
            words!("Click on a colour in the picture to draw with it."),
        ),
        LETTERS => (
            Icon::Letter,
            words!("Text (T)"),
            b't',
            words!("Click where the text should start, and type."),
        ),
        LINE => (Icon::Stroke, words!("Line (L)"), b'l', words!("Drag to draw a straight line.")),
        BOX => (Icon::Square, words!("Rectangle (R)"), b'r', words!("Drag from corner to corner.")),
        _ => (Icon::Ellipse, words!("Ellipse (O)"), b'o', words!("Drag from corner to corner.")),
    };
    ToolInfo { icon, name, key, hint }
}

pub fn has_width(tool: u32) -> bool {
    matches!(tool, PENCIL | BRUSH | ERASER | LINE | BOX | ELLIPSE)
}

/// The sizes of letters, in pixels of the picture. They are the ones that the fonts have.
pub const LETTER_SETS: [u32; 6] = [
    set_number(Face::Caption, 0),
    set_number(Face::Body, 0),
    set_number(Face::Subtitle, 0),
    set_number(Face::Title, 0),
    set_number(Face::Title, 2),
    set_number(Face::Mono, 0),
];

pub fn letter_set(number: u32) -> u32 {
    LETTER_SETS[number as usize % LETTER_SETS.len()]
}

fn choice_name(id: u32, number: u32) -> Words {
    if id == INSIDE {
        return match number {
            canvas::OUTLINE => words!("Outline only"),
            canvas::FILLED => words!("Filled"),
            _ => words!("Both colours"),
        };
    }
    match number {
        0 => words!("12"),
        1 => words!("14"),
        2 => words!("20"),
        3 => words!("28"),
        4 => words!("42"),
        _ => words!("14, for code"),
    }
}

pub fn option(id: u32, number: u32, out: &mut Label) {
    out.add(choice_name(id, number).bytes());
}

// ---- The colours ----

pub const COLOUR_COUNT: u32 = 20;

pub fn colour(number: u32) -> (u32, Words) {
    match number {
        0 => (0x000000, words!("Black")),
        1 => (0x5f6673, words!("Dark grey")),
        2 => (0x8b1e2d, words!("Dark red")),
        3 => (0xe03c3c, words!("Red")),
        4 => (0xf08a24, words!("Orange")),
        5 => (0xf7d13d, words!("Yellow")),
        6 => (0x1f6b3f, words!("Dark green")),
        7 => (0x3aa655, words!("Green")),
        8 => (0x1d7f8c, words!("Teal")),
        9 => (0x23408e, words!("Navy")),
        10 => (0xffffff, words!("White")),
        11 => (0xc9ced6, words!("Light grey")),
        12 => (0x8a5a3b, words!("Brown")),
        13 => (0xf5a3b7, words!("Pink")),
        14 => (0xe0b46a, words!("Sand")),
        15 => (0xfbeec2, words!("Cream")),
        16 => (0xa6d854, words!("Lime")),
        17 => (0x8fd0f0, words!("Sky blue")),
        18 => (0x3a6fd8, words!("Blue")),
        _ => (0x8e5bc7, words!("Purple")),
    }
}

/// The name of a colour, or its number.
fn colour_name(value: u32) -> Text<12> {
    let mut out = Text::new();
    let mut i = 0;
    while i < COLOUR_COUNT {
        let (known, name) = colour(i);
        if known == value {
            out.set(name.bytes());
            return out;
        }
        i += 1;
    }
    out.push(b'#');
    let mut shift = 24;
    while shift > 0 {
        shift -= 4;
        let digit = (value >> shift & 15) as u8;
        out.push(if digit < 10 { b'0' + digit } else { b'A' + digit - 10 });
    }
    out
}

/// The place of the colour in use among those at the bottom, or the count if it is not there.
fn colour_in_use(me: &State) -> u32 {
    let mut i = 0;
    while i < COLOUR_COUNT && colour(i).0 != me.colours[me.which as usize] {
        i += 1;
    }
    i
}

// ---- Where things are ----

pub struct Plan {
    tools: Rect,
    /// What can be set about the tool in use.
    options: Rect,
    side: Rect,
    pub view: Rect,
    /// The bar that scrolls to the side. Empty if it is not needed.
    across: Rect,
    /// How far that goes.
    pub aside: i32,
    colours: Rect,
    foot: Rect,
    /// The whole canvas, also what cannot be seen now.
    pub canvas: Rect,
}

impl Plan {
    pub fn canvas_at(&self, x: i32, y: i32) -> bool {
        self.view.contains(x, y) && self.canvas.contains(x, y)
    }
}

/// How large the canvas is shown.
pub fn shown(me: &State, whole: &Rect) -> [i32; 2] {
    let find = |v: i32| if v > 0 { max(v * me.zoom / 100, 1) } else { 0 };
    [find(whole.w), find(whole.h)]
}

pub fn plan(state: &Desktop, slot: u32, body: Rect) -> Plan {
    let me = &state.apps.paint[slot as usize];
    let scale = state.scale();
    let pad = scale.px(6);
    let [bar, options, row, foot] = [42, 40, 56, 26].map(|v| scale.px(v));
    let top = body.y + bar + options;
    let side = tool_columns(scale, body.bottom() - foot - row - top) * scale.px(TOOL) + 2 * pad;
    let rest = Rect::new(
        body.x + side,
        top,
        max(body.w - side, 0),
        max(body.bottom() - foot - row - top, 0),
    );
    let margin = scale.px(MARGIN);
    let [w, h] = shown(me, &state.picture(me.canvas.now));
    let aside = max(w + 2 * margin - rest.w, 0);
    let strip = if aside > 0 { scale.px(14) } else { 0 };
    let view = Rect { h: max(rest.h - strip, 0), ..rest };
    let scroll = if me.picking != 0 { 0 } else { state.window(slot).scroll };
    let x = if aside > 0 { view.x + margin - me.aside } else { view.x + (view.w - w) / 2 };
    let fits = h + 2 * margin <= view.h;
    let y = if fits { view.y + (view.h - h) / 2 } else { view.y + margin - scroll };
    Plan {
        tools: Rect::new(body.x + pad, body.y + scale.px(4), body.w - 2 * pad, scale.px(32)),
        options: Rect::new(
            body.x + pad,
            body.y + bar + scale.px(4),
            body.w - 2 * pad,
            scale.px(30),
        ),
        side: Rect { x: body.x, w: side, ..rest },
        view,
        across: Rect { y: view.bottom(), h: strip, ..view },
        aside,
        colours: Rect::new(body.x, rest.bottom(), body.w, row),
        foot: Rect::new(body.x, body.bottom() - foot, body.w, foot),
        canvas: Rect::new(x, y, w, h),
    }
}

/// Where a pixel of the picture is in the window. `canvas` is from [`Plan`].
pub fn place(canvas: &Rect, zoom: i32, at: [i32; 2]) -> Rect {
    let find = |v: i32| (v * zoom).div_euclid(100);
    let (x, y) = (find(at[0]), find(at[1]));
    Rect::new(canvas.x + x, canvas.y + y, max(find(at[0] + 1) - x, 1), max(find(at[1] + 1) - y, 1))
}

fn place_area(canvas: &Rect, zoom: i32, area: &Rect) -> Rect {
    let from = place(canvas, zoom, [area.x, area.y]);
    let to = place(canvas, zoom, [area.right(), area.bottom()]);
    Rect::new(from.x, from.y, max(to.x - from.x, 1), max(to.y - from.y, 1))
}

/// The size of the button of a tool.
const TOOL: i32 = 36;

/// Two, or more if the screen is so small that five rows do not fit.
fn tool_columns(scale: Scale, height: i32) -> i32 {
    let count = TOOL_COUNT as i32;
    let rows = limit(height / scale.px(TOOL), 1, count / 2);
    (count + rows - 1) / rows
}

fn tool_place(scale: Scale, plan: &Plan, number: u32) -> Rect {
    let size = scale.px(TOOL);
    let columns = tool_columns(scale, plan.side.h);
    let (column, row) = (number as i32 % columns, number as i32 / columns);
    let x = plan.side.x + scale.px(6) + column * size;
    Rect::new(x, plan.side.y + row * size, size, size).inset(1)
}

/// The two colours in use: 0 is the one that draws.
fn pot(scale: Scale, plan: &Plan, number: u32) -> Rect {
    let size = scale.px(34);
    let x = plan.colours.x + scale.px(12) + number as i32 * (size + scale.px(6));
    Rect::new(x, plan.colours.y + scale.px(11), size, size)
}

/// The buttons next to them: to exchange the two, and for the sliders.
fn pot_button(scale: Scale, plan: &Plan, number: i32) -> Rect {
    let size = scale.px(32);
    let x = pot(scale, plan, 1).right() + scale.px(6) + number * size;
    Rect::new(x, plan.colours.y + scale.px(12), size, size)
}

fn swatch(scale: Scale, plan: &Plan, number: u32) -> Rect {
    let size = scale.px(24);
    let x = pot_button(scale, plan, 2).x + scale.px(10) + number as i32 % 10 * size;
    let y = plan.colours.y + scale.px(4) + number as i32 / 10 * size;
    Rect::new(x, y, size, size)
}

fn mixer(scale: Scale, plan: &Plan) -> Rect {
    let (w, h, gap) =
        (min(scale.px(320), plan.colours.w - scale.px(16)), scale.px(124), scale.px(8));
    Rect::new(plan.colours.x + gap, plan.colours.y - gap - h, w, h)
}

pub struct SizePlan {
    panel: Rect,
    pub fields: [Rect; 2],
    stretch: Rect,
    buttons: [Rect; 2],
    note: Rect,
}

pub fn size_plan(scale: Scale, body: Rect) -> SizePlan {
    let panel = body.middle(min(scale.px(420), body.w - scale.px(16)), scale.px(234));
    let pad = scale.px(20);
    let wide = (panel.w - 2 * pad - scale.px(16)) / 2;
    let field = |i: i32| {
        let x = panel.x + pad + i * (wide + scale.px(16));
        Rect::new(x, panel.y + scale.px(76), wide, scale.px(32))
    };
    let button = |i: i32| {
        let w = scale.px(108);
        let x = panel.right() - pad - (2 - i) * w - (1 - i) * scale.px(8);
        Rect::new(x, panel.bottom() - scale.px(48), w, scale.px(32))
    };
    let line = |y: i32, h: i32| {
        Rect::new(panel.x + pad, panel.y + scale.px(y), panel.w - 2 * pad, scale.px(h))
    };
    SizePlan {
        panel,
        fields: [field(0), field(1)],
        stretch: line(116, 30),
        buttons: [button(0), button(1)],
        note: line(148, 22),
    }
}

// ---- What there is ----

fn tools(state: &Desktop, slot: u32) -> [Button; 16] {
    let me = &state.apps.paint[slot as usize];
    let ready = is_ready(me);
    let can = |action: Action| This::can(state, slot, action);
    [
        Button::new(NEW, Icon::NewPage, words!("New picture"), me.filling == 0),
        Button::new(OPEN, Icon::Folder, words!("Open"), can(Action::Open)).named(),
        Button::new(SAVE, Icon::Save, words!("Save"), ready).named(),
        Button::new(SAVE_AS, Icon::Download, words!("Save as"), ready).named(),
        Button::GAP,
        Button::new(UNDO, Icon::Undo, words!("Undo"), can(Action::Undo)).named(),
        Button::new(REDO, Icon::Redo, words!("Redo"), can(Action::Redo)).named(),
        Button::GAP,
        Button::new(OUT, Icon::ZoomOut, words!("Zoom out"), ready && me.zoom > ZOOMS[0]),
        Button::new(IN, Icon::ZoomIn, words!("Zoom in"), ready && me.zoom < 1600),
        Button::new(REAL, Icon::Fit, words!("Show it at its real size"), ready && me.zoom != 100),
        Button::GAP,
        Button::new(RESIZE, Icon::NewSize, words!("New size"), ready).named(),
        Button::new(TURN, Icon::Turn, words!("Rotate"), ready).named(),
        Button::new(ACROSS, Icon::Across, words!("Flip left to right"), ready),
        Button::new(OVER, Icon::Over, words!("Flip top to bottom"), ready),
    ]
}

/// What can be done with a selection.
fn select_tools(state: &Desktop, slot: u32) -> [Button; 7] {
    let me = &state.apps.paint[slot as usize];
    let can = |action: Action| This::can(state, slot, action);
    [
        Button::new(ALL, Icon::Select, words!("Select all"), is_ready(me)).named(),
        Button::GAP,
        Button::new(CUT, Icon::Cut, words!("Cut"), can(Action::Cut)).named(),
        Button::new(COPY, Icon::Copy, words!("Copy"), can(Action::Copy)).named(),
        Button::new(PASTE, Icon::Paste, words!("Paste"), can(Action::Paste)).named(),
        Button::new(CROP, Icon::Crop, words!("Keep only this"), can(Action::Copy)).named(),
        Button::new(REMOVE, Icon::Bin, words!("Delete"), can(Action::Delete)).named(),
    ]
}

/// The words on the buttons of a question, and how many there are.
pub fn buttons(about: u32) -> ([Words; 3], u32) {
    match about {
        UNSAVED => ([words!("Save"), words!("Don't save"), words!("Cancel")], 3),
        _ => ([words!("Replace"), words!("Cancel"), words!("")], 2),
    }
}

fn question(me: &State, out: &mut Text<120>) -> Words {
    match me.ask.about {
        UNSAVED => {
            out.add(b"Save the changes to ");
            out.add(if me.name.is_empty() { b"this picture" } else { me.name.bytes() });
            out.add(b"?");
            words!("If you don't, they are lost.")
        }
        EXISTS => {
            out.add(b"Replace the file with that name?");
            words!("There is one already. What is in it now will be lost.")
        }
        _ => {
            out.add(b"Something else has changed this file.");
            words!("If you replace it, the other changes are lost.")
        }
    }
}

/// What is said at the bottom on the left.
fn say(state: &Desktop, slot: u32, out: &mut Text<120>) {
    let me = &state.apps.paint[slot as usize];
    if let Some(percent) = state.reading(me.canvas.now) {
        out.add(b"Reading, ");
        out.number(percent as u64);
        out.add(b"%");
    } else if me.filling != 0 {
        out.add(b"Filling. Escape stops it.");
    } else if !me.message.is_empty() {
        out.add(me.message.bytes());
    } else if me.writing != 0 {
        out.add(b"Type. Enter starts a new line, and Escape takes this one away.");
    } else if me.by_keys != 0 {
        out.add(b"Arrow keys move the pen, with Shift faster. Space puts it down and lifts it.");
    } else {
        out.add(tool(me.tool).hint.bytes());
    }
}

/// The place of the pen, the size of the picture and the zoom.
fn say_size(state: &Desktop, slot: u32, at: Option<[i32; 2]>, out: &mut Text<120>) {
    let me = &state.apps.paint[slot as usize];
    let whole = state.picture(me.canvas.now);
    if whole.w == 0 {
        return;
    }
    let at = if me.by_keys != 0 { Some(me.at) } else { at };
    if let Some([x, y]) = at
        && whole.contains(x, y)
    {
        out.number(x as u64);
        out.add(b", ");
        out.number(y as u64);
        out.add(b"   ");
    }
    if me.chosen.w > 0 {
        size_words(&me.chosen, out);
        out.add(b" of ");
    }
    size_words(&whole, out);
    out.add(b"   ");
    out.number(me.zoom as u64);
    out.add(b"%");
}

fn size_words(area: &Rect, out: &mut Text<120>) {
    out.number(area.w as u64);
    out.add(words!(" × ").bytes());
    out.number(area.h as u64);
}

pub fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let me = &state.apps.paint[slot as usize];
    let scale = state.scale();
    if me.ask.is_open() {
        let mut title = Text::<120>::new();
        let text = question(me, &mut title);
        let (words, count) = buttons(me.ask.about);
        let words = &words[..count as usize];
        return me.ask.parts(scale, body, title.bytes(), text.bytes(), words, ui);
    }
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        return me.picker.parts(scale, body, &state.apps.files, scroll, ui);
    }
    if me.sizing != 0 {
        return size_parts(me, scale, body, ui);
    }
    let plan = plan(state, slot, body);
    controls(state, slot, &plan, ui);
    let (mut left, mut right) = (Text::<120>::new(), Text::<120>::new());
    if ui.reads() {
        say(state, slot, &mut left);
        say_size(state, slot, None, &mut right);
    }
    ui.add_with(Part::new(Widget::Picture, VIEW, plan.view).with(OWN), b"Canvas", right.bytes());
    if plan.aside > 0 {
        let bar = Part::new(Widget::Slider, ASIDE, plan.across).with(OWN);
        ui.add(bar.value(me.aside, 0, plan.aside, scale.px(20)), words!("Scroll to the side"));
    }
    let name: &[u8] = if left.is_empty() { b"Hint" } else { left.bytes() };
    ui.add(Part::new(Widget::Note, FOOT, plan.foot).with(OWN), name);
}

/// Everything but the canvas.
fn controls(state: &Desktop, slot: u32, plan: &Plan, ui: &mut Ui) {
    let me = &state.apps.paint[slot as usize];
    let scale = state.scale();
    toolbar::parts(state, plan.tools, &tools(state, slot), ui);
    let mut i = 0;
    while i < TOOL_COUNT {
        let part = Part::new(Widget::Option, TOOLS + i, tool_place(scale, plan, i))
            .when(i == me.tool, CHOSEN)
            .when(i != me.tool, PASS)
            .when(!is_ready(me), OFF)
            .with(OWN);
        ui.add(part, tool(i).name);
        i += 1;
    }
    tool_parts(state, slot, plan, ui);
    if me.mixing != 0 {
        let panel = mixer(scale, plan);
        let mut i = 0;
        while i < 3 {
            let y = panel.y + scale.px(10) + i as i32 * scale.px(36);
            let left = panel.x + scale.px(64);
            let place = Rect::new(left, y, panel.right() - scale.px(52) - left, scale.px(32));
            let value = me.colours[me.which as usize] >> (16 - 8 * i) & 0xff;
            let part = Part::new(Widget::Slider, RED + i, place).value(value as i32, 0, 255, 1);
            ui.add(part, part_name(i));
            i += 1;
        }
        ui.add(Part::new(Widget::Note, MIXER, panel).with(OWN), words!("Mix a colour"));
    }
    let mut i = 0;
    while i < 2 {
        let name = if i == 0 { words!("Drawing colour") } else { words!("Second colour") };
        let part = Part::new(Widget::Option, INK + i, pot(scale, plan, i))
            .when(i == me.which, CHOSEN)
            .when(i != me.which, PASS)
            .with(OWN);
        ui.add_with(part, name.bytes(), colour_name(me.colours[i as usize]).bytes());
        i += 1;
    }
    let change = Part::new(Widget::Button, CHANGE, pot_button(scale, plan, 0)).icon(Icon::Swap);
    ui.add(change, words!("Exchange the two colours (X)"));
    let mix = Part::new(Widget::Button, MIX, pot_button(scale, plan, 1)).icon(Icon::Sliders);
    ui.add(mix.when(me.mixing != 0, CHOSEN | OPENED), words!("Mix a colour"));
    let now = colour_in_use(me);
    let mut i = 0;
    while i < COLOUR_COUNT {
        let part = Part::new(Widget::Option, COLOURS + i, swatch(scale, plan, i))
            .when(i == now, CHOSEN)
            .when(i != now && (now < COLOUR_COUNT || i > 0), PASS)
            .with(OWN);
        ui.add(part, colour(i).1);
        i += 1;
    }
}

fn part_name(number: u32) -> Words {
    match number {
        0 => words!("Red"),
        1 => words!("Green"),
        _ => words!("Blue"),
    }
}

/// What can be set about the tool in use.
fn tool_parts(state: &Desktop, slot: u32, plan: &Plan, ui: &mut Ui) {
    let me = &state.apps.paint[slot as usize];
    let (scale, row) = (state.scale(), plan.options);
    if me.tool == SELECT {
        return toolbar::parts(state, row, &select_tools(state, slot), ui);
    }
    let mut x = row.x + scale.px(6);
    // A name, and then the control that it is the name of.
    let mut add = |ui: &mut Ui, name: Words, wide: i32, part: Part, text: &[u8]| {
        let label = state.metrics.width(scale, name.bytes()) + scale.px(8);
        let place = Rect { x: x + label, w: scale.px(wide), ..row };
        ui.add_with(Part { area: place, ..part }, name.bytes(), text);
        x = place.right() + scale.px(20);
    };
    if has_width(me.tool) {
        let mut text = Label::new();
        text.number(me.widths[me.tool as usize] as u64);
        text.add(b" px");
        let part = Part::new(Widget::Number, WIDTH, row);
        let part = part.value(me.widths[me.tool as usize], 1, WIDEST, 1);
        add(ui, words!("Width"), 140, part, text.bytes());
    }
    if me.tool == BOX || me.tool == ELLIPSE {
        let part = Part::new(Widget::Choice, INSIDE, row).value(me.fill as i32, 0, 2, 1);
        add(ui, words!("Inside"), 150, part, choice_name(INSIDE, me.fill).bytes());
    }
    if me.tool == BUCKET {
        let mut text = Label::new();
        text.number(me.alike as u64);
        text.add(b"%");
        let part = Part::new(Widget::Number, ALIKE, row).value(me.alike, 0, 100, 5);
        add(ui, words!("How different colours may be"), 140, part, text.bytes());
    }
    if me.tool == LETTERS {
        let part = Part::new(Widget::Choice, LETTER_SIZE, row).value(me.letters as i32, 0, 5, 1);
        add(
            ui,
            words!("Size of the letters"),
            130,
            part,
            choice_name(LETTER_SIZE, me.letters).bytes(),
        );
    }
}

fn size_parts(me: &State, scale: Scale, body: Rect, ui: &mut Ui) {
    let plan = size_plan(scale, body);
    let mut i = 0;
    while i < 2 {
        let name = if i == 0 { words!("Width") } else { words!("Height") };
        let part = Part::new(Widget::Field, WIDE_FIELD + i, plan.fields[i as usize]).with(OWN);
        ui.add_with(part, name.bytes(), me.sizes[i as usize].bytes());
        i += 1;
    }
    let stretch = Part::new(Widget::CheckBox, STRETCH, plan.stretch).when(me.stretch != 0, ON);
    ui.add(stretch, words!("Stretch the picture to fit"));
    ui.add(Part::new(Widget::Button, SIZE_OK, plan.buttons[0]).with(MAIN), words!("Change"));
    ui.add(Part::new(Widget::Button, SIZE_NO, plan.buttons[1]), words!("Cancel"));
    let panel = Part::new(Widget::Note, SIZE_PANEL, plan.panel).with(OWN);
    ui.add_with(panel, words!("New size, in pixels").bytes(), me.complaint.bytes());
}

// ---- Drawing it ----

pub fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.paint[slot as usize];
    let pressed = state.pressed_in(slot);
    if me.picking != 0 && !me.ask.is_open() {
        let scroll = state.window(slot).scroll;
        let mark = state.active == slot && state.caret_on();
        let files = &state.apps.files;
        return me.picker.draw(p, &state.metrics, files, body, scroll, mark, pressed);
    }
    let (mouse, waits) = (p.mouse, me.ask.is_open() || me.sizing != 0);
    if waits {
        p.mouse = AWAY;
    }
    let plan = plan(state, slot, body);
    draw_canvas(state, slot, &plan, p);
    draw_frame(state, slot, &plan, p, if waits { 0 } else { pressed });
    if me.ask.is_open() {
        p.mouse = mouse;
        let mut title = Text::<120>::new();
        let text = question(me, &mut title);
        let (words, count) = buttons(me.ask.about);
        let words = &words[..count as usize];
        Ask::draw(&me.ask, p, body, title.bytes(), text.bytes(), words, pressed);
    } else if me.sizing != 0 {
        p.mouse = mouse;
        draw_size(state, slot, body, p, pressed);
    }
}

fn draw_frame(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter, pressed: u32) {
    let me = &state.apps.paint[slot as usize];
    let scale = p.scale;
    if plan.aside > 0 {
        let bar = plan.across;
        p.fill(bar, 0, p.colour(Role::Page));
        let all = plan.aside + plan.view.w;
        let w = max(bar.w * plan.view.w / max(all, 1), p.px(24));
        let x = bar.x + (bar.w - w) * me.aside / max(plan.aside, 1);
        let thick = p.px(if p.over(&bar) || pressed == ASIDE { 8 } else { 4 });
        let knob = Rect::new(x, bar.y + (bar.h - thick) / 2, w, thick);
        p.fill(knob.inset(0), thick / 2, p.colour(Role::Quiet));
    }
    let mut i = 0;
    while i < TOOL_COUNT {
        let (info, area) = (tool(i), tool_place(scale, plan, i));
        if i == me.tool {
            p.fill(area, p.px(5), p.colour(Role::Chosen));
        }
        if is_ready(me) {
            p.hover(area, p.px(5), pressed == TOOLS + i);
        }
        let size = p.px(18);
        p.icon(info.icon, area.middle(size, size), WEIGHT, p.colour(Role::Text));
        i += 1;
    }
    draw_labels(state, slot, plan, p);
    let mut i = 0;
    while i < COLOUR_COUNT {
        let area = swatch(scale, plan, i);
        let big = p.over(&area) as i32;
        pot_of(p, area.inset(p.px(3) - big), colour(i).0, colour_in_use(me) == i);
        i += 1;
    }
    pot_of(p, pot(scale, plan, 1), me.colours[1], me.which == 1);
    pot_of(p, pot(scale, plan, 0), me.colours[0], me.which == 0);
    if me.mixing != 0 {
        draw_mixer(me, plan, p);
    }
    controls(state, slot, plan, &mut Ui::paint(p, pressed));
    draw_foot(state, slot, plan, p);
}

/// The names in front of what can be set about the tool.
fn draw_labels(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.paint[slot as usize];
    let (quiet, row) = (p.colour(Role::Quiet), plan.options);
    let mut x = row.x + p.px(6);
    let mut label = |p: &mut Painter, name: Words, wide: i32| {
        let w = state.metrics.width(p.scale, name.bytes());
        p.text(Face::Body, Rect { x, w: w + 2, ..row }, Align::Left, name, quiet);
        x += w + p.px(8) + p.px(wide) + p.px(20);
    };
    if has_width(me.tool) {
        label(p, words!("Width"), 140);
    }
    match me.tool {
        BOX | ELLIPSE => label(p, words!("Inside"), 150),
        BUCKET => label(p, words!("How different colours may be"), 140),
        LETTERS => label(p, words!("Size of the letters"), 130),
        DROPPER => label(p, words!("Click on a colour in the picture."), 0),
        _ => {}
    }
}

fn pot_of(p: &mut Painter, area: Rect, colour: u32, chosen: bool) {
    p.fill(area, p.px(4), 0xff00_0000 | colour);
    p.outline(area, p.px(4), 1.0, p.colour(Role::Edge));
    if chosen {
        let ring = area.inset(-p.px(2));
        p.outline(ring, p.px(6), p.px(2) as f32, p.look.accent());
    }
}

fn draw_mixer(me: &State, plan: &Plan, p: &mut Painter) {
    let panel = mixer(p.scale, plan);
    p.shadow(panel.moved(0, p.px(4)), p.px(8), p.px(16), p.colour(Role::Shadow));
    p.fill(panel, p.px(8), p.colour(Role::Menu));
    p.outline(panel, p.px(8), 1.0, p.colour(Role::Edge));
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let mut i = 0;
    while i < 3 {
        let y = panel.y + p.px(10) + i * p.px(36);
        let row = Rect::new(panel.x + p.px(14), y, panel.w - p.px(28), p.px(32));
        p.text(Face::Body, row, Align::Left, part_name(i as u32), quiet);
        let mut text = Text::<12>::new();
        text.number((me.colours[me.which as usize] >> (16 - 8 * i) & 0xff) as u64);
        p.text(Face::Body, row, Align::Right, text.bytes(), ink);
        i += 1;
    }
}

fn draw_foot(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.paint[slot as usize];
    let (mut left, mut right) = (Text::<120>::new(), Text::<120>::new());
    say(state, slot, &mut left);
    let mut name = toolbar::under(state, plan.tools, &tools(state, slot), p);
    if me.tool == SELECT && name.bytes().is_empty() {
        name = toolbar::under(state, plan.options, &select_tools(state, slot), p);
    }
    let mut i = 0;
    while i < TOOL_COUNT {
        if p.over(&tool_place(p.scale, plan, i)) {
            name = tool(i).name;
        }
        i += 1;
    }
    let mut i = 0;
    while i < COLOUR_COUNT {
        if p.over(&swatch(p.scale, plan, i)) {
            name = colour(i).1;
        }
        i += 1;
    }
    let pots = [
        (pot(p.scale, plan, 0), words!("Drawing colour")),
        (pot(p.scale, plan, 1), words!("Second colour")),
        (pot_button(p.scale, plan, 0), words!("Exchange the two colours (X)")),
        (pot_button(p.scale, plan, 1), words!("Mix a colour")),
    ];
    let mut i = 0;
    while i < pots.len() {
        if p.over(&pots[i].0) {
            name = pots[i].1;
        }
        i += 1;
    }
    if !name.bytes().is_empty() {
        left.set(name.bytes());
    }
    let [x, y] = p.mouse;
    let at = if plan.canvas_at(x, y) && p.over(&plan.view) {
        let zoom = max(me.zoom, 1);
        Some([(x - plan.canvas.x) * 100 / zoom, (y - plan.canvas.y) * 100 / zoom])
    } else {
        None
    };
    say_size(state, slot, at, &mut right);
    toolbar::foot(p, plan.foot, left.bytes(), right.bytes());
}

fn draw_canvas(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.paint[slot as usize];
    let view = plan.view;
    p.fill(view, 0, p.colour(Role::Page));
    p.fill(view, 0, p.colour(Role::Press));
    p.outline(view.inset(-1), 0, 1.0, p.colour(Role::Outline));
    if me.canvas.now == NONE {
        let text = words!("There is no room for a picture. Close another one first.");
        return p.text(Face::Body, view, Align::Middle, text, p.colour(Role::Quiet));
    }
    let old = p.narrow(view);
    p.outline(plan.canvas.inset(-1), 0, 1.0, p.colour(Role::Edge));
    p.picture(plan.canvas, 0, me.canvas.now);
    let seen = p.narrow(plan.canvas);
    if me.float != NONE {
        p.picture(place_area(&plan.canvas, me.zoom, &me.chosen), 0, me.float);
    }
    p.widen(seen);
    if me.chosen.w > 0 {
        mark(p, place_area(&plan.canvas, me.zoom, &me.chosen));
    }
    if me.writing != 0 {
        draw_caret(state, slot, plan, p);
    }
    if me.by_keys != 0 {
        draw_pen(me, plan, p);
    } else if matches!(me.tool, BRUSH | ERASER) && p.over(&plan.canvas) && p.over(&view) {
        // A ring that shows how wide the stroke will be.
        let wide = me.widths[me.tool as usize] * me.zoom / 100;
        if wide >= 6 {
            let ring = Rect::new(p.mouse[0] - wide / 2, p.mouse[1] - wide / 2, wide, wide);
            p.outline(ring, wide / 2, 1.0, 0xc0ffffff);
            p.outline(ring.inset(-1), wide / 2 + 1, 1.0, 0xc0000000);
        }
    }
    p.widen(old);
}

/// A thin frame that can be seen on every colour.
fn mark(p: &mut Painter, area: Rect) {
    p.outline(area.inset(-1), 0, 1.0, 0xff000000);
    p.outline(area, 0, 1.0, 0xffffffff);
}

/// Where the keyboard holds the pen: the pixel itself, and four short lines around it.
fn draw_pen(me: &State, plan: &Plan, p: &mut Painter) {
    let spot = place(&plan.canvas, me.zoom, me.at);
    let (near, far) = (p.px(5), p.px(12));
    let (x, y) = (spot.x + spot.w / 2, spot.y + spot.h / 2);
    let mut i = 0;
    while i < 2 {
        let (colour, w) = [(0xff000000, 3), (0xffffffff, 1)][i];
        let out = (w - 1) / 2;
        let wide = Rect::new(0, y - out, far - near + 2 * out, w);
        let high = Rect::new(x - out, 0, w, far - near + 2 * out);
        p.fill(Rect { x: spot.x - far - out, ..wide }, 0, colour);
        p.fill(Rect { x: spot.right() + near - out, ..wide }, 0, colour);
        p.fill(Rect { y: spot.y - far - out, ..high }, 0, colour);
        p.fill(Rect { y: spot.bottom() + near - out, ..high }, 0, colour);
        i += 1;
    }
    if spot.w >= 4 {
        mark(p, spot);
    }
}

fn draw_caret(state: &Desktop, slot: u32, plan: &Plan, p: &mut Painter) {
    let me = &state.apps.paint[slot as usize];
    let set = letter_set(me.letters);
    let before = state.metrics.width_in(set, &me.text.bytes()[..me.text.at()]);
    let high = state.metrics.line(set);
    let line = Rect::new(me.from[0] + before, me.from[1], 1, high);
    let place = place_area(&plan.canvas, me.zoom, &line);
    p.mark_at(place);
    if state.active == slot && state.caret_on() {
        let w = p.px(2);
        p.fill(Rect { w, ..place }, 0, 0xff000000);
        p.fill(Rect { x: place.x + w, w: 1, ..place }, 0, 0xffffffff);
    }
}

fn draw_size(state: &Desktop, slot: u32, body: Rect, p: &mut Painter, pressed: u32) {
    let me = &state.apps.paint[slot as usize];
    let plan = size_plan(p.scale, body);
    p.fill(body, 0, 0x4d000000);
    p.shadow(plan.panel.moved(0, p.px(4)), p.px(8), p.px(20), p.colour(Role::Shadow));
    p.fill(plan.panel, p.px(8), p.colour(Role::Menu));
    p.outline(plan.panel, p.px(8), 1.0, p.colour(Role::Edge));
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let title = Rect { h: p.px(26), ..plan.panel.inset(p.px(20)) };
    p.text(Face::Strong, title, Align::Left, words!("New size, in pixels"), ink);
    let focus = state.window(slot).focus;
    let mut i = 0;
    while i < 2 {
        let area = plan.fields[i];
        let name = if i == 0 { words!("Width") } else { words!("Height") };
        let label = Rect { y: area.y - p.px(24), h: p.px(22), ..area };
        p.text(Face::Body, label, Align::Left, name, quiet);
        let here = focus == WIDE_FIELD + i as u32;
        let mark = here && state.active == slot && state.caret_on();
        me.sizes[i].draw_one(p, &state.metrics, area, mark, here);
        i += 1;
    }
    p.text(Face::Caption, plan.note, Align::Left, me.complaint.bytes(), ink);
    size_parts(me, p.scale, body, &mut Ui::paint(p, pressed));
}
