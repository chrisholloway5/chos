//! UDP: single messages, for programs.

use chos_firewall::{Program, Protocol};

use crate::address::{Endpoint, IpAddress};
use crate::gate::{Gate, two};
use crate::handle::{Error, Handle, User, find, free_place};
use crate::link::{Cable, Link};
use crate::packet::Outer;

/// Programs' UDP ports open at the same time.
pub const PORTS: usize = 8;
/// Messages waiting in each direction of a port.
const MESSAGES: usize = 16;
/// The longest one that fits into a frame. Longer ones would have to be cut into
/// pieces, which is not supported.
pub(crate) const MOST: usize = 1472;
pub(crate) const MOST_V6: usize = 1452;
/// If the other computer cannot be found for this long, its message is dropped.
const PATIENCE_US: u64 = 4_000_000;

#[derive(Clone, Copy)]
#[repr(C)]
struct Message {
    other: Endpoint,
    length: u32,
    since: u64,
    data: [u8; MOST],
}

/// The oldest message is at `first`, and the others follow in a ring.
#[repr(C)]
struct Queue {
    first: u32,
    count: u32,
    list: [Message; MESSAGES],
}

impl Queue {
    /// False if there is no room.
    fn add(&mut self, now: u64, other: Endpoint, data: &[u8]) -> bool {
        if self.count as usize == MESSAGES {
            return false;
        }
        let message = &mut self.list[(self.first + self.count) as usize % MESSAGES];
        self.count += 1;
        message.other = other;
        message.since = now;
        message.length = data.len() as u32;
        message.data[..data.len()].copy_from_slice(data);
        true
    }

    fn oldest(&self) -> Option<&Message> {
        if self.count == 0 { None } else { Some(&self.list[self.first as usize % MESSAGES]) }
    }

    fn drop_oldest(&mut self) {
        self.first = (self.first + 1) % MESSAGES as u32;
        self.count -= 1;
    }
}

/// All zero is fine.
#[repr(C)]
pub(crate) struct Datagrams {
    pub users: [User; PORTS],
    input: [Queue; PORTS],
    output: [Queue; PORTS],
}

impl Datagrams {
    /// Opens a port that already belongs to the program.
    pub fn open(&mut self, program: Program, port: u16) -> Result<Handle, Error> {
        let index = free_place(&self.users)?;
        self.input[index].count = 0;
        self.output[index].count = 0;
        Ok(self.users[index].begin(index, program, port))
    }

    pub fn send(
        &mut self,
        now: u64,
        program: Program,
        handle: Handle,
        to: Endpoint,
        data: &[u8],
    ) -> Result<(), Error> {
        let index = find(&self.users, program, handle)?;
        if self.output[index].add(now, to, data) { Ok(()) } else { Err(Error::Busy) }
    }

    pub fn receive(
        &mut self,
        program: Program,
        handle: Handle,
        data: &mut [u8],
    ) -> Result<Option<(usize, Endpoint)>, Error> {
        let index = find(&self.users, program, handle)?;
        let queue = &mut self.input[index];
        let Some(message) = queue.oldest() else { return Ok(None) };
        let (length, from) = (message.length as usize, message.other);
        let fits = length <= data.len();
        if fits {
            data[..length].copy_from_slice(&message.data[..length]);
        }
        queue.drop_oldest();
        if fits { Ok(Some((length, from))) } else { Err(Error::TooLong) }
    }

    /// What was queued is still sent.
    pub fn close(&mut self, program: Program, handle: Handle) -> Result<(), Error> {
        let index = find(&self.users, program, handle)?;
        let user = &mut self.users[index];
        // Without a program to match, no handle works any more.
        user.turn = user.turn.wrapping_add(1);
        user.forgotten = true;
        Ok(())
    }

    /// What was not sent yet never is, because nobody would be responsible for it.
    pub fn program_ended(&mut self, program: Program) {
        for index in 0..PORTS {
            if self.users[index].program == program {
                self.users[index].end();
                self.output[index].count = 0;
            }
        }
    }

    /// Without a network, nothing that waits can be sent any more.
    pub fn give_up(&mut self) {
        for queue in &mut self.output {
            queue.count = 0;
        }
    }

    /// A message that the firewall let in, for a program that may or may not be there.
    pub fn hear(&mut self, now: u64, frame: &[u8], ip: &Outer) {
        let Some((from, to, start, end)) = read_udp(frame, ip) else { return };
        for index in 0..PORTS {
            let user = &self.users[index];
            if !user.is_free() && !user.forgotten && user.port == to {
                // If the program does not read, new messages are lost. UDP allows that.
                let other = Endpoint { addr: ip.from, port: from };
                self.input[index].add(now, other, &frame[start..end]);
                return;
            }
        }
    }

    pub fn send_due<C: Cable>(&mut self, link: &mut Link<C>) {
        for index in 0..PORTS {
            while let Some(message) = self.output[index].oldest() {
                if !link.can_send() {
                    return;
                }
                let (to, port) = (message.other.addr, message.other.port);
                if let Some(envelope) = link.envelope(link.own.source(to), to) {
                    let (start, length) = (envelope.start() + 8, message.length as usize);
                    link.frame[start..start + length].copy_from_slice(&message.data[..length]);
                    let own_port = self.users[index].port;
                    let length = envelope.udp(link.frame, own_port, port, length);
                    link.send(length);
                } else if link.now.saturating_sub(message.since) < PATIENCE_US {
                    break;
                }
                self.output[index].drop_oldest();
            }
        }
    }

    /// Lets go of ports that are closed and have nothing more to send.
    pub fn tidy(&mut self, now: u64, gate: &mut Gate) {
        for index in 0..PORTS {
            let user = &mut self.users[index];
            if user.forgotten && self.output[index].count == 0 {
                gate.rest_owner(now, Protocol::Udp, user.port);
                user.end();
            }
        }
    }
}

/// The two ports of a UDP message, and where its data starts and ends.
pub(crate) fn read_udp(frame: &[u8], ip: &Outer) -> Option<(u16, u16, usize, usize)> {
    if ip.end < ip.at + 8 {
        return None;
    }
    let end = ip.at + two(frame, ip.at + 4) as usize;
    let start = ip.at + 8;
    if end < start || end > ip.end || end - start > MOST {
        return None;
    }
    Some((two(frame, ip.at) as u16, two(frame, ip.at + 2) as u16, start, end))
}

/// The answer to a message that chos itself sent to port `port` of `from`, from its own
/// port `own_port`.
pub(crate) fn answer_from(
    frame: &[u8],
    ip: &Outer,
    from: IpAddress,
    port: u16,
    own_port: u16,
) -> Option<(usize, usize)> {
    let (other_port, to, start, end) = read_udp(frame, ip)?;
    let fits = ip.from == from && other_port == port && to == own_port;
    if fits { Some((start, end)) } else { None }
}
