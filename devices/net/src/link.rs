//! Between the cable and TCP/IP. Every frame goes through the [`Gate`] here, in both
//! directions, and no other code can reach the card.

use chos_bus::Bus;
use chos_firewall::{Direction, Firewall};

use crate::address::{IpAddress, Own};
use crate::card::{Card, FRAME};
use crate::gate::Gate;
use crate::hosts::Hosts;
use crate::packet::{CABLE, Envelope, ICMP, ICMP_V6};
use crate::tcp::Segment;

/// The most blocked frames to skip in one go, so that a flood cannot keep us busy.
const SKIP: u32 = 64;

/// Where frames come from and go to: a card, or a piece of memory in `lanes.rs`.
pub(crate) trait Cable {
    fn can_send(&mut self) -> bool;
    /// Takes one frame. Without room, it is lost.
    fn send(&mut self, frame: &[u8]);
    /// Copies the next frame and returns its length, or 0 if there is none.
    fn receive(&mut self, frame: &mut [u8; FRAME]) -> usize;
}

/// The cable behind a real card.
pub(crate) struct Wire<'a, B: Bus> {
    pub card: &'a mut Card,
    pub bus: &'a mut B,
}

impl<B: Bus> Cable for Wire<'_, B> {
    fn can_send(&mut self) -> bool {
        self.card.can_send(self.bus)
    }

    fn send(&mut self, frame: &[u8]) {
        self.card.send(self.bus, frame);
    }

    fn receive(&mut self, frame: &mut [u8; FRAME]) -> usize {
        self.card.receive(self.bus, frame)
    }
}

/// Everything needed to send and receive.
pub(crate) struct Link<'a, C: Cable> {
    cable: C,
    wall: &'a mut Firewall,
    gate: &'a mut Gate,
    pub own: &'a Own,
    pub hosts: &'a mut Hosts,
    /// The frame that is being written.
    pub frame: &'a mut [u8; FRAME],
    /// In microseconds.
    pub now: u64,
    skipped: u32,
}

impl<'a, C: Cable> Link<'a, C> {
    pub fn new(
        cable: C,
        wall: &'a mut Firewall,
        gate: &'a mut Gate,
        own: &'a Own,
        hosts: &'a mut Hosts,
        frame: &'a mut [u8; FRAME],
        now: u64,
    ) -> Link<'a, C> {
        Link { cable, wall, gate, own, hosts, frame, now, skipped: 0 }
    }

    pub fn into_cable(self) -> C {
        self.cable
    }

    pub fn can_send(&mut self) -> bool {
        self.cable.can_send()
    }

    /// Sends the first `length` bytes of `frame`, if the firewall agrees. None for 0.
    pub fn send(&mut self, length: usize) {
        if length == 0 {
            return;
        }
        let frame = &self.frame[..length];
        let allowed = self.gate.check(self.wall, self.now / 1000, Direction::Outgoing, frame);
        if allowed > 0 {
            self.cable.send(&frame[..allowed]);
        }
    }

    /// The next frame that may come in. Returns its length, or 0.
    pub fn receive(&mut self, heard: &mut [u8; FRAME]) -> usize {
        while self.skipped < SKIP {
            let length = self.cable.receive(heard);
            if length == 0 {
                return 0;
            }
            let frame = &heard[..length];
            let allowed = self.gate.check(self.wall, self.now / 1000, Direction::Incoming, frame);
            if allowed > 0 {
                return allowed;
            }
            self.skipped += 1;
        }
        0
    }

    /// Finds the card that a packet has to go to. `None` if nobody can pass it on, or
    /// if that is not known yet. Then the question is already on its way.
    pub fn envelope(&mut self, from: IpAddress, to: IpAddress) -> Option<Envelope> {
        self.address(from, to, true)
    }

    /// The same for an answer to a stranger, who may not even exist.
    pub fn answer(&mut self, from: IpAddress, to: IpAddress) -> Option<Envelope> {
        self.address(from, to, false)
    }

    fn address(&mut self, from: IpAddress, to: IpAddress, for_us: bool) -> Option<Envelope> {
        let hop = self.own.next_hop(to);
        if from == IpAddress::NONE || hop == IpAddress::NONE {
            return None;
        }
        // The router is always ours: everybody else needs it too.
        let to_card = self.hosts.find(self.now, hop, for_us || hop != to)?;
        Some(Envelope { from_card: self.own.card, to_card, from, to })
    }

    /// Sends one packet of a TCP connection.
    pub fn send_tcp(&mut self, envelope: &Envelope, ports: [u16; 2], seg: &Segment, ring: &[u8]) {
        if seg.flags != 0 {
            let length = envelope.tcp(self.frame, ports, seg, ring);
            self.send(length);
        }
    }

    /// Sends a ping or the answer to one. `heard` is everything after the checksum.
    pub fn send_echo(&mut self, envelope: &Envelope, kind: u8, rest: &[u8]) {
        let start = envelope.start();
        self.frame[start] = kind;
        self.frame[start + 1] = 0;
        self.frame[start + 4..start + 4 + rest.len()].copy_from_slice(rest);
        let protocol = if envelope.to.is_v4() { ICMP } else { ICMP_V6 };
        let length = envelope.seal(self.frame, protocol, 4 + rest.len(), 2);
        self.send(length);
    }
}

/// The most TCP data in one packet to this address.
pub(crate) fn most_data(to: IpAddress) -> u32 {
    let headers = if to.is_v4() { CABLE + 40 } else { CABLE + 60 };
    (FRAME - headers) as u32
}
