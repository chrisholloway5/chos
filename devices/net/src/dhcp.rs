//! Getting an IPv4 address from the router. RFC 2131, and RFC 2132 for the options.
//!
//! Anybody on the cable can play the router. We can only make sure that an answer is to
//! our own question, and that it makes sense.

use crate::address::IpAddress;
use crate::card::FRAME;
use crate::datagrams::read_udp;
use crate::gate::same;
use crate::link::{Cable, Link};
use crate::packet::{Envelope, Outer, four, put_four, put_two};
use crate::random::{Secrets, Use};

const SECOND: u64 = 1_000_000;
const CLIENT: u16 = 68;
const SERVER: u16 = 67;
const EVERYBODY: IpAddress = IpAddress::v4(255, 255, 255, 255);
const NOBODY: IpAddress = IpAddress::v4(0, 0, 0, 0);

const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACK: u8 = 5;
const NAK: u8 = 6;

/// Where the options start, after a fixed part and a number that marks them.
const OPTIONS: usize = 240;
const MAGIC: u32 = 0x6382_5363;
/// Some servers ignore messages that are shorter than this.
const LENGTH: usize = 300;
/// Asking for an offered address this often. Then look for another one.
const ASK_TIMES: u32 = 4;
/// Shorter leases would keep us busy with nothing else.
const SHORTEST: u64 = 60 * SECOND;

/// The IPv4 part of the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Lease {
    pub address: IpAddress,
    pub bits: u32,
    /// [`IpAddress::NONE`] if there is none, as in the others.
    pub router: IpAddress,
    pub names: [IpAddress; 3],
    pub server: IpAddress,
}

const NO_LEASE: Lease = Lease {
    address: IpAddress::NONE,
    bits: 0,
    router: IpAddress::NONE,
    names: [IpAddress::NONE; 3],
    server: IpAddress::NONE,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Off = 0,
    /// Asking everybody for an offer.
    Looking = 1,
    /// Asking for the address that was offered.
    Asking = 2,
    /// We have one. Later it is asked for again.
    Bound = 3,
}

/// All zero is switched off.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Dhcp {
    stage: Stage,
    tries: u32,
    /// Every question has its own number, and an answer must repeat it. Zero if none is
    /// open.
    number: u32,
    asked: u32,
    started: u64,
    next_at: u64,
    /// The lease, or what is being asked for.
    lease: Lease,
    renew_at: u64,
    rebind_at: u64,
    ends_at: u64,
    /// The lease came, went, or says something new.
    pub changed: bool,
}

/// What a server said, besides the lease.
#[derive(Clone, Copy)]
struct Said {
    kind: u8,
    mask: u32,
    life: u64,
    renew: u64,
    rebind: u64,
}

impl Dhcp {
    const OFF: Dhcp = Dhcp {
        stage: Stage::Off,
        tries: 0,
        number: 0,
        asked: 0,
        started: 0,
        next_at: 0,
        lease: NO_LEASE,
        renew_at: 0,
        rebind_at: 0,
        ends_at: 0,
        changed: false,
    };

    /// Forgets everything and looks for a server.
    pub fn start(&mut self, now: u64) {
        let (asked, had) = (self.asked, self.stage == Stage::Bound);
        *self = Dhcp { stage: Stage::Looking, asked, started: now, next_at: now, ..Dhcp::OFF };
        self.changed = had;
    }

    pub fn stop(&mut self) {
        *self = Dhcp { asked: self.asked, ..Dhcp::OFF };
    }

    pub fn lease(&self) -> Option<&Lease> {
        if self.stage == Stage::Bound { Some(&self.lease) } else { None }
    }

    /// Lets go of a lease whose time is over.
    pub fn end_old(&mut self, now: u64) {
        if self.stage == Stage::Bound && now >= self.ends_at {
            self.start(now);
        }
    }

    /// Sends the question that is due, if any.
    pub fn send_due<C: Cable>(&mut self, link: &mut Link<C>, secrets: &Secrets) {
        let now = link.now;
        let is_due = match self.stage {
            Stage::Off => false,
            Stage::Bound => now >= self.renew_at && now >= self.next_at,
            _ => now >= self.next_at,
        };
        if !is_due || !link.can_send() {
            return;
        }
        if self.stage == Stage::Asking && self.tries == ASK_TIMES {
            self.start(now);
        }
        let is_bound = self.stage == Stage::Bound;
        let mut envelope = Envelope {
            from_card: link.own.card,
            to_card: [0xff; 6],
            from: if is_bound { self.lease.address } else { NOBODY },
            to: EVERYBODY,
        };
        if is_bound && now < self.rebind_at {
            // Our own server first. Later, anybody.
            match link.envelope(self.lease.address, self.lease.server) {
                Some(found) => envelope = found,
                None => {
                    self.next_at = now + SECOND;
                    return;
                }
            }
        }
        self.asked = self.asked.wrapping_add(1);
        let random = secrets.number(Use::Other, &[0, now, self.asked as u64, 68, 0]);
        self.number = random as u32 | 1;
        // Not exactly at the same time as all the others after a power cut.
        let jitter = (random >> 32) % SECOND;
        let wait = ((2 * SECOND) << self.tries.min(4)) - SECOND / 2 + jitter;
        self.tries += 1;
        self.next_at = now + if is_bound { self.next_renewal(now) } else { wait };
        let start = envelope.start() + 8;
        self.write(&mut link.frame[start..start + LENGTH], link.own.card, now);
        let length = envelope.udp(link.frame, CLIENT, SERVER, LENGTH);
        link.send(length);
    }

    /// Half of the time that is left, as RFC 2131 section 4.4.5 wants it.
    fn next_renewal(&self, now: u64) -> u64 {
        let goal = if now < self.rebind_at { self.rebind_at } else { self.ends_at };
        (goal.saturating_sub(now) / 2).max(SHORTEST / 2)
    }

    fn write(&self, message: &mut [u8], card: [u8; 6], now: u64) {
        for byte in message.iter_mut() {
            *byte = 0;
        }
        message[..4].copy_from_slice(&[1, 1, 6, 0]);
        put_four(message, 4, self.number);
        put_two(message, 8, ((now - self.started) / SECOND).min(0xffff) as u32);
        if self.stage == Stage::Bound {
            message[12..16].copy_from_slice(&self.lease.address.v4_bytes());
        } else {
            // "Answer to everybody", because the firewall does not know our address yet.
            message[10] = 0x80;
        }
        message[28..34].copy_from_slice(&card);
        put_four(message, 236, MAGIC);
        let kind = if self.stage == Stage::Looking { DISCOVER } else { REQUEST };
        message[OPTIONS..OPTIONS + 3].copy_from_slice(&[53, 1, kind]);
        let mut at = OPTIONS + 3;
        if self.stage == Stage::Asking {
            message[at..at + 2].copy_from_slice(&[50, 4]);
            message[at + 2..at + 6].copy_from_slice(&self.lease.address.v4_bytes());
            message[at + 6..at + 8].copy_from_slice(&[54, 4]);
            message[at + 8..at + 12].copy_from_slice(&self.lease.server.v4_bytes());
            at += 12;
        }
        // What we would like to know, and that a message may be 1500 bytes long.
        let rest = [55, 7, 1, 3, 6, 51, 54, 58, 59, 57, 2, 5, 0xdc, 255];
        message[at..at + rest.len()].copy_from_slice(&rest);
    }

    /// A UDP message to port 68. The firewall only lets it in after a question.
    pub fn hear(&mut self, now: u64, frame: &[u8], ip: &Outer, card: [u8; 6]) {
        let Some((from, to, start, end)) = read_udp(frame, ip) else { return };
        let message = &frame[start..end];
        let fits = from == SERVER
            && to == CLIENT
            && message.len() > OPTIONS
            && same(&message[..3], &[2, 1, 6])
            && four(message, 4) == self.number
            && same(&message[28..34], &card)
            && four(message, 236) == MAGIC;
        if fits && self.number != 0 {
            let mut lease = NO_LEASE;
            let mut said = Said { kind: 0, mask: 0, life: 0, renew: 0, rebind: 0 };
            if read_options(message, &mut lease, &mut said) {
                self.understand(now, &lease, &said);
            }
        }
    }

    fn understand(&mut self, now: u64, lease: &Lease, said: &Said) {
        // After a long time without an answer, any server may speak.
        let may_speak = lease.server == self.lease.server
            || (self.stage == Stage::Bound && now >= self.rebind_at);
        if self.stage == Stage::Looking {
            if said.kind == OFFER && can_be_used(lease, said.mask) {
                self.lease = *lease;
                (self.stage, self.tries, self.next_at) = (Stage::Asking, 0, now);
                self.number = 0;
            }
        } else if said.kind == NAK && may_speak {
            self.start(now);
            // It may say no every time, and nobody should ask without a break.
            self.next_at = now + SECOND;
        } else if said.kind == ACK && may_speak && can_be_used(lease, said.mask) && said.life > 0 {
            self.changed |= self.stage != Stage::Bound || *lease != self.lease;
            self.lease = *lease;
            (self.stage, self.tries, self.number) = (Stage::Bound, 0, 0);
            let life = said.life.max(SHORTEST);
            let in_order = said.renew > 0 && said.renew < said.rebind && said.rebind < life;
            let (renew, rebind) =
                if in_order { (said.renew, said.rebind) } else { (life / 2, life / 8 * 7) };
            self.renew_at = now + renew.max(SHORTEST / 2);
            self.rebind_at = now + rebind;
            self.next_at = 0;
            self.ends_at = now + life;
        }
    }
}

/// False if the message is broken.
fn read_options(message: &[u8], lease: &mut Lease, said: &mut Said) -> bool {
    lease.address = IpAddress::read_v4(message, 16);
    let (mut at, mut names) = (OPTIONS, 0);
    while at + 1 < message.len() && message[at] != 255 {
        if message[at] == 0 {
            at += 1;
            continue;
        }
        let (option, length) = (message[at], message[at + 1] as usize);
        at += 2;
        if at + length > message.len() {
            return false;
        }
        let time = if length == 4 { four(message, at) as u64 * SECOND } else { 0 };
        match option {
            53 if length == 1 => said.kind = message[at],
            1 if length == 4 => said.mask = four(message, at),
            3 if length >= 4 => lease.router = IpAddress::read_v4(message, at),
            54 if length == 4 => lease.server = IpAddress::read_v4(message, at),
            51 => said.life = time,
            58 => said.renew = time,
            59 => said.rebind = time,
            6 => {
                let mut i = 0;
                while i + 4 <= length && names < lease.names.len() {
                    lease.names[names] = IpAddress::read_v4(message, at + i);
                    names += 1;
                    i += 4;
                }
            }
            _ => {}
        }
        at += length;
    }
    lease.bits = said.mask.leading_ones();
    // A router that is us, or that is not a computer, is worse than none.
    let router = lease.router;
    if router == lease.address || !router.wall().is_one_computer() {
        lease.router = IpAddress::NONE;
    }
    true
}

/// One computer's address with a sensible mask, from a server that says who it is.
fn can_be_used(lease: &Lease, mask: u32) -> bool {
    lease.address.wall().is_one_computer()
        && lease.server.wall().is_one_computer()
        && lease.bits > 0
        && lease.bits < 32
        && mask.trailing_zeros() == 32 - lease.bits
}

/// A question fits into a frame, after the headers of Ethernet, IPv4 and UDP.
const _: () = assert!(14 + 28 + LENGTH <= FRAME);
