//! Asking a time server what time it is.
//!
//! The simple form of NTP, as RFC 5905 section 14 and RFC 4330 describe it: one
//! question, one answer, and no attempt to average many servers. The answers are not
//! signed, so a hostile network can still give a wrong time.

use crate::address::IpAddress;
use crate::address::eight;
use crate::datagrams::answer_from;
use crate::link::{Cable, Link};
use crate::packet::Outer;
use crate::random::{Secrets, Use};

const SERVER: u16 = 123;
const TRIES: u32 = 3;
const WAIT_US: u64 = 2_000_000;
/// If there is no way to the server, this is when we stop trying.
const LONGEST_US: u64 = 6_000_000;

/// The length of a question and of the part of an answer that we read.
pub(crate) const LENGTH: usize = 48;

/// From 1900, where NTP starts counting, to 1970.
const TO_1970: u64 = 2_208_988_800;
/// A question takes this long at most. After that the answer is too imprecise.
const SLOWEST_US: u64 = 2_000_000;

/// Asks one server at a time. All zero is a clock that does not know the time.
#[repr(C)]
pub(crate) struct Clock {
    /// Who is being asked, or [`IpAddress::NONE`].
    server: IpAddress,
    pub port: u16,
    tries: u32,
    cookie: u64,
    asked: u64,
    sent: u64,
    /// What to add to the bus's clock to get microseconds since 1970. Zero if unknown.
    ahead: u64,
}

impl Clock {
    pub fn ask(&mut self, now: u64, server: IpAddress) {
        (self.server, self.asked) = (server, now);
        (self.tries, self.cookie) = (0, 0);
    }

    pub fn is_asking(&self) -> bool {
        self.server != IpAddress::NONE
    }

    pub fn time(&self, now: u64) -> Option<u64> {
        if self.ahead == 0 { None } else { Some(self.ahead + now) }
    }

    pub fn end_old(&mut self, now: u64) {
        if self.is_asking() && now.saturating_sub(self.asked) > LONGEST_US {
            self.server = IpAddress::NONE;
        }
    }

    pub fn send_due<C: Cable>(&mut self, link: &mut Link<C>, secrets: &Secrets) {
        let waits = self.cookie != 0 && link.now.saturating_sub(self.sent) < WAIT_US;
        if !self.is_asking() || waits || self.tries == TRIES || !link.can_send() {
            return;
        }
        let Some(envelope) = link.envelope(link.own.source(self.server), self.server) else {
            return;
        };
        self.tries += 1;
        self.sent = link.now;
        let what = [link.now, self.tries as u64, SERVER as u64, 0, 0];
        self.cookie = secrets.number(Use::Other, &what) | 1;
        let start = envelope.start() + 8;
        link.frame[start..start + LENGTH].copy_from_slice(&question(self.cookie));
        let length = envelope.udp(link.frame, self.port, SERVER, LENGTH);
        link.send(length);
    }

    /// A UDP message that the firewall let in.
    pub fn hear(&mut self, now: u64, frame: &[u8], ip: &Outer) {
        if !self.is_asking() {
            return;
        }
        let took = now.saturating_sub(self.sent);
        if let Some((start, end)) = answer_from(frame, ip, self.server, SERVER, self.port)
            && let Some(time) = read(&frame[start..end], self.cookie, took)
        {
            self.ahead = time.saturating_sub(now);
            self.server = IpAddress::NONE;
        }
    }
}

/// `cookie` is random. Only a server that saw the question can repeat it, and it does
/// not reveal what this computer thinks the time is.
pub(crate) fn question(cookie: u64) -> [u8; LENGTH] {
    let mut message = [0; LENGTH];
    message[0] = 4 << 3 | 3; // Version 4, from a client.
    message[40..].copy_from_slice(&cookie.to_be_bytes());
    message
}

/// Microseconds since 1970 at the moment the answer arrived. `None` if the answer is
/// not for our question, or if the server itself does not know the time.
pub(crate) fn read(answer: &[u8], cookie: u64, took_us: u64) -> Option<u64> {
    if answer.len() < LENGTH || cookie == 0 || took_us > SLOWEST_US {
        return None;
    }
    let (alarm, mode, distance) = (answer[0] >> 6, answer[0] & 7, answer[1]);
    if alarm == 3 || mode != 4 || distance == 0 || distance > 15 || eight(answer, 24) != cookie {
        return None;
    }
    let (heard, sent) = (from_1970(eight(answer, 32))?, from_1970(eight(answer, 40))?);
    // How long the server thought about it does not count as travelling.
    let thinking = sent.checked_sub(heard)?;
    let travelling = took_us.checked_sub(thinking)?;
    Some(sent + travelling / 2)
}

/// Turns NTP's time, 32 bits of seconds and 32 bits of fraction, into microseconds
/// since 1970.
fn from_1970(time: u64) -> Option<u64> {
    if time == 0 {
        return None;
    }
    let (mut seconds, fraction) = (time >> 32, time & 0xffff_ffff);
    // The seconds start again in February 2036. Half the range belongs to each turn.
    if seconds < 1 << 31 {
        seconds += 1 << 32;
    }
    // The server may say anything, even a time before 1970.
    Some(seconds.checked_sub(TO_1970)? * 1_000_000 + ((fraction * 1_000_000) >> 32))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COOKIE: u64 = 0x0123_4567_89ab_cdef;

    fn answer(heard: u64, sent: u64) -> [u8; LENGTH] {
        let mut message = [0; LENGTH];
        message[0] = 4 << 3 | 4;
        message[1] = 2;
        message[24..32].copy_from_slice(&COOKIE.to_be_bytes());
        message[32..40].copy_from_slice(&heard.to_be_bytes());
        message[40..].copy_from_slice(&sent.to_be_bytes());
        message
    }

    #[test]
    fn an_answer_gives_the_time_it_arrived() {
        // 1 January 2026 is 3,976,214,400 seconds after 1900.
        let heard = 3_976_214_400 << 32;
        let sent = heard | 1 << 31; // half a second later
        let time = read(&answer(heard, sent), COOKIE, 600_000);
        assert_eq!(time, Some(1_767_225_600_000_000 + 500_000 + 50_000));
        // After the counter started again in 2036.
        let time = read(&answer(1 << 32, 1 << 32), COOKIE, 0);
        assert_eq!(time, Some((4_294_967_297 - TO_1970) * 1_000_000));
    }

    #[test]
    fn a_wrong_answer_is_ignored() {
        let time = 3_976_214_400 << 32;
        let good = answer(time, time);
        assert!(read(&good, COOKIE, 1000).is_some());
        assert!(read(&good, COOKIE + 1, 1000).is_none());
        assert!(read(&good, COOKIE, SLOWEST_US + 1).is_none());
        assert!(read(&good[..47], COOKIE, 1000).is_none());
        for (at, value) in [(0, 4 << 3 | 3), (0, 3 << 6 | 4 << 3 | 4), (1, 0), (1, 16)] {
            let mut bad = good;
            bad[at] = value;
            assert!(read(&bad, COOKIE, 1000).is_none());
        }
        assert!(read(&answer(0, time), COOKIE, 1000).is_none());
        assert!(read(&answer(time, time - 1), COOKIE, 1000).is_none());
        assert!(read(&answer(time, time + (1 << 32)), COOKIE, 1000).is_none());
        assert!(read(&answer(0, 0), 0, 1000).is_none());
        // Between 1968 and 1970, which is before we start counting.
        for seconds in [1 << 31, TO_1970 - 1] {
            assert!(read(&answer(seconds << 32, seconds << 32), COOKIE, 1000).is_none());
        }
        assert_eq!(read(&answer(TO_1970 << 32, TO_1970 << 32), COOKIE, 0), Some(0));
    }
}
