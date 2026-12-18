//! Makes packets in memory, and a firewall to try them on. Nothing here touches a
//! real network.
#![allow(dead_code)] // Each test file uses a part of it.

use std::net::IpAddr;

use chos_abi::capability::{Capability, Handle, Issuer, Rights};
use chos_firewall::*;

pub const ISSUER: Issuer = Issuer { machine: 0, boot: 5 };
pub const OBJECT: u64 = 77;
/// The program with the firewall's settings.
pub const MANAGER: Program = Program(9);
pub const BROWSER: Program = Program(20);
pub const SERVER: Program = Program(21);
pub const GAME: Program = Program(22);

pub const ME: &str = "192.168.1.5";
pub const ME6: &str = "2001:db8:1::5";
pub const ME_LINK: &str = "fe80::5";
pub const WEB: &str = "93.184.216.34";
pub const WEB6: &str = "2606:2800::1";
pub const NEAR: &str = "192.168.1.9";
pub const NEAR6: &str = "fe80::9";

pub const FIN: u8 = 1;
pub const SYN: u8 = 2;
pub const RST: u8 = 4;
pub const ACK: u8 = 16;

pub fn address(text: &str) -> Address {
    match text.parse().unwrap() {
        IpAddr::V4(a) => Address::v4(a.into()),
        IpAddr::V6(a) => {
            let n = u128::from(a);
            Address { high: (n >> 64) as u64, low: n as u64 }
        }
    }
}

pub fn add_up(parts: &[&[u8]]) -> u16 {
    let mut sum = 0u64;
    for part in parts {
        for pair in part.chunks(2) {
            sum += u64::from(pair[0]) << 8 | u64::from(*pair.get(1).unwrap_or(&0));
        }
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum as u16
}

/// Puts the right checksum in TCP, UDP or ICMP contents.
pub fn seal(from: IpAddr, to: IpAddr, protocol: u8, contents: &mut [u8]) {
    let at = match protocol {
        6 => 16,
        17 => 6,
        1 | 58 => 2,
        _ => return,
    };
    if at + 2 > contents.len() {
        return;
    }
    contents[at..at + 2].fill(0);
    let mut extra = vec![];
    if protocol != 1 {
        for side in [from, to] {
            match side {
                IpAddr::V4(a) => extra.extend(a.octets()),
                IpAddr::V6(a) => extra.extend(a.octets()),
            }
        }
        extra.extend([0, protocol]);
        extra.extend((contents.len() as u16).to_be_bytes());
    }
    let mut sum = !add_up(&[&extra, contents]);
    if sum == 0 && protocol == 17 {
        sum = 0xffff;
    }
    contents[at..at + 2].copy_from_slice(&sum.to_be_bytes());
}

/// An IP packet around contents that are already sealed.
pub fn wrap(from: &str, to: &str, protocol: u8, contents: &[u8]) -> Vec<u8> {
    let hops = match (protocol, contents[0]) {
        (58, 133..=136) => 255,
        (58, 130..=132 | 143) => 1,
        _ => 64,
    };
    match (from.parse().unwrap(), to.parse().unwrap()) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let mut p = vec![0x45, 0];
            p.extend((20 + contents.len() as u16).to_be_bytes());
            p.extend([0, 0, 0, 0, hops, protocol, 0, 0]);
            p.extend(a.octets());
            p.extend(b.octets());
            fix_header(&mut p);
            p.extend(contents);
            p
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let mut p = vec![0x60, 0, 0, 0];
            p.extend((contents.len() as u16).to_be_bytes());
            p.extend([protocol, hops]);
            p.extend(a.octets());
            p.extend(b.octets());
            p.extend(contents);
            p
        }
        _ => panic!("{from} and {to} are different kinds"),
    }
}

/// Puts the right checksum in an IPv4 header.
pub fn fix_header(packet: &mut [u8]) {
    let header = usize::from(packet[0] & 15) * 4;
    if packet[0] >> 4 == 4 && header >= 20 && packet.len() >= header {
        packet[10..12].fill(0);
        let sum = !add_up(&[&packet[..header]]);
        packet[10..12].copy_from_slice(&sum.to_be_bytes());
    }
}

pub fn ip(from: &str, to: &str, protocol: u8, mut contents: Vec<u8>) -> Vec<u8> {
    seal(from.parse().unwrap(), to.parse().unwrap(), protocol, &mut contents);
    wrap(from, to, protocol, &contents)
}

pub fn udp_contents(from: u16, to: u16, data: &[u8]) -> Vec<u8> {
    let mut c = [from.to_be_bytes(), to.to_be_bytes()].concat();
    c.extend((8 + data.len() as u16).to_be_bytes());
    c.extend([0, 0]);
    c.extend(data);
    c
}

pub fn udp(from: (&str, u16), to: (&str, u16), data: &[u8]) -> Vec<u8> {
    ip(from.0, to.0, 17, udp_contents(from.1, to.1, data))
}

#[derive(Clone, Copy)]
pub struct Segment<'a> {
    pub flags: u8,
    pub sequence: u32,
    pub acknowledged: u32,
    pub window: u16,
    pub options: &'a [u8],
    pub data: &'a [u8],
}

impl Segment<'_> {
    pub const fn new(flags: u8, sequence: u32, acknowledged: u32) -> Self {
        Segment { flags, sequence, acknowledged, window: 60_000, options: &[], data: &[] }
    }
}

pub fn tcp(from: (&str, u16), to: (&str, u16), s: Segment) -> Vec<u8> {
    let mut c = [from.1.to_be_bytes(), to.1.to_be_bytes()].concat();
    c.extend(s.sequence.to_be_bytes());
    c.extend(s.acknowledged.to_be_bytes());
    c.extend([((20 + s.options.len()) as u8 / 4) << 4, s.flags]);
    c.extend(s.window.to_be_bytes());
    c.extend([0; 4]);
    c.extend(s.options);
    c.extend(s.data);
    ip(from.0, to.0, 6, c)
}

/// An ICMP message for either version. `kind` is the IPv6 number; the IPv4 one is
/// used if the addresses are IPv4.
pub fn icmp(from: &str, to: &str, kind: u8, code: u8, rest: &[u8]) -> Vec<u8> {
    let old = from.contains('.');
    let kind = match (old, kind) {
        (true, 128) => 8,
        (true, 129) => 0,
        (true, 1) => 3,
        _ => kind,
    };
    let mut c = vec![kind, code, 0, 0];
    c.extend(rest);
    ip(from, to, if old { 1 } else { 58 }, c)
}

pub fn ping(from: &str, to: &str, number: u16) -> Vec<u8> {
    icmp(from, to, 128, 0, &[number.to_be_bytes().as_slice(), &[0, 1, 9, 9]].concat())
}

pub fn pong(from: &str, to: &str, number: u16) -> Vec<u8> {
    icmp(from, to, 129, 0, &[number.to_be_bytes().as_slice(), &[0, 1, 9, 9]].concat())
}

/// "I could not deliver this packet."
pub fn unreachable(from: &str, to: &str, about: &[u8]) -> Vec<u8> {
    let about = &about[..about.len().min(60)];
    icmp(from, to, 1, u8::from(from.contains('.')), &[&[0; 4], about].concat())
}

pub fn too_big(from: &str, to: &str, mtu: u32, about: &[u8]) -> Vec<u8> {
    let about = &about[..about.len().min(60)];
    let rest = [mtu.to_be_bytes().as_slice(), about].concat();
    if from.contains('.') { icmp(from, to, 1, 4, &rest) } else { icmp(from, to, 2, 0, &rest) }
}

/// "Who has `target`?" (135) or "`target` is here" (136).
pub fn neighbour(from: &str, to: &str, kind: u8, target: &str) -> Vec<u8> {
    let IpAddr::V6(target) = target.parse().unwrap() else { panic!() };
    icmp(from, to, kind, 0, &[&[0; 4], target.octets().as_slice()].concat())
}

/// Cuts a UDP message into pieces that carry `size` bytes each.
pub fn cut(from: (&str, u16), to: (&str, u16), id: u32, data: &[u8], size: usize) -> Vec<Vec<u8>> {
    let mut message = udp_contents(from.1, to.1, data);
    seal(from.0.parse().unwrap(), to.0.parse().unwrap(), 17, &mut message);
    let count = message.len().div_ceil(size);
    message
        .chunks(size)
        .enumerate()
        .map(|(i, part)| piece(from.0, to.0, id, i * size, i + 1 < count, part))
        .collect()
}

pub fn piece(from: &str, to: &str, id: u32, start: usize, more: bool, part: &[u8]) -> Vec<u8> {
    if from.contains('.') {
        let mut p = wrap(from, to, 17, part);
        p[4..6].copy_from_slice(&(id as u16).to_be_bytes());
        let cut = (start / 8) as u16 | u16::from(more) << 13;
        p[6..8].copy_from_slice(&cut.to_be_bytes());
        fix_header(&mut p);
        p
    } else {
        let cut = start as u16 | u16::from(more);
        let mut c = vec![17, 0];
        c.extend(cut.to_be_bytes());
        c.extend(id.to_be_bytes());
        c.extend(part);
        wrap(from, to, 44, &c)
    }
}

/// Puts an extra header in front of the contents of an IPv6 packet.
pub fn with_header(packet: &[u8], kind: u8, header: &[u8]) -> Vec<u8> {
    assert_eq!((packet[0] >> 4, header.len() % 8), (6, 0));
    let mut p = packet[..40].to_vec();
    p[4..6].copy_from_slice(&((packet.len() - 40 + header.len()) as u16).to_be_bytes());
    p[6] = kind;
    p.push(packet[6]);
    p.extend(&header[1..]);
    p.extend(&packet[40..]);
    p
}

pub fn empty() -> Box<Firewall> {
    // SAFETY: all zero bytes is a valid `Firewall`, as its documentation says.
    unsafe { Box::<Firewall>::new_zeroed().assume_init() }
}

/// A firewall on a home network, with a clock.
pub struct Net {
    pub wall: Box<Firewall>,
    pub now: u64,
}

pub const HANDLE: Handle = Handle { index: 3, generation: 2 };

pub const FULL: Capability = Capability {
    issuer: ISSUER,
    object: OBJECT,
    start: 0,
    length: 1,
    generation: 2,
    rights: Rights::READ.or(Rights::WRITE),
};

pub const OWNER: Access = Access { caller: MANAGER, handle: HANDLE, capability: &FULL };

impl Net {
    pub fn new() -> Net {
        let mut wall = empty();
        wall.start(ISSUER, OBJECT, MANAGER, [0x1234_5678_9abc_def0, 0x0fed_cba9_8765_4321]);
        for (text, bits) in [(ME, 24), (ME6, 64), (ME_LINK, 64)] {
            wall.add_address(address(text), bits).unwrap();
        }
        Net { wall, now: 1000 }
    }

    /// Outgoing connections are allowed without asking.
    pub fn open() -> Net {
        let mut net = Net::new();
        net.wall.set_outgoing(&OWNER, Outgoing::Allow).unwrap();
        net
    }

    pub fn pass(&mut self, program: Program, direction: Direction, bytes: &[u8]) -> Verdict {
        let packet = Packet { start: 0, length: bytes.len() as u32, program, direction };
        let mut verdicts = [Verdict::BLOCKED];
        assert_eq!(self.wall.check_batch(self.now, bytes, &[packet], &mut verdicts), 1);
        check_words(&verdicts[0]);
        verdicts[0]
    }

    /// A program on this computer sends a packet.
    pub fn send(&mut self, program: Program, bytes: &[u8]) -> Reason {
        self.pass(program, Direction::Outgoing, bytes).reason
    }

    /// A packet arrives for a port that `program` waits on.
    pub fn receive(&mut self, program: Program, bytes: &[u8]) -> Reason {
        self.pass(program, Direction::Incoming, bytes).reason
    }

    pub fn rule(&mut self, rule: Rule) -> u32 {
        self.wall.add_rule(self.now, &OWNER, &rule, 0).unwrap()
    }

    /// Opens a TCP connection from this computer, with all three packets. After
    /// that, our next byte is number 101 and the other side's is 501.
    pub fn connect(&mut self, program: Program, own: (&str, u16), other: (&str, u16)) {
        let syn = self.send(program, &tcp(own, other, Segment::new(SYN, 100, 0)));
        assert!(allowed(syn), "{syn:?}");
        let answer = tcp(other, own, Segment::new(SYN | ACK, 500, 101));
        assert_eq!(self.receive(program, &answer), Reason::Connection);
        let done = tcp(own, other, Segment::new(ACK, 101, 501));
        assert_eq!(self.send(program, &done), Reason::Connection);
    }
}

pub fn allowed(reason: Reason) -> bool {
    matches!(reason, Reason::Connection | Reason::Rule | Reason::Default | Reason::Needed)
}

/// The reason and the answer must always say the same.
pub fn check_words(verdict: &Verdict) {
    assert_eq!(verdict.answer == Answer::Allow, allowed(verdict.reason), "{verdict:?}");
    if verdict.answer == Answer::Ask {
        assert!(verdict.reason == Reason::Asking && verdict.question != 0, "{verdict:?}");
    }
}

pub fn allow(direction: Direction) -> Rule {
    Rule::new(Action::Allow, direction)
}

pub fn block(direction: Direction) -> Rule {
    Rule::new(Action::Block, direction)
}

/// SplitMix64: random enough, and the same on every run.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// True once in `n` times.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}
