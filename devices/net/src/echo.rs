//! Pings, ours and those of others, and the one error message that matters.

use chos_firewall::Program;

use crate::address::IpAddress;
use crate::connections::Connections;
use crate::gate::{same, two};
use crate::link::{Cable, Link};
use crate::packet::{ICMP, ICMP_V6, Outer, TCP, four, inner, put_two};
use crate::visitors::Pair;

const PING_US: u64 = 4_000_000;
/// What every ping carries after its two numbers.
const DATA: &[u8; 32] = b"chos ping, 32 bytes of nothing..";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ping {
    Waiting,
    /// It came back after this many microseconds.
    Answer(u64),
    NoAnswer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Empty = 0,
    /// Not sent yet.
    Queued = 1,
    Sent = 2,
    Answered = 3,
    Over = 4,
}

/// The latest ping of a program. All zero is none.
#[repr(C)]
pub(crate) struct Echo {
    stage: Stage,
    pub program: Program,
    to: IpAddress,
    /// Takes the place of a port.
    pub number: u16,
    sequence: u16,
    asked: u64,
    sent: u64,
    took: u64,
}

impl Echo {
    pub fn is_waiting(&self) -> bool {
        matches!(self.stage, Stage::Queued | Stage::Sent)
    }

    pub fn ask(&mut self, now: u64, program: Program, to: IpAddress) {
        (self.stage, self.program, self.to, self.asked) = (Stage::Queued, program, to, now);
        self.sequence = self.sequence.wrapping_add(1);
    }

    pub fn forget(&mut self) {
        (self.stage, self.program) = (Stage::Empty, Program::NONE);
    }

    pub fn result(&self) -> Ping {
        match self.stage {
            Stage::Answered => Ping::Answer(self.took),
            Stage::Queued | Stage::Sent => Ping::Waiting,
            _ => Ping::NoAnswer,
        }
    }

    pub fn end_old(&mut self, now: u64) {
        if self.is_waiting() && now.saturating_sub(self.asked) > PING_US {
            self.stage = Stage::Over;
        }
    }

    pub fn send_due<C: Cable>(&mut self, link: &mut Link<C>) {
        if self.stage != Stage::Queued || !link.can_send() {
            return;
        }
        let Some(envelope) = link.envelope(link.own.source(self.to), self.to) else { return };
        let mut rest = [0; 4 + DATA.len()];
        put_two(&mut rest, 0, self.number as u32);
        put_two(&mut rest, 2, self.sequence as u32);
        rest[4..].copy_from_slice(DATA);
        link.send_echo(&envelope, if self.to.is_v4() { 8 } else { 128 }, &rest);
        (self.stage, self.sent) = (Stage::Sent, link.now);
    }

    /// A message that the firewall let in: a ping, its answer, or an error.
    pub fn hear<C: Cable>(
        &mut self,
        link: &mut Link<C>,
        connections: &mut Connections,
        frame: &[u8],
        ip: &Outer,
    ) {
        if ip.end < ip.at + 8 {
            return;
        }
        let old = ip.protocol == ICMP;
        let (kind, rest) = (frame[ip.at], &frame[ip.at + 4..ip.end]);
        match kind {
            8 if old => answer(link, ip, 0, rest),
            128 if !old => answer(link, ip, 129, rest),
            0 | 129 if old == (kind == 0) => {
                let fits = self.stage == Stage::Sent
                    && ip.from == self.to
                    && two(rest, 0) == self.number as u32
                    && two(rest, 2) == self.sequence as u32
                    && same(&rest[4..], DATA);
                if fits {
                    self.stage = Stage::Answered;
                    self.took = link.now.saturating_sub(self.sent);
                }
            }
            _ => hear_error(connections, frame, ip),
        }
    }
}

/// Sends a ping back as it came.
fn answer<C: Cable>(link: &mut Link<C>, ip: &Outer, kind: u8, rest: &[u8]) {
    if link.own.has(ip.to)
        && let Some(envelope) = link.envelope(ip.to, ip.from)
    {
        link.send_echo(&envelope, kind, rest);
    }
}

/// "Your packet did not fit", with the start of that packet. The firewall has checked
/// that we really sent it. No other error matters: whoever does not answer is given up
/// soon enough, and a false message must not end a connection.
pub(crate) fn hear_error(connections: &mut Connections, frame: &[u8], ip: &Outer) {
    if ip.end < ip.at + 8 {
        return;
    }
    let (kind, rest) = (frame[ip.at], &frame[ip.at + 4..ip.end]);
    // No network is so narrow that it needs less than these two limits.
    let (inside, most) = match (ip.protocol, kind, frame[ip.at + 1]) {
        (ICMP, 3, 4) => (0x0800, two(rest, 2).max(576) - 40),
        (ICMP_V6, 2, _) => (0x86dd, four(rest, 0).clamp(1280, 0xffff) - 60),
        _ => return,
    };
    if let Some(ours) = inner(frame, inside, ip.at + 8, ip.end)
        && ours.protocol == TCP
        && ours.at + 4 <= ours.end
    {
        let pair = Pair {
            own: ours.from,
            other: ours.to,
            own_port: two(frame, ours.at) as u16,
            other_port: two(frame, ours.at + 2) as u16,
        };
        connections.hear_too_large(&pair, most);
    }
}
