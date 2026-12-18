//! Which card on the cable has which address: ARP for IPv4 (RFC 826), and neighbour
//! messages for IPv6 (RFC 4861).
//!
//! Anybody on the cable can lie about this. So an answer counts only while we are
//! asking, and nobody can replace an answer that we already have. What somebody says in
//! passing only makes us ask.
//!
//! Strangers can also make us look for computers that do not exist. They only get places
//! that nobody needs, so those that we use ourselves stay.

use crate::address::{IpAddress, Own};
use crate::gate::{same, two};
use crate::packet::{CABLE, Envelope, ICMP_V6, put_two};

/// Computers on the cable that are known at the same time.
const HOSTS: usize = 32;
const SECOND: u64 = 1_000_000;
/// After this long, ask again. Until the answer comes, the old one is used.
const FRESH: u64 = 60 * SECOND;
const TRIES: u32 = 3;
const EVERYBODY: [u8; 6] = [0xff; 6];

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Empty = 0,
    /// Nothing is known yet.
    Wanted = 1,
    Known = 2,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Host {
    address: IpAddress,
    card: [u8; 6],
    stage: Stage,
    /// We need it ourselves. The others are only here because of what a stranger said.
    is_needed: bool,
    asking: bool,
    tries: u32,
    ask_at: u64,
    until: u64,
    used: u64,
}

const EMPTY: Host = Host {
    address: IpAddress::NONE,
    card: [0; 6],
    stage: Stage::Empty,
    is_needed: false,
    asking: false,
    tries: 0,
    ask_at: 0,
    until: 0,
    used: 0,
};

/// All zero is an empty list.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Hosts {
    list: [Host; HOSTS],
}

impl Hosts {
    pub const fn new() -> Hosts {
        Hosts { list: [EMPTY; HOSTS] }
    }

    fn place(&self, address: IpAddress) -> Option<usize> {
        (0..HOSTS).find(|&i| self.list[i].stage != Stage::Empty && self.list[i].address == address)
    }

    /// The card with this address. If it is not known, this starts asking. `for_us` is
    /// false if this is only for the answer to a stranger.
    pub(crate) fn find(&mut self, now: u64, address: IpAddress, for_us: bool) -> Option<[u8; 6]> {
        let Some(at) = self.place(address) else {
            let at = self.least_needed(now, for_us);
            if at == HOSTS {
                return None;
            }
            self.list[at] = Host {
                address,
                stage: Stage::Wanted,
                is_needed: for_us,
                asking: true,
                ask_at: now,
                used: now,
                ..EMPTY
            };
            return None;
        };
        let host = &mut self.list[at];
        host.used = now;
        host.is_needed |= for_us;
        if now >= host.until && !host.asking {
            (host.asking, host.tries, host.ask_at) = (true, 0, now);
        }
        if host.stage == Stage::Known { Some(host.card) } else { None }
    }

    /// An empty place, or the one that is worth least and was not used for the longest
    /// time. Strangers cannot push out those we need, and then this may be `HOSTS`.
    fn least_needed(&self, now: u64, for_us: bool) -> usize {
        let (mut found, mut least, mut oldest) = (HOSTS, u32::MAX, u64::MAX);
        for i in 0..HOSTS {
            let host = &self.list[i];
            if host.stage == Stage::Empty {
                return i;
            }
            let is_certain = host.until == u64::MAX;
            let is_needed = is_certain || (host.is_needed && now.saturating_sub(host.used) < FRESH);
            // For those who do not answer, we ask in vain. The others are in use.
            let worth = is_needed as u32 * (1 + (host.stage == Stage::Known) as u32);
            // A question of a stranger gets its time, or a flood would make us ask for a
            // new one with every frame.
            let is_open = host.stage == Stage::Wanted && now < host.ask_at + SECOND;
            let may_go = for_us || (worth == 0 && !is_open);
            if may_go && (worth < least || (worth == least && host.used < oldest)) {
                (found, least, oldest) = (i, worth, host.used);
            }
        }
        found
    }

    /// Somebody said which card an address belongs to. `asks`: in a question to us, and
    /// not in an answer.
    pub(crate) fn hear(&mut self, now: u64, address: IpAddress, card: &[u8], asks: bool) {
        if card[0] & 1 != 0 || same(card, &[0; 6]) || !address.wall().is_one_computer() {
            return;
        }
        let at = match self.place(address) {
            Some(at) => at,
            None if !asks => return,
            None => {
                let at = self.least_needed(now, false);
                if at == HOSTS {
                    return;
                }
                self.list[at] = Host { address, asking: true, used: now, ..EMPTY };
                at
            }
        };
        let host = &mut self.list[at];
        if host.asking {
            host.card.copy_from_slice(card);
            host.stage = Stage::Known;
            host.asking = false;
            host.until = now + FRESH;
        } else if !same(&host.card, card) {
            (host.asking, host.tries, host.ask_at) = (true, 0, now);
        }
    }

    /// Enters one that is known for certain.
    pub(crate) fn set(&mut self, address: IpAddress, card: &[u8; 6]) {
        let at = self.least_needed(0, true);
        self.list[at] =
            Host { address, card: *card, stage: Stage::Known, until: u64::MAX, ..EMPTY };
    }

    /// One whose card is not known yet, or `NONE`.
    pub(crate) fn wanted(&self) -> IpAddress {
        for host in &self.list {
            if host.stage == Stage::Wanted {
                return host.address;
            }
        }
        IpAddress::NONE
    }

    /// Writes the next question that is due. Returns the frame's length, or 0.
    pub(crate) fn ask(&mut self, now: u64, own: &Own, frame: &mut [u8]) -> usize {
        for i in 0..HOSTS {
            let host = &mut self.list[i];
            if host.stage == Stage::Empty || !host.asking || now < host.ask_at {
                continue;
            }
            if host.tries == TRIES {
                *host = EMPTY;
                continue;
            }
            host.tries += 1;
            host.ask_at = now + SECOND;
            let address = host.address;
            let from = own.source(address);
            if from == IpAddress::NONE {
                continue;
            }
            return if address.is_v4() {
                arp(frame, 1, own.card, from, [&EVERYBODY, &[0; 6]], address)
            } else {
                ask_neighbour(frame, own.card, from, address)
            };
        }
        0
    }
}

/// Writes an ARP message: 1 asks and 2 answers. `to` is the card it goes to, and the
/// one it names.
fn arp(
    frame: &mut [u8],
    kind: u32,
    card: [u8; 6],
    from: IpAddress,
    to: [&[u8; 6]; 2],
    address: IpAddress,
) -> usize {
    frame[..6].copy_from_slice(to[0]);
    frame[6..12].copy_from_slice(&card);
    put_two(frame, 12, 0x0806);
    put_two(frame, 14, 1);
    put_two(frame, 16, 0x0800);
    put_two(frame, 18, 0x0604);
    put_two(frame, 20, kind);
    frame[22..28].copy_from_slice(&card);
    frame[28..32].copy_from_slice(&from.v4_bytes());
    frame[32..38].copy_from_slice(to[1]);
    frame[38..42].copy_from_slice(&address.v4_bytes());
    CABLE + 28
}

/// Reads an ARP message that the gate has let in, so it is complete and for us. Writes
/// the answer if it needs one, and returns its length or 0.
pub(crate) fn hear_arp(
    hosts: &mut Hosts,
    now: u64,
    own: &Own,
    heard: &[u8],
    frame: &mut [u8],
) -> usize {
    if heard.len() < CABLE + 28 {
        return 0;
    }
    let asks = two(heard, 20) == 1;
    let (other, ours) = (IpAddress::read_v4(heard, 28), IpAddress::read_v4(heard, 38));
    hosts.hear(now, other, &heard[22..28], asks);
    if !asks || !own.has(ours) {
        return 0;
    }
    let mut card = [0; 6];
    card.copy_from_slice(&heard[22..28]);
    arp(frame, 2, own.card, ours, [&card, &card], other)
}

/// "Who has this IPv6 address?", to the few computers whose address ends like it.
fn ask_neighbour(frame: &mut [u8], card: [u8; 6], from: IpAddress, address: IpAddress) -> usize {
    let mut group = [0xff, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, 0, 0, 0];
    group[13..].copy_from_slice(&address.v6_bytes()[13..]);
    let to = IpAddress::read_v6(&group, 0);
    let to_card = [0x33, 0x33, 0xff, group[13], group[14], group[15]];
    neighbour(frame, 135, 0, Envelope { from_card: card, to_card, from, to }, address)
}

fn neighbour(
    frame: &mut [u8],
    kind: u8,
    flags: u8,
    envelope: Envelope,
    subject: IpAddress,
) -> usize {
    let start = envelope.start();
    for byte in &mut frame[start..start + 8] {
        *byte = 0;
    }
    frame[start] = kind;
    frame[start + 4] = flags;
    frame[start + 8..start + 24].copy_from_slice(&subject.v6_bytes());
    // The card: 1 for the sender's, 2 for the subject's. Here they are always the same.
    frame[start + 24] = if kind == 135 { 1 } else { 2 };
    frame[start + 25] = 1;
    frame[start + 26..start + 32].copy_from_slice(&envelope.from_card);
    envelope.seal(frame, ICMP_V6, 32, 2)
}

/// Reads a neighbour message. The gate has made sure that it comes from this cable.
/// `setup.rs` deals with those about addresses that are still being tested. Writes the
/// answer if it needs one, and returns its length or 0.
pub(crate) fn hear_neighbour(
    hosts: &mut Hosts,
    now: u64,
    own: &Own,
    heard: &[u8],
    at: usize,
    end: usize,
    frame: &mut [u8],
) -> usize {
    if end < at + 24 || at < CABLE + 40 {
        return 0;
    }
    let asks = heard[at] == 135;
    let from = IpAddress::read_v6(heard, CABLE + 8);
    let subject = IpAddress::read_v6(heard, at + 8);
    // The option that names the card.
    let mut card = [0; 6];
    let mut option = at + 24;
    while option + 8 <= end && heard[option + 1] != 0 {
        if heard[option] == if asks { 1 } else { 2 } {
            card.copy_from_slice(&heard[option + 2..option + 8]);
        }
        option += heard[option + 1] as usize * 8;
    }
    if !asks {
        hosts.hear(now, subject, &card, false);
        return 0;
    }
    if from.is_none() || !own.has(subject) {
        return 0;
    }
    hosts.hear(now, from, &card, true);
    if same(&card, &[0; 6]) {
        card.copy_from_slice(&heard[6..12]);
    }
    // "I have it, you asked, and forget what you knew before."
    let envelope = Envelope { from_card: own.card, to_card: card, from: subject, to: from };
    neighbour(frame, 136, 0x60, envelope, subject)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HIM: IpAddress = IpAddress::v4(10, 0, 0, 2);
    const CARD: [u8; 6] = [2, 0, 0, 0, 0, 2];
    const LIAR: [u8; 6] = [2, 0, 0, 0, 0, 66];

    fn own() -> Own {
        let mut own = Own::new([2, 0, 0, 0, 0, 1]);
        let address = IpAddress::v4(10, 0, 0, 1);
        own.add(crate::address::Cidr { address, bits: 24, retiring: false });
        own
    }

    #[test]
    fn only_answers_to_our_questions_count() {
        let (mut hosts, own, mut frame) = (Hosts::new(), own(), [0; 100]);
        hosts.hear(5, HIM, &LIAR, false);
        assert_eq!(hosts.find(10, HIM, true), None);
        assert_eq!(hosts.ask(10, &own, &mut frame), 42);
        assert_eq!(hosts.ask(10, &own, &mut frame), 0);
        hosts.hear(20, HIM, &CARD, false);
        assert_eq!(hosts.find(30, HIM, true), Some(CARD));
        // A liar only makes us ask, and while we wait, the old answer stays.
        hosts.hear(40, HIM, &LIAR, true);
        assert_eq!(hosts.find(50, HIM, true), Some(CARD));
        assert_eq!(hosts.ask(50, &own, &mut frame), 42);
        hosts.hear(60, HIM, &CARD, false);
        hosts.hear(70, HIM, &LIAR, false);
        assert_eq!(hosts.find(80, HIM, true), Some(CARD));
    }

    #[test]
    fn who_does_not_answer_is_forgotten() {
        let (mut hosts, own, mut frame) = (Hosts::new(), own(), [0; 100]);
        hosts.find(0, HIM, true);
        let asked = (0..10).filter(|i| hosts.ask(i * SECOND, &own, &mut frame) > 0).count();
        assert_eq!(asked, 3);
        assert!(hosts.place(HIM).is_none());
        hosts.find(0, HIM, true);
        hosts.hear(0, HIM, &CARD, false);
        // After a minute it is asked again, and used until that fails.
        assert_eq!(hosts.find(FRESH, HIM, true), Some(CARD));
        for i in 0..4 {
            assert_eq!(hosts.find(FRESH + i * SECOND, HIM, true), Some(CARD));
            hosts.ask(FRESH + i * SECOND, &own, &mut frame);
        }
        assert!(hosts.place(HIM).is_none());
    }

    #[test]
    fn strangers_cannot_push_out_those_we_need() {
        let mut hosts = Hosts::new();
        hosts.find(0, HIM, true);
        hosts.hear(0, HIM, &CARD, false);
        for i in 0..1000 {
            hosts.hear(1, IpAddress::v4(10, 1, (i / 256) as u8, i as u8), &LIAR, true);
        }
        assert_eq!(hosts.find(2, HIM, true), Some(CARD));
        // But we can push out them.
        for i in 0..20 {
            hosts.find(3, IpAddress::v4(10, 2, 0, i), true);
        }
        assert_eq!(hosts.find(4, HIM, true), Some(CARD));
    }
}
