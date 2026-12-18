//! Calculator: plus, minus, times and divide, exact to fifteen digits.

use chos_shell::text::{Text, is_space};

use crate::apps::{Act, App, Group, Input, Program};
use crate::control::{CHOSEN, MAIN, Part, Ui, Widget};
use crate::decimal::{DIGITS, Decimal};
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::font::Face;
use crate::geom::{Rect, Scale, max};
use crate::icon::{self, Icon};
use crate::place::Action;
use crate::state::{CTRL, State as Desktop, WINDOWS};
use crate::theme::Role;
use crate::words;
use crate::words::Words;

const FINE: u32 = 0;
const BY_ZERO: u32 = 1;
const TOO_LARGE: u32 = 2;
const NO_NUMBER: u32 = 3;

#[repr(C)]
pub struct State {
    /// The number in front of the sign that was chosen, and the one to repeat.
    left: Decimal,
    right: Decimal,
    /// The number on the display, unless it is being typed.
    shown: Decimal,
    /// The sign that waits for its second number, such as `+`. Zero for none.
    sign: u32,
    /// The sign that `=` repeats.
    last: u32,
    /// 1 if `shown` or `entry` is a number the sum can use.
    ready: u32,
    /// 1 while `entry` is being typed.
    typing: u32,
    trouble: u32,
    entry: Text<24>,
    /// The sum above the number.
    line: Text<88>,
}

pub type Memory = [State; WINDOWS];

pub struct This;

/// The number of the display. The buttons come before it.
const DISPLAY: u32 = BUTTONS.len() as u32 + 1;

impl Program for This {
    const APP: App = App::Calculator;
    const NAME: Words = words!("Calculator");
    const WORDS: Words = words!("sums maths plus minus");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::Calculator;
    const SIZE: [i32; 2] = [320, 452];
    const SMALLEST: [i32; 2] = [260, 272];
    const MEMORY: usize = size_of::<State>();
    const ON_BAR: bool = true;
    const ON_START: bool = true;

    fn start(state: &mut Desktop, slot: u32) {
        state.apps.calculators[slot as usize].reset();
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let me = &state.apps.calculators[slot as usize];
        let mut shown = Text::<40>::new();
        if ui.reads() {
            me.display(&mut shown);
        }
        let top = Rect { h: state.px(104), ..body };
        ui.add_with(Part::new(Widget::Note, DISPLAY, top), b"Display", shown.bytes());
        let mut i = 0;
        while i < BUTTONS.len() {
            let part = Part::new(Widget::Button, i as u32 + 1, button(state.scale(), body, i));
            let sign = BUTTONS[i];
            let waits = me.sign == sign as u32 && me.ready == 0;
            ui.add(part.when(waits, CHOSEN).when(sign == b'=', MAIN), name(sign));
            i += 1;
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        if id > 0 && id < DISPLAY {
            state.apps.calculators[slot as usize].press(BUTTONS[id as usize - 1]);
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn menu(_state: &Desktop, _slot: u32) -> &'static [Action] {
        &MENU
    }

    fn can(state: &Desktop, slot: u32, action: Action) -> bool {
        can(state, slot, action)
    }

    fn perform(state: &mut Desktop, slot: u32, action: Action) {
        perform(state, slot, action);
    }
}

/// What a button is called.
fn name(button: u8) -> Words {
    match button {
        b'0' => words!("0"),
        b'1' => words!("1"),
        b'2' => words!("2"),
        b'3' => words!("3"),
        b'4' => words!("4"),
        b'5' => words!("5"),
        b'6' => words!("6"),
        b'7' => words!("7"),
        b'8' => words!("8"),
        b'9' => words!("9"),
        b'.' => words!("Point"),
        b'+' => words!("Plus"),
        b'-' => words!("Minus"),
        b'*' => words!("Times"),
        b'/' => words!("Divide"),
        b'=' => words!("Equals"),
        b'n' => words!("Change sign"),
        b'b' => words!("Remove the last digit"),
        _ => words!("Clear"),
    }
}

pub static MENU: [Action; 2] = [Action::Copy, Action::Paste];

/// The buttons, row by row. `n` changes between plus and minus, `b` takes away the
/// last digit. The `0` is twice as wide.
const ROWS: i32 = 5;
const BUTTONS: [u8; 19] = *b"cnb/789*456-123+0.=";

/// Where a button is, in a window at `body`.
fn button(scale: Scale, body: Rect, number: usize) -> Rect {
    let (pad, gap, top) = (scale.px(10), scale.px(4), scale.px(104));
    let (w, h) = ((body.w - 2 * pad + gap) / 4, (body.h - top - pad + gap) / ROWS);
    // After the wide zero, everything is one place further on.
    let place = if number > 16 { number as i32 + 1 } else { number as i32 };
    let wide = if number == 16 { 2 } else { 1 };
    let (column, row) = (place % 4, place / 4);
    Rect::new(body.x + pad + column * w, body.y + top + row * h, wide * w - gap, max(h - gap, 1))
}

impl State {
    fn reset(&mut self) {
        self.left = Decimal::ZERO;
        self.right = Decimal::ZERO;
        self.shown = Decimal::ZERO;
        self.sign = 0;
        self.last = 0;
        self.ready = 1;
        self.typing = 0;
        self.trouble = FINE;
        self.entry.clear();
        self.line.clear();
    }

    /// The number on the display.
    fn value(&self) -> Decimal {
        if self.typing != 0 {
            Decimal::read(self.entry.bytes()).unwrap_or(Decimal::ZERO)
        } else {
            self.shown
        }
    }

    fn digits(&self) -> usize {
        let (mut count, mut i) = (0, 0);
        while i < self.entry.len() {
            count += self.entry.bytes()[i].is_ascii_digit() as usize;
            i += 1;
        }
        count
    }

    fn type_digit(&mut self, digit: u8) {
        if self.typing == 0 {
            self.typing = 1;
            self.ready = 1;
            self.entry.set(b"0");
            if self.sign == 0 {
                self.line.clear();
            }
        }
        let mut has_point = false;
        let mut i = 0;
        while i < self.entry.len() {
            has_point = has_point || self.entry.bytes()[i] == b'.';
            i += 1;
        }
        if digit == b'.' {
            if !has_point {
                self.entry.push(b'.');
            }
        } else if self.entry.len() == 1 && self.entry.bytes()[0] == b'0' {
            self.entry.set(&[digit]);
        } else if self.digits() < DIGITS {
            self.entry.push(digit);
        }
    }

    fn work_out(&mut self, sign: u32, left: Decimal, right: Decimal) {
        self.typing = 0;
        self.ready = 1;
        self.shown = match sign as u8 {
            b'+' => left.plus(&right),
            b'-' => left.minus(&right),
            b'*' => left.times(&right),
            _ if right.is_zero() => {
                self.trouble = BY_ZERO;
                return;
            }
            _ => left.divided_by(&right),
        };
        if self.shown.is_too_far() {
            self.trouble = TOO_LARGE;
        }
    }

    fn write_line(&mut self, left: &Decimal, sign: u32, right: Option<&Decimal>) {
        let mut number = Text::<40>::new();
        left.write(&mut number);
        self.line.set(number.bytes());
        self.line.push(b' ');
        // The signs of the font, which look better than the ones on the keyboard.
        self.line.add(match sign as u8 {
            b'*' => words!("×").bytes(),
            b'-' => words!("–").bytes(),
            b'+' => b"+",
            _ => b"/",
        });
        if let Some(right) = right {
            self.line.push(b' ');
            number.clear();
            right.write(&mut number);
            self.line.add(number.bytes());
            self.line.add(b" =");
        }
    }

    /// Handles one button, given as in [`BUTTONS`].
    fn press(&mut self, button: u8) {
        if self.trouble != FINE || button == b'c' {
            // Any button starts again after something that cannot be done.
            self.reset();
            if !button.is_ascii_digit() {
                return;
            }
        }
        match button {
            b'0'..=b'9' | b'.' => self.type_digit(button),
            b'b' => {
                if self.typing != 0 {
                    let len = self.entry.len();
                    self.entry.delete(len - 1, len);
                    if self.digits() == 0 {
                        self.entry.set(b"0");
                    }
                }
            }
            b'n' => {
                if self.typing == 0 {
                    self.shown = self.shown.negated();
                    self.ready = 1;
                } else if self.entry.bytes()[0] == b'-' {
                    self.entry.delete(0, 1);
                } else if !self.value().is_zero() {
                    self.entry.insert(0, b"-");
                }
            }
            b'=' => {
                let value = self.value();
                let (sign, left, right) = if self.sign != 0 {
                    (self.sign, self.left, value)
                } else {
                    (self.last, value, self.right)
                };
                self.typing = 0;
                self.shown = value;
                if sign != 0 {
                    self.write_line(&left, sign, Some(&right));
                    self.work_out(sign, left, right);
                }
                self.last = sign;
                self.right = right;
                self.sign = 0;
            }
            sign => {
                let value = self.value();
                // Choosing another sign only replaces the first one.
                if self.sign != 0 && self.ready != 0 {
                    self.work_out(self.sign, self.left, value);
                } else {
                    self.shown = value;
                }
                self.typing = 0;
                if self.trouble == FINE {
                    self.left = self.shown;
                    self.sign = sign as u32;
                    self.ready = 0;
                    let left = self.left;
                    self.write_line(&left, self.sign, None);
                }
            }
        }
    }

    /// What the display says.
    fn display(&self, out: &mut Text<40>) {
        match self.trouble {
            BY_ZERO => out.set(b"Cannot divide by zero"),
            TOO_LARGE => out.set(b"Too large to show"),
            NO_NUMBER => out.set(b"That is not a number"),
            _ if self.typing == 0 => self.shown.write(out),
            _ => grouped(self.entry.bytes(), out),
        }
    }
}

/// Adds the commas that make a number easier to read while it is being typed.
fn grouped(entry: &[u8], out: &mut Text<40>) {
    let mut point = 0;
    while point < entry.len() && entry[point] != b'.' {
        point += 1;
    }
    let mut i = 0;
    while i < entry.len() {
        out.push(entry[i]);
        let left = point.saturating_sub(i + 1);
        if i < point && left > 0 && left.is_multiple_of(3) && entry[i] != b'-' {
            out.push(b',');
        }
        i += 1;
    }
}

pub fn event(state: &mut Desktop, slot: u32, input: &Input) {
    let me = &mut state.apps.calculators[slot as usize];
    match input.act {
        Act::Char => match input.code as u8 {
            _ if input.code > 127 => {}
            b',' => me.press(b'.'),
            c @ (b'0'..=b'9' | b'.' | b'+' | b'-' | b'*' | b'/' | b'=') => me.press(c),
            _ => {}
        },
        Act::Key => {
            const C: u32 = b'C' as u32;
            const V: u32 = b'V' as u32;
            match input.code {
                key::ENTER => me.press(b'='),
                key::BACKSPACE => me.press(b'b'),
                key::ESCAPE | key::DELETE => me.press(b'c'),
                C if state.held & CTRL != 0 => perform(state, slot, Action::Copy),
                V if state.held & CTRL != 0 => perform(state, slot, Action::Paste),
                _ => {}
            }
        }
        Act::Press | Act::Drag | Act::Release | Act::Menu => {}
    }
}

pub fn can(state: &Desktop, slot: u32, action: Action) -> bool {
    match action {
        Action::Copy => state.apps.calculators[slot as usize].trouble == FINE,
        Action::Paste => !state.apps.clipboard.text().is_empty(),
        _ => false,
    }
}

pub fn perform(state: &mut Desktop, slot: u32, action: Action) {
    if !can(state, slot, action) {
        return;
    }
    let apps = &mut state.apps;
    let me = &mut apps.calculators[slot as usize];
    if matches!(action, Action::Copy) {
        let mut text = Text::<40>::new();
        me.display(&mut text);
        apps.clipboard.set(text.bytes());
        return;
    }
    let text = apps.clipboard.text();
    let (mut from, mut to) = (0, text.len());
    while from < to && is_space(text[from]) {
        from += 1;
    }
    while to > from && is_space(text[to - 1]) {
        to -= 1;
    }
    // Longer text cannot be a number that fits.
    let number = if to - from <= 40 { Decimal::read(&text[from..to]) } else { None };
    if me.trouble != FINE {
        me.reset();
    }
    match number {
        Some(number) => {
            me.shown = number;
            me.typing = 0;
            me.ready = 1;
        }
        None => me.trouble = NO_NUMBER,
    }
}

pub fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.calculators[slot as usize];
    let (text, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let pad = p.px(16);
    let line = Rect::new(body.x + pad, body.y + p.px(12), body.w - 2 * pad, p.px(24));
    p.text(Face::Body, line, Align::Right, me.line.bytes(), quiet);
    let mut number = Text::<40>::new();
    me.display(&mut number);
    // Long numbers use smaller letters instead of losing their end.
    let mut face = Face::Title;
    if p.width(face, number.bytes()) > line.w {
        face = Face::Subtitle;
    }
    if p.width(face, number.bytes()) > line.w {
        face = Face::Body;
    }
    let place = Rect::new(line.x, line.bottom() + p.px(6), line.w, p.px(48));
    p.text(face, place, Align::Right, number.bytes(), text);

    let pressed = if state.active == slot { state.apps.pressed } else { 0 };
    let mut i = 0;
    while i < BUTTONS.len() {
        let area = button(p.scale, body, i);
        let (round, what) = (p.px(5), BUTTONS[i]);
        let equals = what == b'=';
        let ink = if equals { p.look.on_accent() } else { text };
        if equals {
            p.fill(area, round, p.look.accent());
        } else {
            let role =
                if what.is_ascii_digit() || what == b'.' { Role::Control } else { Role::Card };
            p.fill(area, round, p.colour(role));
            p.outline(area, round, 1.0, p.colour(Role::Outline));
        }
        p.hover(area, round, pressed == i as u32 + 1);
        let picture = match what {
            b'b' => Some(Icon::Left),
            b'/' => Some(Icon::Divide),
            b'*' => Some(Icon::Cross),
            b'-' => Some(Icon::Minus),
            b'+' => Some(Icon::Plus),
            b'=' => Some(Icon::Equals),
            _ => None,
        };
        if let Some(picture) = picture {
            let size = p.px(18);
            p.icon(picture, area.middle(size, size), icon::WEIGHT, ink);
        } else if what == b'n' {
            p.text(Face::Body, area, Align::Middle, words!("+/–"), ink);
        } else {
            p.text(Face::Subtitle, area, Align::Middle, [what.to_ascii_uppercase()], ink);
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Presses buttons and returns the display.
    fn press(buttons: &str) -> String {
        // SAFETY: all zero bytes is a valid `State`, as its users rely on.
        let mut me: Box<State> = unsafe { Box::new_zeroed().assume_init() };
        me.reset();
        buttons.bytes().filter(|&b| b != b' ').for_each(|b| me.press(b));
        let mut out = Text::new();
        me.display(&mut out);
        String::from_utf8(out.bytes().to_vec()).unwrap()
    }

    #[test]
    fn sums_come_out_right() {
        for (buttons, answer) in [
            ("", "0"),
            ("007", "7"),
            ("1234567.5", "1,234,567.5"),
            ("1.5.2", "1.52"),
            ("12+30=", "42"),
            ("0.1+0.2=", "0.3"),
            ("2+3*4=", "20"), // One step at a time, like any plain calculator.
            ("10/4=", "2.5"),
            ("1/3*3=", "0.999999999999999"),
            ("9-12=", "-3"),
            ("5n+8=", "3"),
            ("5+-*2=", "10"), // The last sign counts.
            ("5+3==", "11"),  // `=` again repeats the last step.
            ("5+3=*2=", "16"),
            ("6*=", "36"),
            ("123bb", "1"),
            ("1b", "0"),
            ("5nb", "0"),
            ("7/0=", "Cannot divide by zero"),
            ("7/0=5+1=", "6"),
            ("7/0=c", "0"),
            ("999999999999999*9=", "8.99999999999999e+15"),
            ("1234567890123456", "123,456,789,012,345"),
        ] {
            assert_eq!(press(buttons), answer, "{buttons}");
        }
    }

    #[test]
    fn numbers_that_grow_for_ever_stop_with_a_message() {
        let sum = |steps: usize| press(&("999999999999999*".to_string() + &"=".repeat(steps)));
        assert!(sum(10).contains("e+"), "{}", sum(10));
        assert!((10..2_000).any(|steps| sum(steps) == "Too large to show"));
    }
}
