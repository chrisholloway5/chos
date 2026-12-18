//! What we remember about each device and each of its endpoints.

use crate::describe::Endpoint;
use crate::hid::FREE;
use crate::layout::PIPES;
use crate::ring::Ring;

/// Speeds, numbered as the controller does.
pub(crate) const FULL_SPEED: u8 = 1;
pub(crate) const LOW_SPEED: u8 = 2;
pub(crate) const HIGH_SPEED: u8 = 3;
/// This and anything above it is USB 3.
pub(crate) const SUPER_SPEED: u8 = 4;
/// Two lanes at 10 Gbit/s each.
pub(crate) const FASTEST: u8 = 7;

/// A socket: one on the PC itself, or one on a hub.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Port {
    /// Number in the list of hubs, or `FREE` for the PC itself.
    pub hub: u8,
    pub number: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Life {
    /// No device here.
    None,
    Live,
    /// Taken out, but nobody has been told yet.
    Gone,
    /// Everyone knows. The controller still has to let go of it.
    Told,
}

/// What an endpoint is for, with the number of its entry in that list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum User {
    Input(u8),
    Hub(u8),
    StickIn(u8),
    StickOut(u8),
    Speaker(u8),
    /// Through this, a speaker says how fast it really plays.
    Feedback(u8),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PipeState {
    Unused,
    /// Known, but not started yet.
    Ready,
    Running,
    /// Stopped by an error. A job will put it right.
    Broken,
}

/// One endpoint in use.
#[derive(Clone, Copy)]
pub(crate) struct Pipe {
    pub state: PipeState,
    pub user: User,
    pub end: Endpoint,
    pub ring: Ring,
    /// The entry the controller should finish next, and the number of jobs that
    /// are with the controller.
    pub oldest: u16,
    pub waiting: u16,
    /// Bytes asked for in each transfer.
    pub length: u32,
    /// Which buffer comes next, and which one the oldest job uses.
    pub next_buffer: u16,
    pub oldest_buffer: u16,
    /// Errors since the last success.
    pub failures: u8,
    /// When a broken one may be put right.
    pub repair_at: u64,
}

impl Pipe {
    pub const UNUSED: Pipe = Pipe {
        state: PipeState::Unused,
        user: User::Input(0),
        end: Endpoint::NONE,
        ring: Ring::EMPTY,
        oldest: 0,
        waiting: 0,
        length: 0,
        next_buffer: 0,
        oldest_buffer: 0,
        failures: 0,
        repair_at: 0,
    };
}

#[derive(Clone, Copy)]
pub(crate) struct Device {
    pub life: Life,
    /// Others know about it, so they must also hear when it goes.
    pub announced: bool,
    pub number: u32,
    pub port: Port,
    /// The socket on the PC, and the path from there through hubs.
    pub root: u8,
    pub route: u32,
    pub depth: u8,
    pub speed: u8,
    /// For slow devices: the fast hub that translates for them, and its socket.
    pub translator: [u8; 2],
    /// Largest packet on the control endpoint.
    pub packet: u16,
    pub ring: Ring,
    pub vendor: u16,
    pub product: u16,
    pub class: u8,
    pub serial_text: u8,
    pub configuration: u8,
    pub pipes: [Pipe; PIPES],
}

impl Device {
    pub const NONE: Device = Device {
        life: Life::None,
        announced: false,
        number: 0,
        port: Port { hub: FREE, number: 0 },
        root: 0,
        route: 0,
        depth: 0,
        speed: 0,
        translator: [0; 2],
        packet: 0,
        ring: Ring::EMPTY,
        vendor: 0,
        product: 0,
        class: 0,
        serial_text: 0,
        configuration: 0,
        pipes: [Pipe::UNUSED; PIPES],
    };
}

/// Sockets on one hub that we can use. The path has one digit for each hub.
pub(crate) const HUB_PORTS: usize = 15;

#[derive(Clone, Copy)]
pub(crate) struct Hub {
    /// Device number, or `FREE`.
    pub owner: u8,
    pub ports: u8,
    /// One bit for each socket with something to look at. Bit 0 is the hub itself.
    pub look: u32,
    /// One bit for each socket with a device that is not set up yet.
    pub wanted: u32,
    pub faults: [u8; HUB_PORTS + 1],
}

impl Hub {
    pub const NONE: Hub =
        Hub { owner: FREE, ports: 0, look: 0, wanted: 0, faults: [0; HUB_PORTS + 1] };
}
