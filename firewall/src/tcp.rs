//! Follows one TCP connection, so that only packets that fit it get through.
//!
//! Every byte sent over TCP has a number. Knowing which numbers are possible
//! right now makes it very hard for a stranger to slip in a fake packet. The
//! four checks are the ones by Guido van Rooij that Linux and BSD use too.

use crate::packet::{ACK, FIN, Facts, NO_SCALE, RST, SYN};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Stage {
    /// One side asked to connect.
    Asked = 0,
    /// The other side agreed.
    Agreed = 1,
    Open = 2,
    /// One side has sent everything it wanted to.
    Closing = 3,
    Closed = 4,
}

/// What one side has sent and may send. The numbers start over after the highest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
struct Side {
    /// The number of its very first packet.
    first: u32,
    /// The number after the last byte it sent.
    sent: u32,
    /// Up to where the other side has received.
    received: u32,
    /// The other side has no room for bytes after this one.
    limit: u32,
    /// The most room this side ever offered.
    window: u32,
    scale: u32,
    finished: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Tcp {
    pub stage: Stage,
    /// The side that asked first, then the other one.
    sides: [Side; 2],
}

pub(crate) enum Fit {
    Yes,
    No,
    /// Yes, and the connection is over before it began.
    Last,
    /// It starts a new connection in place of this one.
    New,
}

/// Packets may arrive late, but not later than this many bytes.
const LATE: u32 = 66_000;

/// `a > b`, for numbers that start over.
fn after(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 > 0
}

const UNKNOWN: Side =
    Side { first: 0, sent: 0, received: 0, limit: 0, window: 1, scale: 0, finished: false };

impl Tcp {
    /// For other protocols, which have no numbers to follow.
    pub const UNUSED: Tcp = Tcp { stage: Stage::Asked, sides: [UNKNOWN; 2] };

    /// `packet` asks for a new connection.
    pub fn start(packet: &Facts) -> Tcp {
        let sent = packet.sequence.wrapping_add(packet.data + 1);
        let asking = Side {
            first: packet.sequence,
            sent,
            received: packet.sequence,
            limit: sent,
            window: at_least_one(packet.window),
            scale: packet.scale,
            finished: false,
        };
        Tcp { stage: Stage::Asked, sides: [asking, UNKNOWN] }
    }

    /// `asker` is true if the packet comes from the side that asked first, and
    /// `ours` if it comes from this computer.
    pub fn next(&mut self, packet: &Facts, asker: bool, ours: bool) -> Fit {
        let [ack, syn, rst] = [ACK, SYN, RST].map(|flag| packet.flags & flag != 0);
        if syn && !ack {
            // TCP repeats a request that got no answer.
            let early = matches!(self.stage, Stage::Asked | Stage::Agreed);
            if asker && early && packet.sequence == self.sides[0].first {
                return Fit::Yes;
            }
            // Our own program may start over at any time. A stranger may not end
            // an open connection that way.
            let may = asker && (ours || matches!(self.stage, Stage::Asked));
            return if may || self.stage == Stage::Closed { Fit::New } else { Fit::No };
        }
        if self.stage == Stage::Asked {
            return if asker { self.give_up(packet, rst) } else { self.agree(packet, rst, syn) };
        }
        self.follow(packet, asker, ours)
    }

    /// The asker may only change its mind before there is an answer.
    fn give_up(&self, packet: &Facts, rst: bool) -> Fit {
        if rst && packet.sequence == self.sides[0].sent { Fit::Last } else { Fit::No }
    }

    /// The first answer must name the number in the request, which a stranger
    /// cannot see.
    fn agree(&mut self, packet: &Facts, rst: bool, syn: bool) -> Fit {
        let [asking, answering] = &mut self.sides;
        let number = packet.acknowledged;
        let right = packet.flags & ACK != 0
            && after(number, asking.first)
            && !after(number, asking.sent)
            && (rst || syn);
        if !right {
            return Fit::No;
        }
        if rst {
            return Fit::Last;
        }
        let sent = packet.sequence.wrapping_add(packet.data + 1);
        answering.first = packet.sequence;
        answering.sent = sent;
        answering.received = packet.sequence;
        answering.limit = packet.sequence.wrapping_add(1 + asking.window);
        answering.window = at_least_one(packet.window);
        // Bigger windows need both sides to agree.
        let scaled = asking.scale != NO_SCALE && packet.scale != NO_SCALE;
        asking.scale = if scaled { asking.scale } else { 0 };
        answering.scale = if scaled { packet.scale } else { 0 };
        asking.received = number;
        let limit = number.wrapping_add(answering.window);
        if after(limit, asking.limit) {
            asking.limit = limit;
        }
        self.stage = Stage::Agreed;
        Fit::Yes
    }

    fn follow(&mut self, packet: &Facts, asker: bool, ours: bool) -> Fit {
        let [ack, syn, rst, fin] = [ACK, SYN, RST, FIN].map(|flag| packet.flags & flag != 0);
        let mut sender = self.sides[!asker as usize];
        let mut other = self.sides[asker as usize];
        // Both the first and the last packet count as one byte.
        let end = packet.sequence.wrapping_add(packet.data + syn as u32 + fin as u32);
        let window = if syn { packet.window } else { packet.window << sender.scale };
        let number = packet.acknowledged;
        let late = if sender.window > LATE { sender.window } else { LATE };

        let too_early = after(packet.sequence, sender.limit);
        let too_late = after(sender.sent.wrapping_sub(other.window), end);
        let never_sent = ack && after(number, other.sent);
        // The answer to a request must be confirmed exactly. Only who saw it knows its
        // number, so a fake sender cannot open a connection.
        let guessed = ack && self.stage == Stage::Agreed && !after(number, other.first);
        let long_ago = guessed || (ack && after(other.sent.wrapping_sub(late), number));
        // Only a repeat of the answer may still carry this flag.
        let odd = syn && (asker || packet.sequence != sender.first);
        if too_early || too_late || never_sent || long_ago || odd {
            return Fit::No;
        }

        if rst {
            // A stranger who guessed roughly right must not be able to close it. Our
            // own network code answers such a packet with a question to the other
            // side.
            let exact = packet.sequence == sender.received || packet.sequence == sender.sent;
            if ours || exact {
                self.stage = Stage::Closed;
            }
            return Fit::Yes;
        }
        if window > sender.window {
            sender.window = window;
        }
        if after(end, sender.sent) {
            sender.sent = end;
        }
        if ack {
            if after(number, other.received) {
                other.received = number;
            }
            let limit = number.wrapping_add(window);
            if after(limit, other.limit) {
                other.limit = limit;
            }
        }
        sender.finished |= fin;
        if self.stage != Stage::Closed {
            if sender.finished && other.finished {
                self.stage = Stage::Closed;
            } else if sender.finished || other.finished {
                self.stage = Stage::Closing;
            } else if asker && ack {
                self.stage = Stage::Open;
            }
        }
        self.sides[!asker as usize] = sender;
        self.sides[asker as usize] = other;
        Fit::Yes
    }

    /// True if an error message about a packet with this number, sent by the side
    /// given, can be about something that is still on its way.
    pub fn on_its_way(&self, sequence: u32, asker: bool) -> bool {
        let side = &self.sides[!asker as usize];
        !after(side.received, sequence) && after(side.sent, sequence)
    }
}

fn at_least_one(window: u32) -> u32 {
    if window == 0 { 1 } else { window }
}
