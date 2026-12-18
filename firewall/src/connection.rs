//! Remembers which connections were allowed.
//!
//! The table is split into rows of [`WAYS`] places. A secret hash of the two ends
//! picks the row. In every row, each program may use only some of the places, and
//! connections from outside may use only some, so nobody can fill the table for
//! everyone else. A program that reaches its limit loses its own oldest unproven
//! connection first. When a row is full for another reason, whoever has the most
//! unproven ones loses one.

use crate::address::End;
use crate::hash::hash;
use crate::log::Reason;
use crate::rule::{Direction, Program, Protocol};
use crate::tcp::{Stage, Tcp};

/// Places in one row. Checking all their tags reads one block of video memory.
pub const WAYS: usize = 32;
const ROWS: usize = 256;
/// The most connections there can be at one time.
pub const CONNECTIONS: usize = ROWS * WAYS;

/// Places in one row for connections that one program started.
const FOR_PROGRAM: u32 = 8;
/// Places in one row for all connections that started outside.
const FOR_OUTSIDE: u32 = 8;
/// The part of those for one program.
const FOR_PROGRAM_FROM_OUTSIDE: u32 = 4;

pub(crate) const NOWHERE: usize = usize::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Connection {
    pub own: End,
    /// No address if we asked a whole group, because anyone in it may answer.
    pub other: End,
    pub protocol: Protocol,
    /// Who started it.
    pub direction: Direction,
    pub program: Program,
    /// Which version of the rules allowed it.
    pub version: u32,
    /// There was a packet in the other direction too.
    pub answered: bool,
    /// When it is forgotten.
    pub ends: u64,
    /// When it was last used.
    pub used: u64,
    pub tcp: Tcp,
}

impl Connection {
    /// How long it is kept after a packet, in milliseconds.
    fn patience(&self) -> u64 {
        match self.protocol {
            Protocol::Tcp => match self.tcp.stage {
                Stage::Asked | Stage::Agreed => 30_000,
                // The internet standards ask for 2 hours and 4 minutes.
                Stage::Open => 7_440_000,
                Stage::Closing => 240_000,
                Stage::Closed => 10_000,
            },
            Protocol::Udp if self.other.address == crate::Address::NONE => 5_000,
            Protocol::Udp if self.answered => 180_000,
            _ => 30_000,
        }
    }

    /// Called after every packet that fits.
    pub fn touch(&mut self, now: u64, ours: bool) {
        self.used = now;
        self.answered |= ours != (self.direction == Direction::Outgoing);
        let tcp = self.protocol == Protocol::Tcp;
        // Without TCP's checks, a stranger could keep a connection open for ever.
        // So then only packets from this computer count.
        if tcp || ours || self.ends == 0 {
            let ends = now.saturating_add(self.patience());
            let closed = tcp && self.tcp.stage == Stage::Closed;
            // A closed connection only gets less time, never more.
            if !closed || self.ends == 0 || ends < self.ends {
                self.ends = ends;
            }
        }
    }

    /// The program, and on which side it started. Limits are for each of these. Never
    /// zero, because a connection always has a program.
    fn owner(&self) -> u64 {
        (self.program.0 as u64) << 1 | self.direction as u64
    }

    /// True if losing it is not a disaster.
    fn can_go(&self) -> bool {
        self.protocol != Protocol::Tcp || !matches!(self.tcp.stage, Stage::Open | Stage::Closing)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Table {
    pub secret: [u64; 2],
    /// Part of the hash of each connection, or zero for an empty place.
    tags: [[u32; WAYS]; ROWS],
    connections: [Connection; CONNECTIONS],
}

impl Table {
    /// The row and the tag for a connection.
    fn home(&self, own: &End, other: &End, protocol: Protocol) -> (usize, u32) {
        let ports = (own.port as u64) << 32 | (other.port as u64) << 8 | protocol as u64;
        let [a, b] = [own.address, other.address];
        let hash = hash(self.secret, &[a.high, a.low, b.high, b.low, ports]);
        (hash as usize % ROWS, (hash >> 32) as u32 | 1)
    }

    pub fn find(&self, now: u64, own: &End, other: &End, protocol: Protocol) -> usize {
        let (row, tag) = self.home(own, other, protocol);
        for way in 0..WAYS {
            if self.tags[row][way] == tag {
                let at = row * WAYS + way;
                let c = &self.connections[at];
                if c.own == *own && c.other == *other && c.protocol == protocol && now < c.ends {
                    return at;
                }
            }
        }
        NOWHERE
    }

    pub fn at(&mut self, at: usize) -> &mut Connection {
        &mut self.connections[at]
    }

    pub fn remove(&mut self, at: usize) {
        self.tags[at / WAYS][at % WAYS] = 0;
    }

    /// Adds a connection that is not in the table yet.
    pub fn add(&mut self, now: u64, new: &Connection) -> Result<(), Reason> {
        let (row, tag) = self.home(&new.own, &new.other, new.protocol);
        let incoming = new.direction == Direction::Incoming;
        let (mut place, mut own, mut own_used) = (NOWHERE, NOWHERE, u64::MAX);
        let (mut same_program, mut from_outside) = (0, 0);
        for way in 0..WAYS {
            let at = row * WAYS + way;
            if !self.is_used(now, at) {
                place = at;
                continue;
            }
            let c = &self.connections[at];
            from_outside += (c.direction == Direction::Incoming) as u32;
            if c.owner() == new.owner() {
                same_program += 1;
                if c.can_go() && c.used < own_used {
                    (own, own_used) = (at, c.used);
                }
            }
        }
        let limit = if incoming { FOR_PROGRAM_FROM_OUTSIDE } else { FOR_PROGRAM };
        let at_limit = same_program >= limit;
        if at_limit {
            place = own;
        } else if place == NOWHERE || (incoming && from_outside >= FOR_OUTSIDE) {
            place = self.least_needed(now, row, incoming);
        }
        if place == NOWHERE {
            return Err(if at_limit { Reason::TooManyConnections } else { Reason::TableFull });
        }
        self.tags[row][place % WAYS] = tag;
        self.connections[place] = *new;
        Ok(())
    }

    fn is_used(&self, now: u64, at: usize) -> bool {
        self.tags[at / WAYS][at % WAYS] != 0 && now < self.connections[at].ends
    }

    /// The place to use when all are taken: the oldest unproven connection of
    /// whoever has the most of them, so that a flood pushes out itself and not the
    /// others. One from outside never pushes out one that started here.
    fn least_needed(&self, now: u64, row: usize, incoming: bool) -> usize {
        // Read once, because the table is in slow memory and the loop below goes
        // through these many times. Zero means it must stay.
        let mut owners = [0; WAYS];
        for (way, owner) in owners.iter_mut().enumerate() {
            let at = row * WAYS + way;
            let c = &self.connections[at];
            let may = !incoming || c.direction == Direction::Incoming;
            if may && self.is_used(now, at) && c.can_go() {
                *owner = c.owner();
            }
        }
        let (mut found, mut most, mut oldest) = (NOWHERE, 0, u64::MAX);
        for way in 0..WAYS {
            if owners[way] == 0 {
                continue;
            }
            let mut count = 0;
            for &other in &owners {
                count += (other == owners[way]) as u32;
            }
            let at = row * WAYS + way;
            let used = self.connections[at].used;
            if count > most || (count == most && used < oldest) {
                (found, most, oldest) = (at, count, used);
            }
        }
        found
    }

    /// Forgets every connection of one program, or all of them.
    pub fn clear(&mut self, program: Program) {
        for row in 0..ROWS {
            for way in 0..WAYS {
                let c = &self.connections[row * WAYS + way];
                if program == Program::NONE || c.program == program {
                    self.tags[row][way] = 0;
                }
            }
        }
    }

    pub fn count(&self, now: u64, program: Program) -> u32 {
        let mut count = 0;
        for row in 0..ROWS {
            for way in 0..WAYS {
                let at = row * WAYS + way;
                let its = program == Program::NONE || self.connections[at].program == program;
                count += (its && self.is_used(now, at)) as u32;
            }
        }
        count
    }
}
