//! What the driver tells the rest of the system.

use crate::host::Fault;

/// One device from the moment it is plugged in until it is taken out. A device
/// plugged in later never gets the same number, even in the same socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id(pub(crate) u32);

impl Id {
    pub const fn number(self) -> u32 {
        self.0
    }
}

/// What a device can do. One device can be several things, such as a headset
/// with volume buttons.
pub const IS_HUB: u32 = 1;
/// Keyboard, mouse, tablet, touchscreen or media buttons.
pub const IS_INPUT: u32 = 2;
pub const IS_STICK: u32 = 4;
pub const IS_SPEAKER: u32 = 8;

/// Why a device, or a request to it, did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Trouble {
    /// It gave no answer, or kept making errors.
    NotAnswering = 1,
    /// What it says about itself breaks the rules.
    BadDescription = 2,
    /// The controller has no room left for it.
    NoRoom = 3,
    /// Behind more hubs than USB allows.
    TooManyHubs = 4,
    /// Part of the stick cannot be read or written.
    BadBlock = 5,
    /// The stick, or the card in it, is not ready or was changed.
    NotReady = 6,
    /// The stick itself refuses to be written.
    WriteProtected = 7,
    /// The stick refused the request for another reason.
    Refused = 8,
}

/// Of a key or button. It is not a `bool`, because NVIDIA's compiler has no room
/// for one among the numbers of other events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Press {
    Up = 0,
    Down = 1,
}

impl Press {
    pub(crate) fn of(down: bool) -> Press {
        if down { Press::Down } else { Press::Up }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Ready to use. `kinds` holds the `IS_` values above. It is 0 for a device
    /// that works but that we have no driver for.
    Connected {
        id: Id,
        kinds: u32,
        vendor: u16,
        product: u16,
    },
    /// Taken out or given up on. Its keys and buttons have been let go first. A
    /// request to it that was not finished gets no other answer than this.
    Disconnected {
        id: Id,
    },
    /// We stopped trying. It stays off until it is plugged in again. `port` is the
    /// socket on the PC and `route` the path through hubs, one digit for each.
    GaveUp {
        port: u8,
        route: u32,
        why: Trouble,
    },
    /// The controller had a fault and is starting again. All devices come back.
    Restarting {
        why: Fault,
    },

    /// A key, by its number in the USB keyboard table. 0x04 is A.
    Key {
        id: Id,
        key: u8,
        press: Press,
    },
    /// A media or power button, by usage page (upper half) and usage.
    Media {
        id: Id,
        button: u32,
        press: Press,
    },
    /// The mouse moved by this much.
    Move {
        id: Id,
        x: i32,
        y: i32,
    },
    /// The pointer is here. Both run from 0 to 65,535 across the whole screen.
    Place {
        id: Id,
        x: u16,
        y: u16,
    },
    /// The wheel turned. Away from the user and to the right are positive.
    Scroll {
        id: Id,
        up: i32,
        right: i32,
    },
    /// Button 1 is the left one, or a finger or pen touching.
    Button {
        id: Id,
        button: u8,
        press: Press,
    },

    /// A stick can be read. Its size is in [`crate::Usb::stick`].
    StickReady {
        id: Id,
    },
    StickDone {
        id: Id,
    },
    StickFailed {
        id: Id,
        why: Trouble,
    },

    /// The speaker plays what it is given.
    SpeakerStarted {
        id: Id,
    },
    SpeakerStopped {
        id: Id,
    },
}

const ROOM: usize = 512;
/// The most that one report from a keyboard or mouse, or unplugging it, can lead to.
pub(crate) const MOST: usize = 340;

/// Waiting events. The driver makes sure there is room before it makes any.
pub(crate) struct News {
    list: [Event; ROOM],
    first: usize,
    count: usize,
}

impl News {
    pub const EMPTY: News =
        News { list: [Event::Disconnected { id: Id(0) }; ROOM], first: 0, count: 0 };

    pub fn has_room(&self) -> bool {
        self.count + MOST <= ROOM
    }

    pub fn push(&mut self, event: Event) {
        if self.count < ROOM {
            self.list[(self.first + self.count) % ROOM] = event;
            self.count += 1;
        }
    }

    pub fn take(&mut self) -> Option<Event> {
        if self.count == 0 {
            return None;
        }
        let event = self.list[self.first % ROOM];
        self.first = (self.first + 1) % ROOM;
        self.count -= 1;
        Some(event)
    }
}
