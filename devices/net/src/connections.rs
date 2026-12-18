//! All TCP connections of one network, or of one lane of it.
//!
//! One thread works on one of these at a time, so the packets of a connection stay in
//! order. `lanes.rs` lets many threads work on many of them.

use chos_firewall::{Firewall, Program, Protocol};

use crate::gate::Gate;
use crate::handle::{Error, Handle, User, find, free_place};
use crate::link::{Cable, Link, most_data};
use crate::packet::{Outer, read_tcp};
use crate::random::{Secrets, Use};
use crate::tcp::{ACK, FIN, Greeting, RST, SYN, Segment, State, Tcp};
use crate::visitors::{LOOKS, Pair, Visitors};

/// TCP connections open or waiting at the same time, over all programs.
pub const CONNECTIONS: usize = 16;

/// The other side gets this long to close its half of a connection we are done with.
const GOODBYE_US: u64 = 60_000_000;
/// If what a program that ended still had to say cannot be sent by then, it never is.
const LAST_WORD_US: u64 = 3_000_000;
/// Packets sent in one call, so that nobody can keep us busy.
const PACKETS_OUT: u32 = 64;

/// The bytes that wait in each direction. `ROOM` must be a power of two.
#[repr(C)]
pub struct Rings<const ROOM: usize> {
    input: [[u8; ROOM]; CONNECTIONS],
    output: [[u8; ROOM]; CONNECTIONS],
}

/// All zero is fine.
#[repr(C)]
pub(crate) struct Connections {
    pub users: [User; CONNECTIONS],
    pub pairs: [Pair; CONNECTIONS],
    pub tcp: [Tcp; CONNECTIONS],
    pub visitors: Visitors,
    /// Who may send first next time.
    turn: u32,
}

/// What programs do.
impl Connections {
    /// Starts connecting. `own` is a port that already belongs to the program.
    pub fn connect(
        &mut self,
        now: u64,
        secrets: &Secrets,
        program: Program,
        pair: &Pair,
        limit: u32,
    ) -> Result<Handle, Error> {
        let index = free_place(&self.users)?;
        self.tcp[index].connect(now, first_number(now, secrets, pair), limit);
        self.pairs[index] = *pair;
        Ok(self.users[index].begin(index, program, pair.own_port))
    }

    /// Waits for one visitor to a port that already belongs to the program.
    pub fn listen(&mut self, program: Program, port: u16) -> Result<Handle, Error> {
        let index = free_place(&self.users)?;
        self.tcp[index].listen();
        self.pairs[index] = Pair { own_port: port, ..Pair::NONE };
        let handle = self.users[index].begin(index, program, port);
        self.users[index].listens = true;
        Ok(handle)
    }

    pub fn send<const ROOM: usize>(
        &mut self,
        rings: &mut Rings<ROOM>,
        program: Program,
        handle: Handle,
        data: &[u8],
    ) -> Result<usize, Error> {
        let index = find(&self.users, program, handle)?;
        let (user, tcp) = (&self.users[index], &mut self.tcp[index]);
        match tcp.write(&mut rings.output[index], data) {
            Some(count) => Ok(count),
            None if user.blocked => Err(Error::Blocked),
            None if tcp.is_opening() && user.closed_at == 0 => Ok(0),
            None => Err(Error::Closed),
        }
    }

    pub fn receive<const ROOM: usize>(
        &mut self,
        rings: &Rings<ROOM>,
        program: Program,
        handle: Handle,
        data: &mut [u8],
    ) -> Result<usize, Error> {
        let index = find(&self.users, program, handle)?;
        match self.tcp[index].read(&rings.input[index], data) {
            Some(count) => Ok(count),
            None if self.users[index].blocked => Err(Error::Blocked),
            None => Err(Error::Closed),
        }
    }

    pub fn state(&self, program: Program, handle: Handle) -> Result<State, Error> {
        Ok(self.tcp[find(&self.users, program, handle)?].state())
    }

    pub fn close(&mut self, now: u64, program: Program, handle: Handle) -> Result<(), Error> {
        let index = find(&self.users, program, handle)?;
        self.users[index].closed_at = now.max(1);
        self.tcp[index].close();
        Ok(())
    }

    pub fn forget(&mut self, now: u64, program: Program, handle: Handle) -> Result<(), Error> {
        self.close(now, program, handle)?;
        let index = handle.index as usize;
        let user = &mut self.users[index];
        // Without a program to match, no handle works any more.
        user.turn = user.turn.wrapping_add(1);
        user.forgotten = true;
        self.tcp[index].stop_reading();
        Ok(())
    }

    /// Makes room for one more, if there is a connection that only waits for late
    /// packets, or else for a goodbye. Those are worth less than a new one. Otherwise a
    /// few visitors who never say goodbye would keep all others out. Those of a program
    /// that ended go soon anyway, and then the firewall has to hear of it.
    pub fn make_room(&mut self, now: u64, gate: &mut Gate) -> Result<(), Error> {
        if free_place(&self.users).is_ok() {
            return Ok(());
        }
        let (mut found, mut oldest) = (CONNECTIONS, u64::MAX);
        for index in 0..CONNECTIONS {
            let (user, tcp) = (&self.users[index], &self.tcp[index]);
            let closed_at = user.closed_at;
            if closed_at == 0 || user.ended {
                continue;
            }
            if tcp.only_waits(now) {
                (found, oldest) = (index, 0);
            } else if tcp.only_lacks_goodbye() && closed_at < oldest {
                (found, oldest) = (index, closed_at);
            }
        }
        if found == CONNECTIONS {
            return Err(Error::TooMany);
        }
        self.end(now, found, gate);
        Ok(())
    }
}

/// What the network does.
impl Connections {
    /// A TCP packet that the firewall let in.
    pub fn hear<C: Cable, const ROOM: usize>(
        &mut self,
        link: &mut Link<C>,
        rings: &mut Rings<ROOM>,
        secrets: &Secrets,
        frame: &[u8],
        ip: &Outer,
    ) {
        let Some((other_port, own_port, seg)) = read_tcp(frame, ip) else { return };
        let data = &frame[seg.at as usize..(seg.at + seg.length) as usize];
        let pair = Pair { own: ip.to, other: ip.from, own_port, other_port };
        let now = link.now;
        if let Some(index) = self.find(&pair) {
            let tcp = &mut self.tcp[index];
            if !tcp.gives_way(&seg) {
                if tcp.receive(now, &seg, data, &mut rings.input[index]) {
                    refuse(link, &pair, &seg);
                }
                return;
            }
            // The same two ports again, for a new connection.
            tcp.vanish();
        }
        let row = secrets.number(Use::Row, &pair.words()) as usize;
        if let Some(at) = self.visitors.find(row, &pair)
            && !seg.has(SYN)
        {
            let visitor = *self.visitors.at(at);
            if seg.has(RST) {
                if seg.sequence == visitor.hello.theirs.wrapping_add(1) {
                    self.visitors.leave(at);
                }
            } else if !visitor.is_real(&seg, ROOM as u32) {
                if seg.has(ACK) {
                    refuse(link, &pair, &seg);
                }
            } else if let Some(index) = self.waiting(own_port) {
                // Only now does he get a place. Without one, he tries again.
                let took = if visitor.tries == 1 { now - visitor.since } else { 0 };
                self.visitors.leave(at);
                self.pairs[index] = pair;
                self.tcp[index].accept(now, &visitor.hello, took, ROOM as u32);
                self.tcp[index].receive(now, &seg, data, &mut rings.input[index]);
            }
            return;
        }
        if seg.flags & (SYN | ACK | RST | FIN) != SYN || self.waiting(own_port).is_none() {
            refuse(link, &pair, &seg);
            return;
        }
        let hello = Greeting {
            ours: first_number(now, secrets, &pair),
            theirs: seg.sequence,
            window: seg.window,
            most: seg.most,
            scale: seg.scale,
            can_report: seg.can_report,
            limit: most_data(pair.other),
        };
        let at = self.visitors.knock(now, row, &pair, &hello);
        self.greet(link, at, ROOM as u32);
    }

    /// Answers somebody who knocked, if it is known how to reach him.
    fn greet<C: Cable>(&mut self, link: &mut Link<C>, at: usize, room: u32) {
        let pair = self.visitors.at(at).pair;
        if let Some(envelope) = link.answer(pair.own, pair.other) {
            let answer = self.visitors.answer(link.now, at, room);
            link.send_tcp(&envelope, [pair.own_port, pair.other_port], &answer, &[0]);
        } else {
            self.visitors.wait(link.now, at);
        }
    }

    /// The place of a connection that is alive.
    pub fn find(&self, pair: &Pair) -> Option<usize> {
        for index in 0..CONNECTIONS {
            let is_here = !matches!(self.tcp[index].state(), State::Closed | State::Listen);
            if is_here && self.pairs[index] == *pair {
                return Some(index);
            }
        }
        None
    }

    /// A place where a program waits for a visitor to this port.
    fn waiting(&self, port: u16) -> Option<usize> {
        (0..CONNECTIONS).find(|&index| {
            self.tcp[index].state() == State::Listen && self.pairs[index].own_port == port
        })
    }

    /// Sends what is due, one packet of each connection after the other.
    pub fn send_due<C: Cable, const ROOM: usize>(
        &mut self,
        link: &mut Link<C>,
        rings: &Rings<ROOM>,
    ) {
        for _ in 0..LOOKS {
            if let Some(at) = self.visitors.next_due(link.now)
                && link.can_send()
            {
                self.greet(link, at, ROOM as u32);
            }
        }
        let (mut sent, mut quiet) = (0, 0);
        // Until everybody had nothing to send, one after the other.
        while sent < PACKETS_OUT && quiet < CONNECTIONS {
            let index = self.turn as usize % CONNECTIONS;
            self.turn = self.turn.wrapping_add(1);
            quiet += 1;
            if !self.tcp[index].may_send(link.now, ROOM as u32) {
                continue;
            }
            if !link.can_send() {
                return;
            }
            let pair = self.pairs[index];
            let Some(envelope) = link.envelope(pair.own, pair.other) else {
                self.tcp[index].has_no_way(link.now);
                continue;
            };
            let seg = self.tcp[index].next(link.now, ROOM as u32);
            if seg.flags != 0 {
                let ports = [pair.own_port, pair.other_port];
                link.send_tcp(&envelope, ports, &seg, &rings.output[index]);
                (sent, quiet) = (sent + 1, 0);
            }
        }
    }

    /// The network on the way cannot carry packets this large.
    pub fn hear_too_large(&mut self, pair: &Pair, most: u32) {
        if let Some(index) = self.find(pair) {
            self.tcp[index].use_smaller(most);
        }
    }

    /// The firewall has just forgotten all connections, so none of them can go on.
    /// Programs must hear that now, because the network may never come back.
    pub fn give_up(&mut self) {
        for tcp in &mut self.tcp {
            if tcp.state() != State::Listen {
                tcp.vanish();
            }
        }
        self.visitors.forget(0);
    }

    /// Lets go of what is over.
    pub fn tidy(&mut self, now: u64, gate: &mut Gate, wall: &mut Firewall) {
        let refused = gate.refused;
        gate.refused = 0;
        for index in 0..CONNECTIONS {
            let (user, tcp) = (&mut self.users[index], &mut self.tcp[index]);
            if user.is_free() {
                continue;
            }
            tcp.watch(now);
            // A packet in the middle can be refused for other reasons, and then TCP
            // sends it again. The first one is only refused by a rule.
            if user.port == refused && tcp.state() == State::SynSent {
                user.blocked = true;
                tcp.vanish();
            }
            let waited = now.saturating_sub(user.closed_at);
            if user.ended && waited > LAST_WORD_US {
                // At first it still tells the other side that this was not all.
                if tcp.has_last_word() { tcp.vanish() } else { tcp.abort() }
            }
            // Some computers never say goodbye.
            if user.forgotten && waited > GOODBYE_US {
                tcp.abort();
            }
            let is_over = tcp.state() == State::Closed
                && !tcp.has_last_word()
                && user.closed_at != 0
                && (user.forgotten || !tcp.has_data());
            if is_over || (user.ended && !tcp.is_unfinished()) {
                let (program, ended) = (user.program, user.ended);
                self.end(now, index, gate);
                // The firewall had to know the connection until the last message left.
                if ended && !self.is_ending(program) {
                    gate.remove_program(program);
                    wall.program_ended(program);
                }
            }
        }
    }

    fn end(&mut self, now: u64, index: usize, gate: &mut Gate) {
        self.tcp[index].vanish();
        self.pairs[index] = Pair::NONE;
        let (port, listens) = (self.users[index].port, self.users[index].listens);
        self.users[index].end();
        for user in &self.users {
            if user.port == port {
                return;
            }
        }
        self.visitors.forget(port);
        if listens {
            gate.rest_owner(now, Protocol::Tcp, port);
        } else {
            gate.remove_owner(Protocol::Tcp, port);
        }
    }

    /// A program has stopped. The other sides hear it with the next packets. What it sent
    /// before it closed a connection still arrives, as on every other computer.
    pub fn program_ended(&mut self, now: u64, program: Program, gate: &mut Gate) {
        for index in 0..CONNECTIONS {
            if self.users[index].program != program {
                continue;
            }
            if self.users[index].closed_at == 0 {
                self.tcp[index].abort();
            }
            self.tcp[index].stop_reading();
            if self.tcp[index].is_unfinished() {
                let user = &mut self.users[index];
                user.turn = user.turn.wrapping_add(1);
                user.closed_at = now.max(1);
                (user.forgotten, user.ended) = (true, true);
            } else {
                self.end(now, index, gate);
            }
        }
    }

    /// True while a program that has stopped still has something to say.
    pub fn is_ending(&self, program: Program) -> bool {
        for user in &self.users {
            if user.program == program && user.ended {
                return true;
            }
        }
        false
    }
}

/// "There is no such connection."
fn refuse<C: Cable>(link: &mut Link<C>, pair: &Pair, seg: &Segment) {
    if let Some(envelope) = link.answer(pair.own, pair.other) {
        link.send_tcp(&envelope, [pair.own_port, pair.other_port], &seg.refusal(), &[0]);
    }
}

/// RFC 6528: a clock, so that old packets do not fit a new connection, and a secret, so
/// that nobody can guess the number from another connection.
fn first_number(now: u64, secrets: &Secrets, pair: &Pair) -> u32 {
    ((now / 4) as u32).wrapping_add(secrets.number(Use::Sequence, &pair.words()) as u32)
}
