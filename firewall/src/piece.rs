//! Follows messages that were cut into pieces on the way.
//!
//! Only the first piece says which program and port the message is for. So the
//! first piece must come first, and the rest follow its decision. A piece that
//! overlaps another is a known way to trick firewalls, and spoils the message.

use crate::address::Address;
use crate::log::Reason;
use crate::packet::Facts;
use crate::rule::{Direction, Program};

/// How many messages in pieces can be followed at a time, for both directions.
pub const DATAGRAMS: usize = 64;
const HALF: usize = DATAGRAMS / 2;
/// The most for one program in one direction.
const FOR_PROGRAM: u32 = 8;
const PATIENCE_MS: u64 = 15_000;
/// One bit for every 8 bytes of the longest message.
const WORDS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Datagram {
    from: Address,
    to: Address,
    id: u32,
    program: Program,
    total: u32,
    received: u32,
    /// Kept until its time is over, so that nothing else gets through as part of
    /// the same message.
    spoiled: bool,
    ends: u64,
    seen: [u64; WORDS],
}

/// The first half is for incoming messages, the rest for outgoing ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Pieces {
    datagrams: [Datagram; DATAGRAMS],
}

impl Datagram {
    fn spoil(&mut self, reason: Reason) -> Result<(), Reason> {
        self.spoiled = true;
        Err(reason)
    }

    /// Notes which part has arrived. Fails if any of it was already here.
    fn mark(&mut self, start: u32, length: u32) -> Result<(), Reason> {
        let (mut unit, end) = (start / 8, (start + length).div_ceil(8));
        while unit < end {
            let bit = unit % 64;
            let count = if end - unit < 64 - bit { end - unit } else { 64 - bit };
            let mask = (u64::MAX >> (64 - count)) << bit;
            let word = &mut self.seen[(unit / 64) as usize % WORDS];
            if *word & mask != 0 {
                return self.spoil(Reason::OverlappingPiece);
            }
            *word |= mask;
            unit += count;
        }
        self.received += length;
        if self.received == self.total {
            self.ends = 0; // All there.
        }
        Ok(())
    }
}

impl Pieces {
    fn find(&self, now: u64, direction: Direction, facts: &Facts) -> usize {
        let first = direction as usize * HALF;
        for at in first..first + HALF {
            let d = &self.datagrams[at];
            let same = d.id == facts.piece.id
                && d.from == facts.from.address
                && d.to == facts.to.address
                && now < d.ends;
            if same {
                return at;
            }
        }
        DATAGRAMS
    }

    /// The first piece of a message that was just allowed for `program`.
    pub fn start(
        &mut self,
        now: u64,
        direction: Direction,
        program: Program,
        facts: &Facts,
    ) -> Result<(), Reason> {
        let found = self.find(now, direction, facts);
        if found < DATAGRAMS {
            let d = &mut self.datagrams[found];
            if direction == Direction::Outgoing && d.program != program {
                return Err(Reason::OtherProgram);
            }
            return d.spoil(Reason::OverlappingPiece);
        }
        let first = direction as usize * HALF;
        let (mut free, mut used) = (DATAGRAMS, 0);
        for at in first..first + HALF {
            let d = &self.datagrams[at];
            if now >= d.ends {
                free = at;
            } else {
                used += (d.program == program) as u32;
            }
        }
        if free == DATAGRAMS || used >= FOR_PROGRAM {
            return Err(Reason::TooManyPieces);
        }
        let d = &mut self.datagrams[free];
        d.from = facts.from.address;
        d.to = facts.to.address;
        d.id = facts.piece.id;
        d.program = program;
        d.total = facts.piece.total;
        d.received = 0;
        d.spoiled = false;
        d.ends = now.saturating_add(PATIENCE_MS);
        for i in 0..WORDS {
            d.seen[i] = 0;
        }
        d.mark(0, facts.piece.length)
    }

    /// Any later piece. Returns the program it belongs to.
    pub fn next(
        &mut self,
        now: u64,
        direction: Direction,
        program: Program,
        facts: &Facts,
    ) -> Result<Program, Reason> {
        let found = self.find(now, direction, facts);
        if found == DATAGRAMS {
            return Err(Reason::NoFirstPiece);
        }
        let d = &mut self.datagrams[found];
        // Checked first, so that no program can spoil another one's message.
        if direction == Direction::Outgoing && d.program != program {
            return Err(Reason::OtherProgram);
        }
        if d.spoiled {
            return Err(Reason::OverlappingPiece);
        }
        let end = facts.piece.start + facts.piece.length;
        if end > d.total || (end == d.total) != facts.piece.is_last {
            d.spoil(Reason::BadPiece)?;
        }
        d.mark(facts.piece.start, facts.piece.length)?;
        Ok(d.program)
    }

    /// Forgets the messages of one program, or all of them.
    pub fn clear(&mut self, program: Program) {
        for at in 0..DATAGRAMS {
            let d = &mut self.datagrams[at];
            if program == Program::NONE || d.program == program {
                d.ends = 0;
            }
        }
    }
}
