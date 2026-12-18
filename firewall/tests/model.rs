//! A million random and damaged packets, decided twice: by the firewall, and by a
//! second version written in the plainest way possible. Both must always agree.
//!
//! The second version shares no code with the first. It uses lists and maps that
//! can grow, 128-bit addresses and 64-bit byte numbers that never start over.

mod common;
use common::*;

use std::collections::HashMap;
use std::net::IpAddr;

use chos_firewall::{Place as Where, *};

/// What the second version says: allowed, and for whom. Or `Ask`. Or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Says {
    Pass(u32),
    Ask,
    Stop,
}

type Place = (u128, u32);

#[derive(Debug, Default, Clone)]
struct Seen {
    v4: bool,
    protocol: u8,
    from: Place,
    to: Place,
    hops: u8,
    /// Identification, start, length, more to come.
    piece: Option<(u32, usize, usize, bool)>,
    has_piece_header: bool,
    body: Vec<u8>,
    sum_ok: bool,
}

fn n16(b: &[u8], at: usize) -> usize {
    usize::from(b[at]) << 8 | usize::from(b[at + 1])
}

fn n32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

fn mapped(v4: u32) -> u128 {
    0xffff_0000_0000 | u128::from(v4)
}

/// Takes the outside off a packet. `cut_off` is for one inside an error message.
fn unwrap(b: &[u8], cut_off: bool) -> Option<Seen> {
    let mut seen = Seen::default();
    let ip: [IpAddr; 2];
    if b.len() >= 20 && b[0] >> 4 == 4 {
        let (header, total) = (usize::from(b[0] % 16) * 4, n16(b, 2));
        if header < 20 || header > b.len() || total < header || (!cut_off && total > b.len()) {
            return None;
        }
        if !cut_off && (add_up(&[&b[..header]]) != 0xffff || b[8] == 0) {
            return None;
        }
        let mut options = &b[20..header];
        while let [first, rest @ ..] = options {
            options = match (first, rest) {
                (0, _) => &[],
                (1, rest) => rest,
                (148, [4, _, _, rest @ ..]) => rest,
                _ => return None,
            };
        }
        seen.v4 = true;
        seen.protocol = b[9];
        seen.hops = b[8];
        seen.from.0 = mapped(n32(b, 12));
        seen.to.0 = mapped(n32(b, 16));
        let array = |at: usize| <[u8; 4]>::try_from(&b[at..at + 4]).unwrap();
        ip = [array(12).into(), array(16).into()];
        seen.body = b[header..total.min(b.len())].to_vec();
        let word = n16(b, 6);
        if word >= 0x8000 {
            return None;
        }
        if word & 0x3fff != 0 {
            let start = word % 0x2000 * 8;
            let id = n16(b, 4) as u32;
            seen.piece = Some((id, start, seen.body.len(), word & 0x2000 != 0));
            seen.has_piece_header = true;
        }
    } else if b.len() >= 40 && b[0] >> 4 == 6 {
        let length = n16(b, 4);
        if !cut_off && (length + 40 > b.len() || b[7] == 0) {
            return None;
        }
        seen.hops = b[7];
        let number = |at: usize| u128::from_be_bytes(b[at..at + 16].try_into().unwrap());
        (seen.from.0, seen.to.0) = (number(8), number(24));
        if [seen.from.0, seen.to.0].iter().any(|a| a >> 32 == 0xffff) {
            return None;
        }
        ip = [
            std::net::Ipv6Addr::from(seen.from.0).into(),
            std::net::Ipv6Addr::from(seen.to.0).into(),
        ];
        let mut rest = &b[40..b.len().min(length + 40)];
        let (mut kind, mut count) = (b[6], 0);
        while [0, 43, 44, 60].contains(&kind) {
            count += 1;
            if count == 5 || kind == 43 || (kind == 0 && count != 1) || rest.len() < 8 {
                return None;
            }
            let next = rest[0];
            if kind == 44 {
                if seen.has_piece_header {
                    return None;
                }
                seen.has_piece_header = true;
                let word = n16(rest, 2);
                let id = n32(rest, 4);
                rest = &rest[8..];
                if word & 0xfff9 != 0 {
                    seen.piece = Some((id, word / 8 * 8, rest.len(), word % 2 == 1));
                    if word / 8 != 0 {
                        kind = next;
                        break;
                    }
                }
            } else {
                let size = 8 * (usize::from(rest[1]) + 1);
                let mut options = rest.get(2..size)?;
                while let [first, more @ ..] = options {
                    options = match (first, more) {
                        (0, more) => more,
                        (1 | 5, [size, more @ ..]) => more.get(usize::from(*size)..)?,
                        _ => return None,
                    };
                }
                rest = &rest[size..];
            }
            kind = next;
        }
        seen.protocol = kind;
        seen.body = rest.to_vec();
    } else {
        return None;
    }
    if let (Some((_, start, length, more)), false) = (seen.piece, cut_off) {
        // For IPv6 the first piece may carry more headers, which count too.
        if length == 0 || start + length > 65_515 || (more && (length < 512 || length % 8 != 0)) {
            return None;
        }
    }
    let mut again = seen.body.clone();
    seal(ip[0], ip[1], seen.protocol, &mut again);
    let udp = seen.protocol == 17 && seen.body.len() >= 8;
    let zero = udp && seen.v4 && n16(&seen.body, 6) == 0;
    // Both zero and 0xffff are right when the sum comes out as nothing.
    let same = again == seen.body || {
        let mut extra = vec![];
        for side in ip {
            match side {
                IpAddr::V4(a) => extra.extend(a.octets()),
                IpAddr::V6(a) => extra.extend(a.octets()),
            }
        }
        extra.extend([0, seen.protocol]);
        extra.extend((seen.body.len() as u16).to_be_bytes());
        let parts: [&[u8]; 2] = [if seen.protocol == 1 { &[] } else { &extra }, &seen.body];
        add_up(&parts) == 0xffff && !(udp && n16(&seen.body, 6) == 0)
    };
    seen.sum_ok = zero || same;
    Some(seen)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Asked,
    Agreed,
    Open,
    Closing,
    Closed,
}

#[derive(Clone, Debug)]
struct Flow {
    program: u32,
    out: bool,
    group: bool,
    version: u64,
    ends: u64,
    answered: bool,
    phase: Phase,
    /// First for the side that asked. Numbers count on for ever.
    first: [i64; 2],
    sent: [i64; 2],
    got: [i64; 2],
    limit: [i64; 2],
    window: [i64; 2],
    scale: [Option<u32>; 2],
    done: [bool; 2],
}

struct Message {
    program: u32,
    ends: u64,
    total: usize,
    parts: Vec<(usize, usize)>,
    spoiled: bool,
}

#[derive(Default)]
struct Model {
    version: u64,
    private: bool,
    ask: bool,
    own: Vec<(u128, u32)>,
    rules: Vec<Rule>,
    /// When each program was asked about.
    asked: HashMap<u32, u64>,
    flows: HashMap<(u8, Place, Place), Flow>,
    messages: HashMap<(bool, u128, u128, u32), Message>,
}

/// The number closest to `near` that looks like `n` in 32 bits.
fn unroll(near: i64, n: u32) -> i64 {
    near + i64::from((n as i32).wrapping_sub(near as i32))
}

fn number(a: Address) -> u128 {
    u128::from(a.high) << 64 | u128::from(a.low)
}

fn is_v4(a: u128) -> bool {
    a >> 32 == 0xffff
}

fn is_group(a: u128) -> bool {
    if is_v4(a) { (a as u32) >> 28 == 14 } else { a >> 120 == 255 }
}

fn is_one(a: u128) -> bool {
    let top = (a as u32) >> 24;
    if is_v4(a) { top != 0 && top != 127 && top < 224 } else { a >> 64 != 0 && !is_group(a) }
}

const EVERYONE: u128 = 0xffff_ffff_ffff;
const NOBODY: Place = (0, 0);

impl Model {
    fn is_own(&self, a: u128) -> bool {
        self.own.iter().any(|own| own.0 == a)
    }

    /// The last address of each IPv4 network this computer is in.
    fn is_last(&self, a: u128) -> bool {
        self.own.iter().any(|&(own, bits)| is_v4(own) && own | ((1 << (32 - bits)) - 1) == a)
    }

    fn is_near(&self, a: u128) -> bool {
        let shift = |bits: u32| if is_v4(a) { 32 - bits } else { 128 - bits };
        let same = |&(own, bits): &(u128, u32)| {
            is_v4(own) == is_v4(a) && own >> shift(bits) == a >> shift(bits)
        };
        let link = if is_v4(a) { (a as u32) >> 16 == 0xa9fe } else { a >> 118 == 0x3fa };
        let kept = if is_v4(a) {
            (a as u32) >> 8 == 0xe0_0000 || (a as u32) >> 16 == 0xefff || a == EVERYONE
        } else {
            a >> 120 == 255 && a >> 112 & 15 == 2
        };
        link || kept || self.own.iter().any(same)
    }

    /// A rule or setting is different now.
    fn changed(&mut self) {
        self.version += 1;
        self.messages.clear();
    }

    /// The rules about a connection.
    fn matching(&self, program: u32, out: bool, protocol: u8, to: Place, port: u32) -> Vec<Rule> {
        let kind = match protocol {
            6 => Protocol::Tcp,
            17 => Protocol::Udp,
            _ => Protocol::Icmp,
        };
        let near = self.is_near(to.0);
        let fits = |rule: &&Rule| {
            (rule.program.0 == 0 || rule.program.0 == program)
                && (rule.direction == Direction::Outgoing) == out
                && (rule.protocol == Protocol::Any || rule.protocol == kind)
                && if self.private { rule.on_private } else { rule.on_public }
                && (kind == Protocol::Icmp
                    || (u32::from(rule.first_port)..=u32::from(rule.last_port)).contains(&port))
                && match rule.remote.place {
                    Where::Anywhere => true,
                    Where::LocalNetwork => near,
                    Where::Range => {
                        is_v4(number(rule.remote.first)) == is_v4(to.0)
                            && (number(rule.remote.first)..=number(rule.remote.last))
                                .contains(&to.0)
                    }
                }
        };
        self.rules.iter().filter(fits).copied().collect()
    }

    /// `None` means yes.
    fn rules_say(
        &mut self,
        now: u64,
        program: u32,
        out: bool,
        protocol: u8,
        to: Place,
        port: u32,
    ) -> Option<Says> {
        let matching = self.matching(program, out, protocol, to, port);
        if matching.iter().any(|rule| rule.action == Action::Block) {
            return Some(Says::Stop);
        }
        if !matching.is_empty() {
            return None;
        }
        if !out {
            return Some(Says::Stop);
        }
        if program == 1 || !self.ask {
            return None;
        }
        let asked = *self.asked.get(&program).unwrap_or(&0);
        if asked == 0 || now >= asked + 360_000 {
            self.asked.insert(program, now);
            return Some(Says::Ask);
        }
        Some(if now < asked + 60_000 { Says::Ask } else { Says::Stop })
    }

    fn decide(&mut self, now: u64, out: bool, program: u32, bytes: &[u8]) -> Says {
        self.inner(now, out, program, bytes).unwrap_or(Says::Stop)
    }

    fn inner(&mut self, now: u64, out: bool, program: u32, bytes: &[u8]) -> Option<Says> {
        let ended = self.rules.iter().any(|r| r.ends != 0 && now >= r.ends);
        if ended {
            self.rules.retain(|r| r.ends == 0 || now < r.ends);
            self.changed();
        }
        self.flows.retain(|_, flow| now < flow.ends);
        self.messages.retain(|_, m| now < m.ends);

        let seen = unwrap(bytes, false)?;
        if program == MANAGER.0 || (out && program == 0) {
            return None;
        }
        let (from, to, body) = (seen.from.0, seen.to.0, &seen.body[..]);
        let group = is_group(to) || to == EVERYONE || self.is_last(to);

        // Middle and last pieces.
        if let Some((id, start, length, more)) = seen.piece.filter(|p| p.1 > 0) {
            if seen.v4 && seen.protocol != 17 {
                return None;
            }
            self.addresses(out, from, to, group, false)?;
            let m = self.messages.get_mut(&(out, from, to, id))?;
            if (out && m.program != program) || m.spoiled {
                return None;
            }
            let end = start + length;
            let units = |start: usize, end: usize| (start / 8, end.div_ceil(8));
            let (a, b) = units(start, end);
            let clash = m.parts.iter().any(|&(s, e)| a < units(s, e).1 && units(s, e).0 < b);
            if end > m.total || (end == m.total) == more || clash {
                m.spoiled = true;
                return None;
            }
            m.parts.push((start, end));
            let owner = m.program;
            if m.parts.iter().map(|(s, e)| e - s).sum::<usize>() == m.total {
                self.messages.remove(&(out, from, to, id));
            }
            return Some(Says::Pass(owner));
        }
        let first_piece = seen.piece.is_some();
        if first_piece && seen.protocol != 17 {
            return None;
        }

        let mut flags = 0;
        let (a, b);
        let mut total = 0;
        match (seen.protocol, seen.v4) {
            (6, _) => {
                if body.len() < 20 || !seen.sum_ok {
                    return None;
                }
                let header = usize::from(body[12] >> 4) * 4;
                (a, b) = (n16(body, 0), n16(body, 2));
                if header < 20 || header > body.len() || a == 0 || b == 0 {
                    return None;
                }
                flags = body[13] & 23;
                if ![SYN, RST, ACK, SYN | ACK, RST | ACK, FIN | ACK].contains(&flags) {
                    return None;
                }
                options(&body[20..header])?;
            }
            (17, _) => {
                if body.len() < 8 {
                    return None;
                }
                (a, b) = (n16(body, 0), n16(body, 2));
                if a == 0 || b == 0 || n16(body, 4) < 8 || (!seen.v4 && n16(body, 6) == 0) {
                    return None;
                }
                if let Some((_, _, length, _)) = seen.piece {
                    total = n16(body, 4) + length - body.len();
                    if total <= length || total > 65_515 {
                        return None;
                    }
                } else if n16(body, 4) != body.len() || !seen.sum_ok {
                    return None;
                }
            }
            (1, true) | (58, false) => {
                if body.len() < 8 || !seen.sum_ok {
                    return None;
                }
                match (seen.v4, body[0]) {
                    (true, 8) | (false, 128) if body[1] == 0 => (a, b) = (n16(body, 4), 65_536),
                    (true, 0) | (false, 129) if body[1] == 0 => (a, b) = (65_536, n16(body, 4)),
                    (true, 3 | 11 | 12) | (false, 1..=4) => {
                        return self.error(now, out, program, &seen, group);
                    }
                    (false, 130..=136 | 143) => return self.neighbour(out, program, &seen, group),
                    _ => return None,
                }
            }
            _ => return None,
        }
        if group && seen.protocol != 17 {
            return None;
        }
        let dhcp = |x, y| (a, b) == (x, y) && seen.protocol == 17 && to == EVERYONE;
        let fresh = out && program == 1 && dhcp(68, 67) && from == mapped(0);
        self.addresses(out, from, to, group, fresh)?;

        let (mut mine, theirs) = ((from, a as u32), (to, b as u32));
        let mut theirs = theirs;
        if !out {
            (mine, theirs) = ((to, b as u32), (from, a as u32));
        }
        let offer = !out && dhcp(67, 68);
        if offer {
            mine.0 = mapped(0);
        }
        let says = self.flow(now, out, program, &seen, (mine, theirs), group, offer, flags)?;
        if let (Says::Pass(owner), Some((id, _, length, _))) = (says, seen.piece) {
            let key = (out, from, to, id);
            if let Some(m) = self.messages.get_mut(&key) {
                if !out || m.program == owner {
                    m.spoiled = true;
                }
                return None;
            }
            let same =
                |(k, m): &(&(bool, u128, u128, u32), &Message)| k.0 == out && m.program == owner;
            if self.messages.iter().filter(same).count() == 8 {
                return None;
            }
            let parts = vec![(0, length)];
            let ends = now + 15_000;
            self.messages
                .insert(key, Message { program: owner, ends, total, parts, spoiled: false });
        }
        Some(says)
    }

    fn addresses(&self, out: bool, from: u128, to: u128, group: bool, fresh: bool) -> Option<()> {
        let fine = if out {
            (self.is_own(from) || fresh) && !self.is_own(to) && (group || is_one(to))
        } else {
            let real = is_one(from) && !self.is_own(from) && !self.is_last(from);
            real && (group || self.is_own(to))
        };
        fine.then_some(())
    }

    fn neighbour(&self, out: bool, program: u32, seen: &Seen, group: bool) -> Option<Says> {
        let (from, to, body) = (seen.from.0, seen.to.0, &seen.body);
        let kind = body[0];
        let about_groups = matches!(kind, 130..=132 | 143);
        let size = match kind {
            133 | 143 => 8,
            134 => 16,
            _ => 24,
        };
        if body[1] != 0
            || body.len() < size
            || seen.has_piece_header
            || seen.hops != if about_groups { 1 } else { 255 }
        {
            return None;
        }
        let mut target = 0;
        if matches!(kind, 135 | 136) {
            target = u128::from_be_bytes(body[8..24].try_into().unwrap());
            if !is_one(target) {
                return None;
            }
        }
        if !about_groups {
            let mut rest = &body[size..];
            while !rest.is_empty() {
                let step = 8 * usize::from(*rest.get(1)?);
                if step == 0 {
                    return None;
                }
                rest = rest.get(step..)?;
            }
        }
        let link = from >> 118 == 0x3fa;
        if out {
            let fine =
                (self.is_own(from) || from == 0) && !self.is_own(to) && (group || is_one(to));
            let fine = fine && program == 1 && !matches!(kind, 130 | 134);
            return fine.then_some(Says::Pass(1));
        }
        let test = kind == 135 && from == 0 && group;
        let taken = kind == 136 && from == target;
        let real = is_one(from) && (!self.is_own(from) || taken);
        let fine = match kind {
            130 | 134 => link,
            135 => self.is_own(target),
            136 => true,
            _ => false,
        };
        let here = group || self.is_own(to);
        ((real || test) && here && fine).then_some(Says::Pass(1))
    }

    fn error(
        &mut self,
        now: u64,
        out: bool,
        program: u32,
        seen: &Seen,
        group: bool,
    ) -> Option<Says> {
        let body = &seen.body;
        let small = match (seen.v4, body[0], body[1]) {
            (true, 3, 4) => n16(body, 6) < 576,
            (false, 2, _) => n32(body, 4) < 1280,
            _ => false,
        };
        let old = unwrap(&body[8..], true)?;
        let late = old.piece.is_some_and(|p| p.1 > 0);
        if small || group || old.v4 != seen.v4 || late || old.body.len() < 8 {
            return None;
        }
        self.addresses(out, seen.from.0, seen.to.0, false, false)?;
        if out && program != 1 {
            return None;
        }
        let b = &old.body;
        let (from, to, protocol) = match (old.protocol, old.v4) {
            (6 | 17, _) => (n16(b, 0), n16(b, 2), old.protocol),
            (1, true) if b[0] == 8 => (n16(b, 4), 65_536, 1),
            (58, false) if b[0] == 128 => (n16(b, 4), 65_536, 1),
            _ => return None,
        };
        let (from, to) = ((old.from.0, from as u32), (old.to.0, to as u32));
        let key = if out { (protocol, to, from) } else { (protocol, from, to) };
        let flow = self.flows.get(&key).filter(|flow| now < flow.ends && !flow.group)?.clone();
        if flow.version != self.version {
            let port = if flow.out { key.2.1 } else { key.1.1 };
            let says = self.rules_say(now, flow.program, flow.out, protocol, key.2, port);
            if says.is_some() {
                if says != Some(Says::Ask) {
                    self.flows.remove(&key);
                }
                return says;
            }
        }
        if protocol == 6 {
            let side = usize::from(flow.out == out);
            let sequence = unroll(flow.sent[side], n32(b, 4));
            if sequence < flow.got[side] || sequence >= flow.sent[side] {
                return None;
            }
        }
        Some(Says::Pass(flow.program))
    }

    #[allow(clippy::too_many_arguments)]
    fn flow(
        &mut self,
        now: u64,
        out: bool,
        program: u32,
        seen: &Seen,
        (mine, theirs): (Place, Place),
        group: bool,
        offer: bool,
        flags: u8,
    ) -> Option<Says> {
        let protocol = if seen.protocol == 58 { 1 } else { seen.protocol };
        let mut program = if !out && protocol == 1 { 0 } else { program };
        let port = if out { theirs.1 } else { mine.1 };
        let anyone = (protocol, mine, (NOBODY.0, theirs.1));
        let mut key = (protocol, mine, theirs);
        if out && group {
            let says = self.rules_say(now, program, out, protocol, theirs, port);
            if says.is_some() {
                return says;
            }
            key = anyone;
        } else if !self.flows.contains_key(&key)
            && !out
            && protocol == 17
            && (offer || self.is_near(theirs.0))
        {
            key = if self.flows.contains_key(&anyone) { anyone } else { key };
        }
        if let Some(flow) = self.flows.get(&key).cloned() {
            if program != 0 && program != flow.program {
                return None;
            }
            if flow.version != self.version && !(out && group) {
                let port = if flow.out { theirs.1 } else { mine.1 };
                let says = self.rules_say(now, flow.program, flow.out, protocol, theirs, port);
                if let Some(says) = says {
                    if says != Says::Ask {
                        self.flows.remove(&key);
                    }
                    return if out { Some(says) } else { None };
                }
            }
            if !out && key == anyone {
                let rules = self.matching(flow.program, true, protocol, theirs, theirs.1);
                if rules.iter().any(|rule| rule.action == Action::Block) {
                    return None;
                }
            }
            let version = self.version;
            let flow = self.flows.get_mut(&key).unwrap();
            flow.version = version;
            let step =
                if protocol == 6 { tcp_step(flow, &seen.body, flags, out) } else { Some(true) };
            if step? {
                flow.answered |= out != flow.out;
                let keep = if protocol == 6 {
                    match flow.phase {
                        Phase::Asked | Phase::Agreed => 30_000,
                        Phase::Open => 7_440_000,
                        Phase::Closing => 240_000,
                        Phase::Closed => 10_000,
                    }
                } else if flow.group {
                    5_000
                } else if protocol == 17 && flow.answered {
                    180_000
                } else {
                    30_000
                };
                if flow.phase == Phase::Closed {
                    flow.ends = flow.ends.min(now + keep);
                } else if protocol == 6 || out {
                    flow.ends = now + keep;
                }
                return Some(Says::Pass(flow.program));
            }
            self.flows.remove(&key);
        }
        let starts = match protocol {
            6 => flags == SYN,
            1 => port == 65_536,
            _ => true,
        };
        if !starts {
            return None;
        }
        if !out && protocol == 1 {
            program = 1;
        }
        if let Some(says) = self.rules_say(now, program, out, protocol, theirs, port) {
            return Some(says);
        }
        if program == 0 {
            return None;
        }
        if group && !out {
            return Some(Says::Pass(program));
        }
        let mut flow = Flow {
            program,
            out,
            group: key.2.0 == 0,
            version: self.version,
            ends: now + if group { 5_000 } else { 30_000 },
            answered: false,
            phase: Phase::Asked,
            first: [0; 2],
            sent: [0; 2],
            got: [0; 2],
            limit: [0; 2],
            window: [1; 2],
            scale: [None; 2],
            done: [false; 2],
        };
        if protocol == 6 {
            let first = i64::from(n32(&seen.body, 4)) + (1 << 40);
            let data = seen.body.len() as i64 - i64::from(seen.body[12] >> 4) * 4;
            flow.first[0] = first;
            flow.got[0] = first;
            flow.sent[0] = first + data + 1;
            flow.limit[0] = flow.sent[0];
            flow.window[0] = (n16(&seen.body, 14) as i64).max(1);
            flow.scale[0] = scale(&seen.body);
        }
        self.flows.insert(key, flow);
        Some(Says::Pass(program))
    }
}

fn options(mut rest: &[u8]) -> Option<Option<u32>> {
    let mut scale = None;
    loop {
        rest = match rest {
            [] | [0, ..] => return Some(scale),
            [1, rest @ ..] => rest,
            [kind, size, ..] if *size >= 2 => {
                if (*kind, *size) == (3, 3) {
                    scale = Some(u32::from(*rest.get(2)?).min(14));
                }
                rest.get(usize::from(*size)..)?
            }
            _ => return None,
        };
    }
}

fn scale(body: &[u8]) -> Option<u32> {
    options(&body[20..usize::from(body[12] >> 4) * 4]).unwrap()
}

/// Nothing: it does not fit. False: it starts a new connection.
fn tcp_step(f: &mut Flow, body: &[u8], flags: u8, out: bool) -> Option<bool> {
    let side = usize::from(f.out != out);
    let other = 1 - side;
    let [syn, ack, rst, fin] = [SYN, ACK, RST, FIN].map(|flag| flags & flag != 0);
    let data = body.len() as i64 - i64::from(body[12] >> 4) * 4;
    let window = n16(body, 14) as i64;
    let sequence = unroll(f.sent[side], n32(body, 4));
    let confirmed = unroll(f.sent[other], n32(body, 8));
    let early = matches!(f.phase, Phase::Asked | Phase::Agreed);

    if flags == SYN {
        if side == 0 && early && n32(body, 4) == f.first[0] as u32 {
            return Some(true);
        }
        let again = side == 0 && (out || f.phase == Phase::Asked);
        return if again || f.phase == Phase::Closed { Some(false) } else { None };
    }
    if f.phase == Phase::Asked {
        if side == 0 {
            if !(rst && sequence == f.sent[0]) {
                return None;
            }
            (f.phase, f.ends) = (Phase::Closed, 0);
            return Some(true);
        }
        if !ack || !(f.first[0] < confirmed && confirmed <= f.sent[0]) || !(rst || syn) {
            return None;
        }
        if rst {
            (f.phase, f.ends) = (Phase::Closed, 0);
            return Some(true);
        }
        let first = i64::from(n32(body, 4)) + (1 << 40);
        f.first[1] = first;
        f.got = [confirmed, first];
        f.sent[1] = first + data + 1;
        f.limit = [f.limit[0].max(confirmed + window.max(1)), first + 1 + f.window[0]];
        f.window[1] = window.max(1);
        f.scale[1] = scale(body);
        if f.scale.contains(&None) {
            f.scale = [Some(0); 2];
        }
        f.phase = Phase::Agreed;
        return Some(true);
    }
    let end = sequence + data + i64::from(syn) + i64::from(fin);
    let window = if syn { window } else { window << f.scale[side].unwrap() };
    let fits = sequence <= f.limit[side]
        && end >= f.sent[side] - f.window[other]
        && (!ack || confirmed <= f.sent[other])
        && (!ack || f.phase != Phase::Agreed || confirmed > f.first[other])
        && (!ack || confirmed >= f.sent[other] - f.window[side].max(66_000))
        && (!syn || (side == 1 && n32(body, 4) == f.first[1] as u32));
    if !fits {
        return None;
    }
    if rst {
        if out || sequence == f.got[side] || sequence == f.sent[side] {
            f.phase = Phase::Closed;
        }
        return Some(true);
    }
    f.window[side] = f.window[side].max(window);
    f.sent[side] = f.sent[side].max(end);
    if ack {
        f.got[other] = f.got[other].max(confirmed);
        f.limit[other] = f.limit[other].max(confirmed + window);
    }
    f.done[side] |= fin;
    f.phase = match (f.phase, f.done) {
        (Phase::Closed, _) | (_, [true, true]) => Phase::Closed,
        (_, [true, false] | [false, true]) => Phase::Closing,
        (_, _) if side == 0 && ack => Phase::Open,
        (phase, _) => phase,
    };
    Some(true)
}

/// Makes traffic that makes some sense, so that the packets reach every part.
struct Traffic {
    random: Random,
    /// For each pair of ports: the next byte of each side.
    numbers: HashMap<(usize, u16, u16), [u32; 2]>,
    /// How far each of those got, and whether we asked first.
    steps: HashMap<(usize, u16, u16), (u32, bool)>,
    recent: Vec<(bool, Vec<u8>)>,
}

const OTHERS: [[&str; 2]; 8] = [
    [ME, WEB],
    [ME, NEAR],
    [ME, "10.1.2.3"],
    [ME6, WEB6],
    [ME6, "2001:db8:1::9"],
    [ME_LINK, NEAR6],
    [ME, "192.168.1.255"],
    [ME_LINK, "ff02::fb"],
];

impl Traffic {
    fn packet(&mut self) -> (bool, Vec<u8>) {
        let r = &mut self.random;
        let pairs = r.pick(&[1, 2, 4, 6, 8]);
        let pair = r.below(pairs);
        let [me, other] = OTHERS[pair];
        let (a, b) = (r.pick(&[4000, 4000, 4000, 4001, 80]), r.pick(&[443, 443, 443, 53, 5000]));
        let out = r.one_in(2);
        let ends = |out| if out { ((me, a), (other, b)) } else { ((other, b), (me, a)) };
        let (from, to) = ends(out);
        let size = r.pick(&[0, 1, 5, 40, 1200]);
        let data = vec![r.next() as u8; size];
        match r.below(16) {
            0..=7 => {
                let start = [r.next() as u32, r.next() as u32];
                let numbers = self.numbers.entry((pair, a, b)).or_insert(start);
                let mut flags = r.pick(&[SYN, SYN | ACK, ACK, ACK, FIN | ACK, RST, RST | ACK]);
                // Mostly a conversation that makes sense, sometimes anything.
                let (step, asked) = self.steps.entry((pair, a, b)).or_insert((0, out));
                let mut from_us = out;
                if !r.one_in(5) {
                    (from_us, flags) = match *step {
                        0 => {
                            *asked = !r.one_in(4);
                            (*asked, SYN)
                        }
                        1 => (!*asked, SYN | ACK),
                        2 => (*asked, ACK),
                        _ => {
                            (out, r.pick(&[ACK, ACK, ACK, ACK, ACK, ACK, ACK, ACK, FIN | ACK, RST]))
                        }
                    };
                    *step = if *step > 2 && r.one_in(25) { 0 } else { *step + 1 };
                }
                let out = from_us;
                let (from, to) = ends(out);
                let data = if flags == ACK { &data[..] } else { &[] };
                let side = usize::from(!out);
                let mut sequence = numbers[side];
                let mut acknowledged = numbers[1 - side];
                let window = r.pick(&[0, 1, 1000, 60_000]);
                if flags & SYN != 0 {
                    sequence = sequence.wrapping_sub(1);
                }
                if flags & (SYN | RST) == 0 {
                    let more = data.len() as u32 + u32::from(flags & FIN != 0);
                    numbers[side] = numbers[side].wrapping_add(more);
                }
                if r.one_in(8) {
                    let far = r.pick(&[1, 2, 1400, 59_000, 61_000, 66_000, 1 << 20, 1 << 31]);
                    let by = if r.one_in(2) { far } else { 0u32.wrapping_sub(far) };
                    if r.one_in(2) {
                        sequence = sequence.wrapping_add(by)
                    } else {
                        acknowledged = acknowledged.wrapping_add(by)
                    }
                }
                let scale = [3, 3, r.below(16) as u8, 0];
                let options: &[u8] = if flags & SYN != 0 && !r.one_in(4) { &scale } else { &[] };
                let s = Segment { flags, sequence, acknowledged, window, options, data };
                (out, tcp(from, to, s))
            }
            8..=10 => (out, udp(from, to, &data)),
            11 => {
                let message = vec![3; r.pick(&[600, 1300, 2500])];
                let mut pieces =
                    cut(from, to, r.below(8) as u32, &message, r.pick(&[512, 1024, 1200]));
                if r.one_in(8) {
                    let i = r.below(pieces.len());
                    pieces.insert(r.below(i + 1), pieces[i].clone());
                }
                let last = pieces.remove(0);
                pieces.reverse();
                self.recent.extend(pieces.into_iter().map(|p| (out, p)));
                (out, last)
            }
            12 => {
                let number = r.below(3) as u16;
                (
                    out,
                    if r.one_in(2) {
                        ping(from.0, to.0, number)
                    } else {
                        pong(from.0, to.0, number)
                    },
                )
            }
            13 => {
                // About the byte that was sent last, or a UDP packet.
                let (from2, to2) = ends(!out);
                let numbers = self.numbers.get(&(pair, a, b)).copied().unwrap_or([0; 2]);
                let sequence = numbers[usize::from(out)].wrapping_sub(r.below(3) as u32);
                let about = match r.below(3) {
                    0 => tcp(from2, to2, Segment::new(ACK, sequence, 0)),
                    1 => udp(from2, to2, b"hello"),
                    _ => ping(from2.0, to2.0, r.below(3) as u16),
                };
                let mtu = r.pick(&[0, 575, 576, 1279, 1280, 1400]);
                (
                    out,
                    if r.one_in(2) {
                        unreachable(from.0, to.0, &about)
                    } else {
                        too_big(from.0, to.0, mtu, &about)
                    },
                )
            }
            14 => {
                let ones = [ME_LINK, NEAR6, ME6, "ff02::1", "::", "2001:db8:1::9"];
                let (from, to, target) = (r.pick(&ones), r.pick(&ones), r.pick(&ones));
                (
                    out,
                    if r.one_in(4) {
                        icmp(
                            from,
                            to,
                            r.pick(&[130, 131, 133, 134, 137, 143]),
                            0,
                            &[0; 24][..r.pick(&[4, 12, 20, 24])],
                        )
                    } else {
                        neighbour(from, to, r.pick(&[135, 136]), target)
                    },
                )
            }
            _ => {
                let everyone = "255.255.255.255";
                if out {
                    (out, udp(("0.0.0.0", 68), (everyone, 67), &data))
                } else {
                    (out, udp((r.pick(&[NEAR, WEB]), 67), (everyone, 68), &data))
                }
            }
        }
    }

    /// The next packet, sometimes an old one, often damaged.
    fn next(&mut self) -> (bool, Vec<u8>) {
        let (mut out, mut bytes) = if !self.recent.is_empty() && self.random.one_in(2) {
            self.recent.pop().unwrap()
        } else {
            self.packet()
        };
        let r = &mut self.random;
        if !r.one_in(3) {
            return (out, bytes);
        }
        for _ in 0..=r.below(3) {
            let at = if r.one_in(3) { r.below(bytes.len()) } else { r.below(bytes.len().min(60)) };
            match r.below(8) {
                0..=2 => bytes[at] ^= 1 << r.below(8),
                3 => bytes[at] = r.pick(&[0, 1, 6, 17, 43, 44, 58, 60, 127, 255]),
                4 => bytes.truncate(at + 1),
                5 => bytes.extend([0; 9]),
                6 if bytes[0] >> 4 == 6 && bytes.len() > 40 => {
                    let options =
                        r.pick(&[[0, 0, 1, 4, 0, 0, 0, 0], [0, 0, 5, 2, 0, 0, 1, 0], [0; 8]]);
                    bytes = with_header(&bytes, r.pick(&[0, 44, 60, 60]), &options);
                }
                6 => {
                    let options =
                        r.pick(&[[1, 1, 1, 1], [148, 4, 0, 0], [0, 9, 9, 9], [131, 4, 4, 0]]);
                    if bytes[0] == 0x45 && bytes.len() > 20 {
                        bytes.splice(20..20, options);
                        bytes[0] = 0x46;
                        let length = n16(&bytes, 2) as u16;
                        bytes[2..4].copy_from_slice(&length.wrapping_add(4).to_be_bytes());
                    }
                }
                _ => out = !out,
            }
        }
        // Half of them get right checksums again, or few would get past those.
        if r.one_in(2) {
            repair(&mut bytes);
        }
        (out, bytes)
    }
}

fn repair(bytes: &mut [u8]) {
    let length = bytes.len();
    if bytes[0] >> 4 == 4 && length >= 20 {
        fix_header(bytes);
        let header = usize::from(bytes[0] & 15) * 4;
        let end = n16(bytes, 2).min(length);
        if (20..end).contains(&header) && n16(bytes, 6) & 0x3fff == 0 {
            let ip = |at: usize| IpAddr::from(<[u8; 4]>::try_from(&bytes[at..at + 4]).unwrap());
            seal(ip(12), ip(16), bytes[9], &mut bytes[header..end]);
        }
    } else if bytes[0] >> 4 == 6 && length > 40 {
        let ip = |at: usize| IpAddr::from(<[u8; 16]>::try_from(&bytes[at..at + 16]).unwrap());
        let (end, mut kind, mut at) = ((n16(bytes, 4) + 40).min(length), bytes[6], 40);
        while [0, 60].contains(&kind) && at + 8 <= end {
            kind = bytes[at];
            at += 8 * (usize::from(bytes[at + 1]) + 1);
        }
        if at < end {
            seal(ip(8), ip(24), kind, &mut bytes[at..end]);
        }
    }
}

fn random_rule(r: &mut Random) -> Rule {
    let mut rule = Rule::new(
        r.pick(&[Action::Allow, Action::Allow, Action::Allow, Action::Allow, Action::Block]),
        r.pick(&[Direction::Incoming, Direction::Incoming, Direction::Outgoing]),
    );
    rule.program = Program(r.pick(&[0, 1, 20, 21, 22]));
    rule.protocol = r.pick(&[Protocol::Any, Protocol::Tcp, Protocol::Udp, Protocol::Icmp]);
    if matches!(rule.protocol, Protocol::Tcp | Protocol::Udp) && r.one_in(2) {
        (rule.first_port, rule.last_port) = r.pick(&[(80, 80), (1, 443), (444, 65_535), (53, 53)]);
    }
    (rule.on_public, rule.on_private) =
        r.pick(&[(true, true), (true, true), (true, false), (false, true)]);
    rule.remote = match r.below(6) {
        0 => Remote::LOCAL_NETWORK,
        1 => Remote::network(address(r.pick(&[WEB, NEAR, NEAR6, WEB6])), 8 + r.below(25) as u32),
        2 => Remote::range(address("10.0.0.0"), address("192.168.1.9")),
        _ => Remote::ANYWHERE,
    };
    rule
}

/// Runs both side by side. `count` packets, or panics at the first difference.
fn compare(seed: u64, count: u32, seen: &mut [u64; 64]) {
    let mut net = Net::new();
    let mut model = Model { ask: true, ..Model::default() };
    if seed.is_multiple_of(2) {
        net.wall.set_outgoing(&OWNER, Outgoing::Allow).unwrap();
        model.ask = false;
    }
    let own = [(ME, 24), (ME6, 64), (ME_LINK, 64)];
    model.own = own.map(|(text, bits)| (number(address(text)), bits)).to_vec();
    let mut traffic = Traffic {
        random: Random(seed),
        numbers: HashMap::new(),
        steps: HashMap::new(),
        recent: vec![],
    };
    for i in 0..count {
        let r = &mut traffic.random;
        net.now += match r.below(20_000) {
            0 => 8_000_000,
            1..=4 => 400_000,
            5..=30 => 31_000,
            31..=150 => 5_000,
            n => n as u64 % 3,
        };
        if r.one_in(400) {
            let wall = &mut net.wall;
            match r.below(12) {
                0..=3 if wall.rules().len() < 8 => {
                    let mut rule = random_rule(r);
                    let lasts = r.pick(&[0, 0, 20_000]);
                    wall.add_rule(net.now, &OWNER, &rule, lasts).unwrap();
                    rule.id = wall.rules().last().unwrap().id;
                    rule.ends = if lasts == 0 { 0 } else { net.now + lasts };
                    model.rules.push(rule);
                    model.changed();
                }
                4..=6 if !wall.rules().is_empty() => {
                    let id = r.pick(wall.rules()).id;
                    wall.remove_rule(&OWNER, id).unwrap();
                    model.rules.retain(|rule| rule.id != id);
                    model.changed();
                }
                7 => {
                    let private = r.one_in(2);
                    let network = if private { Network::Private } else { Network::Public };
                    wall.set_network(&OWNER, network).unwrap();
                    model.private = private;
                    model.changed();
                }
                8 => {
                    model.ask = r.one_in(2);
                    let outgoing = if model.ask { Outgoing::Ask } else { Outgoing::Allow };
                    wall.set_outgoing(&OWNER, outgoing).unwrap();
                    model.changed();
                }
                9 => {
                    let program = r.pick(&[1, 20, 21, 22]);
                    wall.program_ended(Program(program));
                    model.flows.retain(|_, flow| flow.program != program);
                    model.messages.retain(|_, m| m.program != program);
                }
                10 => {
                    wall.new_network();
                    for (text, bits) in own {
                        wall.add_address(address(text), bits).unwrap();
                    }
                    model.private = false;
                    model.flows.clear();
                    model.changed();
                }
                _ => {
                    let open = (0..QUESTIONS).find_map(|i| wall.question(net.now, i).copied());
                    if let Some(q) = open.filter(|_| wall.rules().len() < 8) {
                        let action = r.pick(&[Action::Allow, Action::Block]);
                        let id = wall.answer(net.now, &OWNER, q.id, action, 0).unwrap();
                        let rule = Rule {
                            id,
                            program: q.program,
                            ..Rule::new(action, Direction::Outgoing)
                        };
                        model.rules.push(rule);
                        model.asked.remove(&q.program.0);
                        model.changed();
                    }
                }
            }
        }
        let (out, bytes) = traffic.next();
        let r = &mut traffic.random;
        // Mostly the program that belongs to the port.
        let usual = [20, 21, 22, 1][usize::from(bytes.last().unwrap_or(&0) % 4)];
        let program = match r.below(20) {
            0 => r.pick(&[0, 20, 20, MANAGER.0]),
            1 => r.pick(&[1, 20, 21, 22]),
            5..=8 if !out => 0,
            2 => usual,
            _ => 20,
        };
        let direction = if out { Direction::Outgoing } else { Direction::Incoming };
        let verdict = net.pass(Program(program), direction, &bytes);
        seen[verdict.reason as usize] += 1;
        assert!(
            !matches!(verdict.reason, Reason::TableFull | Reason::TooManyConnections),
            "the traffic was meant to fit in the table"
        );
        let expected = model.decide(net.now, out, program, &bytes);
        let got = match verdict.answer {
            Answer::Allow => Says::Pass(verdict.program.0),
            Answer::Ask => Says::Ask,
            Answer::Block => Says::Stop,
        };
        // Incoming packets are not held while a question is open.
        let expected = if expected == Says::Ask && !out { Says::Stop } else { expected };
        assert_eq!(
            got, expected,
            "seed {seed}, packet {i}: {verdict:?} for {program} {direction:?} {bytes:02x?}"
        );
    }
}

#[test]
fn a_million_random_packets_are_decided_the_same_way_twice() {
    let parts: Vec<_> = (0..16)
        .map(|part| {
            std::thread::spawn(move || {
                let mut seen = [0; 64];
                for seed in 0..5 {
                    compare(1000 * part + seed, 12_500, &mut seen);
                }
                seen
            })
        })
        .collect();
    let mut total = [0; 64];
    for part in parts {
        let seen = part.join().unwrap();
        total.iter_mut().zip(seen).for_each(|(sum, n)| *sum += n);
    }
    for reason in Reason::ALL {
        println!("{:>8}  {reason:?}", total[*reason as usize]);
    }
    assert_eq!(total.iter().sum::<u64>(), 1_000_000);
    // Every reason must come up, or the test tries less than it seems to.
    let never = [
        Reason::NotChecked,
        Reason::TableFull,
        Reason::TooManyConnections,
        Reason::TooManyQuestions,
    ];
    for reason in Reason::ALL {
        let count = total[*reason as usize];
        assert!(never.contains(reason) || count > 20, "{reason:?} only {count} times");
    }
}

/// Whatever was going on, after a rule that blocks everything only the messages
/// that IPv6 cannot work without may pass.
#[test]
fn nothing_gets_past_a_block_whatever_came_before() {
    let mut before = 0;
    for seed in 0..300 {
        let mut net = Net::open();
        net.rule(allow(Direction::Incoming));
        let mut traffic = Traffic {
            random: Random(seed),
            numbers: HashMap::new(),
            steps: HashMap::new(),
            recent: vec![],
        };
        for i in 0..2000 {
            if i == 1000 {
                net.rule(block(Direction::Incoming));
                net.rule(block(Direction::Outgoing));
            }
            let (out, bytes) = traffic.next();
            let direction = if out { Direction::Outgoing } else { Direction::Incoming };
            let program = Program(traffic.random.pick(&[1, 20, 20, 20]));
            let reason = net.pass(program, direction, &bytes).reason;
            if i < 1000 {
                before += u32::from(allowed(reason));
            } else {
                assert!(!allowed(reason) || reason == Reason::Needed, "{reason:?} {bytes:02x?}");
            }
        }
    }
    assert!(before > 10_000, "only {before} were allowed before");
}

/// The largest and smallest times, places and lengths.
#[test]
fn extreme_numbers_never_crash_it() {
    let most = u64::MAX;
    let data = udp((WEB, 53), (ME, 4000), b"x");
    let mut net = Net::open();
    net.wall.add_rule(0, &OWNER, &allow(Direction::Incoming), most).unwrap();
    for now in [0, 1, most - 60_000, most - 1, most, 0] {
        for start in [0, 1, data.len() as u32, 1 << 31, u32::MAX] {
            for length in [0, 1, data.len() as u32, u32::MAX] {
                for direction in [Direction::Incoming, Direction::Outgoing] {
                    let packet = Packet { start, length, program: BROWSER, direction };
                    let mut verdicts = [Verdict::BLOCKED];
                    net.wall.check_batch(now, &data, &[packet], &mut verdicts);
                    let whole = start == 0 && length as usize == data.len();
                    assert!(whole || !allowed(verdicts[0].reason));
                }
            }
        }
        net.now = now;
        net.send(BROWSER, &udp((ME, 4000), (WEB, 53), b"x"));
        for piece in cut((ME, 4000), (WEB, 53), 1, &[0; 2000], 1200) {
            net.send(BROWSER, &piece);
        }
        net.wall.set_outgoing(&OWNER, Outgoing::Ask).unwrap();
        net.send(GAME, &udp((ME, 4001), (WEB, 53), b"x"));
        net.wall.set_outgoing(&OWNER, Outgoing::Allow).unwrap();
        net.wall.connections(now, Program::NONE);
        net.wall.question(now, usize::MAX);
        net.wall.log_line(Direction::Incoming, usize::MAX);
    }
}

/// Bytes without any sense at all.
#[test]
fn pure_noise_is_never_allowed_and_never_crashes() {
    let mut random = Random(99);
    let mut net = Net::open();
    net.rule(allow(Direction::Incoming));
    for _ in 0..200_000 {
        let mut bytes: Vec<u8> = (0..random.below(90)).map(|_| random.next() as u8).collect();
        if let (Some(first), true) = (bytes.first_mut(), random.one_in(2)) {
            *first = random.pick(&[0x45, 0x46, 0x4f, 0x60]);
        }
        let direction = random.pick(&[Direction::Incoming, Direction::Outgoing]);
        let verdict = net.pass(BROWSER, direction, &bytes);
        assert_eq!(verdict.answer, Answer::Block);
    }
}
