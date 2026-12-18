//! Visitors who have knocked but not come in yet.
//!
//! A visitor sends a first packet, gets our answer, and has to answer that. Until then
//! nobody knows whether he really exists, so he gets only one of these small places and
//! never one of a program's connections. However many knock and then say nothing, a
//! program that waits for visitors goes on waiting. The others still get in, unless so many
//! knock that their places are gone before they can answer.

use crate::address::IpAddress;
use crate::ranges::after;
use crate::tcp::{ACK, Greeting, NO_SCALE, Segment, greeting};

/// A hash that outsiders cannot guess picks the row. In a full row, the oldest goes.
pub(crate) const ROWS: usize = 32;
const WAYS: usize = 8;
const VISITORS: usize = ROWS * WAYS;

const SECOND: u64 = 1_000_000;
/// Our answer is sent this often: after 1, 2, 4 and 8 seconds again.
const TRIES: u32 = 5;
/// Nobody stays longer than that takes.
const LONGEST: u64 = 32 * SECOND;
/// This long, we look for the card of a visitor. Perhaps he does not exist.
const NO_WAY: u64 = 4 * SECOND;
/// Places to look at in one go for answers that have to be sent again.
pub(crate) const LOOKS: u32 = 8;

/// Both ends of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Pair {
    pub own: IpAddress,
    pub other: IpAddress,
    pub own_port: u16,
    pub other_port: u16,
}

impl Pair {
    pub const NONE: Pair =
        Pair { own: IpAddress::NONE, other: IpAddress::NONE, own_port: 0, other_port: 0 };

    /// For hashing.
    pub fn words(&self) -> [u64; 5] {
        let ([a, b], [c, d]) = (self.own.words(), self.other.words());
        [a, b, c, d, (self.own_port as u64) << 16 | self.other_port as u64]
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Visitor {
    pub pair: Pair,
    pub hello: Greeting,
    /// When our answer was sent for the first time.
    pub since: u64,
    /// When to send it again. Zero for an empty place.
    pub due: u64,
    pub tries: u32,
}

const NOBODY: Visitor = Visitor {
    pair: Pair::NONE,
    hello: Greeting {
        ours: 0,
        theirs: 0,
        window: 0,
        most: 0,
        scale: 0,
        can_report: false,
        limit: 0,
    },
    since: 0,
    due: 0,
    tries: 0,
};

/// All zero is an empty list.
#[repr(C)]
pub(crate) struct Visitors {
    list: [Visitor; VISITORS],
    looked: u32,
}

impl Visitors {
    pub fn at(&mut self, at: usize) -> &mut Visitor {
        &mut self.list[at % VISITORS]
    }

    pub fn find(&self, row: usize, pair: &Pair) -> Option<usize> {
        let first = row % ROWS * WAYS;
        (first..first + WAYS).find(|&at| self.list[at].due != 0 && self.list[at].pair == *pair)
    }

    /// Somebody knocks. Returns his place. If he only repeats himself, he keeps it, and
    /// our first number stays the same.
    pub fn knock(&mut self, now: u64, row: usize, pair: &Pair, hello: &Greeting) -> usize {
        let known = self.find(row, pair);
        if let Some(at) = known
            && self.list[at].hello.theirs == hello.theirs
        {
            return at;
        }
        let first = row % ROWS * WAYS;
        let at = match known {
            Some(at) => at,
            None => {
                let mut oldest = first;
                for at in first..first + WAYS {
                    if self.list[at].due == 0 {
                        oldest = at;
                        break;
                    }
                    if self.list[at].since < self.list[oldest].since {
                        oldest = at;
                    }
                }
                oldest
            }
        };
        let now = now.max(1);
        self.list[at] = Visitor { pair: *pair, hello: *hello, since: now, due: now, tries: 0 };
        at
    }

    /// Our answer to the visitor at `at`. The caller must send it.
    pub fn answer(&mut self, now: u64, at: usize, room: u32) -> Segment {
        let visitor = &mut self.list[at];
        if visitor.tries == 0 {
            visitor.since = now.max(1);
        }
        visitor.tries += 1;
        visitor.due = now + (SECOND << visitor.tries.min(TRIES)) / 2;
        let hello = &visitor.hello;
        let mut answer = greeting(hello.ours, hello.limit, room);
        answer.flags |= ACK;
        answer.acknowledged = hello.theirs.wrapping_add(1);
        // Only offer what the visitor knows.
        answer.can_report = hello.can_report;
        if hello.scale == NO_SCALE {
            answer.scale = NO_SCALE;
        }
        answer
    }

    /// There is no way to the visitor at `at`, or not yet. Looks again soon, and then less
    /// and less often.
    pub fn wait(&mut self, now: u64, at: usize) {
        let visitor = &mut self.list[at];
        visitor.due = now + now.saturating_sub(visitor.since).clamp(1000, SECOND);
    }

    /// Looks at the next place. Returns it if its visitor needs our answer again.
    pub fn next_due(&mut self, now: u64) -> Option<usize> {
        let at = self.looked as usize % VISITORS;
        self.looked = self.looked.wrapping_add(1);
        let visitor = &mut self.list[at];
        if visitor.due == 0 || now < visitor.due {
            return None;
        }
        let patience = if visitor.tries == 0 { NO_WAY } else { LONGEST };
        if visitor.tries >= TRIES || now.saturating_sub(visitor.since) > patience {
            *visitor = NOBODY;
            return None;
        }
        Some(at)
    }

    pub fn leave(&mut self, at: usize) {
        self.list[at] = NOBODY;
    }

    /// Forgets everybody who knocked on this port, or on any port if it is zero.
    pub fn forget(&mut self, port: u16) {
        for visitor in &mut self.list {
            if port == 0 || visitor.pair.own_port == port {
                visitor.due = 0;
            }
        }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.list.iter().filter(|visitor| visitor.due != 0).count()
    }
}

impl Visitor {
    /// True if a packet can be the answer to our answer. Only who saw that one knows its
    /// number. `room` is how much we offered.
    pub fn is_real(&self, seg: &Segment, room: u32) -> bool {
        let next = self.hello.theirs.wrapping_add(1);
        seg.acknowledged == self.hello.ours.wrapping_add(1)
            && !after(next, seg.sequence)
            && !after(seg.sequence, next.wrapping_add(room.min(0xffff)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELLO: Greeting = Greeting { ours: u32::MAX, theirs: 999, ..NOBODY.hello };

    /// The firewall checks this too, but here nothing relies on that.
    #[test]
    fn only_who_saw_our_number_is_real() {
        let visitor = Visitor { hello: HELLO, ..NOBODY };
        let answer = |acknowledged, sequence| {
            let seg = Segment { flags: ACK, sequence, acknowledged, ..Segment::NOTHING };
            visitor.is_real(&seg, 4096)
        };
        assert!(answer(0, 1000) && answer(0, 1000 + 4096));
        assert!(!answer(0, 999) && !answer(0, 1000 + 4097));
        assert!(!answer(1, 1000) && !answer(u32::MAX, 1000) && !answer(1 << 31, 1000));
    }

    #[test]
    fn in_a_full_row_the_oldest_goes() {
        // SAFETY: all zero is an empty list, as its description says.
        let mut visitors: Box<Visitors> = unsafe { Box::new_zeroed().assume_init() };
        let pair = |port| Pair { own_port: 80, other_port: port, ..Pair::NONE };
        for port in 1..=WAYS as u16 + 1 {
            let at = visitors.knock(port as u64, 3, &pair(port), &HELLO);
            visitors.answer(port as u64, at, 4096);
            // Who repeats himself keeps his place, and our number for him.
            assert_eq!(visitors.knock(50, 3, &pair(port), &HELLO), at);
        }
        assert_eq!(visitors.count(), WAYS);
        assert!(visitors.find(3, &pair(1)).is_none());
        assert!((2..=WAYS as u16 + 1).all(|port| visitors.find(3, &pair(port)).is_some()));
        // Nobody stays for ever.
        for now in 1..100_000 {
            if let Some(at) = visitors.next_due(now * 1000) {
                visitors.answer(now * 1000, at, 4096);
            }
        }
        assert_eq!(visitors.count(), 0);
    }
}
