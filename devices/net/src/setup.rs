//! Getting IPv6 addresses without asking a server.
//!
//! The router says which network this is, and the computer makes up the rest of the
//! address itself, after checking that nobody else uses it. RFC 4862 describes this,
//! RFC 4861 the messages, RFC 8106 the part about name servers, and RFC 8981 why the
//! made-up part is random: a fixed one would let websites follow a computer around.
//!
//! An address has two ends (RFC 4862 section 5.5.4). After the first one, new connections
//! use a newer address if there is one. After the second one, it is gone.

use crate::gate::{same, two};
use crate::packet::four;

pub(crate) type Address = [u8; 16];

const NONE: Address = [0; 16];
const ALL_NODES: Address = [0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
const ALL_ROUTERS: Address = [0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2];

const ASK_ROUTER: u8 = 133;
const ROUTER: u8 = 134;
const ASK_NEIGHBOUR: u8 = 135;
const NEIGHBOUR: u8 = 136;

/// The first place is for the address that only works on this cable.
pub(crate) const PLACES: usize = 3;
/// The frame header and the IPv6 header.
const START: usize = 14 + 40;

const SECOND: u64 = 1_000_000;
/// How long somebody has to say that an address is taken.
const TEST_US: u64 = SECOND;
/// If three made-up addresses are all taken, something is wrong with this network.
const TRIES: u32 = 3;
const ASK_TIMES: u32 = 3;
const ASK_EVERY_US: u64 = 4 * SECOND;
/// Nobody may shorten the life of an address below this with one false message.
const TWO_HOURS_US: u64 = 7200 * SECOND;
const FOR_EVER: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Stage {
    Empty = 0,
    /// Waiting to ask, or to hear, whether somebody else has it.
    New = 1,
    Asked = 2,
    Ready = 3,
    /// Every address we tried was taken.
    Taken = 4,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Place {
    pub address: Address,
    pub stage: Stage,
    /// Others on this network can be reached without the router.
    pub on_link: bool,
    /// Only for conversations that have already begun. The router wants to change it.
    pub retiring: bool,
    asked_at: u64,
    valid_until: u64,
    /// After this time, it is retiring.
    preferred_until: u64,
    tries: u32,
}

const EMPTY: Place = Place {
    address: NONE,
    stage: Stage::Empty,
    on_link: false,
    retiring: false,
    asked_at: 0,
    valid_until: 0,
    preferred_until: 0,
    tries: 0,
};

#[repr(C)]
pub(crate) struct Setup {
    card: [u8; 6],
    secret: u64,
    made: u64,
    pub places: [Place; PLACES],
    pub router: Address,
    router_until: u64,
    pub names: [Address; 2],
    names_until: u64,
    asked: u32,
    ask_at: u64,
    heard_router: bool,
    /// The place somebody asked about while testing it for themselves, or `PLACES`.
    defend: usize,
    /// Something below changed, so TCP/IP and the firewall must be told.
    pub changed: bool,
}

impl Setup {
    pub const fn new() -> Setup {
        Setup {
            card: [0; 6],
            secret: 0,
            made: 0,
            places: [EMPTY; PLACES],
            router: NONE,
            router_until: 0,
            names: [NONE; 2],
            names_until: 0,
            asked: 0,
            ask_at: 0,
            heard_router: false,
            defend: PLACES,
            changed: true,
        }
    }

    /// Begins on a new network. `secret` is used for nothing else.
    pub fn start(&mut self, card: [u8; 6], secret: u64) {
        let made = self.made;
        *self = Setup { card, secret, made, ..Setup::new() };
        self.places[0].on_link = true;
        self.places[0].valid_until = FOR_EVER;
        self.places[0].preferred_until = FOR_EVER;
        self.places[0].address[0] = 0xfe;
        self.places[0].address[1] = 0x80;
        self.make_up(0);
    }

    /// Fills in the second half of an address, different each time.
    fn make_up(&mut self, at: usize) {
        self.made += 1;
        let mut z = self.secret.wrapping_add(self.made.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let random = (z ^ (z >> 31)).to_be_bytes();
        self.places[at].address[8..].copy_from_slice(&random);
        self.places[at].stage = Stage::New;
        self.changed = true;
    }

    /// Reads a frame that the firewall let in. Most are not for us.
    pub fn look(&mut self, now: u64, frame: &[u8]) {
        if frame.len() < START + 16 || two(frame, 12) != 0x86dd || frame[14 + 6] != 58 {
            return;
        }
        let (kind, hops) = (frame[START], frame[14 + 7]);
        // Routers lower this number, so 255 proves that it comes from this cable.
        if hops != 255 {
            return;
        }
        match kind {
            ROUTER => self.hear_router(now, frame),
            ASK_NEIGHBOUR | NEIGHBOUR if frame.len() >= START + 24 => {
                for at in 0..PLACES {
                    if same(&self.places[at].address, &frame[START + 8..START + 24]) {
                        let testing = same(&frame[14 + 8..14 + 24], &NONE);
                        self.hear_about(at, kind, testing);
                    }
                }
            }
            _ => {}
        }
    }

    /// Somebody mentioned our address `at`. `testing`: they want to use it too.
    fn hear_about(&mut self, at: usize, kind: u8, testing: bool) {
        let claimed = kind == NEIGHBOUR || testing;
        match self.places[at].stage {
            Stage::New | Stage::Asked if claimed => {
                self.places[at].tries += 1;
                if self.places[at].tries < TRIES {
                    self.make_up(at);
                } else {
                    self.places[at].stage = Stage::Taken;
                    self.changed = true;
                }
            }
            Stage::Ready if testing => self.defend = at,
            _ => {}
        }
    }

    fn hear_router(&mut self, now: u64, frame: &[u8]) {
        // Routers always use their address for this cable.
        if frame[14 + 8] != 0xfe || frame[14 + 9] >> 6 != 2 {
            return;
        }
        self.heard_router = true;
        let mut from = NONE;
        from.copy_from_slice(&frame[14 + 8..14 + 24]);
        let seconds = two(frame, START + 6) as u64;
        // Stay with the first router as long as it is there.
        if same(&from, &self.router) || self.router_until <= now {
            self.changed |= !same(&from, &self.router) || seconds == 0;
            self.router = if seconds == 0 { NONE } else { from };
            self.router_until = now + seconds * SECOND;
        }
        let mut at = START + 16;
        while at + 8 <= frame.len() {
            let length = frame[at + 1] as usize * 8;
            if length == 0 || at + length > frame.len() {
                return;
            }
            let option = &frame[at..at + length];
            match option[0] {
                3 if length == 32 => self.hear_network(now, option),
                25 if length >= 24 => self.hear_names(now, option),
                _ => {}
            }
            at += length;
        }
    }

    fn hear_network(&mut self, now: u64, option: &[u8]) {
        let (bits, flags) = (option[2], option[3]);
        let (valid, preferred) = (four(option, 4), four(option, 8));
        let prefix = &option[16..24];
        // We may make up half an address, if the router says so. A network that only
        // works on one cable is not for a router to announce.
        let local = prefix[0] == 0xfe && prefix[1] >> 6 == 2;
        let group = prefix[0] == 0xff;
        if flags & 0x40 == 0 || bits != 64 || preferred > valid || local || group {
            return;
        }
        let end = |time: u32| if time == u32::MAX { FOR_EVER } else { now + time as u64 * SECOND };
        let (until, preferred_until) = (end(valid), end(preferred));
        let mut free = PLACES;
        for at in 1..PLACES {
            let place = &mut self.places[at];
            if place.stage == Stage::Empty {
                free = at;
            } else if same(&place.address[..8], prefix) {
                // This may always be shortened, because the address still works then.
                place.preferred_until = preferred_until;
                let left = place.valid_until.saturating_sub(now);
                if until - now > TWO_HOURS_US || until > place.valid_until {
                    place.valid_until = until;
                } else if left > TWO_HOURS_US {
                    place.valid_until = now + TWO_HOURS_US;
                }
                return;
            }
        }
        if free < PLACES && valid > 0 {
            self.places[free] =
                Place { valid_until: until, preferred_until, on_link: flags & 0x80 != 0, ..EMPTY };
            self.places[free].address[..8].copy_from_slice(prefix);
            self.make_up(free);
        }
    }

    fn hear_names(&mut self, now: u64, option: &[u8]) {
        let seconds = four(option, 4) as u64;
        let mut names = [NONE; 2];
        if seconds > 0 {
            for (i, name) in names.iter_mut().enumerate() {
                let at = 8 + i * 16;
                // Neither "nobody" nor a group can answer questions.
                if at + 16 <= option.len() && option[at] != 0xff && option[at] != 0 {
                    name.copy_from_slice(&option[at..at + 16]);
                }
            }
        }
        self.changed |= !same(&names[0], &self.names[0]) || !same(&names[1], &self.names[1]);
        self.names = names;
        self.names_until = now + seconds * SECOND;
    }

    /// Writes the next message that is due to `frame`. Returns its length, or 0.
    pub fn next(&mut self, now: u64, frame: &mut [u8]) -> usize {
        if self.defend < PLACES {
            let place = self.places[self.defend];
            self.defend = PLACES;
            if place.stage == Stage::Ready {
                return self.claim(frame, &place.address);
            }
        }
        for at in 0..PLACES {
            let place = &mut self.places[at];
            if place.stage == Stage::New {
                place.stage = Stage::Asked;
                place.asked_at = now;
                let address = place.address;
                return self.ask_about(frame, &address);
            }
            if place.stage == Stage::Asked && now.saturating_sub(place.asked_at) >= TEST_US {
                place.stage = Stage::Ready;
                place.tries = 0;
                self.changed = true;
            }
        }
        let wants_router = !self.heard_router && self.asked < ASK_TIMES;
        if wants_router && self.places[0].stage == Stage::Ready && now >= self.ask_at {
            self.asked += 1;
            self.ask_at = now + ASK_EVERY_US;
            let mut body = [0; 8 + 8];
            body[0] = ASK_ROUTER;
            self.add_card(&mut body[8..], 1);
            return self.wrap(frame, &self.places[0].address, &ALL_ROUTERS, &mut body);
        }
        0
    }

    /// Lets go of addresses and routers whose time is over.
    pub fn end_old(&mut self, now: u64) {
        for place in &mut self.places[1..] {
            if place.stage != Stage::Empty && place.valid_until <= now {
                *place = EMPTY;
                self.changed = true;
            }
            let retiring = place.stage != Stage::Empty && place.preferred_until <= now;
            if place.retiring != retiring {
                place.retiring = retiring;
                self.changed = true;
            }
        }
        if self.router_until <= now && !same(&self.router, &NONE) {
            self.router = NONE;
            // It may have been replaced, so ask again.
            self.heard_router = false;
            self.asked = 0;
            self.ask_at = now;
            self.changed = true;
        }
        if self.names_until <= now && !same(&self.names[0], &NONE) {
            self.names = [NONE; 2];
            self.changed = true;
        }
    }

    /// "Does anybody have this address?", from nobody, because it is not ours yet.
    fn ask_about(&self, frame: &mut [u8], address: &Address) -> usize {
        let mut body = [0; 8 + 16];
        body[0] = ASK_NEIGHBOUR;
        body[8..].copy_from_slice(address);
        // Only computers whose address ends the same listen to this group.
        let mut group = [0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, 0, 0, 0];
        group[13..].copy_from_slice(&address[13..]);
        self.wrap(frame, &NONE, &group, &mut body)
    }

    /// "This address is mine", to everyone.
    fn claim(&self, frame: &mut [u8], address: &Address) -> usize {
        let mut body = [0; 8 + 16 + 8];
        body[0] = NEIGHBOUR;
        body[4] = 0x20;
        body[8..24].copy_from_slice(address);
        self.add_card(&mut body[24..], 2);
        self.wrap(frame, address, &ALL_NODES, &mut body)
    }

    /// Adds "and I am here on the cable": 1 for the sender, 2 for the subject.
    fn add_card(&self, option: &mut [u8], kind: u8) {
        option[0] = kind;
        option[1] = 1;
        option[2..8].copy_from_slice(&self.card);
    }

    /// Puts both headers in front and fills in the checksum.
    fn wrap(&self, frame: &mut [u8], from: &Address, to: &Address, body: &mut [u8]) -> usize {
        let length = body.len();
        if frame.len() < START + length {
            return 0;
        }
        // The GPU compiler cannot do `fill` yet.
        for byte in &mut frame[..START] {
            *byte = 0;
        }
        // All our messages go to a group, and its address on the cable follows from it.
        frame[0] = 0x33;
        frame[1] = 0x33;
        frame[2..6].copy_from_slice(&to[12..]);
        frame[6..12].copy_from_slice(&self.card);
        frame[12] = 0x86;
        frame[13] = 0xdd;
        frame[14] = 0x60;
        frame[18] = (length >> 8) as u8;
        frame[19] = length as u8;
        frame[20] = 58;
        frame[21] = 255;
        frame[22..38].copy_from_slice(from);
        frame[38..54].copy_from_slice(to);
        let mut sum = 58 + length as u32;
        for part in [from.as_slice(), to.as_slice(), &*body] {
            let mut i = 0;
            while i + 1 < part.len() {
                sum += two(part, i);
                i += 2;
            }
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        let sum = !sum as u16;
        body[2] = (sum >> 8) as u8;
        body[3] = sum as u8;
        frame[START..START + length].copy_from_slice(body);
        START + length
    }
}
