//! The whole network on pretend cards: with the pretend router, with a second PC behind
//! a bad cable, and with frames and answers that were changed on purpose.

use chos_abi::capability::{Capability, Handle as Key, Issuer, Rights};
use chos_firewall::{Access, Action, Direction, Firewall, Outgoing, Program, Protocol, Rule};

use super::pretend::{ADDRESS, KINDS, Kind, Pretend, Random, Trouble};
use super::router;
use crate::gate::{Gate, two};
use crate::network::{ANSWERS, Error, IpAddress, Names, Network, Ping, Secrets};

const MANAGER: Program = Program(9);
pub const TESTER: Program = Program(20);
pub const NAUGHTY: Program = Program(21);
pub const OPEN: u16 = 7000;

pub const SECOND: u64 = 1_000_000;
const MOST_WORK: u64 = 400_000;

fn zero_firewall() -> Box<Firewall> {
    // SAFETY: the firewall's own description says that all zero is a valid one.
    unsafe { Box::new_zeroed().assume_init() }
}

/// Lets programs out and pings in, and everybody to `TESTER`'s port. Nobody else.
pub fn firewall() -> Box<Firewall> {
    let mut wall = zero_firewall();
    let issuer = Issuer { machine: 0, boot: 1 };
    let rights = Rights::READ.or(Rights::WRITE);
    let capability = Capability { issuer, object: 1, start: 0, length: 1, generation: 1, rights };
    let handle = Key { index: 1, generation: 1 };
    let access = Access { caller: MANAGER, handle, capability: &capability };
    wall.start(issuer, 1, MANAGER, [3, 4]);
    let visitors = Rule {
        program: TESTER,
        protocol: Protocol::Tcp,
        first_port: OPEN,
        last_port: OPEN,
        ..Rule::new(Action::Allow, Direction::Incoming)
    };
    let pings = Rule { protocol: Protocol::Icmp, ..Rule::new(Action::Allow, Direction::Incoming) };
    let naughty = Rule { program: NAUGHTY, ..Rule::new(Action::Block, Direction::Outgoing) };
    for rule in [visitors, pings, naughty] {
        wall.add_rule(0, &access, &rule, 0).expect("a rule");
    }
    wall.set_outgoing(&access, Outgoing::Allow).expect("a setting");
    wall
}

pub struct Pc {
    pub net: Box<Network>,
    pub bus: Pretend,
    pub wall: Box<Firewall>,
}

impl Pc {
    pub fn new(kind: Kind, last: u8, wall: Box<Firewall>) -> Pc {
        let mut bus = Pretend::new(kind);
        bus.address[5] = last;
        bus.tick = 1;
        let seed = last as u64 * 1000;
        let secrets = Secrets([seed + 1, seed + 2, seed + 3, seed + 4]);
        // SAFETY: the network's own description says that all zero is a valid one.
        let mut net: Box<Network> = unsafe { Box::new_zeroed().assume_init() };
        net.start(bus.card(), secrets);
        Pc { net, bus, wall }
    }

    pub fn end(&mut self, program: Program) {
        self.net.program_ended(program, &mut self.wall);
    }

    /// One call, and some time passes. Returns what was sent.
    pub fn step(&mut self, us: u64) -> Vec<Vec<u8>> {
        let before = self.bus.operations;
        self.bus.now += us;
        self.net.poll(&mut self.bus, &mut self.wall);
        assert!(self.bus.operations - before < MOST_WORK, "too much work in one call");
        assert!(self.bus.mistakes.is_empty(), "{:?}", self.bus.mistakes);
        std::mem::take(&mut self.bus.sent)
    }

    /// Keeps going with the router on the cable until `done`.
    pub fn with_router(
        &mut self,
        seconds: u64,
        mut done: impl FnMut(&mut Network) -> bool,
    ) -> bool {
        let end = self.bus.now + seconds * SECOND;
        while self.bus.now < end {
            for frame in self.step(1000) {
                router::learn(&frame);
                self.bus.inbox.extend(router::answer(&frame));
            }
            if done(&mut self.net) {
                return true;
            }
        }
        false
    }

    pub fn join(&mut self) {
        let joined =
            self.with_router(20, |net| net.lease().is_some() && net.addresses().len() >= 3);
        let state = (self.net.card.state(), self.net.lease(), self.net.addresses());
        assert!(joined, "only got {state:?}");
    }
}

#[test]
fn addresses_names_pings_and_the_time() {
    for kind in KINDS {
        let mut pc = Pc::new(kind, 0x0b, firewall());
        pc.join();
        for to in [IpAddress::v4(10, 77, 0, 1), IpAddress::v6(0xfd77, 0, 0, 0, 0, 0, 0, 1)] {
            pc.net.ping(TESTER, to).unwrap();
            assert_eq!(pc.net.ping(TESTER, to), Err(Error::Busy));
            assert_eq!(pc.net.ping_result(NAUGHTY), Err(Error::NotYours));
            pc.with_router(5, |net| net.ping_result(TESTER) != Ok(Ping::Waiting));
            assert!(matches!(pc.net.ping_result(TESTER), Ok(Ping::Answer(_))));
        }
        let mut found = [IpAddress::v4(0, 0, 0, 0); ANSWERS];
        for (name, v6, expected) in [
            ("server.chos.test", false, Names::Found(1)),
            ("server.chos.test", true, Names::Found(1)),
            ("nobody.chos.test", false, Names::NotFound),
        ] {
            let handle = pc.net.look_up(TESTER, name.as_bytes(), v6).unwrap();
            let mut result = Names::Waiting;
            pc.with_router(12, |net| {
                result = net.names(TESTER, handle, &mut found).unwrap();
                result != Names::Waiting
            });
            assert_eq!(result, expected, "{name}");
            // A handle works once.
            assert_eq!(pc.net.names(TESTER, handle, &mut found), Err(Error::NotYours));
        }
        pc.net.ask_time(IpAddress::v4(10, 77, 0, 1)).unwrap();
        assert!(pc.with_router(7, |net| !net.is_asking_time()));
        let time = pc.net.time(pc.bus.now).expect("the time");
        assert!(time.abs_diff(2_000_000_000 * SECOND) < SECOND);
    }
}

#[test]
fn after_a_pulled_cable_everything_starts_again() {
    let mut pc = Pc::new(Kind::I82574, 0x0c, firewall());
    pc.join();
    pc.bus.trouble = Trouble::NoCable;
    pc.with_router(4, |_| false);
    assert!(pc.net.lease().is_none() && pc.net.addresses().is_empty());
    assert_eq!(pc.net.connect(TESTER, IpAddress::v4(1, 1, 1, 1), 80), Err(Error::NoNetwork));
    pc.bus.trouble = Trouble::None;
    pc.join();
}

/// Nobody may wait for ever for a network that is gone.
#[test]
fn without_a_cable_everything_that_waits_gets_an_answer() {
    for trouble in [Trouble::NoCable, Trouble::Gone] {
        let mut pc = Pc::new(Kind::Virtio, 0x0c, firewall());
        pc.join();
        let to = IpAddress::v4(10, 77, 0, 1);
        let tcp = pc.net.connect(TESTER, to, 80).unwrap();
        let listener = pc.net.listen(TESTER, OPEN).unwrap();
        pc.bus.trouble = trouble;
        pc.net.ping(TESTER, to).unwrap();
        pc.net.ask_time(to).unwrap();
        let name = pc.net.look_up(TESTER, b"server.chos.test", false).unwrap();
        for _ in 0..10_000 {
            pc.step(1000);
        }
        assert_eq!(pc.net.ping_result(TESTER), Ok(Ping::NoAnswer));
        assert!(!pc.net.is_asking_time());
        let mut found = [IpAddress::v4(0, 0, 0, 0); ANSWERS];
        assert_eq!(pc.net.names(TESTER, name, &mut found), Ok(Names::NotFound));
        assert_eq!(pc.net.names(TESTER, name, &mut found), Err(Error::NotYours));
        assert_eq!(pc.net.receive(TESTER, tcp, &mut [0; 4]), Err(Error::Closed));
        // New ones fail at once, and whoever waits for visitors can go on waiting.
        assert_eq!(pc.net.look_up(TESTER, b"a.test", false), Err(Error::NoNetwork));
        assert_eq!(pc.net.receive(TESTER, listener, &mut [0; 4]), Ok(0));
        pc.net.forget(TESTER, tcp).unwrap();
        pc.with_router(1, |_| false);
        assert!(pc.net.connection(0).is_none());
    }
}

/// One visitor who knocks and then says nothing must not close the door for the others.
#[test]
fn a_silent_visitor_does_not_end_listening() {
    let mut pair = Pair::new();
    let server = pair.pcs[1].net.listen(TESTER, OPEN).unwrap();
    let to = IpAddress::v4(10, 77, 0, 11);
    pair.pcs[0].net.connect(TESTER, to, OPEN).unwrap();
    // Only the first message and what it takes to send it get through.
    let mut knocked = false;
    while !knocked {
        pair.step(|_, frame, arriving| {
            knocked |= frame.len() > 47 && frame[23] == 6 && frame[47] & 2 != 0;
            arriving.push(frame);
        });
    }
    for _ in 0..45_000 {
        pair.pcs[1].step(1000);
        assert_eq!(pair.pcs[1].net.receive(TESTER, server, &mut [0; 4]), Ok(0));
    }
    pair.pcs[0].end(TESTER);
    let client = pair.pcs[0].net.connect(TESTER, to, OPEN).unwrap();
    let mut got = [0; 4];
    for _ in 0..50_000 {
        pair.step(|_, frame, arriving| arriving.push(frame));
        let _ = pair.pcs[0].net.send(TESTER, client, b"good");
        if pair.pcs[1].net.receive(TESTER, server, &mut got) == Ok(4) {
            return;
        }
    }
    panic!("the next visitor did not get in");
}

#[test]
fn a_firewall_that_is_not_set_up_lets_nothing_through() {
    let mut pc = Pc::new(Kind::Virtio, 0x0d, zero_firewall());
    let mut other = Pc::new(Kind::Virtio, 0x0e, firewall());
    for _ in 0..30_000 {
        // It hears everything that a working PC and the router say.
        for frame in other.step(1000) {
            let answers = router::answer(&frame);
            pc.bus.inbox.extend(answers.iter().cloned());
            pc.bus.inbox.push_back(frame);
            other.bus.inbox.extend(answers);
        }
        assert!(pc.step(1000).is_empty(), "something got out");
    }
    assert!(pc.net.lease().is_none());
    assert_eq!(pc.net.gate.counts(Direction::Incoming).0, 0);
    assert!(pc.net.gate.counts(Direction::Incoming).1 > 3);
    assert_eq!(pc.net.gate.counts(Direction::Outgoing).0, 0);
    assert!(pc.net.gate.counts(Direction::Outgoing).1 > 0);
}

#[test]
fn programs_cannot_touch_what_belongs_to_others() {
    let mut pc = Pc::new(Kind::Virtio, 0x0f, firewall());
    pc.join();
    let to = IpAddress::v4(10, 77, 0, 1);
    let tcp = pc.net.connect(TESTER, to, 80).unwrap();
    let udp = pc.net.open_port(TESTER, 5000).unwrap();
    assert_eq!(pc.net.send(NAUGHTY, tcp, b"x"), Err(Error::NotYours));
    assert_eq!(pc.net.receive(NAUGHTY, tcp, &mut [0; 4]), Err(Error::NotYours));
    assert_eq!(pc.net.close(NAUGHTY, tcp), Err(Error::NotYours));
    assert_eq!(pc.net.send_to(NAUGHTY, udp, to, 1, b"x"), Err(Error::NotYours));
    assert_eq!(pc.net.open_port(NAUGHTY, 5000), Err(Error::PortTaken));
    assert_eq!(pc.net.open_port(NAUGHTY, 68), Err(Error::PortTaken));
    let listener = pc.net.listen(TESTER, OPEN).unwrap();
    assert_eq!(pc.net.listen(NAUGHTY, OPEN), Err(Error::PortTaken));
    assert!(pc.net.listen(TESTER, OPEN).is_ok());
    assert_eq!(pc.net.connect(Program::NONE, to, 80), Err(Error::BadAddress));
    for bad in [[0, 0, 0, 0], [255; 4], [127, 0, 0, 1], [224, 0, 0, 1], [10, 77, 0, 15]] {
        let bad = IpAddress::v4(bad[0], bad[1], bad[2], bad[3]);
        assert_eq!(pc.net.connect(TESTER, bad, 80), Err(Error::BadAddress), "{bad}");
    }
    pc.end(TESTER);
    assert_eq!(pc.net.receive(TESTER, listener, &mut [0; 4]), Err(Error::NotYours));
    assert!(pc.net.listen(NAUGHTY, OPEN).is_ok());
    assert!(pc.net.open_port(NAUGHTY, 5000).is_ok());
    // A rule stops this one, and it is told so.
    let blocked = pc.net.connect(NAUGHTY, to, 80).unwrap();
    pc.with_router(3, |net| net.send(NAUGHTY, blocked, b"x").is_err());
    assert_eq!(pc.net.send(NAUGHTY, blocked, b"x"), Err(Error::Blocked));
    // All places can be used, then no more, and they all come back.
    pc.end(NAUGHTY);
    for _ in 0..3 {
        let handles: Vec<_> = std::iter::from_fn(|| pc.net.connect(TESTER, to, 80).ok()).collect();
        assert_eq!(handles.len(), crate::network::CONNECTIONS);
        assert_eq!(pc.net.connect(TESTER, to, 80), Err(Error::TooMany));
        for handle in handles {
            pc.net.forget(TESTER, handle).unwrap();
        }
        pc.with_router(1, |_| false);
    }
}

/// Two PCs, the router, and a cable that does what `carry` says with every frame.
pub struct Pair {
    pub pcs: [Pc; 2],
    random: Random,
}

impl Pair {
    /// Before either has an address.
    pub fn unjoined() -> Pair {
        let pcs = [(Kind::I82576, 0x0a), (Kind::Virtio, 0x0b)];
        Pair { pcs: pcs.map(|(kind, last)| Pc::new(kind, last, firewall())), random: Random(8) }
    }

    pub fn new() -> Pair {
        let mut pair = Pair::unjoined();
        pair.pcs.iter_mut().for_each(Pc::join);
        pair
    }

    pub fn step(&mut self, mut carry: impl FnMut(&mut Random, Vec<u8>, &mut Vec<Vec<u8>>)) {
        for from in 0..2 {
            let mut arriving = Vec::new();
            for frame in self.pcs[from].step(200) {
                let mut back = Vec::new();
                for answer in router::answer(&frame) {
                    carry(&mut self.random, answer, &mut back);
                }
                self.pcs[from].bus.inbox.extend(back);
                carry(&mut self.random, frame, &mut arriving);
            }
            self.pcs[1 - from].bus.inbox.extend(arriving);
        }
    }
}

#[test]
fn a_bad_cable_changes_nothing_that_arrives() {
    const LENGTH: usize = 400_000;
    let mut pair = Pair::new();
    let mut random = Random(9);
    let sent: Vec<u8> = (0..LENGTH).map(|_| random.next() as u8).collect();
    let server = pair.pcs[1].net.listen(TESTER, OPEN).unwrap();
    let to = IpAddress::v4(10, 77, 0, 11);
    let client = pair.pcs[0].net.connect(TESTER, to, OPEN).unwrap();
    let mut progress = [(0, Vec::<u8>::new()), (0, Vec::new())];
    let mut late: Vec<Vec<u8>> = Vec::new();
    let mut steps = 0;
    while progress.iter().any(|(_, received)| received.len() < LENGTH) {
        for (pc, (handle, (done, received))) in
            pair.pcs.iter_mut().zip([client, server].into_iter().zip(&mut progress))
        {
            *done += pc.net.send(TESTER, handle, &sent[*done..]).unwrap();
            let mut room = [0; 5000];
            let count = pc.net.receive(TESTER, handle, &mut room).unwrap();
            received.extend(&room[..count]);
        }
        pair.step(|random, frame, arriving| match random.below(100) {
            0 => {}
            1 => late.push(frame),
            2 => arriving.extend([frame.clone(), frame]),
            3 => {
                let mut bad = frame.clone();
                bad[random.below(frame.len() as u64) as usize] ^= 1 << random.below(8);
                arriving.extend([bad, frame]);
            }
            _ => {
                arriving.push(frame);
                // These are for the other PC too, or they are ignored there.
                arriving.append(&mut late);
            }
        });
        steps += 1;
        assert!(steps < 2_000_000, "it never ended");
    }
    assert!(progress.iter().all(|(_, received)| *received == sent));
}

/// Makes the checksums right again, so that a changed frame gets past the first check.
pub fn repair(frame: &mut [u8]) {
    let sum = |parts: &[&[u8]]| {
        let pairs = parts.iter().flat_map(|part| part.chunks(2));
        let mut sum: u32 = pairs.map(|p| (p[0] as u32) << 8 | *p.get(1).unwrap_or(&0) as u32).sum();
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        (!sum as u16).to_be_bytes()
    };
    if frame.len() < 60 {
        return;
    }
    let packet = &mut frame[14..];
    let (kind, addresses, start, end) = match packet[0] >> 4 {
        4 => {
            let start = (packet[0] & 15) as usize * 4;
            if !(20..=packet.len()).contains(&start) {
                return;
            }
            packet[10..12].fill(0);
            let check = sum(&[&packet[..start]]);
            packet[10..12].copy_from_slice(&check);
            (packet[9], 12..20, start, two(packet, 2) as usize)
        }
        6 => (packet[6], 8..40, 40, 40 + two(packet, 4) as usize),
        _ => return,
    };
    let at = match kind {
        6 => 16,
        17 => 6,
        1 | 58 => 2,
        _ => return,
    };
    if start + at + 2 > end || end > packet.len() {
        return;
    }
    packet[start + at..start + at + 2].fill(0);
    let length = ((end - start) as u16).to_be_bytes();
    let body = &packet[start..end];
    let check = if kind == 1 {
        sum(&[body])
    } else {
        sum(&[&packet[addresses], &[0, kind], &length, body])
    };
    packet[start + at..start + at + 2].copy_from_slice(&check);
}

#[test]
fn changed_frames_do_no_harm() {
    let mut pair = Pair::new();
    let mut changed = 0;
    let (mut ends, mut turns) = ([None; 2], 0);
    let mut connected = 0;
    while changed < 150_000 {
        // Programs that keep trying, whatever happens to their connections.
        turns += 1;
        if turns % 400 == 1 {
            for (pc, end) in pair.pcs.iter_mut().zip(&mut ends) {
                if let Some(handle) = end.take() {
                    let _ = pc.net.forget(TESTER, handle);
                }
            }
            ends[1] = pair.pcs[1].net.listen(TESTER, OPEN).ok();
            let to = IpAddress::v4(10, 77, 0, 11);
            ends[0] = pair.pcs[0].net.connect(TESTER, to, OPEN).ok();
            for pc in &mut pair.pcs {
                if pc.net.lease().is_some() {
                    let _ = pc.net.ping(TESTER, IpAddress::v4(10, 77, 0, 1));
                    let _ = pc.net.look_up(TESTER, b"server.chos.test", turns % 800 == 1);
                    let _ = pc.net.ask_time(IpAddress::v4(10, 77, 0, 1));
                }
            }
        }
        for (pc, end) in pair.pcs.iter_mut().zip(ends) {
            if let Some(handle) = end {
                connected += matches!(pc.net.send(TESTER, handle, &[1; 900]), Ok(1..)) as u32;
                let _ = pc.net.receive(TESTER, handle, &mut [0; 3000]);
            }
        }
        pair.step(|random, frame, arriving| {
            for _ in 0..4 {
                arriving.push(change(random, &frame));
                changed += 1;
            }
            arriving.push(frame);
        });
        if turns % 50_000 == 0 {
            pair.pcs.iter_mut().for_each(|pc| pc.bus.now += 1000 * SECOND);
        }
    }
    let passed = pair.pcs.each_ref().map(|pc| pc.net.gate.counts(Direction::Incoming));
    println!("{changed} changed frames, in and out: {passed:?}, {connected} sends");
    assert!(connected > 1000, "connections never worked, so this tested too little");
    // And it all still works.
    for pc in &mut pair.pcs {
        pc.end(TESTER);
        pc.bus.trouble = Trouble::NoCable;
        pc.with_router(4, |_| false);
        pc.bus.trouble = Trouble::None;
        pc.join();
    }
}

pub fn change(random: &mut Random, frame: &[u8]) -> Vec<u8> {
    let mut frame = frame.to_vec();
    if frame.len() < 20 {
        return frame;
    }
    for _ in 0..1 + random.below(3) {
        let at = match random.below(3) {
            0 => random.below(frame.len() as u64),
            // Mostly in the headers, where it matters.
            _ => 12 + random.below(70.min(frame.len() as u64 - 12)),
        };
        frame[at as usize] = match random.below(4) {
            0 => 0,
            1 => 0xff,
            2 => frame[at as usize] ^ 1 << random.below(8),
            _ => random.next() as u8,
        };
    }
    if random.below(8) == 0 {
        frame.truncate(random.below(frame.len() as u64) as usize);
    }
    if random.below(5) > 0 {
        repair(&mut frame);
    }
    frame
}

#[test]
fn a_lying_card_does_no_harm_to_the_whole_network() {
    let mut answers = 0;
    let mut joined = 0;
    for round in 0.. {
        let kind = KINDS[round % 3];
        let mut pc = Pc::new(kind, 0x0a, firewall());
        pc.bus.garbage = [30, 300, 3000][round / 3 % 3];
        pc.bus.random = Random(round as u64);
        let mut lease = false;
        pc.with_router(12, |net| {
            lease |= net.lease().is_some();
            false
        });
        joined += lease as u32;
        answers += pc.bus.random_answers;
        assert!(pc.net.card.restarts() <= 3);
        if answers > 20_000 || round > 60 {
            break;
        }
    }
    println!("{answers} random answers, joined {joined} times");
    assert!(joined > 3);
}

#[test]
fn the_gate_drops_what_the_firewall_cannot_read() {
    let mut wall = firewall();
    wall.add_address(crate::network::to_wall(IpAddress::v4(10, 77, 0, 10)), 24).unwrap();
    let mut gate = Gate::new();
    gate.card = ADDRESS;
    gate.v4 = [10, 77, 0, 10];
    let mut check = |direction, frame: &[u8]| gate.check(&mut wall, 1000, direction, frame);
    let other = [2, 0, 0, 0, 0, 0x77];
    let arp = |to: [u8; 6], from: [u8; 6], inside: [u8; 6], who: [u8; 4], whom: [u8; 4]| {
        let start = [&to[..], &from, &[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]].concat();
        [&start[..], &inside, &who, &[0; 6], &whom, &[0; 18]].concat()
    };
    let (us, them) = ([10, 77, 0, 10], [10, 77, 0, 1]);
    use Direction::{Incoming, Outgoing};
    // What has to work. The filling at the end is cut off.
    assert_eq!(check(Incoming, &arp([0xff; 6], other, other, them, us)), 42);
    assert_eq!(check(Outgoing, &arp([0xff; 6], ADDRESS, ADDRESS, us, them)), 42);
    // Lies about who is asking, and questions for somebody else.
    for frame in [
        arp([0xff; 6], other, [2, 0, 0, 0, 0, 1], them, us),
        arp([0xff; 6], other, other, us, us),
        arp([0xff; 6], other, other, [224, 0, 0, 1], us),
        arp([0xff; 6], other, other, them, [10, 77, 0, 9]),
        arp([2, 0, 0, 0, 0, 9], other, other, them, us),
        arp([0xff; 6], ADDRESS, ADDRESS, them, us),
        arp([0xff; 6], [3, 0, 0, 0, 0, 0x77], [3, 0, 0, 0, 0, 0x77], them, us),
    ] {
        assert_eq!(check(Incoming, &frame), 0);
    }
    assert_eq!(check(Outgoing, &arp([0xff; 6], ADDRESS, ADDRESS, them, us)), 0);
    // Other kinds of frame, with every number that could stand there.
    let mut frame = [&ADDRESS[..], &other, &[0; 80]].concat();
    for kind in 0..=u16::MAX {
        frame[12..14].copy_from_slice(&kind.to_be_bytes());
        for version in [0, 0x45, 0x60] {
            frame[14] = version;
            assert_eq!(check(Incoming, &frame), 0);
        }
    }
    for length in 0..15 {
        assert_eq!(check(Incoming, &frame[..length]), 0);
    }
}
