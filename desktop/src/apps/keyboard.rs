//! On-Screen Keyboard: types into the window in use, as if it came from a real keyboard.
//!
//! Its window never takes the keyboard itself, so what is typed always goes where the typing
//! mark is, also to the start menu. The keys are those of a British keyboard, as far as the
//! fonts have their characters.

use crate::apps::{Act, App, Group, Input, Program, characters};
use crate::control::{CHOSEN, Label, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, max};
use crate::icon::Icon;
use crate::state::{ALT, CTRL, SHIFT, SUPER, State as Desktop};
use crate::theme::Role;
use crate::words;
use crate::words::Words;

/// What it remembers. All zero bytes must be a valid start.
#[repr(C)]
pub struct State {
    /// 1 if letters come out as capitals.
    caps: u32,
    /// Ctrl, Shift, Alt or the Windows key, if they were pressed here. They stay down until
    /// the next key.
    sticky: u32,
    /// The key that the mouse holds down, plus one.
    down: u32,
}

pub type Memory = State;

pub struct This;

impl Program for This {
    const APP: App = App::Keyboard;
    const NAME: Words = words!("On-Screen Keyboard");
    const WORDS: Words = words!("typing keys touch osk");
    const GROUP: Group = Group::Ease;
    const ICON: Icon = Icon::Keys;
    const SIZE: [i32; 2] = [860, 300];
    const SMALLEST: [i32; 2] = [620, 220];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const ON_TOP: bool = true;
    const TAKES_KEYS: bool = false;

    /// It opens at the bottom of the screen, where it is least in the way.
    fn start(state: &mut Desktop, slot: u32) {
        let work = state.work();
        let area = state.window(slot).area;
        let x = (work.w - area.w) / 2;
        let y = max(work.bottom() - area.h - state.px(12), 0);
        let area = state.keep_reachable(App::Keyboard, Rect { x, y, ..area });
        let window = state.window_mut(slot);
        window.area = area;
        window.free = area;
        state.apps.keyboard = State { caps: 0, sticky: 0, down: 0 };
    }

    fn parts(state: &Desktop, _slot: u32, body: Rect, ui: &mut Ui) {
        let mut i = 0;
        while i < KEYS.len() && !ui.is_done() {
            let key = &KEYS[i];
            let mut name = Label::new();
            if ui.reads() {
                spoken(state, key, &mut name);
            }
            let part = Part::new(Widget::Button, i as u32 + 1, place(state, body, key)).with(OWN);
            ui.add(part.when(is_on(state, key), CHOSEN), name.bytes());
            i += 1;
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        let pressed = state.pressed_in(slot);
        let mut i = 0;
        while i < KEYS.len() {
            let key = &KEYS[i];
            let area = place(state, body, key);
            let (round, on) = (p.px(5), is_on(state, key));
            let fill = if on { p.look.accent() } else { p.colour(Role::Control) };
            p.fill(area, round, fill);
            p.outline(area, round, 1.0, p.colour(Role::Outline));
            p.hover(area, round, pressed == i as u32 + 1);
            let ink = if on { p.look.on_accent() } else { p.colour(Role::Text) };
            let mut text = Label::new();
            words_on(state, key, &mut text);
            let single = key.low != 0 && key.low != ' ' as u32;
            let face = if single { Face::Body } else { Face::Caption };
            p.text(face, area.inset(p.px(2)), Align::Middle, text.bytes(), ink);
            i += 1;
        }
    }

    /// A key types as soon as it goes down, and again and again while it stays down.
    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        match input.act {
            Act::Press if input.part != 0 && input.part as usize <= KEYS.len() => {
                state.apps.keyboard.down = input.part;
                strike(state, &KEYS[input.part as usize - 1]);
                state.wake_in(slot, 500);
            }
            _ => {}
        }
    }

    fn wake(state: &mut Desktop, slot: u32) {
        let down = state.apps.keyboard.down;
        if down == 0 || state.pressed_in(slot) != down {
            state.apps.keyboard.down = 0;
            return;
        }
        let key = &KEYS[(down as usize - 1) % KEYS.len()];
        if key.low != 0 || repeats(key.code) {
            strike(state, key);
            state.wake_in(slot, 50);
        }
    }

    fn closed(state: &mut Desktop, _slot: u32) {
        state.held &= !state.apps.keyboard.sticky;
        state.apps.keyboard.sticky = 0;
    }
}

// ---- The keys ----

struct Key {
    /// From [`key`], or zero if a real one only types its character.
    code: u32,
    /// What it types, alone and with Shift. Zero if nothing.
    low: u32,
    high: u32,
    /// Its row, and its left edge and width in quarters of a common key.
    row: i32,
    x: i32,
    w: i32,
}

/// Not a key that anybody can send: it only changes what the others type.
const CAPS: u32 = 1000;

/// The rows, and how wide they are in quarters of a common key.
const ROWS: i32 = 6;
const WIDE: i32 = 76;
/// Where the keys on the right start.
const SIDE: i32 = 61;

const COUNT: usize = 84;
static KEYS: [Key; COUNT] = keys();

struct Maker {
    keys: [Key; COUNT],
    count: usize,
    row: i32,
    x: i32,
}

impl Maker {
    const fn add(&mut self, w: i32, code: u32, low: u32, high: u32) {
        self.keys[self.count] = Key { code, low, high, row: self.row, x: self.x, w };
        self.count += 1;
        self.x += w;
    }

    /// A row of keys that type a character, with what they type under it with Shift.
    const fn signs(&mut self, low: &[u8], high: &[u8]) {
        let mut i = 0;
        while i < low.len() {
            let byte = low[i];
            let code = if byte.is_ascii_alphanumeric() {
                byte.to_ascii_uppercase() as u32
            } else {
                byte as u32
            };
            // The one sign in these rows that is no ASCII.
            let high = if high[i] == b'L' && byte == b'3' { '£' as u32 } else { high[i] as u32 };
            self.add(4, code, byte as u32, high);
            i += 1;
        }
    }

    const fn go(&mut self, row: i32, x: i32) {
        self.row = row;
        self.x = x;
    }
}

const fn keys() -> [Key; COUNT] {
    const NOTHING: Key = Key { code: 0, low: 0, high: 0, row: 0, x: 0, w: 0 };
    let mut all = Maker { keys: [NOTHING; COUNT], count: 0, row: 0, x: 0 };
    all.add(5, key::ESCAPE, 0, 0);
    let mut i = 0;
    while i < 12 {
        all.add(4, key::F1 + i, 0, 0);
        i += 1;
    }
    all.add(7, key::PRINT, 0, 0);

    // A real one has a sign with Shift here that the fonts do not have.
    all.go(1, 0);
    all.signs(b"`1234567890-=", b"`!\"L$%^&*()_+");
    all.add(8, key::BACKSPACE, 0, 0);

    all.go(2, 0);
    all.add(6, key::TAB, 0, 0);
    all.signs(b"qwertyuiop[]", b"QWERTYUIOP{}");
    all.add(6, key::ENTER, 0, 0);

    all.go(3, 0);
    all.add(7, CAPS, 0, 0);
    all.signs(b"asdfghjkl;'#", b"ASDFGHJKL:@~");
    all.add(5, key::ENTER, 0, 0);

    all.go(4, 0);
    all.add(5, key::SHIFT, 0, 0);
    all.signs(b"\\zxcvbnm,./", b"|ZXCVBNM<>?");
    all.add(11, key::SHIFT, 0, 0);

    all.go(5, 0);
    all.add(6, key::CTRL, 0, 0);
    all.add(5, key::SUPER, 0, 0);
    all.add(5, key::ALT, 0, 0);
    all.add(32, b' ' as u32, b' ' as u32, b' ' as u32);
    all.add(6, key::MENU, 0, 0);
    all.add(6, key::CTRL, 0, 0);

    all.go(0, SIDE);
    all.add(5, key::DELETE, 0, 0);
    all.add(5, key::HOME, 0, 0);
    all.add(5, key::END, 0, 0);
    all.go(1, SIDE + 5);
    all.add(5, key::PAGE_UP, 0, 0);
    all.add(5, key::PAGE_DOWN, 0, 0);
    all.go(4, SIDE + 5);
    all.add(5, key::UP, 0, 0);
    all.go(5, SIDE);
    all.add(5, key::LEFT, 0, 0);
    all.add(5, key::DOWN, 0, 0);
    all.add(5, key::RIGHT, 0, 0);
    assert!(all.count == COUNT);
    all.keys
}

fn place(state: &Desktop, body: Rect, key: &Key) -> Rect {
    let body = body.inset(state.px(6));
    let gap = state.px(4);
    let (x, right) = (body.w * key.x / WIDE, body.w * (key.x + key.w) / WIDE);
    let (y, bottom) = (body.h * key.row / ROWS, body.h * (key.row + 1) / ROWS);
    let (w, h) = (max(right - x - gap, 1), max(bottom - y - gap, 1));
    Rect::new(body.x + x + gap / 2, body.y + y + gap / 2, w, h)
}

/// The bit in [`Desktop::held`] of a key that stays down, or zero.
const fn modifier(code: u32) -> u32 {
    match code {
        key::CTRL => CTRL,
        key::SHIFT => SHIFT,
        key::ALT => ALT,
        key::SUPER => SUPER,
        _ => 0,
    }
}

/// Keys that do the same again while they are held down.
const fn repeats(code: u32) -> bool {
    matches!(
        code,
        key::BACKSPACE
            | key::DELETE
            | key::LEFT
            | key::RIGHT
            | key::UP
            | key::DOWN
            | key::PAGE_UP
            | key::PAGE_DOWN
    )
}

fn is_on(state: &Desktop, key: &Key) -> bool {
    if key.code == CAPS {
        state.apps.keyboard.caps != 0
    } else {
        state.held & modifier(key.code) != 0
    }
}

/// What a key types now, or zero.
fn types(state: &Desktop, key: &Key) -> u32 {
    let is_letter = key.low >= 'a' as u32 && key.low <= 'z' as u32;
    let shift = state.held & SHIFT != 0;
    let caps = is_letter && state.apps.keyboard.caps != 0;
    if shift != caps { key.high } else { key.low }
}

/// A key went down, or repeats.
fn strike(state: &mut Desktop, key: &Key) {
    let bit = modifier(key.code);
    if key.code == CAPS {
        state.apps.keyboard.caps ^= 1;
        return;
    }
    if bit != 0 {
        if state.held & bit == 0 {
            state.held |= bit;
            state.apps.keyboard.sticky |= bit;
        } else {
            // Nothing was pressed in between, which means something for the Windows key.
            state.super_alone = (bit == SUPER) as u32;
            state.send_key(key.code);
            state.apps.keyboard.sticky &= !bit;
        }
        return;
    }
    let plain = state.held & (CTRL | ALT | SUPER) == 0;
    // The other signs reach a program as characters only, unless a key is held with them.
    let sign = key.low != 0 && !is_named(key.low);
    if !(plain && sign) {
        state.send_key(key.code);
    }
    if plain && key.low != 0 {
        state.send_char(types(state, key));
    }
    let sticky = state.apps.keyboard.sticky & state.held;
    state.apps.keyboard.sticky = 0;
    let mut i = 0;
    while i < 4 {
        const ALL: [u32; 4] = [key::CTRL, key::SHIFT, key::ALT, key::SUPER];
        if sticky & modifier(ALL[i]) != 0 {
            state.send_key(ALL[i]);
        }
        i += 1;
    }
}

/// Letters, digits, the space and the grave accent have a key of their own in [`key`].
const fn is_named(low: u32) -> bool {
    low < 128 && (low as u8).is_ascii_alphanumeric() || low == b' ' as u32 || low == b'`' as u32
}

// ---- What is on them ----

const fn name(code: u32) -> Words {
    match code {
        key::ESCAPE => words!("Esc"),
        key::PRINT => words!("PrtScn"),
        key::BACKSPACE => words!("Backspace"),
        key::TAB => words!("Tab"),
        key::ENTER => words!("Enter"),
        CAPS => words!("Caps"),
        key::SHIFT => words!("Shift"),
        key::CTRL => words!("Ctrl"),
        key::SUPER => words!("Win"),
        key::ALT => words!("Alt"),
        key::MENU => words!("Menu"),
        key::DELETE => words!("Del"),
        key::HOME => words!("Home"),
        key::END => words!("End"),
        key::PAGE_UP => words!("PgUp"),
        key::PAGE_DOWN => words!("PgDn"),
        key::UP => words!("↑"),
        key::DOWN => words!("↓"),
        key::LEFT => words!("←"),
        key::RIGHT => words!("→"),
        _ => words!(""),
    }
}

fn words_on(state: &Desktop, key: &Key, out: &mut Label) {
    if key.low == ' ' as u32 {
    } else if key.low != 0 {
        let mut bytes = [0u8; 4];
        let len = chos_shell::text::encode(types(state, key), &mut bytes);
        out.add(&bytes[..len]);
    } else if key.code >= key::F1 && key.code < key::F1 + 12 {
        out.push(b'F');
        out.number((key.code - key::F1 + 1) as u64);
    } else {
        out.add(name(key.code).bytes());
    }
}

/// What the key with this number says now.
pub fn printed(state: &Desktop, id: u32, out: &mut Label) {
    if id >= 1 && id as usize <= KEYS.len() {
        words_on(state, &KEYS[id as usize - 1], out);
    }
}

/// The same in words, for a reader.
fn spoken(state: &Desktop, key: &Key, out: &mut Label) {
    if key.low != 0 {
        if let Some(c) = char::from_u32(types(state, key)) {
            characters::name(c, out);
        }
        return;
    }
    let long = match key.code {
        key::ESCAPE => words!("Escape"),
        key::PRINT => words!("Print Screen"),
        CAPS => words!("Caps Lock"),
        key::SUPER => words!("Windows key"),
        key::DELETE => words!("Delete"),
        key::PAGE_UP => words!("Page Up"),
        key::PAGE_DOWN => words!("Page Down"),
        key::UP => words!("Up"),
        key::DOWN => words!("Down"),
        key::LEFT => words!("Left"),
        key::RIGHT => words!("Right"),
        _ => return words_on(state, key, out),
    };
    out.add(long.bytes());
}
