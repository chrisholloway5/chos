//! What the processor may tell the desktop, and how it fits in a message.
//!
//! The processor only reports what happened. It never says what it means.

use chos_abi::call::Call;
use chos_abi::message::Message;

/// Keys that do not type a character. Letters, digits and punctuation use the
/// ASCII code of their capital: `b'W'`.
pub mod key {
    pub const ESCAPE: u32 = 256;
    pub const ENTER: u32 = 257;
    pub const TAB: u32 = 258;
    pub const BACKSPACE: u32 = 259;
    pub const DELETE: u32 = 260;
    pub const LEFT: u32 = 261;
    pub const RIGHT: u32 = 262;
    pub const UP: u32 = 263;
    pub const DOWN: u32 = 264;
    pub const HOME: u32 = 265;
    pub const END: u32 = 266;
    pub const PAGE_UP: u32 = 267;
    pub const PAGE_DOWN: u32 = 268;
    /// `F1 + 1` is F2, up to F12.
    pub const F1: u32 = 269;
    pub const F2: u32 = F1 + 1;
    pub const F4: u32 = F1 + 3;
    pub const F6: u32 = F1 + 5;
    pub const F10: u32 = F1 + 9;
    pub const CTRL: u32 = 281;
    pub const SHIFT: u32 = 282;
    pub const ALT: u32 = 283;
    /// The Windows key.
    pub const SUPER: u32 = 284;
    /// The key that opens a menu, next to the right Ctrl key.
    pub const MENU: u32 = 285;
    /// Print Screen.
    pub const PRINT: u32 = 286;
}

macro_rules! kinds {
    ($($(#[$doc:meta])* $name:ident = $value:literal,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u32)]
        pub enum Kind { $($(#[$doc])* $name = $value,)+ }

        impl Kind {
            pub const ALL: &'static [Kind] = &[$(Kind::$name,)+];

            const fn from_u32(value: u32) -> Option<Kind> {
                match value { $($value => Some(Kind::$name),)+ _ => None }
            }
        }
    };
}

kinds! {
    /// The pointer is now at `x`, `y`.
    Move = 1,
    /// A mouse button went down: `code` 0 is left, 1 is right.
    Down = 2,
    /// The same button came up.
    Up = 3,
    /// The wheel turned: `y` is positive towards the user, 120 for one notch.
    Wheel = 4,
    /// A key went down, or repeats while held. `code` is from [`key`].
    KeyDown = 5,
    KeyUp = 6,
    /// A character was typed. `code` is its Unicode number.
    Char = 7,
    /// The time. `code` is milliseconds since the start. `x` is seconds since 1970 in
    /// UTC, or zero if that is not known, and `y` is how many minutes the local clock
    /// is ahead of that.
    Tick = 8,
    /// The screen is now `x` by `y` pixels.
    Screen = 9,
    /// Input goes elsewhere now, so nothing is held down any more.
    Away = 10,
    /// The card's memory is `code` MiB, of which `x` is in use.
    CardMemory = 11,
    /// Part of the card's name: eight bytes in `x` and `y`, to go at `code`.
    CardName = 12,
    /// How long the last picture took in all, in millionths of a second. `x` is the
    /// part for events and layout, `y` the part for colouring.
    Frame = 13,
    /// The desktop has set aside `code` KiB of the card's memory.
    OurMemory = 14,
    /// The picture of the screen that was asked for is ready. The processor sends this right
    /// after a frame that had `wants_screen` set.
    Captured = 15,
    /// Random numbers from the processor's own system, in `code` and `x`, so that nobody can
    /// guess how the cards lie.
    Seed = 16,
    /// A number about the PC outside: `code` says which one, see [`crate::machine`].
    Machine = 17,
    /// Eight letters about it.
    MachineText = 18,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: Kind,
    pub code: u32,
    pub x: i32,
    pub y: i32,
}

impl Event {
    pub const fn new(kind: Kind, code: u32, x: i32, y: i32) -> Self {
        Event { kind, code, x, y }
    }

    pub const fn to_message(&self, id: u64) -> Message {
        let place = self.x as u32 as u64 | (self.y as u32 as u64) << 32;
        let args = [self.kind as u64 | (self.code as u64) << 32, place, 0];
        Message::new(id, Call::ChannelSend as u32, args)
    }

    /// Anything that is not a well-formed event is refused.
    pub const fn from_message(m: &Message) -> Option<Event> {
        if m.code != Call::ChannelSend as u32 || m.flags != 0 || m.handle != 0 || m.args[2] != 0 {
            return None;
        }
        match Kind::from_u32(m.args[0] as u32) {
            Some(kind) => Some(Event {
                kind,
                code: (m.args[0] >> 32) as u32,
                x: m.args[1] as u32 as i32,
                y: (m.args[1] >> 32) as u32 as i32,
            }),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_survive_the_trip_and_nonsense_is_refused() {
        for &kind in Kind::ALL {
            let event = Event::new(kind, u32::MAX, i32::MIN, -1);
            assert_eq!(Event::from_message(&event.to_message(7)), Some(event));
        }
        let good = Event::new(Kind::Move, 0, 1, 2).to_message(1);
        assert!(Event::from_message(&good).is_some());
        assert_eq!(Event::from_message(&Message { code: 0, ..good }), None);
        assert_eq!(Event::from_message(&Message { flags: 1, ..good }), None);
        assert_eq!(Event::from_message(&Message { handle: 1, ..good }), None);
        assert_eq!(Event::from_message(&Message { args: [0, 0, 0], ..good }), None);
        assert_eq!(Event::from_message(&Message { args: [99, 0, 0], ..good }), None);
        assert_eq!(Event::from_message(&Message { args: [1, 0, 1], ..good }), None);
    }
}
