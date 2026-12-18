//! What is known about the PC outside: its processor, its memory, and how busy things are.
//!
//! The GPU cannot see any of this by itself. The processor measures it and sends it here, one
//! number or eight letters at a time. What was never sent, or could not be measured, stays
//! unknown, and then it is shown as that. Nothing is guessed.

use chos_shell::text::Text;

use crate::event::{Event, Kind};
use crate::state::State;

// The numbers. These do not change while chos runs.
/// How many things the processor can do at the same time.
pub const THREADS: u32 = 0;
/// The memory of the system that chos was started from, in KiB.
pub const MEMORY: u32 = 1;
/// How many groups of cores the graphics card has.
pub const UNITS: u32 = 2;
// These are measured every second.
/// In thousandths.
pub const PROCESSOR_BUSY: u32 = 3;
/// In KiB.
pub const MEMORY_USED: u32 = 4;
/// In thousandths.
pub const CARD_BUSY: u32 = 5;
/// In degrees Celsius.
pub const CARD_HEAT: u32 = 6;
/// In thousandths of a watt.
pub const CARD_POWER: u32 = 7;
pub const NUMBERS: usize = 8;

/// The same names for scripts, in this order.
pub const NAMES: [&str; NUMBERS] = [
    "threads",
    "memory",
    "units",
    "processor-busy",
    "memory-used",
    "card-busy",
    "card-heat",
    "card-power",
];

// The texts.
pub const PROCESSOR_NAME: u32 = 0;
/// The system that chos was started from.
pub const SYSTEM_NAME: u32 = 1;
/// The version of the card's driver.
pub const DRIVER: u32 = 2;
pub const TEXTS: usize = 3;

/// Sent instead of a number that cannot be measured.
pub const UNKNOWN: u64 = u64::MAX;
/// Anything above this is not a sensible measurement.
const MOST: u64 = 1 << 48;

#[repr(C)]
pub struct Memory {
    number: [u64; NUMBERS],
    /// One bit for each number that is known.
    known: u64,
    text: [Text<64>; TEXTS],
    /// Keeps the size a multiple of eight bytes without a gap.
    unused: u32,
}

/// The processor sent a number: `code` says which, and `x` and `y` are its two halves.
pub fn number_came(state: &mut State, e: &Event) {
    if e.code >= NUMBERS as u32 {
        return;
    }
    let value = e.x as u32 as u64 | (e.y as u32 as u64) << 32;
    let me = &mut state.machine;
    let bit = 1 << e.code;
    if value <= MOST {
        me.number[e.code as usize] = value;
        me.known |= bit;
    } else {
        me.known &= !bit;
    }
}

/// The processor sent eight letters. `code` holds which text, and from bit 16 on the place
/// where they go. They come in order, and the first ones start the text anew.
pub fn text_came(state: &mut State, e: &Event) {
    let (which, at) = (e.code & 0xffff, e.code >> 16);
    if which >= TEXTS as u32 {
        return;
    }
    let text = &mut state.machine.text[which as usize];
    if at == 0 {
        text.clear();
    }
    if at != text.len() as u32 {
        return;
    }
    let bytes = (e.x as u32 as u64 | (e.y as u32 as u64) << 32).to_le_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] >= b' ' && bytes[i] < 0x7f {
        text.push(bytes[i]);
        i += 1;
    }
}

/// A number, if it is known.
pub fn number(state: &State, which: u32) -> Option<u64> {
    if state.machine.known >> which & 1 != 0 {
        Some(state.machine.number[which as usize])
    } else {
        None
    }
}

/// A text. It is empty if it is not known.
pub fn text(state: &State, which: u32) -> &[u8] {
    state.machine.text[which as usize].bytes()
}

// ---- For those who send them ----

/// Says that a number is now this, or [`UNKNOWN`].
pub const fn number_event(which: u32, value: u64) -> Event {
    Event::new(Kind::Machine, which, value as u32 as i32, (value >> 32) as u32 as i32)
}

/// The `part`th piece of a text, or `None` after the last one. There is always a first one.
pub fn text_event(which: u32, text: &[u8], part: u32) -> Option<Event> {
    let at = part as usize * 8;
    if at >= text.len() && part > 0 || at >= 64 {
        return None;
    }
    let mut halves = [0u32; 2];
    let mut i = 0;
    while i < 8 && at + i < text.len() {
        halves[i / 4] |= (text[at + i] as u32) << (8 * (i % 4));
        i += 1;
    }
    let code = which | (at as u32) << 16;
    Some(Event::new(Kind::MachineText, code, halves[0] as i32, halves[1] as i32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{Layout, alloc_zeroed};

    fn state() -> Box<State> {
        // SAFETY: zero bytes are a valid state.
        unsafe { Box::from_raw(alloc_zeroed(Layout::new::<State>()).cast()) }
    }

    fn send(state: &mut State, which: u32, words: &str) {
        for event in (0..).map_while(|part| text_event(which, words.as_bytes(), part)) {
            text_came(state, &event);
        }
    }

    #[test]
    fn texts_arrive_whole_and_can_be_replaced() {
        let mut state = state();
        assert_eq!(text(&state, DRIVER), b"");
        for words in ["A processor with 12 cores", "12345678", "short", "", &"x".repeat(64)] {
            send(&mut state, PROCESSOR_NAME, words);
            assert_eq!(text(&state, PROCESSOR_NAME), words.as_bytes());
        }
        send(&mut state, PROCESSOR_NAME, &"y".repeat(100));
        assert_eq!(text(&state, PROCESSOR_NAME), "y".repeat(64).as_bytes());
        assert_eq!(text(&state, DRIVER), b"");
        // A piece without the ones before it is left out, and so is what is not a letter.
        send(&mut state, PROCESSOR_NAME, "old");
        text_came(&mut state, &text_event(PROCESSOR_NAME, &[b'z'; 40], 3).unwrap());
        assert_eq!(text(&state, PROCESSOR_NAME), b"old");
        send(&mut state, PROCESSOR_NAME, "a\u{1b}[2J");
        assert_eq!(text(&state, PROCESSOR_NAME), b"a");
        send(&mut state, TEXTS as u32, "nowhere");
    }

    #[test]
    fn numbers_are_unknown_until_they_are_sent() {
        let mut state = state();
        assert_eq!(number(&state, CARD_HEAT), None);
        number_came(&mut state, &number_event(CARD_HEAT, 0));
        assert_eq!(number(&state, CARD_HEAT), Some(0));
        number_came(&mut state, &number_event(CARD_HEAT, 5_000_000_000));
        assert_eq!(number(&state, CARD_HEAT), Some(5_000_000_000));
        for wrong in [UNKNOWN, MOST + 1] {
            number_came(&mut state, &number_event(CARD_HEAT, 41));
            number_came(&mut state, &number_event(CARD_HEAT, wrong));
            assert_eq!(number(&state, CARD_HEAT), None);
        }
        number_came(&mut state, &number_event(NUMBERS as u32, 1));
        number_came(&mut state, &number_event(u32::MAX, 1));
        assert_eq!(state.machine.known, 0);
    }
}
