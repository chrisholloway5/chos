//! Character Map: every character that chos can show, with its name and its number, to find
//! those that no key types and copy them.

use chos_shell::text::{Text, encode, lower};

use crate::apps::{Act, App, Group, Input, Program};
use crate::control::{CHOSEN, Label, MAIN, OFF, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::{ASCII, CHARS, EXTRA, Face, next_char};
use crate::geom::{Rect, Scale, limit, max};
use crate::icon::Icon;
use crate::state::{ALT, CTRL, NONE, State as Desktop, WINDOWS};
use crate::theme::Role;
use crate::words;
use crate::words::Words;

// The numbers of its parts.
const SEARCH: u32 = 1;
const GRID: u32 = 2;
const COPY: u32 = 3;
const ABOUT: u32 = 4;
/// The characters, counted as they are found.
const CELLS: u32 = 0x100;

/// What it remembers about one window. All zero bytes must be a valid start.
#[repr(C)]
pub struct State {
    search: Field,
    /// The characters that the search found, as places in the font.
    found: [u8; CHARS],
    count: u32,
    /// The chosen one of those.
    chosen: u32,
    /// How many stood in a row when it was last looked at.
    columns: i32,
    message: Text<32>,
}

pub type Memory = [State; WINDOWS];

pub struct This;

impl Program for This {
    const APP: App = App::Characters;
    const NAME: Words = words!("Character Map");
    const WORDS: Words = words!("symbols letters accents unicode special");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::Characters;
    const SIZE: [i32; 2] = [600, 500];
    const SMALLEST: [i32; 2] = [360, 320];
    const MEMORY: usize = size_of::<State>();
    const BLINKS: bool = true;
    const FIRST: u32 = SEARCH;

    fn start(state: &mut Desktop, slot: u32) {
        let me = &mut state.apps.characters[slot as usize];
        me.search.set(b"");
        me.message.clear();
        find(state, slot);
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        parts(state, slot, body, ui);
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        if id == COPY {
            copy(state, slot);
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        plan(state.scale(), body).grid
    }

    fn height(state: &Desktop, slot: u32) -> i32 {
        let grid = plan(state.scale(), state.body(slot)).grid;
        let columns = columns(state.scale(), grid);
        let rows = (state.apps.characters[slot as usize].count as i32 + columns - 1) / columns;
        rows * state.px(CELL) + state.px(PAD)
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        plan(state.scale(), state.body(slot)).search.contains(x, y)
    }

    fn sized(state: &mut Desktop, slot: u32) {
        let now = columns(state.scale(), plan(state.scale(), state.body(slot)).grid);
        if state.apps.characters[slot as usize].columns != now {
            // The chosen character stands in another row.
            state.apps.characters[slot as usize].columns = now;
            // `show` would come back here. What is too far is put right after this.
            let grid = plan(state.scale(), state.body(slot)).grid;
            let cell = cell(state.scale(), grid, state.apps.characters[slot as usize].chosen);
            let window = state.window_mut(slot);
            window.scroll = limit(window.scroll, cell.bottom() - grid.h, cell.y);
        }
    }

    fn check(state: &Desktop, slot: u32) -> Result<(), &'static str> {
        let me = &state.apps.characters[slot as usize];
        if me.count as usize > CHARS || me.chosen >= max(me.count as i32, 1) as u32 {
            return Err("Character Map chose nothing");
        }
        me.search.check()
    }
}

// ---- The characters ----

/// The character at a place in the font.
fn character(place: u8) -> char {
    let place = place as usize;
    if place < ASCII { (b' ' + place as u8) as char } else { EXTRA[(place - ASCII) % EXTRA.len()] }
}

pub fn name(c: char, out: &mut Label) {
    let kind = match c {
        'a'..='z' => words!("Small letter "),
        'A'..='Z' => words!("Capital letter "),
        '0'..='9' => words!("Digit "),
        _ => return out.add(sign(c).bytes()),
    };
    out.add(kind.bytes());
    out.push(c as u8);
}

/// The usual names, shortened where the official ones are long.
fn sign(c: char) -> Words {
    match c {
        ' ' => words!("Space"),
        '!' => words!("Exclamation mark"),
        '"' => words!("Straight double quotation mark"),
        '#' => words!("Number sign, hash"),
        '$' => words!("Dollar sign"),
        '%' => words!("Percent sign"),
        '&' => words!("Ampersand, and sign"),
        '\'' => words!("Straight apostrophe"),
        '(' => words!("Left bracket"),
        ')' => words!("Right bracket"),
        '*' => words!("Asterisk, star"),
        '+' => words!("Plus sign"),
        ',' => words!("Comma"),
        '-' => words!("Hyphen"),
        '.' => words!("Full stop, dot"),
        '/' => words!("Slash"),
        ':' => words!("Colon"),
        ';' => words!("Semicolon"),
        '<' => words!("Less than sign"),
        '=' => words!("Equals sign"),
        '>' => words!("Greater than sign"),
        '?' => words!("Question mark"),
        '@' => words!("At sign"),
        '[' => words!("Left square bracket"),
        '\\' => words!("Backslash"),
        ']' => words!("Right square bracket"),
        '^' => words!("Circumflex, caret"),
        '_' => words!("Low line, underscore"),
        '`' => words!("Grave accent, backtick"),
        '{' => words!("Left curly bracket"),
        '|' => words!("Vertical line, pipe"),
        '}' => words!("Right curly bracket"),
        '~' => words!("Tilde"),
        '…' => words!("Ellipsis, three dots"),
        '–' => words!("En dash"),
        '—' => words!("Em dash"),
        '·' => words!("Middle dot"),
        '•' => words!("Bullet"),
        '°' => words!("Degree sign"),
        '×' => words!("Multiplication sign, times"),
        '©' => words!("Copyright sign"),
        '®' => words!("Registered sign"),
        '£' => words!("Pound sign"),
        '€' => words!("Euro sign"),
        '‘' => words!("Left single quotation mark"),
        '’' => words!("Right single quotation mark, apostrophe"),
        '“' => words!("Left double quotation mark"),
        '”' => words!("Right double quotation mark"),
        '→' => words!("Right arrow"),
        '←' => words!("Left arrow"),
        '↑' => words!("Up arrow"),
        '↓' => words!("Down arrow"),
        'é' => words!("Small letter e with acute accent"),
        'µ' => words!("Micro sign"),
        '²' => words!("Superscript two, squared"),
        '─' => words!("Box line, across"),
        '│' => words!("Box line, down"),
        '┌' => words!("Box corner, top left"),
        '┐' => words!("Box corner, top right"),
        '└' => words!("Box corner, bottom left"),
        '┘' => words!("Box corner, bottom right"),
        '├' => words!("Box line, down and right"),
        '┤' => words!("Box line, down and left"),
        '┬' => words!("Box line, across and down"),
        '┴' => words!("Box line, across and up"),
        '┼' => words!("Box cross"),
        '█' => words!("Full block"),
        '░' => words!("Light shade"),
        '■' => words!("Black square"),
        '▶' => words!("Triangle to the right"),
        '▼' => words!("Triangle downwards"),
        '✓' => words!("Tick, check mark"),
        _ => words!("Unknown character sign"),
    }
}

/// Such as `U+00E9`.
fn number(c: char, out: &mut Label) {
    out.add(b"U+");
    let mut shift = 16;
    while shift > 0 {
        shift -= 4;
        let digit = (c as u32 >> shift & 15) as u8;
        out.push(if digit < 10 { b'0' + digit } else { b'A' + digit - 10 });
    }
}

// ---- Searching ----

/// The number that is typed as `U+00E9`, `00e9` or `e9`, or [`NONE`].
fn typed_number(search: &[u8]) -> u32 {
    let mut i = 0;
    if search.len() > 2 && lower(search[0]) == b'u' && search[1] == b'+' {
        i = 2;
    }
    if search.len() < i + 2 || search.len() > i + 6 {
        return NONE;
    }
    let mut value = 0;
    while i < search.len() {
        let digit = match lower(search[i]) {
            byte @ b'0'..=b'9' => byte - b'0',
            byte @ b'a'..=b'f' => byte - b'a' + 10,
            _ => return NONE,
        };
        value = value * 16 + digit as u32;
        i += 1;
    }
    value
}

/// True if a word in `name` starts with this one.
fn has_start(name: &[u8], word: &[u8]) -> bool {
    let mut i = 0;
    while i + word.len() <= name.len() {
        if i == 0 || name[i - 1] == b' ' {
            let mut same = 0;
            while same < word.len() && lower(name[i + same]) == lower(word[same]) {
                same += 1;
            }
            if same == word.len() {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn matches(c: char, search: &[u8], number: u32) -> bool {
    if search.is_empty() || c as u32 == number {
        return true;
    }
    let first = next_char(search, 0);
    if first.bytes == search.len() {
        // One character alone means itself, also as a capital.
        let same =
            |a: u32, b: u32| a == b || a < 128 && b < 128 && lower(a as u8) == lower(b as u8);
        return same(first.c, c as u32);
    }
    let mut about = Label::new();
    name(c, &mut about);
    let (mut start, mut i) = (0, 0);
    while i <= search.len() {
        if i == search.len() || search[i] == b' ' {
            if i > start && !has_start(about.bytes(), &search[start..i]) {
                return false;
            }
            start = i + 1;
        }
        i += 1;
    }
    true
}

/// Looks for what is typed in the box. The chosen character stays if it is still there.
fn find(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.characters[slot as usize];
    let old = if me.count > 0 { me.found[me.chosen as usize] } else { 0 };
    let number = typed_number(me.search.bytes());
    me.count = 0;
    me.chosen = 0;
    let mut place = 0;
    while place < CHARS {
        if matches(character(place as u8), me.search.bytes(), number) {
            if place as u8 == old {
                me.chosen = me.count;
            }
            me.found[me.count as usize] = place as u8;
            me.count += 1;
        }
        place += 1;
    }
    show(state, slot);
}

/// The chosen character, if the search found any.
fn chosen(me: &State) -> Option<char> {
    if me.count > 0 { Some(character(me.found[me.chosen as usize])) } else { None }
}

fn copy(state: &mut Desktop, slot: u32) {
    let apps = &mut state.apps;
    let me = &mut apps.characters[slot as usize];
    let Some(c) = chosen(me) else { return };
    let mut bytes = [0u8; 4];
    let len = encode(c as u32, &mut bytes);
    apps.clipboard.set(&bytes[..len]);
    me.message.set(b"Copied ");
    me.message.add(if c == ' ' { b"a space" } else { &bytes[..len] });
}

// ---- Where things are ----

const PAD: i32 = 12;
const CELL: i32 = 44;

struct Plan {
    search: Rect,
    grid: Rect,
    /// The large character, its name and number, and the button.
    foot: Rect,
    large: Rect,
    about: Rect,
    copy: Rect,
}

fn plan(scale: Scale, body: Rect) -> Plan {
    let (pad, foot) = (scale.px(PAD), scale.px(96));
    let search = Rect::new(body.x + pad, body.y + pad, body.w - 2 * pad, scale.px(34));
    let top = search.bottom() + pad - body.y;
    let foot = Rect { y: body.bottom() - foot, h: foot, ..body };
    let side = foot.h - 2 * pad;
    let large = Rect::new(foot.x + pad, foot.y + pad, side, side);
    let (w, h) = (scale.px(88), scale.px(32));
    let copy = Rect::new(foot.right() - pad - w, foot.y + (foot.h - h) / 2, w, h);
    let x = large.right() + pad;
    Plan {
        search,
        grid: Rect { y: body.y + top, h: max(body.h - top - foot.h, 0), ..body },
        foot,
        large,
        about: Rect { x, w: copy.x - pad - x, ..large },
        copy,
    }
}

fn columns(scale: Scale, grid: Rect) -> i32 {
    max((grid.w - 2 * scale.px(PAD)) / scale.px(CELL), 1)
}

/// Where a character stands, counted from the top of the grid without scrolling.
fn cell(scale: Scale, grid: Rect, number: u32) -> Rect {
    let (side, columns) = (scale.px(CELL), columns(scale, grid));
    // What is left over is shared by both sides.
    let left = grid.x + (grid.w - columns * side) / 2;
    Rect::new(left + number as i32 % columns * side, number as i32 / columns * side, side, side)
}

/// Scrolls to the chosen character.
fn show(state: &mut Desktop, slot: u32) {
    let grid = plan(state.scale(), state.body(slot)).grid;
    let cell = cell(state.scale(), grid, state.apps.characters[slot as usize].chosen);
    state.settle_scroll(slot);
    state.scroll_to(slot, cell);
}

fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let me = &state.apps.characters[slot as usize];
    let scale = state.scale();
    let plan = plan(scale, body);
    let search = Part::new(Widget::Field, SEARCH, plan.search).with(OWN);
    ui.add_with(search, b"Search by name or number", me.search.bytes());
    let list = Part::new(Widget::List, GRID, plan.grid);
    if ui.open(list, words!("Characters")) {
        let old = ui.narrow(plan.grid, true);
        let top = plan.grid.y - state.window(slot).scroll;
        let mut i = 0;
        while i < me.count && !ui.is_done() {
            let area = cell(scale, plan.grid, i).moved(0, top);
            let part = Part::new(Widget::Row, CELLS + i, area).with(OWN);
            let c = character(me.found[i as usize]);
            let mut label = Label::new();
            if ui.reads() {
                name(c, &mut label);
            }
            ui.add(part.when(i == me.chosen, CHOSEN), label.bytes());
            i += 1;
        }
        ui.widen(old, true);
        ui.close();
    }
    let mut about = Label::new();
    if ui.reads()
        && let Some(c) = chosen(me)
    {
        name(c, &mut about);
        about.add(b", ");
        number(c, &mut about);
    }
    let note = Part::new(Widget::Note, ABOUT, plan.about).with(OWN);
    ui.add_with(note, b"The chosen character", about.bytes());
    let copy = Part::new(Widget::Button, COPY, plan.copy).with(MAIN);
    ui.add(copy.when(me.count == 0, OFF), words!("Copy"));
}

// ---- What happens ----

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let scale = state.scale();
    let body = state.body(slot);
    let plan = plan(scale, body);
    let held = state.held;
    let code = input.code;
    match input.act {
        Act::Char => {
            state.apps.characters[slot as usize].search.typed(code);
            find(state, slot);
        }
        Act::Key if code == key::ENTER || held & CTRL != 0 && code == b'C' as u32 => {
            copy(state, slot);
        }
        Act::Key if code == key::ESCAPE => {
            state.apps.characters[slot as usize].search.set(b"");
            find(state, slot);
        }
        Act::Key if held & (CTRL | ALT) == 0 && walk(state, slot, code) => {}
        Act::Key => {
            let apps = &mut state.apps;
            let me = &mut apps.characters[slot as usize];
            let before = me.search.bytes().len();
            me.search.key(code, held, &mut apps.clipboard);
            // Moving the typing mark changes nothing of what is found.
            if me.search.bytes().len() != before || held & CTRL != 0 {
                find(state, slot);
            }
        }
        Act::Press | Act::Drag if input.part == SEARCH => {
            let x = body.x + input.x;
            let select = matches!(input.act, Act::Drag) || input.code != 0;
            let me = &mut state.apps.characters[slot as usize];
            me.search.press(&state.metrics, scale, plan.search, x, select);
        }
        Act::Press if input.part >= CELLS => {
            choose(state, slot, input.part - CELLS);
            if input.code != 0 {
                copy(state, slot);
            }
        }
        _ => {}
    }
}

fn choose(state: &mut Desktop, slot: u32, number: u32) {
    let me = &mut state.apps.characters[slot as usize];
    if number < me.count {
        me.chosen = number;
        me.message.clear();
        show(state, slot);
    }
}

/// The keys that go from character to character, also while the box has the typing mark.
fn walk(state: &mut Desktop, slot: u32, code: u32) -> bool {
    let grid = plan(state.scale(), state.body(slot)).grid;
    let columns = columns(state.scale(), grid);
    let page = columns * max(grid.h / state.px(CELL), 1);
    let by = match code {
        key::LEFT => -1,
        key::RIGHT => 1,
        key::UP => -columns,
        key::DOWN => columns,
        key::PAGE_UP => -page,
        key::PAGE_DOWN => page,
        _ => return false,
    };
    let me = &state.apps.characters[slot as usize];
    let (now, last) = (me.chosen as i32, max(me.count as i32 - 1, 0));
    let to = now + by;
    // Up and down keep to their column.
    let stays = (to < 0 || to > last) && (code == key::UP || code == key::DOWN);
    choose(state, slot, if stays { now } else { limit(to, 0, last) } as u32);
    true
}

// ---- How it looks ----

fn put(p: &mut Painter, face: Face, area: Rect, c: char, colour: u32) {
    let mut bytes = [0u8; 4];
    let len = encode(c as u32, &mut bytes);
    p.text(face, area, Align::Middle, &bytes[..len], colour);
}

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.characters[slot as usize];
    let plan = plan(p.scale, body);
    let here = state.active == slot && state.window(slot).focus == 0;
    me.search.draw_one(p, &state.metrics, plan.search, here && state.caret_on(), here);
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    if me.search.bytes().is_empty() {
        let hint = plan.search.inset(p.px(8));
        p.text(Face::Body, hint, Align::Left, words!("Search, such as arrow or U+00E9"), quiet);
    }

    let old = p.narrow(plan.grid);
    let top = plan.grid.y - state.window(slot).scroll;
    let mut i = 0;
    while i < me.count {
        let area = cell(p.scale, plan.grid, i).moved(0, top);
        if area.bottom() > plan.grid.y && area.y < plan.grid.bottom() {
            let box_ = area.inset(p.px(2));
            let is_chosen = i == me.chosen;
            p.fill(box_, p.px(5), p.colour(Role::Card));
            p.hover(box_, p.px(5), false);
            if is_chosen {
                p.fill(box_, p.px(5), p.look.accent());
            }
            let colour = if is_chosen { p.look.on_accent() } else { text };
            match character(me.found[i as usize]) {
                // It cannot be seen, so its name stands there.
                ' ' => p.text(Face::Caption, box_, Align::Middle, words!("space"), colour),
                c => put(p, Face::Subtitle, box_, c, colour),
            }
        }
        i += 1;
    }
    if me.count == 0 {
        let line = Rect { h: p.px(80), ..plan.grid };
        p.text(Face::Body, line, Align::Middle, words!("No character has this name."), quiet);
    }
    p.widen(old);

    p.fill(plan.foot, 0, p.colour(Role::Page));
    p.fill(Rect { h: 1, ..plan.foot }, 0, p.colour(Role::Outline));
    if let Some(c) = chosen(me) {
        p.fill(plan.large, p.px(6), p.colour(Role::Card));
        p.outline(plan.large, p.px(6), 1.0, p.colour(Role::Outline));
        put(p, Face::Title, plan.large, c, text);
        let (mut about, mut code) = (Label::new(), Label::new());
        name(c, &mut about);
        number(c, &mut code);
        let third = plan.about.h / 3;
        let line = Rect { h: third, ..plan.about };
        p.text(Face::Strong, line, Align::Left, about.bytes(), text);
        p.text(Face::Body, line.moved(0, third), Align::Left, code.bytes(), quiet);
        p.text(Face::Caption, line.moved(0, 2 * third), Align::Left, me.message.bytes(), quiet);
    }
    super::paint_parts::<This>(state, slot, body, p);
}
