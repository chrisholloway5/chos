//! Looking up names. RFC 1035, and RFC 5452 against forged answers.
//!
//! The answers are not signed, so a hostile network can still lie. But somebody who does
//! not see the question has to guess its number and its port, which are random and new
//! for every try.

use chos_firewall::Program;

use crate::address::IpAddress;
use crate::datagrams::answer_from;
use crate::gate::{same, two};
use crate::handle::{Error, Handle, User, find, free_place};
use crate::link::{Cable, Link};
use crate::packet::{Outer, put_two};
use crate::random::{Secrets, Use};

/// Names being looked up at the same time.
pub const LOOKUPS: usize = 8;
/// Addresses that one look-up can give.
pub const ANSWERS: usize = 8;

const SERVER: u16 = 53;
const HEADER: usize = 12;
/// The longest name, as it is sent: with the length before every part, and a zero.
const NAME: usize = 255;
const A: u32 = 1;
const ALIAS: u32 = 5;
const AAAA: u32 = 28;
/// One name may stand for another, but not more often than this.
const ALIASES: u32 = 8;
/// A name may go on somewhere else, and there go on somewhere else again.
const JUMPS: u32 = 4;

const TRIES: u32 = 5;
const WAIT_US: u64 = 1_500_000;
const LONGEST_US: u64 = 9_000_000;

/// What became of a look-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Names {
    Waiting,
    /// This many addresses were written.
    Found(usize),
    /// The name does not exist, or no server answered.
    NotFound,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Lookup {
    /// The question as it is sent: the name, the kind of address, and the class.
    question: [u8; NAME + 4],
    length: u32,
    is_over: bool,
    tries: u32,
    /// Our port, or zero if no question is open.
    port: u16,
    number: u32,
    server: IpAddress,
    started: u64,
    next_at: u64,
    found: [IpAddress; ANSWERS],
    count: u32,
}

/// All zero is fine.
#[repr(C)]
pub(crate) struct Lookups {
    users: [User; LOOKUPS],
    list: [Lookup; LOOKUPS],
}

impl Lookups {
    pub fn start(
        &mut self,
        now: u64,
        program: Program,
        name: &[u8],
        v6: bool,
    ) -> Result<Handle, Error> {
        let index = free_place(&self.users)?;
        let lookup = &mut self.list[index];
        let Some(length) = write_name(name, &mut lookup.question) else {
            return Err(Error::BadName);
        };
        put_two(&mut lookup.question, length, if v6 { AAAA } else { A });
        put_two(&mut lookup.question, length + 2, 1);
        lookup.length = length as u32 + 4;
        lookup.is_over = false;
        (lookup.tries, lookup.port, lookup.count) = (0, 0, 0);
        (lookup.started, lookup.next_at) = (now, now);
        Ok(self.users[index].begin(index, program, 0))
    }

    /// The result. After any answer but `Waiting`, the handle is used up.
    pub fn result(
        &mut self,
        program: Program,
        handle: Handle,
        found: &mut [IpAddress; ANSWERS],
    ) -> Result<Names, Error> {
        let index = find(&self.users, program, handle)?;
        let lookup = &self.list[index];
        if !lookup.is_over {
            return Ok(Names::Waiting);
        }
        self.users[index].end();
        let count = lookup.count as usize;
        if count == 0 {
            return Ok(Names::NotFound);
        }
        found[..count].copy_from_slice(&lookup.found[..count]);
        Ok(Names::Found(count))
    }

    pub fn program_ended(&mut self, program: Program) {
        for user in &mut self.users {
            if user.program == program {
                user.end();
            }
        }
    }

    /// The network went away, so no answer will come.
    pub fn give_up(&mut self) {
        for lookup in &mut self.list {
            lookup.is_over = true;
        }
    }

    /// Ends what takes too long.
    pub fn end_old(&mut self, now: u64) {
        for lookup in &mut self.list {
            lookup.is_over |= now.saturating_sub(lookup.started) > LONGEST_US;
        }
    }

    /// Sends the questions that are due, each to the next server in the list.
    pub fn send_due<C: Cable>(
        &mut self,
        link: &mut Link<C>,
        secrets: &Secrets,
        servers: &[IpAddress],
    ) {
        for index in 0..LOOKUPS {
            let (user, lookup) = (&self.users[index], &mut self.list[index]);
            let waits = user.is_free() || lookup.is_over || link.now < lookup.next_at;
            if waits || servers.is_empty() || !link.can_send() {
                continue;
            }
            if lookup.tries == TRIES {
                lookup.is_over = true;
                continue;
            }
            let server = servers[lookup.tries as usize % servers.len()];
            let Some(envelope) = link.envelope(link.own.source(server), server) else {
                // Soon it is known how to reach it. If not, try the next one.
                if link.now.saturating_sub(lookup.next_at) > WAIT_US {
                    lookup.tries += 1;
                    lookup.next_at = link.now;
                }
                continue;
            };
            let what = [index as u64, link.now, user.turn as u64, 53, lookup.tries as u64];
            let random = secrets.number(Use::Other, &what);
            lookup.number = random as u32 & 0xffff;
            lookup.port = 49152 + (random >> 32) as u16 % 16384;
            lookup.server = server;
            lookup.tries += 1;
            lookup.next_at = link.now + WAIT_US;
            let start = envelope.start() + 8;
            let length = HEADER + lookup.length as usize;
            let message = &mut link.frame[start..start + length];
            // Our number, "please find out the rest too", one question, nothing else.
            put_two(message, 0, lookup.number);
            message[2..HEADER].copy_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
            message[HEADER..].copy_from_slice(&lookup.question[..length - HEADER]);
            let length = envelope.udp(link.frame, lookup.port, SERVER, length);
            link.send(length);
        }
    }

    /// A UDP message that the firewall let in. True if it was an answer to us.
    pub fn hear(&mut self, now: u64, frame: &[u8], ip: &Outer) -> bool {
        for index in 0..LOOKUPS {
            let lookup = &mut self.list[index];
            if self.users[index].is_free() || lookup.is_over || lookup.port == 0 {
                continue;
            }
            let answer = answer_from(frame, ip, lookup.server, SERVER, lookup.port);
            if let Some((start, end)) = answer {
                lookup.understand(now, &frame[start..end]);
                return true;
            }
        }
        false
    }
}

impl Lookup {
    fn understand(&mut self, now: u64, message: &[u8]) {
        let length = self.length as usize;
        let fits = message.len() >= HEADER + length
            && two(message, 0) == self.number
            // It is an answer, to a question.
            && two(message, 2) & 0xf800 == 0x8000
            && two(message, 4) == 1
            && same(&message[HEADER..HEADER + length], &self.question[..length]);
        if !fits {
            return;
        }
        self.port = 0;
        match message[3] & 15 {
            0 => {
                self.read_answers(message, HEADER + length);
                self.is_over = true;
            }
            // The name does not exist.
            3 => self.is_over = true,
            // This server cannot help, but another one may.
            _ => self.next_at = now,
        }
    }

    /// Follows the name through its aliases to the addresses.
    fn read_answers(&mut self, message: &[u8], start: usize) {
        let mut name = HEADER;
        for _ in 0..=ALIASES {
            let Some(alias) = self.read_for(message, start, name) else { return };
            if self.count > 0 || alias == 0 {
                return;
            }
            name = alias;
        }
    }

    /// Takes the addresses of one name. Returns where its alias is, or zero, or `None`
    /// if the message is broken.
    fn read_for(&mut self, message: &[u8], start: usize, name: usize) -> Option<usize> {
        let wanted = two(&self.question, self.length as usize - 4);
        let size = if wanted == A { 4 } else { 16 };
        let (mut at, mut left, mut alias) = (start, two(message, 6), 0);
        while left > 0 {
            let body = skip_name(message, at)?;
            if body + 10 > message.len() {
                return None;
            }
            let (kind, class) = (two(message, body), two(message, body + 2));
            let (data, length) = (body + 10, two(message, body + 8) as usize);
            if data + length > message.len() {
                return None;
            }
            if class == 1 && is_same_name(message, at, name) {
                if kind == wanted && length == size && (self.count as usize) < ANSWERS {
                    self.found[self.count as usize] = if size == 4 {
                        IpAddress::read_v4(message, data)
                    } else {
                        IpAddress::read_v6(message, data)
                    };
                    self.count += 1;
                } else if kind == ALIAS {
                    alias = data;
                }
            }
            at = data + length;
            left -= 1;
        }
        Some(alias)
    }
}

/// Writes `www.example.org` as `3www7example3org0` and returns the length. `None` if it
/// is not a name.
fn write_name(name: &[u8], out: &mut [u8; NAME + 4]) -> Option<usize> {
    // A dot at the end only says that the name is complete.
    let is_dotted = name.len() > 1 && name[name.len() - 1] == b'.';
    let count = name.len() - is_dotted as usize;
    if count == 0 || count + 2 > NAME {
        return None;
    }
    let mut start = 0;
    for i in 0..=count {
        if i == count || name[i] == b'.' {
            if i == start || i - start > 63 {
                return None;
            }
            out[start] = (i - start) as u8;
            start = i + 1;
        } else if matches!(name[i], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_') {
            out[i + 1] = name[i];
        } else {
            return None;
        }
    }
    out[count + 1] = 0;
    Some(count + 2)
}

/// Where a name ends in the message.
fn skip_name(message: &[u8], mut at: usize) -> Option<usize> {
    while at < message.len() {
        let length = message[at] as usize;
        if length == 0 {
            return Some(at + 1);
        }
        if length >= 192 {
            return Some(at + 2);
        }
        if length > 63 {
            return None;
        }
        at += length + 1;
    }
    None
}

/// A name may go on somewhere before itself. Finds where its next real part is.
fn follow(message: &[u8], mut at: usize) -> Option<usize> {
    let mut jumps = 0;
    while at + 1 < message.len() && message[at] >= 192 {
        let to = (two(message, at) & 0x3fff) as usize;
        jumps += 1;
        if to >= at || jumps > JUMPS {
            return None;
        }
        at = to;
    }
    if at < message.len() && message[at] < 64 { Some(at) } else { None }
}

/// Compares two names in a message. Large and small letters are the same.
fn is_same_name(message: &[u8], mut a: usize, mut b: usize) -> bool {
    // No name is longer than this, even if it is made to go in circles. Without this limit,
    // one answer could keep a thread of a GPU busy for far too long.
    let mut left = NAME;
    while left > 0 {
        let (Some(x), Some(y)) = (follow(message, a), follow(message, b)) else { return false };
        let length = message[x] as usize;
        if length + 1 > left {
            return false;
        }
        left -= length + 1;
        if message[y] as usize != length || x.max(y) + 1 + length > message.len() {
            return false;
        }
        if length == 0 {
            return true;
        }
        for i in 1..=length {
            if !message[x + i].eq_ignore_ascii_case(&message[y + i]) {
                return false;
            }
        }
        (a, b) = (x + length + 1, y + length + 1);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::pretend::Random;

    fn written(name: &str) -> Option<Vec<u8>> {
        let mut out = [0xaa; NAME + 4];
        write_name(name.as_bytes(), &mut out).map(|length| out[..length].to_vec())
    }

    #[test]
    fn names_are_written_part_by_part() {
        assert_eq!(written("www.example.org").unwrap(), b"\x03www\x07example\x03org\0");
        assert_eq!(written("a.").unwrap(), b"\x01a\0");
        let long = "a".repeat(63);
        assert!(written(&long).is_some() && written(&(long.clone() + "a")).is_none());
        let longest = [&long[..], &long, &long, &long[..61]].join(".");
        assert_eq!(written(&longest).unwrap().len(), 255);
        assert!(written(&(longest + "a")).is_none());
        for wrong in ["", ".", "..", ".a", "a..b", "a b", "\u{e4}", "a\0"] {
            assert_eq!(written(wrong), None, "{wrong:?}");
        }
    }

    /// One record of an answer: whose it is, its kind, and what it says.
    fn record(name: &[u8], kind: u8, data: &[u8]) -> Vec<u8> {
        [name, &[0, kind, 0, 1, 0, 0, 0, 60, 0, data.len() as u8], data].concat()
    }

    /// What a look-up of `a.b` makes of these records.
    fn ask(v6: bool, records: &[Vec<u8>]) -> Vec<IpAddress> {
        // SAFETY: all zero is fine, as its description says.
        let mut lookups: Box<Lookups> = unsafe { Box::new_zeroed().assume_init() };
        let handle = lookups.start(5, Program(3), b"a.b", v6).unwrap();
        let lookup = &mut lookups.list[0];
        (lookup.port, lookup.number) = (9, 77);
        let mut message = vec![0, 77, 0x81, 0x80, 0, 1, 0, records.len() as u8, 0, 0, 0, 0];
        message.extend(&lookup.question[..lookup.length as usize]);
        message.extend(records.concat());
        lookup.understand(6, &message);
        let mut found = [IpAddress::NONE; ANSWERS];
        match lookups.result(Program(3), handle, &mut found).unwrap() {
            Names::Found(count) => found[..count].to_vec(),
            Names::NotFound => Vec::new(),
            Names::Waiting => panic!("no answer"),
        }
    }

    #[test]
    fn aliases_lead_to_the_address_in_any_order() {
        let (one, two) = (IpAddress::v4(1, 2, 3, 4), IpAddress::v4(5, 6, 7, 8));
        // "a.b is c", with the name of the question, and then c's address.
        let question = b"\xc0\x0c";
        let alias = record(question, 5, b"\x01c\0");
        let real = record(b"\x01C\0", 1, &[1, 2, 3, 4]);
        let other = record(b"\x01d\0", 1, &[9; 4]);
        let direct = record(question, 1, &[5, 6, 7, 8]);
        assert_eq!(ask(false, &[alias.clone(), real.clone()]), [one]);
        assert_eq!(ask(false, &[other.clone(), real.clone(), alias]), [one]);
        assert_eq!(ask(false, &[direct.clone(), direct.clone()]), [two, two]);
        assert_eq!(ask(false, &vec![direct.clone(); 20]).len(), ANSWERS);
        // Not for this name, the wrong kind, and a name that stands for itself.
        assert!(ask(false, &[other, real]).is_empty());
        assert!(ask(true, &[direct]).is_empty());
        assert!(ask(false, &[record(question, 5, question)]).is_empty());
    }

    #[test]
    fn only_the_answer_to_our_question_counts() {
        // SAFETY: all zero is fine, as its description says.
        let mut lookups: Box<Lookups> = unsafe { Box::new_zeroed().assume_init() };
        lookups.start(5, Program(3), b"a.b", false).unwrap();
        let lookup = &mut lookups.list[0];
        (lookup.port, lookup.number) = (9, 77);
        let mut message = vec![0, 77, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
        message.extend(&lookup.question[..lookup.length as usize]);
        message.extend(record(b"\xc0\x0c", 1, &[1, 2, 3, 4]));
        // Another number, a question, two questions, another name, another kind.
        for (at, value) in [(0, 1), (1, 78), (2, 1), (5, 2), (13, b'x'), (18, 28)] {
            let mut wrong = message.clone();
            assert_ne!(std::mem::replace(&mut wrong[at], value), value);
            lookup.understand(6, &wrong);
            assert!(!lookup.is_over, "byte {at}");
        }
        lookup.understand(6, &message);
        assert!(lookup.is_over && lookup.count == 1);
    }

    #[test]
    fn nonsense_never_gets_out_of_bounds() {
        let mut random = Random(4);
        for _ in 0..200_000 {
            let bytes = |random: &mut Random| {
                let length = random.below(60) as usize;
                (0..length)
                    .map(|_| match random.below(4) {
                        0 => 0xc0,
                        1 => random.below(50) as u8,
                        2 => random.below(6) as u8,
                        _ => random.next() as u8,
                    })
                    .collect::<Vec<u8>>()
            };
            let records = [
                bytes(&mut random),
                record(b"\xc0\x0c", 5, &bytes(&mut random)),
                bytes(&mut random),
            ];
            ask(random.below(2) == 0, &records);
        }
    }

    /// Names made so that comparing two of them takes as long as it can. A thread of a GPU
    /// is much slower than this and must not be busy for long.
    #[test]
    fn an_answer_made_to_be_slow_is_not() {
        // The first record comes after 12 bytes and the question, and its text 12 later.
        let text = 12 + 5 + 4 + 12;
        // 63 letters, and then the same again and again.
        let mut endless = vec![63];
        endless.extend([b'a'; 63]);
        endless.extend([0xc0, text]);
        let mut circles = vec![record(b"\xc0\x0c", 5, &endless)];
        circles.extend((0..100).map(|_| record(&[0xc0, text], 5, &[0xc0, text])));
        // The question's name, but only after hundreds of jumps.
        let (mut jumps, mut at, mut last) = (Vec::new(), text as usize, 12);
        for _ in 0..4 {
            let mut chain = Vec::new();
            for _ in 0..120 {
                chain.extend([0xc0 | (last >> 8) as u8, last as u8]);
                (last, at) = (at, at + 2);
            }
            jumps.push(record(b"\xc0\x0c", 16, &chain));
            at += 12;
        }
        let name = [0xc0 | (last >> 8) as u8, last as u8];
        jumps.extend((0..40).map(|_| record(&name, 5, &name)));
        for records in [circles, jumps] {
            let start = std::time::Instant::now();
            for _ in 0..5000 {
                assert!(ask(false, &records).is_empty());
            }
            assert!(start.elapsed().as_millis() < 1000, "{:?}", start.elapsed());
        }
    }
}
