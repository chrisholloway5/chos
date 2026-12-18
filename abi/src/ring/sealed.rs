//! A faster way to use the same [`Ring`]: the stamp is a sum over the whole message.
//!
//! With the plain queue, the reader must see the stamp first and fetch the words after
//! it. From the GPU that means two slow trips to far memory and a fence. Here the stamp
//! says what the words must be, so one look at all 64 bytes is enough: if they do not
//! fit together, the message is not complete yet. Nothing has to arrive in order.
//!
//! Both ends must use this module. The sum is there for messages that are half written,
//! not for liars: a program can only spoil its own queue, as with the plain one.
//!
//! Others choose some of the words that a program gets, such as a label. With a sum that
//! everybody can work out, they could choose them so that half of one message and half of
//! another look whole. So each queue has a **key**, a number that only its two ends know.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use super::{Ring, SLOTS, SendError};
use crate::message::{Message, WORDS};

/// One whole slot, as it lies in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Sealed {
    pub stamp: u64,
    pub message: Message,
}

const _: () = assert!(size_of::<Sealed>() == 64);

impl Sealed {
    pub const EMPTY: Sealed = Sealed { stamp: 0, message: Message::new(0, 0, [0; 3]) };

    /// Is this the complete message for this position?
    pub fn fits(&self, key: u64, position: u64) -> bool {
        self.stamp == stamp(key, position, &self.message.to_words())
    }
}

/// From the digits of pi.
const SALT: [u64; WORDS + 1] = [
    0x243f_6a88_85a3_08d3,
    0x1319_8a2e_0370_7345,
    0xa409_3822_299f_31d1,
    0x082e_fa98_ec4e_6c89,
    0x4528_21e6_38d0_1377,
    0xbe54_66cf_34e9_0c6d,
    0xc0ac_29b7_c97c_50dd,
    0x3f84_d5b5_b547_0917,
];

/// The part of the stamp that two neighbouring words give: a product of 128 bits, folded.
/// `pair` says which two. For the first pair, the position stands in for the stamp itself.
///
/// Nobody who does not know the key can tell how a change of the words changes this.
#[inline(always)]
pub fn share(key: u64, pair: usize, a: u64, b: u64) -> u64 {
    let a = a ^ key ^ SALT[2 * pair];
    let b = b ^ key.rotate_left(32) ^ SALT[2 * pair + 1];
    let product = a as u128 * b as u128;
    product as u64 ^ (product >> 64) as u64
}

/// The stamp for these words at this position.
pub fn stamp(key: u64, position: u64, words: &[u64; WORDS]) -> u64 {
    share(key, 0, position, words[0])
        .wrapping_add(share(key, 1, words[1], words[2]))
        .wrapping_add(share(key, 2, words[3], words[4]))
        .wrapping_add(share(key, 3, words[5], words[6]))
}

impl Ring {
    /// The eight numbers of one slot: the stamp, then the message. For code that moves
    /// a whole slot at once.
    pub fn slot_words(&self, position: u64) -> &[AtomicU64; WORDS + 1] {
        // SAFETY: a slot is exactly these eight atomics, one after the other.
        unsafe { &*core::ptr::from_ref(self.slot(position)).cast() }
    }

    /// The key of this queue. Whoever sets up the queue writes it, before either end uses
    /// it, and tells nobody else.
    pub fn key_word(&self) -> &AtomicU64 {
        &self.key
    }

    /// How many messages the receiver says it has taken.
    pub fn taken_word(&self) -> &AtomicU64 {
        &self.taken
    }
}

/// The sending end. Create only one for each queue.
pub struct Sender<'a> {
    ring: &'a Ring,
    key: u64,
    sent: u64,
    taken: u64,
}

impl<'a> Sender<'a> {
    /// `sent` is how many messages were already sent: zero for a new queue.
    pub fn new(ring: &'a Ring, sent: u64) -> Self {
        let key = ring.key.load(Ordering::Relaxed);
        Sender { ring, key, sent, taken: sent.saturating_sub(SLOTS as u64) }
    }

    /// How many more messages fit. Looks at the other side only if the answer would
    /// otherwise be less than `wanted`.
    pub fn room(&mut self, wanted: usize) -> Result<usize, SendError> {
        if self.sent - self.taken + wanted as u64 > SLOTS as u64 {
            self.taken =
                check_taken(self.ring.taken.load(Ordering::Relaxed), self.taken, self.sent)?;
        }
        Ok(SLOTS - (self.sent - self.taken) as usize)
    }

    /// Sends, and makes sure that whoever gets the message also sees everything this
    /// side wrote before it.
    pub fn send(&mut self, message: &Message) -> Result<(), SendError> {
        if self.room(1)? == 0 {
            return Err(SendError::Full);
        }
        fence(Ordering::Release);
        self.send_alone(message)
    }

    /// Sends without that promise, which saves a GPU about 0.4 microseconds. Use it
    /// when the message does not point at anything that was just written.
    pub fn send_alone(&mut self, message: &Message) -> Result<(), SendError> {
        if self.room(1)? == 0 {
            return Err(SendError::Full);
        }
        let words = message.to_words();
        let slot = self.ring.slot(self.sent);
        let mut i = 0;
        while i < WORDS {
            slot.words[i].store(words[i], Ordering::Relaxed);
            i += 1;
        }
        slot.stamp.store(stamp(self.key, self.sent, &words), Ordering::Relaxed);
        self.sent += 1;
        Ok(())
    }

    /// How many messages have been sent in total.
    pub fn sent(&self) -> u64 {
        self.sent
    }
}

/// Checks what the receiver says it has taken: it can only move forward, and never past
/// what was sent.
pub fn check_taken(now: u64, before: u64, sent: u64) -> Result<u64, SendError> {
    if now < before || now > sent { Err(SendError::Corrupt) } else { Ok(now) }
}

/// The receiving end. Create only one for each queue.
pub struct Receiver<'a> {
    ring: &'a Ring,
    key: u64,
    taken: u64,
}

impl<'a> Receiver<'a> {
    /// `taken` is how many messages were already taken: zero for a new queue.
    pub fn new(ring: &'a Ring, taken: u64) -> Self {
        Receiver { ring, key: ring.key.load(Ordering::Relaxed), taken }
    }

    /// Takes the next message, or returns `None` if there is no complete one yet. What
    /// the sender wrote before it can be seen from here on.
    pub fn receive(&mut self) -> Option<Message> {
        let message = self.receive_alone();
        if message.is_some() {
            fence(Ordering::Acquire);
        }
        message
    }

    /// Takes the next message without that promise. See [`Sender::send_alone`].
    pub fn receive_alone(&mut self) -> Option<Message> {
        let slot = self.ring.slot(self.taken);
        let found = slot.stamp.load(Ordering::Relaxed);
        let mut words = [0u64; WORDS];
        let mut i = 0;
        while i < WORDS {
            words[i] = slot.words[i].load(Ordering::Relaxed);
            i += 1;
        }
        // The copy is checked, not the queue, so a change after this is harmless.
        if found != stamp(self.key, self.taken, &words) {
            return None;
        }
        self.taken += 1;
        self.ring.taken.store(self.taken, Ordering::Relaxed);
        Some(Message::from_words(words))
    }

    /// How many messages have been taken in total.
    pub fn taken(&self) -> u64 {
        self.taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: u64) -> Message {
        Message::new(id, 0, [id ^ 0xff, id.wrapping_mul(31), !id])
    }

    #[test]
    fn fills_empties_and_wraps_in_order() {
        let ring = Ring::new();
        let (mut tx, mut rx) = (Sender::new(&ring, 0), Receiver::new(&ring, 0));
        let mut next = 0;
        for round in 0..10u64 {
            for i in 0..SLOTS as u64 {
                tx.send(&message(round * SLOTS as u64 + i)).unwrap();
            }
            assert_eq!(tx.send(&message(0)), Err(SendError::Full));
            while let Some(got) = rx.receive() {
                assert_eq!(got, message(next));
                next += 1;
            }
        }
        assert_eq!(next, 10 * SLOTS as u64);
    }

    #[test]
    fn empty_memory_is_an_empty_queue() {
        let ring = Ring::new();
        assert_eq!(Receiver::new(&ring, 0).receive(), None);
        assert!(!Sealed::EMPTY.fits(0, 0));
        assert!(!Sealed::EMPTY.fits(0x1234_5678_9abc_def1, 0));
    }

    #[test]
    fn a_half_written_message_is_not_taken_in_any_order() {
        // Every mixture of the old and the new contents of a slot, except all new.
        const KEY: u64 = 0x0123_4567_89ab_cdef;
        let (old, new) = (message(5), message(5 + SLOTS as u64));
        let old_words = old.to_words();
        let new_words = new.to_words();
        for mixture in 0..(1u32 << (WORDS + 1)) - 1 {
            let pick = |i: usize, old: u64, new: u64| if mixture >> i & 1 != 0 { new } else { old };
            let mut words = [0; WORDS];
            for i in 0..WORDS {
                words[i] = pick(i + 1, old_words[i], new_words[i]);
            }
            let found = Sealed {
                stamp: pick(0, stamp(KEY, 5, &old_words), stamp(KEY, 5 + SLOTS as u64, &new_words)),
                message: Message::from_words(words),
            };
            // Words that did not change may come from either.
            let whole = found.message == new && mixture & 1 != 0;
            assert_eq!(found.fits(KEY, 5 + SLOTS as u64), whole);
        }
    }

    #[test]
    fn the_same_message_again_is_a_new_message() {
        let same = message(7);
        let words = same.to_words();
        assert_ne!(stamp(1, 0, &words), stamp(1, SLOTS as u64, &words));
    }

    /// Others choose some words of a message, such as a label. Can they choose them so that
    /// the new stamp also fits when one word is still from the message before?
    #[test]
    fn only_whoever_knows_the_key_can_plan_a_mixture_that_looks_whole() {
        let (old, position) = (message(1), 1 + SLOTS as u64);
        let looks_whole = |key: u64, guess: u64| {
            let mut new = message(position);
            new.args[0] = guess ^ SALT[4]; // Makes the product zero, whatever `args[1]` is.
            let mut mixture = new;
            mixture.args[1] = old.args[1];
            assert_ne!(mixture, new);
            let stamp = stamp(key, position, &new.to_words());
            Sealed { stamp, message: mixture }.fits(key, position)
        };
        let key = 0xfeed_beef_0bad_cafe;
        assert!(looks_whole(key, key));
        for guess in 0..1000 {
            assert!(!looks_whole(key, guess));
        }
    }

    #[test]
    fn both_ends_need_the_same_key() {
        let ring = Ring::new();
        ring.key_word().store(77, Ordering::Relaxed);
        let (mut tx, mut rx) = (Sender::new(&ring, 0), Receiver::new(&ring, 0));
        ring.key_word().store(78, Ordering::Relaxed);
        let mut other = Receiver::new(&ring, 0);
        tx.send(&message(1)).unwrap();
        assert_eq!(other.receive(), None);
        assert_eq!(rx.receive(), Some(message(1)));
    }

    #[test]
    fn a_lying_receiver_is_caught() {
        for lie in [u64::MAX, SLOTS as u64 + 1] {
            let ring = Ring::new();
            let mut tx = Sender::new(&ring, 0);
            for id in 0..SLOTS as u64 {
                tx.send(&message(id)).unwrap();
            }
            ring.taken.store(lie, Ordering::Relaxed);
            assert_eq!(tx.send(&message(0)), Err(SendError::Corrupt));
        }
    }

    #[test]
    fn two_threads_lose_and_repeat_nothing() {
        const COUNT: u64 = 1_000_000;
        let ring = &Ring::new();
        std::thread::scope(|s| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            let wait = move || {
                assert!(std::time::Instant::now() < deadline, "the queue is stuck");
                std::hint::spin_loop();
            };
            s.spawn(move || {
                let mut tx = Sender::new(ring, 0);
                for id in 0..COUNT {
                    while tx.send_alone(&message(id)) == Err(SendError::Full) {
                        wait();
                    }
                }
            });
            let mut rx = Receiver::new(ring, 0);
            for id in 0..COUNT {
                let got = loop {
                    if let Some(m) = rx.receive_alone() {
                        break m;
                    }
                    wait();
                };
                assert_eq!(got, message(id));
            }
        });
    }
}
