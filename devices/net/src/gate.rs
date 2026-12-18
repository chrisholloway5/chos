//! The one place where the firewall judges every frame, in both directions.
//!
//! `link.rs` is the only code that can reach the card, and it calls [`Gate::check`]
//! for every frame it receives or sends. Whatever is not clearly allowed is dropped:
//! unknown kinds of frame, damaged ones, and everything while the firewall is not set
//! up, because an empty firewall blocks everything.

use chos_firewall::{Answer, Direction, Facts, Firewall, Packet, Program, Protocol, read};

use crate::card::{FRAME, HEADER};

/// Ports in use at the same time, over all programs.
pub const OWNERS: usize = 48;

const IPV4: u32 = 0x0800;
const IPV6: u32 = 0x86dd;
const ARP: u32 = 0x0806;

/// Which program a port belongs to. For a ping, the port is its number.
#[derive(Clone, Copy)]
#[repr(C)]
struct Owner {
    protocol: Protocol,
    port: u16,
    program: Program,
    /// If not zero, the port is closed. Until then, only the same program may open it.
    until: u64,
}

const NOBODY: Owner = Owner { protocol: Protocol::Any, port: 0, program: Program::NONE, until: 0 };

/// The firewall may remember what a closed port was used for this long. Another program
/// could not reach the same computers from it.
const REST_US: u64 = 240_000_000;

#[repr(C)]
pub struct Gate {
    /// This computer's address on the cable, and its IPv4 address (zero if none).
    pub(crate) card: [u8; 6],
    pub(crate) v4: [u8; 4],
    owners: [Owner; OWNERS],
    /// The port of a TCP connection of ours that was just blocked, or zero.
    pub(crate) refused: u16,
    passed: [u64; 2],
    dropped: [u64; 2],
}

/// What a packet says about its ports. Zero if it has none.
struct Ports {
    kind: Protocol,
    from: u16,
    to: u16,
    is_ping: bool,
}

impl Gate {
    pub(crate) const fn new() -> Gate {
        Gate {
            card: [0; 6],
            v4: [0; 4],
            owners: [NOBODY; OWNERS],
            refused: 0,
            passed: [0; 2],
            dropped: [0; 2],
        }
    }

    /// Frames that got through and frames that did not.
    pub fn counts(&self, direction: Direction) -> (u64, u64) {
        (self.passed[direction as usize], self.dropped[direction as usize])
    }

    /// Reserves a port. False if it is taken or the list is full.
    pub(crate) fn add_owner(&mut self, protocol: Protocol, port: u16, program: Program) -> bool {
        if port == 0 || program == Program::NONE {
            return false;
        }
        for owner in &mut self.owners {
            if owner.protocol == protocol && owner.port == port {
                let is_back = owner.program == program && owner.until != 0;
                if is_back {
                    owner.until = 0;
                }
                return is_back;
            }
        }
        // A free line, or the closed port that has rested longest.
        let (mut found, mut best) = (OWNERS, u64::MAX);
        for (i, owner) in self.owners.iter().enumerate() {
            let until = if owner.program == Program::NONE { 0 } else { owner.until };
            if (until != 0 || owner.program == Program::NONE) && until < best {
                (found, best) = (i, until);
            }
        }
        if found == OWNERS {
            return false;
        }
        self.owners[found] = Owner { protocol, port, program, until: 0 };
        true
    }

    /// The port is closed, but the firewall still remembers what it was used for.
    pub(crate) fn rest_owner(&mut self, now: u64, protocol: Protocol, port: u16) {
        for owner in &mut self.owners {
            if owner.protocol == protocol && owner.port == port {
                owner.until = now + REST_US;
            }
        }
    }

    /// Frees the ports that have rested long enough.
    pub(crate) fn end_rests(&mut self, now: u64) {
        for owner in &mut self.owners {
            if owner.until != 0 && now >= owner.until {
                *owner = NOBODY;
            }
        }
    }

    /// The program has stopped. All its ports are free.
    pub(crate) fn remove_program(&mut self, program: Program) {
        for owner in &mut self.owners {
            if owner.program == program {
                *owner = NOBODY;
            }
        }
    }

    pub(crate) fn remove_owner(&mut self, protocol: Protocol, port: u16) {
        for owner in &mut self.owners {
            if owner.protocol == protocol && owner.port == port {
                *owner = NOBODY;
            }
        }
    }

    pub(crate) fn owner(&self, protocol: Protocol, port: u16) -> Program {
        for owner in &self.owners {
            if owner.protocol == protocol && owner.port == port && port != 0 {
                return owner.program;
            }
        }
        Program::NONE
    }

    /// Judges one frame. Returns how many of its bytes may pass, or 0 for none.
    pub(crate) fn check(
        &mut self,
        wall: &mut Firewall,
        now_ms: u64,
        direction: Direction,
        frame: &[u8],
    ) -> usize {
        let length = self.judge(wall, now_ms, direction, frame);
        let count = if length == 0 { &mut self.dropped } else { &mut self.passed };
        count[direction as usize] += 1;
        length
    }

    fn judge(
        &mut self,
        wall: &mut Firewall,
        now_ms: u64,
        direction: Direction,
        frame: &[u8],
    ) -> usize {
        if frame.len() <= HEADER || frame.len() > FRAME || !self.is_for_us(direction, frame) {
            return 0;
        }
        let packet = &frame[HEADER..];
        let version = match two(frame, 12) {
            IPV4 => 4,
            IPV6 => 6,
            ARP if self.is_fair_question(direction, frame) => return HEADER + 28,
            _ => return 0,
        };
        // The firewall goes by the packet and TCP/IP by the frame, so they must agree.
        if packet[0] >> 4 != version {
            return 0;
        }
        let ports = ports(packet);
        let program = match direction {
            Direction::Outgoing => self.sender(&ports),
            Direction::Incoming => self.owner(ports.kind, ports.to),
        };
        let whole = Packet { start: 0, length: packet.len() as u32, program, direction };
        let mut facts = Facts::UNREAD;
        read(packet, &whole, &mut facts);
        let verdict = wall.decide(now_ms, &whole, &facts);
        let length = facts.length as usize;
        if verdict.answer == Answer::Allow && length > 0 && length <= packet.len() {
            return HEADER + length;
        }
        // While the owner is being asked, TCP simply tries again a little later.
        if verdict.answer == Answer::Block
            && direction == Direction::Outgoing
            && ports.kind == Protocol::Tcp
        {
            self.refused = ports.from;
        }
        0
    }

    /// Looks at who the frame is from and to on this cable.
    fn is_for_us(&self, direction: Direction, frame: &[u8]) -> bool {
        let from_us = same(&frame[6..12], &self.card);
        match direction {
            Direction::Outgoing => from_us,
            Direction::Incoming => {
                // The lowest bit of the first byte marks a group, which cannot send.
                let to_group = frame[0] & 1 != 0;
                !from_us && frame[6] & 1 == 0 && (to_group || same(&frame[..6], &self.card))
            }
        }
    }

    /// ARP asks "who has this IPv4 address?". It is not an IP packet, so the firewall
    /// cannot read it, and it is checked here instead.
    fn is_fair_question(&self, direction: Direction, frame: &[u8]) -> bool {
        let arp = &frame[HEADER..];
        // Ethernet and IPv4, with addresses of 6 and 4 bytes; 1 asks and 2 answers.
        let fits = arp.len() >= 28 && same(&arp[..6], &[0, 1, 8, 0, 6, 4]);
        if !fits || !matches!(two(arp, 6), 1 | 2) {
            return false;
        }
        let no_address = [0; 4];
        let (from, to) = (&arp[14..18], &arp[24..28]);
        // The sender has to be the same inside and outside.
        if !same(&arp[8..14], &frame[6..12]) {
            return false;
        }
        match direction {
            Direction::Outgoing => same(from, &self.v4) && !same(from, &no_address),
            // Somebody else with our address, or a group as a sender, is never real.
            Direction::Incoming => {
                !same(&self.v4, &no_address)
                    && same(to, &self.v4)
                    && !same(from, &self.v4)
                    && !matches!(from[0], 0 | 127 | 224..)
            }
        }
    }

    /// Finds out which program an outgoing packet belongs to. `NONE` gets it blocked.
    fn sender(&self, ports: &Ports) -> Program {
        let owner = self.owner(ports.kind, ports.from);
        if owner != Program::NONE {
            return owner;
        }
        match ports.kind {
            // chos itself asks for an address and for names. Everything else that uses a
            // port is on the list.
            Protocol::Udp if ports.to == 53 || (ports.from == 68 && ports.to == 67) => {
                Program::SYSTEM
            }
            Protocol::Icmp if !ports.is_ping => Program::SYSTEM,
            _ => Program::NONE,
        }
    }
}

/// Reads the ports of a packet, only to find out whose it is. The firewall reads
/// everything again, and properly.
fn ports(packet: &[u8]) -> Ports {
    let mut found = Ports { kind: Protocol::Any, from: 0, to: 0, is_ping: false };
    let old = packet[0] >> 4 == 4;
    if packet.len() < if old { 20 } else { 40 } {
        return found;
    }
    let (protocol, at) =
        if old { (packet[9], (packet[0] & 15) as usize * 4) } else { (packet[6], 40) };
    // Only the first piece of a message has ports.
    if packet.len() < at + 8 || (old && two(packet, 6) & 0x1fff != 0) {
        return found;
    }
    match protocol {
        6 | 17 => {
            found.kind = if protocol == 6 { Protocol::Tcp } else { Protocol::Udp };
            found.from = two(packet, at) as u16;
            found.to = two(packet, at + 2) as u16;
        }
        1 | 58 => {
            found.kind = Protocol::Icmp;
            found.is_ping = packet[at] == if old { 8 } else { 128 };
            if found.is_ping {
                found.from = two(packet, at + 4) as u16;
            }
        }
        // IPv6 puts an extra header in front of its messages about groups.
        0 if !old => found.kind = Protocol::Icmp,
        _ => {}
    }
    found
}

/// Two bytes as a number. The callers check the length.
pub(crate) fn two(bytes: &[u8], at: usize) -> u32 {
    (bytes[at] as u32) << 8 | bytes[at + 1] as u32
}

/// Compares bytes. The GPU compiler cannot do this with `==`.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}
