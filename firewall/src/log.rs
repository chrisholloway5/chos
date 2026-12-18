//! What was decided, why, and how often.

use crate::address::End;
use crate::packet::Facts;
use crate::rule::{Direction, Program, Protocol};

macro_rules! reasons {
    ($($(#[$doc:meta])* $name:ident = $value:literal, $words:literal;)+) => {
        /// Why a packet was allowed, held or blocked.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u32)]
        pub enum Reason { $($(#[$doc])* $name = $value,)+ }

        impl Reason {
            /// Every reason, in order.
            pub const ALL: &'static [Reason] = &[$(Reason::$name,)+];

            /// For showing to a person.
            pub const fn words(self) -> &'static str {
                match self { $(Reason::$name => $words,)+ }
            }
        }
    };
}

reasons! {
    /// Also what all zero bytes mean.
    NotChecked = 0, "The firewall did not get to this";

    // Allowed.
    Connection = 1, "Part of a connection that is already allowed";
    Rule = 2, "A rule allows it";
    Default = 3, "Outgoing connections are allowed";
    Needed = 4, "The network cannot work without it";

    // Held.
    Asking = 5, "Waiting for your answer";

    // Blocked.
    BlockRule = 6, "A rule blocks it";
    NotRequested = 7, "Nothing on this computer asked for it";
    NobodyListening = 8, "A rule allows it, but no program is waiting for it";
    NotAnswered = 9, "Nobody answered the question about this program";
    NoConnection = 10, "It does not belong to any open connection";
    DoesNotFit = 11, "It does not fit what its connection was doing";
    OtherProgram = 12, "The connection belongs to another program";
    NoProgram = 13, "It is not known which program sent it";
    SystemOnly = 14, "Only chos itself may send this";
    Manager = 15, "The program that manages the firewall gets no network";
    NotNeeded = 16, "This kind of network message is never needed";
    Damaged = 17, "It is damaged or makes no sense";
    BadChecksum = 18, "Its checksum is wrong";
    UnsafeOptions = 19, "It uses options that are unsafe or too many";
    UnknownProtocol = 20, "It uses a protocol chos does not know";
    FakeSender = 21, "The sender's address is fake";
    WrongAddress = 22, "It is addressed to somewhere it should not go";
    BadPiece = 23, "It is a piece of a message, cut up in a suspicious way";
    OverlappingPiece = 24, "It overlaps another piece of the same message";
    NoFirstPiece = 25, "It is a piece of a message whose start was not allowed or not seen";
    TooManyConnections = 26, "This program has too many connections";
    TableFull = 27, "There are too many connections";
    TooManyQuestions = 28, "Too many programs are waiting for an answer";
    TooManyPieces = 29, "Too many messages are arriving in pieces";
}

const REASONS: usize = 30;
const _: () = assert!(REASONS == Reason::ALL.len());

/// What to do with a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Answer {
    Block = 0,
    Allow = 1,
    /// Keep it and hand it in again once the question is answered, or drop it.
    Ask = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Verdict {
    pub answer: Answer,
    pub reason: Reason,
    /// Who the packet belongs to. Deliver an incoming one only to this program.
    pub program: Program,
    /// Which question is open, if `answer` is `Ask`.
    pub question: u32,
}

impl Verdict {
    /// What a packet gets until it is decided.
    pub const BLOCKED: Verdict = Verdict {
        answer: Answer::Block,
        reason: Reason::NotChecked,
        program: Program::NONE,
        question: 0,
    };
}

/// How many blocked packets are remembered for each direction.
pub const LOG: usize = 128;

/// One line of the log: something that was blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Line {
    /// When it last happened, on the firewall's clock.
    pub time: u64,
    pub program: Program,
    pub reason: Reason,
    /// `Any` if the packet could not be read that far.
    pub protocol: Protocol,
    /// How often it happened in a row.
    pub times: u32,
    /// Not to be trusted if the packet was damaged or its sender fake.
    pub from: End,
    pub to: End,
}

/// The two directions are apart, so that a flood from outside cannot push out
/// what a program on this computer tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Log {
    counts: [[u64; REASONS]; 2],
    /// How many lines were ever written.
    written: [u64; 2],
    lines: [[Line; LOG]; 2],
}

impl Log {
    pub fn add(&mut self, now: u64, direction: Direction, facts: &Facts, verdict: &Verdict) {
        let way = direction as usize;
        self.counts[way][verdict.reason as usize] += 1;
        if verdict.answer != Answer::Block {
            return;
        }
        let line = Line {
            time: now,
            program: verdict.program,
            reason: verdict.reason,
            protocol: facts.protocol,
            times: 1,
            from: facts.from,
            to: facts.to,
        };
        let written = self.written[way];
        if written > 0 {
            let last = &mut self.lines[way][(written - 1) as usize % LOG];
            // The sender's port differs for every try, so it does not count.
            if last.program == line.program
                && last.reason == line.reason
                && last.protocol == line.protocol
                && last.from.address == line.from.address
                && last.to == line.to
            {
                last.time = now;
                last.times = last.times.saturating_add(1);
                return;
            }
        }
        self.lines[way][written as usize % LOG] = line;
        self.written[way] = written + 1;
    }

    pub fn count(&self, direction: Direction, reason: Reason) -> u64 {
        self.counts[direction as usize][reason as usize]
    }

    pub fn line(&self, direction: Direction, back: usize) -> Option<&Line> {
        let written = self.written[direction as usize];
        if back >= LOG || back as u64 >= written {
            return None;
        }
        Some(&self.lines[direction as usize][(written - 1 - back as u64) as usize % LOG])
    }
}
