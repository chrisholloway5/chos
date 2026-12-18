//! The network of this computer: one card, its addresses, and what programs do with
//! them.
//!
//! Nothing here waits. Call [`Network::poll`] often; everything else only leaves work
//! for it or looks at the result.

use chos_bus::Bus;
use chos_firewall::{Firewall, Program, Protocol};

pub use crate::address::{Cidr, Endpoint, IpAddress};
pub use crate::connections::CONNECTIONS;
pub use crate::datagrams::PORTS;
pub use crate::dhcp::Lease;
pub use crate::dns::{ANSWERS, LOOKUPS, Names};
pub use crate::echo::Ping;
pub use crate::handle::{Error, Handle};
pub use crate::random::Secrets;

use crate::address::Own;
use crate::card::{Card, FRAME, State};
use crate::clock::Clock;
use crate::connections::{Connections, Rings};
use crate::datagrams::{Datagrams, MOST, MOST_V6};
use crate::dhcp::Dhcp;
use crate::dns::Lookups;
use crate::echo::Echo;
use crate::gate::{Gate, two};
use crate::hosts::{Hosts, hear_arp, hear_neighbour};
use crate::link::{Link, Wire, most_data};
use crate::packet::{ICMP, ICMP_V6, TCP, UDP, outer};
use crate::random::Use;
use crate::setup::{PLACES, Setup, Stage};
use crate::tcp;
use crate::visitors::Pair;

/// Bytes waiting in each direction of a connection.
const TCP_BUFFER: usize = 128 * 1024;
/// Frames handled in one call, so that a flood cannot keep us busy.
const FRAMES_IN: u32 = 64;
/// Without the card for this long, the computer may be on another network.
const LEFT_US: u64 = 2_000_000;

/// What a connection is doing, for `netstat`.
pub struct Connection {
    pub program: Program,
    pub state: tcp::State,
    pub own: Option<Endpoint>,
    pub other: Option<Endpoint>,
    pub listening: u16,
}

const NO_CIDR: Cidr = Cidr { address: IpAddress::NONE, bits: 0, retiring: false };

/// Everything the network knows. It holds no pointers, so it can live in the memory of a
/// GPU and be changed there. It is too large for a stack: take memory that is all zero,
/// and call [`Network::start`].
#[repr(C)]
pub struct Network {
    pub card: Card,
    pub gate: Gate,
    own: Own,
    hosts: Hosts,
    setup: Setup,
    dhcp: Dhcp,
    secrets: Secrets,
    /// Random numbers drawn so far.
    drawn: u64,
    pub(crate) connections: Connections,
    ports: Datagrams,
    lookups: Lookups,
    echo: Echo,
    clock: Clock,
    /// The addresses the firewall knows about.
    known: [Cidr; PLACES + 1],
    /// Since when the card has not been ready, or zero if it is.
    away_since: u64,
    joined: bool,
    now: u64,
    heard: [u8; FRAME],
    writing: [u8; FRAME],
    rings: Rings<TCP_BUFFER>,
}

impl Network {
    /// Begins in memory that is all zero.
    pub fn start(&mut self, card: Card, secrets: Secrets) {
        self.card = card;
        self.gate = Gate::new();
        self.secrets = secrets;
        self.setup = Setup::new();
        self.echo.number = self.free_port(Protocol::Icmp);
        self.clock.port = self.free_port(Protocol::Udp);
        self.gate.add_owner(Protocol::Udp, self.clock.port, Program::SYSTEM);
    }

    /// For a computer that goes on from a saved state. Another one may go on from the
    /// same state, and the two must not use the same numbers. Ends all connections.
    pub fn renew(&mut self, secrets: Secrets) {
        self.secrets = secrets;
        self.leave();
    }

    /// Does a bounded amount of work: reads and answers frames, sends what programs
    /// want to send, and keeps addresses up to date.
    pub fn poll<B: Bus>(&mut self, bus: &mut B, wall: &mut Firewall) -> State {
        self.now = bus.now_us();
        let state = self.card.poll(bus);
        if state != State::Ready {
            self.away(wall);
            return state;
        }
        self.away_since = 0;
        if !self.joined {
            self.join(wall);
        }
        self.setup.end_old(self.now);
        self.dhcp.end_old(self.now);
        self.sync(wall);
        self.work(bus, wall);
        self.card.flush(bus);
        // A new lease is used at once.
        self.sync(wall);
        self.tidy(wall);
        self.card.state()
    }

    /// Reads what has arrived, and sends what is due.
    fn work<B: Bus>(&mut self, bus: &mut B, wall: &mut Firewall) {
        let mut servers = [IpAddress::NONE; 3];
        let count = self.name_servers(&mut servers);
        let wire = Wire { card: &mut self.card, bus };
        let (gate, own, hosts) = (&mut self.gate, &self.own, &mut self.hosts);
        let mut link = Link::new(wire, wall, gate, own, hosts, &mut self.writing, self.now);
        while link.can_send() {
            let length = self.setup.next(link.now, link.frame);
            if length == 0 {
                break;
            }
            link.send(length);
        }
        let mut heard = 0;
        // A frame may need an answer, so leave it with the card until there is room.
        while heard < FRAMES_IN && link.can_send() {
            let length = link.receive(&mut self.heard);
            if length == 0 {
                break;
            }
            heard += 1;
            let frame = &self.heard[..length];
            self.setup.look(link.now, frame);
            if two(frame, 12) == 0x0806 {
                let length = hear_arp(link.hosts, link.now, link.own, frame, link.frame);
                link.send(length);
                continue;
            }
            let Some(ip) = outer(frame) else { continue };
            match ip.protocol {
                TCP => {
                    let rings = &mut self.rings;
                    self.connections.hear(&mut link, rings, &self.secrets, frame, &ip);
                }
                UDP => {
                    let (now, card) = (link.now, link.own.card);
                    self.dhcp.hear(now, frame, &ip, card);
                    self.clock.hear(now, frame, &ip);
                    if !self.lookups.hear(now, frame, &ip) {
                        self.ports.hear(now, frame, &ip);
                    }
                }
                ICMP | ICMP_V6 => {
                    if ip.protocol == ICMP_V6 && matches!(frame[ip.at], 135 | 136) {
                        let (now, at, end) = (link.now, ip.at, ip.end);
                        let out = &mut *link.frame;
                        let length = hear_neighbour(link.hosts, now, link.own, frame, at, end, out);
                        link.send(length);
                    }
                    self.echo.hear(&mut link, &mut self.connections, frame, &ip);
                }
                _ => {}
            }
        }
        self.dhcp.send_due(&mut link, &self.secrets);
        self.lookups.send_due(&mut link, &self.secrets, &servers[..count]);
        self.clock.send_due(&mut link, &self.secrets);
        self.echo.send_due(&mut link);
        self.ports.send_due(&mut link);
        self.connections.send_due(&mut link, &self.rings);
        // Whoever was looked for in vain above is asked for now.
        while link.can_send() {
            let length = link.hosts.ask(link.now, link.own, link.frame);
            if length == 0 {
                break;
            }
            link.send(length);
        }
    }

    /// Ends what took too long or is over, with or without a card.
    fn tidy(&mut self, wall: &mut Firewall) {
        self.lookups.end_old(self.now);
        self.echo.end_old(self.now);
        self.clock.end_old(self.now);
        self.ports.tidy(self.now, &mut self.gate);
        self.connections.tidy(self.now, &mut self.gate, wall);
        self.gate.end_rests(self.now);
    }

    /// The card is not ready: it restarts, or the cable is out.
    fn away(&mut self, wall: &mut Firewall) {
        if self.away_since == 0 {
            self.away_since = self.now.max(1);
        } else if self.joined && self.now - self.away_since > LEFT_US {
            self.leave();
            self.setup.start(self.gate.card, self.secrets.0[0]);
            self.known = [NO_CIDR; PLACES + 1];
            wall.new_network();
            self.use_addresses();
        }
        self.tidy(wall);
    }

    /// The firewall forgets all connections now, so none of them can go on. Programs
    /// must hear that, because the network may never come back.
    fn leave(&mut self) {
        self.joined = false;
        self.dhcp.stop();
        self.connections.give_up();
        self.lookups.give_up();
        self.ports.give_up();
    }

    /// The cable is in: ask for addresses.
    fn join(&mut self, wall: &mut Firewall) {
        self.joined = true;
        self.gate.card = self.card.address();
        self.hosts = Hosts::new();
        self.setup.start(self.gate.card, self.secrets.0[0]);
        self.known = [NO_CIDR; PLACES + 1];
        wall.new_network();
        self.dhcp.start(self.now);
    }

    /// Tells the firewall and TCP/IP about addresses that came or went.
    fn sync(&mut self, wall: &mut Firewall) {
        if !self.setup.changed && !self.dhcp.changed {
            return;
        }
        (self.setup.changed, self.dhcp.changed) = (false, false);
        let mut wanted = [NO_CIDR; PLACES + 1];
        if let Some(lease) = self.dhcp.lease() {
            wanted[0] = Cidr { address: lease.address, bits: lease.bits, retiring: false };
        }
        for at in 0..PLACES {
            let place = &self.setup.places[at];
            // The firewall must know an address even while we still test it.
            if matches!(place.stage, Stage::New | Stage::Asked | Stage::Ready) {
                let address = IpAddress::read_v6(&place.address, 0);
                let bits = if place.on_link { 64 } else { 128 };
                wanted[at + 1] = Cidr { address, bits, retiring: false };
            }
        }
        for old in &self.known {
            if old.address != IpAddress::NONE && !is_in(&wanted, old) {
                wall.remove_address(old.address.wall());
            }
        }
        for new in &wanted {
            if new.address != IpAddress::NONE && !is_in(&self.known, new) {
                // If it refuses, it also blocks every packet from that address.
                let _ = wall.add_address(new.address.wall(), new.bits);
            }
        }
        self.known = wanted;
        self.use_addresses();
    }

    /// Gives TCP/IP the addresses that are ready, and the routers.
    fn use_addresses(&mut self) {
        self.own = Own::new(self.gate.card);
        self.gate.v4 = [0; 4];
        if let Some(lease) = self.dhcp.lease() {
            self.gate.v4 = lease.address.v4_bytes();
            self.own.add(Cidr { address: lease.address, bits: lease.bits, retiring: false });
            self.own.routers[0] = lease.router;
        }
        for place in &self.setup.places {
            if place.stage == Stage::Ready {
                let address = IpAddress::read_v6(&place.address, 0);
                let bits = if place.on_link { 64 } else { 128 };
                self.own.add(Cidr { address, bits, retiring: place.retiring });
            }
        }
        self.own.routers[1] = IpAddress::read_v6(&self.setup.router, 0);
    }

    /// The name servers in use. Returns how many were written.
    pub fn name_servers(&self, servers: &mut [IpAddress; 3]) -> usize {
        let mut all = [IpAddress::NONE; 5];
        if let Some(lease) = self.dhcp.lease() {
            all[..3].copy_from_slice(&lease.names);
        }
        for (i, name) in self.setup.names.iter().enumerate() {
            all[3 + i] = IpAddress::read_v6(name, 0);
        }
        let mut count = 0;
        for name in &all {
            if count < servers.len() && name.wall().is_one_computer() {
                servers[count] = *name;
                count += 1;
            }
        }
        count
    }
}

fn is_in(list: &[Cidr; PLACES + 1], wanted: &Cidr) -> bool {
    for one in list {
        if one.address == wanted.address && one.bits == wanted.bits {
            return true;
        }
    }
    false
}

/// What the network has.
impl Network {
    pub fn lease(&self) -> Option<&Lease> {
        self.dhcp.lease()
    }

    /// This computer's addresses that are ready for use.
    pub fn addresses(&self) -> &[Cidr] {
        self.own.list()
    }

    pub fn router_v6(&self) -> Option<IpAddress> {
        let router = IpAddress::read_v6(&self.setup.router, 0);
        if router.is_none() { None } else { Some(router) }
    }

    pub fn connection(&self, index: usize) -> Option<Connection> {
        let user = self.connections.users.get(index)?;
        if user.is_free() {
            return None;
        }
        let pair = &self.connections.pairs[index];
        let is_known = pair.other != IpAddress::NONE;
        let own = Endpoint { addr: pair.own, port: pair.own_port };
        let other = Endpoint { addr: pair.other, port: pair.other_port };
        Some(Connection {
            program: user.program,
            state: self.connections.tcp[index].state(),
            own: if is_known { Some(own) } else { None },
            other: if is_known { Some(other) } else { None },
            listening: user.port,
        })
    }

    /// The program and number of an open UDP port.
    pub fn port(&self, index: usize) -> Option<(Program, u16)> {
        let user = self.ports.users.get(index)?;
        if user.is_free() { None } else { Some((user.program, user.port)) }
    }

    /// A port that is free now, not guessable by others.
    fn free_port(&mut self, protocol: Protocol) -> u16 {
        // There are far more ports than places, so this ends soon.
        loop {
            self.drawn += 1;
            let number = self.secrets.number(Use::Port, &[self.drawn, self.now, 0, 0, 0]);
            let port = 49152 + (number % 16384) as u16;
            if self.gate.owner(protocol, port) == Program::NONE {
                return port;
            }
        }
    }

    /// Whether there is any point in trying to reach an address.
    fn check_reach(&self, to: IpAddress) -> Result<(), Error> {
        if !to.wall().is_one_computer() || self.own.has(to) {
            return Err(Error::BadAddress);
        }
        let has_way =
            self.own.source(to) != IpAddress::NONE && self.own.next_hop(to) != IpAddress::NONE;
        if has_way { Ok(()) } else { Err(Error::NoNetwork) }
    }

    /// A program that has just stopped cannot begin something new.
    fn check_program(&self, program: Program) -> Result<(), Error> {
        if self.connections.is_ending(program) { Err(Error::Busy) } else { Ok(()) }
    }
}

/// TCP, for programs. The kernel says who `program` is, never the program itself.
impl Network {
    /// Starts connecting. [`Network::send`] works as soon as the other side answers.
    pub fn connect(&mut self, program: Program, to: IpAddress, port: u16) -> Result<Handle, Error> {
        if port == 0 || program == Program::NONE {
            return Err(Error::BadAddress);
        }
        self.check_reach(to)?;
        self.check_program(program)?;
        self.connections.make_room(self.now, &mut self.gate)?;
        let own_port = self.free_port(Protocol::Tcp);
        if !self.gate.add_owner(Protocol::Tcp, own_port, program) {
            return Err(Error::TooMany);
        }
        let pair = Pair { own: self.own.source(to), other: to, own_port, other_port: port };
        let limit = most_data(to);
        self.connections.connect(self.now, &self.secrets, program, &pair, limit)
    }

    /// Waits for one connection to `port`. For more at the same time, call it again.
    pub fn listen(&mut self, program: Program, port: u16) -> Result<Handle, Error> {
        if port == 0 || program == Program::NONE {
            return Err(Error::BadAddress);
        }
        self.check_program(program)?;
        self.connections.make_room(self.now, &mut self.gate)?;
        if !self.gate.add_owner(Protocol::Tcp, port, program) {
            let owner = self.gate.owner(Protocol::Tcp, port);
            if owner == Program::NONE {
                return Err(Error::TooMany);
            }
            if owner != program {
                return Err(Error::PortTaken);
            }
        }
        self.connections.listen(program, port)
    }

    /// Queues as much as fits and returns how much that was.
    pub fn send(&mut self, program: Program, handle: Handle, data: &[u8]) -> Result<usize, Error> {
        self.connections.send(&mut self.rings, program, handle, data)
    }

    /// Copies what has arrived. `Ok(0)` means nothing yet, and `Closed` that there
    /// will not be any more.
    pub fn receive(
        &mut self,
        program: Program,
        handle: Handle,
        data: &mut [u8],
    ) -> Result<usize, Error> {
        self.connections.receive(&self.rings, program, handle, data)
    }

    pub fn state(&self, program: Program, handle: Handle) -> Result<tcp::State, Error> {
        self.connections.state(program, handle)
    }

    /// Sends what is still waiting, and then ends the connection. What the other side
    /// sends can still be received until [`Network::forget`].
    pub fn close(&mut self, program: Program, handle: Handle) -> Result<(), Error> {
        self.connections.close(self.now, program, handle)
    }

    /// The program is done with the handle. What was queued is still sent.
    pub fn forget(&mut self, program: Program, handle: Handle) -> Result<(), Error> {
        self.connections.forget(self.now, program, handle)
    }

    /// A program has stopped. Ends everything it had, and tells the other computers. What
    /// it sent before it closed a connection still arrives, if that takes no more than a
    /// few seconds. UDP messages only leave if there was a [`Network::poll`] after them.
    ///
    /// Do not tell the firewall yourself: it must still let those last messages out. It
    /// hears about it here, or from [`Network::poll`] as soon as they have left.
    pub fn program_ended(&mut self, program: Program, wall: &mut Firewall) {
        if program == Program::NONE {
            return;
        }
        self.ports.program_ended(program);
        self.lookups.program_ended(program);
        if self.echo.program == program {
            self.echo.forget();
        }
        self.connections.program_ended(self.now, program, &mut self.gate);
        if !self.connections.is_ending(program) {
            self.gate.remove_program(program);
            wall.program_ended(program);
        }
    }
}

/// UDP, for programs.
impl Network {
    /// Opens a port, or any free one if `port` is zero.
    pub fn open_port(&mut self, program: Program, port: u16) -> Result<Handle, Error> {
        if program == Program::NONE {
            return Err(Error::NotYours);
        }
        self.check_program(program)?;
        if crate::handle::free_place(&self.ports.users).is_err() {
            return Err(Error::TooMany);
        }
        let port = if port == 0 { self.free_port(Protocol::Udp) } else { port };
        // chos itself needs this one to get an address.
        if port == 68 || !self.gate.add_owner(Protocol::Udp, port, program) {
            return Err(Error::PortTaken);
        }
        self.ports.open(program, port)
    }

    pub fn send_to(
        &mut self,
        program: Program,
        handle: Handle,
        to: IpAddress,
        port: u16,
        data: &[u8],
    ) -> Result<(), Error> {
        crate::handle::find(&self.ports.users, program, handle)?;
        if data.len() > if to.is_v4() { MOST } else { MOST_V6 } {
            return Err(Error::TooLong);
        }
        if port == 0 {
            return Err(Error::BadAddress);
        }
        self.check_reach(to)?;
        self.ports.send(self.now, program, handle, Endpoint { addr: to, port }, data)
    }

    /// The next message: its length, and who sent it. `None` if there is none.
    pub fn receive_from(
        &mut self,
        program: Program,
        handle: Handle,
        data: &mut [u8],
    ) -> Result<Option<(usize, Endpoint)>, Error> {
        self.ports.receive(program, handle, data)
    }

    /// Closes a port. Until the firewall has forgotten what it was used for, only the
    /// same program can open it again.
    pub fn close_port(&mut self, program: Program, handle: Handle) -> Result<(), Error> {
        self.ports.close(program, handle)
    }
}

/// Names, pings and the time.
impl Network {
    /// Starts looking up the IPv4 or IPv6 addresses of a name.
    ///
    /// chos asks the name server itself, so the firewall does not see which program
    /// wanted to know. Whoever calls this must check that the program may use the
    /// network at all.
    pub fn look_up(&mut self, program: Program, name: &[u8], v6: bool) -> Result<Handle, Error> {
        if program == Program::NONE {
            return Err(Error::NotYours);
        }
        if self.name_servers(&mut [IpAddress::NONE; 3]) == 0 {
            return Err(Error::NoNetwork);
        }
        self.lookups.start(self.now, program, name, v6)
    }

    /// The result of a look-up. After any answer but `Waiting`, the handle is used up.
    pub fn names(
        &mut self,
        program: Program,
        handle: Handle,
        found: &mut [IpAddress; ANSWERS],
    ) -> Result<Names, Error> {
        self.lookups.result(program, handle, found)
    }

    /// Sends one ping of 32 bytes. One at a time, over all programs.
    pub fn ping(&mut self, program: Program, to: IpAddress) -> Result<(), Error> {
        if self.echo.is_waiting() {
            return Err(Error::Busy);
        }
        if program == Program::NONE {
            return Err(Error::NotYours);
        }
        self.check_reach(to)?;
        self.check_program(program)?;
        self.gate.remove_owner(Protocol::Icmp, self.echo.number);
        if !self.gate.add_owner(Protocol::Icmp, self.echo.number, program) {
            return Err(Error::TooMany);
        }
        self.echo.ask(self.now, program, to);
        Ok(())
    }

    /// How this program's latest ping went.
    pub fn ping_result(&self, program: Program) -> Result<Ping, Error> {
        if program == Program::NONE || self.echo.program != program {
            return Err(Error::NotYours);
        }
        Ok(self.echo.result())
    }

    /// Asks a time server. The time is set when [`Network::time`] returns it.
    pub fn ask_time(&mut self, server: IpAddress) -> Result<(), Error> {
        self.check_reach(server)?;
        self.clock.ask(self.now, server);
        Ok(())
    }

    /// True while a question to a time server is open.
    pub fn is_asking_time(&self) -> bool {
        self.clock.is_asking()
    }

    /// Microseconds since 1970, if a time server ever answered. `now` is the bus's time.
    pub fn time(&self, now: u64) -> Option<u64> {
        self.clock.time(now)
    }
}

/// The same address in the firewall's form.
pub fn to_wall(address: IpAddress) -> chos_firewall::Address {
    address.wall()
}
