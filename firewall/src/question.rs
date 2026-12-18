//! Asks the owner whether a program may use the network.

use crate::address::End;
use crate::log::Reason;
use crate::rule::{New, Program, Protocol};

/// How many programs can wait for an answer at the same time.
pub const QUESTIONS: usize = 16;
/// How long a question stays open. After that the answer is no.
pub const ASK_MS: u64 = 60_000;
/// How long that "no" lasts before the program can cause a new question.
pub const QUIET_MS: u64 = 300_000;

/// "This program wants to connect. Allow it?"
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Question {
    /// Never used twice. Zero means this place is empty.
    pub id: u32,
    pub program: Program,
    /// The connection that caused the question. The answer is about all of them.
    pub protocol: Protocol,
    pub remote: End,
    /// On the firewall's clock.
    pub asked: u64,
    /// Packets held or dropped since then.
    pub packets: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Questions {
    last_id: u32,
    places: [Question; QUESTIONS],
}

impl Question {
    pub(crate) fn is_open(&self, now: u64) -> bool {
        self.id != 0 && now < self.asked.saturating_add(ASK_MS)
    }

    fn is_over(&self, now: u64) -> bool {
        self.id == 0 || now >= self.asked.saturating_add(ASK_MS + QUIET_MS)
    }
}

impl Questions {
    /// Asks, unless that was already done. Always an error, because the packet
    /// cannot pass yet. Also gives the number of the open question, if any.
    pub fn ask(&mut self, now: u64, new: &New, id: &mut u32) -> Reason {
        let (mut free, mut refused) = (QUESTIONS, QUESTIONS);
        let mut refused_at = u64::MAX;
        for at in 0..QUESTIONS {
            let q = &mut self.places[at];
            if q.is_over(now) {
                free = at;
            } else if q.program == new.program {
                q.packets = q.packets.saturating_add(1);
                if !q.is_open(now) {
                    return Reason::NotAnswered;
                }
                *id = q.id;
                return Reason::Asking;
            } else if !q.is_open(now) && q.asked < refused_at {
                (refused, refused_at) = (at, q.asked);
            }
        }
        // With no empty place, forget the question that was refused first.
        let place = if free < QUESTIONS { free } else { refused };
        if place == QUESTIONS || self.last_id == u32::MAX {
            return Reason::TooManyQuestions;
        }
        self.last_id += 1;
        *id = self.last_id;
        self.places[place] = Question {
            id: self.last_id,
            program: new.program,
            protocol: new.protocol,
            remote: new.remote,
            asked: now,
            packets: 1,
        };
        Reason::Asking
    }

    pub fn get(&self, at: usize) -> &Question {
        &self.places[at]
    }

    /// The place of a question. `QUESTIONS` if there is none with this id.
    pub fn find(&self, id: u32) -> usize {
        for at in 0..QUESTIONS {
            if id != 0 && self.places[at].id == id {
                return at;
            }
        }
        QUESTIONS
    }

    pub fn remove(&mut self, at: usize) {
        self.places[at].id = 0;
    }
}
