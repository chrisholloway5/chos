//! A one-way message queue between two sides that do not trust each other.
//!
//! One side sends, the other receives. Both may be on different hardware, such
//! as the processor and the GPU, so only plain atomic loads and stores are used.
//!
//! Each slot has a stamp. The sender writes the message and then the stamp, so
//! a matching stamp means the message is complete. The receiver copies the
//! message out once and works on the copy, so the sender cannot change it
//! between the check and the use. The receiver then publishes how far it has
//! read, which tells the sender which slots are free.
//!
//! Positions count up for ever and are never reused. At a billion messages a
//! second, 64 bits last more than 500 years.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::message::{Message, WORDS};

pub mod sealed;

/// Number of slots in a queue. Must be a power of two.
pub const SLOTS: usize = 64;
const _: () = assert!(SLOTS.is_power_of_two());

#[repr(C, align(64))]
pub struct Slot {
    /// Position of the message in this slot, plus one. Zero means never used.
    stamp: AtomicU64,
    words: [AtomicU64; WORDS],
}

/// The shared memory. All zero bytes is a valid empty queue.
#[repr(C, align(64))]
pub struct Ring {
    /// How many messages the receiver has taken. Written only by the receiver.
    taken: AtomicU64,
    /// Only for [`sealed`] queues. Written once, before the queue is used.
    key: AtomicU64,
    _pad: [u64; 6],
    slots: [Slot; SLOTS],
}

const _: () = assert!(size_of::<Slot>() == 64);
const _: () = assert!(size_of::<Ring>() == 64 * (SLOTS + 1));

impl Ring {
    pub const fn new() -> Self {
        Ring {
            taken: AtomicU64::new(0),
            key: AtomicU64::new(0),
            _pad: [0; 6],
            slots: [const {
                Slot { stamp: AtomicU64::new(0), words: [const { AtomicU64::new(0) }; WORDS] }
            }; SLOTS],
        }
    }

    fn slot(&self, position: u64) -> &Slot {
        &self.slots[position as usize & (SLOTS - 1)]
    }
}

impl Default for Ring {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// Try again once the receiver has caught up.
    Full,
    /// The other side wrote an impossible value. Stop using this queue.
    Corrupt,
}

/// The sending end. Create only one for each queue.
pub struct Sender<'a> {
    ring: &'a Ring,
    sent: u64,
    /// Last known value of `ring.taken`, to avoid reading it every time.
    taken: u64,
}

impl<'a> Sender<'a> {
    /// `sent` is how many messages were already sent: zero for a new queue.
    pub fn new(ring: &'a Ring, sent: u64) -> Self {
        // Assume the queue is full until the first look at the real value.
        Sender { ring, sent, taken: sent.saturating_sub(SLOTS as u64) }
    }

    /// Succeeds if there is room for one more message.
    pub fn room(&mut self) -> Result<(), SendError> {
        if self.sent - self.taken >= SLOTS as u64 {
            let taken = self.ring.taken.load(Ordering::Acquire);
            // The receiver can only move forward, and never past what was sent.
            if taken < self.taken || taken > self.sent {
                return Err(SendError::Corrupt);
            }
            self.taken = taken;
            if self.sent - taken >= SLOTS as u64 {
                return Err(SendError::Full);
            }
        }
        Ok(())
    }

    pub fn send(&mut self, message: &Message) -> Result<(), SendError> {
        self.room()?;
        let slot = self.ring.slot(self.sent);
        let words = message.to_words();
        let mut i = 0;
        while i < WORDS {
            slot.words[i].store(words[i], Ordering::Relaxed);
            i += 1;
        }
        self.sent += 1;
        slot.stamp.store(self.sent, Ordering::Release);
        Ok(())
    }

    /// How many messages have been sent in total.
    pub fn sent(&self) -> u64 {
        self.sent
    }
}

/// The receiving end. Create only one for each queue.
pub struct Receiver<'a> {
    ring: &'a Ring,
    taken: u64,
}

impl<'a> Receiver<'a> {
    /// `taken` is how many messages were already taken: zero for a new queue.
    pub fn new(ring: &'a Ring, taken: u64) -> Self {
        Receiver { ring, taken }
    }

    /// Takes the next message, or returns `None` if there is none yet.
    ///
    /// A wrong stamp counts as "none yet": a hostile sender can stall its own
    /// queue but cannot make the receiver misbehave.
    pub fn receive(&mut self) -> Option<Message> {
        let slot = self.ring.slot(self.taken);
        if slot.stamp.load(Ordering::Acquire) != self.taken + 1 {
            return None;
        }
        let mut words = [0u64; WORDS];
        let mut i = 0;
        while i < WORDS {
            words[i] = slot.words[i].load(Ordering::Relaxed);
            i += 1;
        }
        self.taken += 1;
        self.ring.taken.store(self.taken, Ordering::Release);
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
    fn both_ends_can_stop_and_carry_on() {
        let ring = Ring::new();
        let (mut sent, mut taken) = (0, 0);
        for id in 0..500 {
            let mut tx = Sender::new(&ring, sent);
            tx.send(&message(id)).unwrap();
            sent = tx.sent();
            let mut rx = Receiver::new(&ring, taken);
            assert_eq!(rx.receive(), Some(message(id)));
            taken = rx.taken();
        }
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
    fn a_wrong_stamp_is_not_a_message() {
        let ring = Ring::new();
        let mut rx = Receiver::new(&ring, 0);
        for lie in [0, 2, SLOTS as u64 + 1, u64::MAX] {
            ring.slots[0].stamp.store(lie, Ordering::Relaxed);
            assert_eq!(rx.receive(), None);
        }
    }

    #[test]
    fn two_threads_lose_and_repeat_nothing() {
        const COUNT: u64 = 1_000_000;
        let ring = &Ring::new();
        std::thread::scope(|s| {
            // Both sides give up in the end, so a broken queue fails the test
            // instead of hanging it.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            let wait = move || {
                assert!(std::time::Instant::now() < deadline, "the queue is stuck");
                std::hint::spin_loop();
            };
            s.spawn(move || {
                let mut tx = Sender::new(ring, 0);
                for id in 0..COUNT {
                    loop {
                        match tx.send(&message(id)) {
                            Ok(()) => break,
                            Err(SendError::Full) => wait(),
                            Err(SendError::Corrupt) => panic!("corrupt at {id}"),
                        }
                    }
                }
            });
            let mut rx = Receiver::new(ring, 0);
            for id in 0..COUNT {
                let got = loop {
                    if let Some(m) = rx.receive() {
                        break m;
                    }
                    wait();
                };
                assert_eq!(got, message(id));
            }
            assert_eq!(rx.receive(), None);
        });
    }
}
