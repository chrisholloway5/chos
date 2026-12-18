//! Many threads for many connections at once, as a GPU needs them.
//!
//! A hash of both addresses and both ports picks a lane for every connection. Each lane
//! has its own connections, its own gate and its own firewall, and one thread at a time
//! works on it. So the lanes never wait for each other, and the packets of a connection
//! stay in the order in which they came. A batch of frames takes two steps:
//!
//! 1. [`sort`]: one thread for each frame finds its lane and leaves a mark there.
//! 2. [`Lane::hear`] and [`Lane::finish`]: one thread for each lane takes its marked
//!    frames in order, passes them through the firewall, answers them, and sends what its
//!    programs queued.
//!
//! Only TCP goes through lanes. Everything else stays with [`crate::Network`], which also
//! finds out the addresses and the neighbours that the lanes use.

use core::sync::atomic::{AtomicU64, Ordering};

use chos_firewall::{Firewall, Program, Protocol};

use crate::address::{Cidr, IpAddress, Own};
use crate::card::FRAME;
use crate::connections::{Connections, Rings};
use crate::gate::Gate;
use crate::handle::{Error, Handle};
use crate::hosts::Hosts;
use crate::link::{Cable, Link};
use crate::packet::{ICMP, ICMP_V6, Outer, TCP, inner, outer, two_at};
use crate::random::{Secrets, Use};
use crate::visitors::Pair;

/// Frames that one lane handles in one call.
const FRAMES_IN: u32 = 64;
/// Bytes waiting in each direction of a connection.
const ROOM: usize = 4096;

/// A frame in memory. Aligned, because the GPU copies whole words much faster.
#[derive(Clone, Copy)]
#[repr(C, align(8))]
pub struct Frame {
    pub length: u32,
    pub bytes: [u8; FRAME],
}

const ROWS: usize = 16;
/// The most frames in one batch.
pub const FRAMES: usize = ROWS * 64 * 64;

/// Which frames of a batch belong to a lane: one bit each. A second list says where the
/// first one is not zero, because most of it is. All zero is none.
#[repr(C)]
pub struct Marks {
    rows: [AtomicU64; ROWS],
    words: [AtomicU64; ROWS * 64],
}

impl Marks {
    /// Many threads can do this at the same time.
    fn set(&self, frame: usize) {
        let word = frame / 64 % (ROWS * 64);
        self.words[word].fetch_or(1 << (frame % 64), Ordering::Relaxed);
        self.rows[word / 64].fetch_or(1 << (word % 64), Ordering::Relaxed);
    }

    fn is_empty(&mut self) -> bool {
        for row in &mut self.rows {
            if *row.get_mut() != 0 {
                return false;
            }
        }
        true
    }

    /// Takes away the first mark and returns its frame.
    pub(crate) fn take(&mut self) -> Option<usize> {
        for row in 0..ROWS {
            let found = *self.rows[row].get_mut();
            if found == 0 {
                continue;
            }
            let word = row * 64 + found.trailing_zeros() as usize;
            let marks = *self.words[word].get_mut();
            let left = marks & marks.wrapping_sub(1);
            *self.words[word].get_mut() = left;
            if left == 0 {
                *self.rows[row].get_mut() = found & (found - 1);
            }
            return Some(word * 64 + marks.trailing_zeros() as usize);
        }
        None
    }
}

/// What all lanes know, and none changes.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Common {
    own: Own,
    hosts: Hosts,
    secrets: Secrets,
    /// Changes when something above does.
    version: u64,
}

impl Common {
    /// For a network with one address that always stays the same, and with neighbours
    /// that are known from the beginning. For tests.
    pub fn fixed(
        card: [u8; 6],
        cidr: Cidr,
        secrets: Secrets,
        neighbours: &[(IpAddress, [u8; 6])],
    ) -> Common {
        let mut common = Common { own: Own::new(card), hosts: Hosts::new(), secrets, version: 1 };
        common.own.add(cidr);
        for (address, card) in neighbours {
            common.hosts.set(*address, card);
        }
        common
    }
}

/// Marks the frame in its lane. False if it is not for any lane.
pub fn sort(common: &Common, frame: &Frame, index: usize, lanes: &[Marks]) -> bool {
    let length = (frame.length as usize).min(FRAME);
    match lane_of(common, &frame.bytes[..length], lanes.len()) {
        Some(lane) => {
            lanes[lane].set(index);
            true
        }
        None => false,
    }
}

/// The lane for a frame that arrived. Nothing has been checked yet, and nothing is
/// believed: in the wrong lane, a frame only finds no connection.
fn lane_of(common: &Common, frame: &[u8], lanes: usize) -> Option<usize> {
    let ip = outer(frame)?;
    let pair = match ip.protocol {
        TCP => pair_at(frame, &ip, false)?,
        // An error is about a packet that we sent, so that one counts.
        ICMP | ICMP_V6 if ip.at + 8 <= ip.end => {
            let kind = two_at(frame, 12)?;
            let is_error = if ip.protocol == ICMP { frame[ip.at] == 3 } else { frame[ip.at] < 128 };
            let ours = inner(frame, kind, ip.at + 8, ip.end)?;
            if !is_error || ours.protocol != TCP {
                return None;
            }
            pair_at(frame, &ours, true)?
        }
        _ => return None,
    };
    Some(lane_for(&common.secrets, &pair, lanes))
}

fn pair_at(frame: &[u8], ip: &Outer, is_ours: bool) -> Option<Pair> {
    if ip.at + 4 > ip.end {
        return None;
    }
    let from = two_at(frame, ip.at)? as u16;
    let to = two_at(frame, ip.at + 2)? as u16;
    Some(if is_ours {
        Pair { own: ip.from, other: ip.to, own_port: from, other_port: to }
    } else {
        Pair { own: ip.to, other: ip.from, own_port: to, other_port: from }
    })
}

/// With a secret, because otherwise somebody could fill one lane on purpose.
fn lane_for(secrets: &Secrets, pair: &Pair, lanes: usize) -> usize {
    (secrets.number(Use::Lane, &pair.words()) % lanes as u64) as usize
}

/// The frames of one lane, as if they came from a card.
struct Memory<'a> {
    frames: &'a [Frame],
    marks: Option<&'a mut Marks>,
    output: &'a mut [Frame],
    sent: usize,
}

impl Cable for Memory<'_> {
    fn can_send(&mut self) -> bool {
        self.sent < self.output.len()
    }

    fn send(&mut self, frame: &[u8]) {
        if self.sent < self.output.len() {
            let to = &mut self.output[self.sent];
            to.length = frame.len() as u32;
            to.bytes[..frame.len()].copy_from_slice(frame);
            self.sent += 1;
        }
    }

    fn receive(&mut self, frame: &mut [u8; FRAME]) -> usize {
        let Some(marks) = &mut self.marks else { return 0 };
        let Some(index) = marks.take() else { return 0 };
        if index >= self.frames.len() {
            return 0;
        }
        let from = &self.frames[index];
        let length = (from.length as usize).min(FRAME);
        frame[..length].copy_from_slice(&from.bytes[..length]);
        length
    }
}

/// One lane. All zero is an empty one; [`Lane::begin`] must come first.
#[repr(C)]
pub struct Lane {
    gate: Gate,
    hosts: Hosts,
    version: u64,
    now: u64,
    /// A computer that was needed and whose card is not known yet, or `NONE`. Ask
    /// [`crate::Network`] to find it.
    pub wanted: IpAddress,
    connections: Connections,
    heard: [u8; FRAME],
    writing: [u8; FRAME],
    rings: Rings<ROOM>,
}

impl Lane {
    /// Takes over what is new in `common`. Call it before anything else.
    pub fn begin(&mut self, common: &Common, now: u64) {
        self.now = now;
        self.wanted = IpAddress::NONE;
        if self.version == common.version {
            return;
        }
        if self.version == 0 {
            self.gate = Gate::new();
        }
        self.version = common.version;
        self.hosts = common.hosts;
        self.gate.card = common.own.card;
    }

    /// Handles the marked frames, in order. `sent` counts the frames in `output`.
    ///
    /// False if some are left, because `output` is full or there were very many. Then
    /// call it again with the same frames. That way, a flood for one lane cannot keep a
    /// thread busy for long, which a GPU would not forgive.
    pub fn hear(
        &mut self,
        common: &Common,
        wall: &mut Firewall,
        frames: &[Frame],
        marks: &mut Marks,
        output: &mut [Frame],
        sent: &mut usize,
    ) -> bool {
        let cable = Memory { frames, marks: Some(&mut *marks), output, sent: *sent };
        let (gate, hosts) = (&mut self.gate, &mut self.hosts);
        let mut link =
            Link::new(cable, wall, gate, &common.own, hosts, &mut self.writing, self.now);
        let mut heard = 0;
        while heard < FRAMES_IN && link.can_send() {
            let length = link.receive(&mut self.heard);
            if length == 0 {
                break;
            }
            heard += 1;
            let frame = &self.heard[..length];
            let Some(ip) = outer(frame) else { continue };
            if ip.protocol == TCP {
                let (rings, secrets) = (&mut self.rings, &common.secrets);
                self.connections.hear(&mut link, rings, secrets, frame, &ip);
            } else {
                crate::echo::hear_error(&mut self.connections, frame, &ip);
            }
        }
        *sent = link.into_cable().sent;
        marks.is_empty()
    }

    /// Sends what is due, and lets go of what is over. Programs get their turn between
    /// [`Lane::hear`] and this, so that their answers leave at once.
    pub fn finish(
        &mut self,
        common: &Common,
        wall: &mut Firewall,
        output: &mut [Frame],
        sent: &mut usize,
    ) {
        let cable = Memory { frames: &[], marks: None, output, sent: *sent };
        let (gate, hosts) = (&mut self.gate, &mut self.hosts);
        let mut link =
            Link::new(cable, wall, gate, &common.own, hosts, &mut self.writing, self.now);
        self.connections.send_due(&mut link, &self.rings);
        *sent = link.into_cable().sent;
        self.connections.tidy(self.now, &mut self.gate, wall);
        self.wanted = self.hosts.wanted();
    }

    /// Waits for one visitor in this lane. Nobody knows in which lane the next one will
    /// arrive, so a program that waits for visitors does it in all of them.
    pub fn listen(&mut self, program: Program, port: u16) -> Result<Handle, Error> {
        if port == 0 || program == Program::NONE {
            return Err(Error::BadAddress);
        }
        self.connections.make_room(self.now, &mut self.gate)?;
        if !self.gate.add_owner(Protocol::Tcp, port, program)
            && self.gate.owner(Protocol::Tcp, port) != program
        {
            return Err(Error::PortTaken);
        }
        self.connections.listen(program, port)
    }

    /// As [`crate::Network::send`].
    pub fn send(&mut self, program: Program, handle: Handle, data: &[u8]) -> Result<usize, Error> {
        self.connections.send(&mut self.rings, program, handle, data)
    }

    /// As [`crate::Network::receive`].
    pub fn receive(
        &mut self,
        program: Program,
        handle: Handle,
        data: &mut [u8],
    ) -> Result<usize, Error> {
        self.connections.receive(&self.rings, program, handle, data)
    }

    /// As [`crate::Network::forget`].
    pub fn forget(&mut self, program: Program, handle: Handle) -> Result<(), Error> {
        self.connections.forget(self.now, program, handle)
    }
}
