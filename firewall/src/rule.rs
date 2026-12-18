//! What the owner allows and blocks.

use crate::address::{Address, End};

/// Which program a packet or a rule belongs to. The kernel gives out these
/// numbers, and a program keeps its own every time it starts. Nothing in a packet
/// can change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Program(pub u32);

impl Program {
    /// No program. In a rule: every program.
    pub const NONE: Program = Program(0);
    /// The part of chos that runs the network itself.
    pub const SYSTEM: Program = Program(1);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Action {
    Block = 0,
    Allow = 1,
}

/// Who started the connection, not which way one packet goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Direction {
    Incoming = 0,
    Outgoing = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Protocol {
    Any = 0,
    Tcp = 1,
    Udp = 2,
    /// Ping. Other ICMP messages do not follow rules.
    Icmp = 3,
}

/// How much the owner trusts the network this computer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Network {
    /// A café or an airport. Every new network starts as this.
    Public = 0,
    /// Home or work.
    Private = 1,
}

/// What [`Remote`] means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Place {
    Anywhere = 0,
    /// Computers on the same network as this one.
    LocalNetwork = 1,
    /// From `first` to `last`. Both are IPv4 or both are IPv6.
    Range = 2,
}

/// The other computers a rule is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Remote {
    pub first: Address,
    pub last: Address,
    pub place: Place,
}

impl Remote {
    pub const ANYWHERE: Remote =
        Remote { first: Address::NONE, last: Address::NONE, place: Place::Anywhere };
    pub const LOCAL_NETWORK: Remote = Remote { place: Place::LocalNetwork, ..Self::ANYWHERE };

    pub const fn range(first: Address, last: Address) -> Remote {
        Remote { first, last, place: Place::Range }
    }

    /// Every address that shares its first `bits` bits with `address`, often
    /// written as `address/bits`.
    pub const fn network(address: Address, bits: u32) -> Remote {
        let bits = if bits > address.size() { address.size() } else { bits };
        let [first, last] = address.network(bits);
        Remote::range(first, last)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Rule {
    /// Given by the firewall. Never used twice.
    pub id: u32,
    /// `Program::NONE` means every program.
    pub program: Program,
    pub direction: Direction,
    pub protocol: Protocol,
    pub action: Action,
    /// True if the rule works on networks of this kind.
    pub on_public: bool,
    pub on_private: bool,
    /// The port that is connected to: on the other computer for outgoing, on this
    /// one for incoming. Both ends of the range are included.
    pub first_port: u16,
    pub last_port: u16,
    pub remote: Remote,
    /// When the rule ends, on the firewall's clock. Zero means never. Set by the
    /// firewall.
    pub ends: u64,
}

impl Rule {
    /// A rule about everything in one direction. Change the fields to narrow it.
    pub const fn new(action: Action, direction: Direction) -> Rule {
        Rule {
            id: 0,
            program: Program::NONE,
            direction,
            protocol: Protocol::Any,
            action,
            on_public: true,
            on_private: true,
            first_port: 0,
            last_port: u16::MAX,
            remote: Remote::ANYWHERE,
            ends: 0,
        }
    }

    /// False if the rule could never do what it seems to say.
    pub(crate) fn makes_sense(&self) -> bool {
        let ports = self.first_port != 0 || self.last_port != u16::MAX;
        let has_ports = matches!(self.protocol, Protocol::Tcp | Protocol::Udp);
        let Remote { first, last, place } = self.remote;
        (self.on_public || self.on_private)
            && self.first_port <= self.last_port
            && (has_ports || !ports)
            && (place != Place::Range || (first.is_v4() == last.is_v4() && first.up_to(last)))
    }

    /// `local` is true if `remote` is on the same network as this computer.
    pub(crate) fn matches(&self, new: &New, network: Network, local: bool) -> bool {
        let place = match self.remote.place {
            Place::Anywhere => true,
            Place::LocalNetwork => local,
            // Without the first check, `::/0` would also cover IPv4.
            Place::Range => {
                self.remote.first.is_v4() == new.remote.address.is_v4()
                    && self.remote.first.up_to(new.remote.address)
                    && new.remote.address.up_to(self.remote.last)
            }
        };
        let on = match network {
            Network::Public => self.on_public,
            Network::Private => self.on_private,
        };
        // Pings have no real port, and a rule with ports is never about pings.
        let port = new.protocol == Protocol::Icmp
            || (self.first_port as u32 <= new.port && new.port <= self.last_port as u32);
        place
            && on
            && port
            && self.direction == new.direction
            && (self.program == Program::NONE || self.program == new.program)
            && (self.protocol == Protocol::Any || self.protocol == new.protocol)
    }
}

/// A connection that someone wants to make.
#[derive(Clone, Copy)]
pub(crate) struct New {
    pub program: Program,
    pub direction: Direction,
    pub protocol: Protocol,
    pub remote: End,
    /// The port that is connected to.
    pub port: u32,
}
