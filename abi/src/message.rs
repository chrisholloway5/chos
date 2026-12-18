//! One request or one reply: always 56 bytes, plus the queue's own 8-byte stamp.

/// The sender's identity is deliberately missing. Each queue belongs to one
/// program, so the kernel knows who is asking without having to believe them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Message {
    /// Chosen by the sender and copied into the reply.
    ///
    /// On one queue, every new request must have a higher id than the one before.
    /// A lower or equal id is a retry. The kernel remembers the last
    /// [`REMEMBERED`] requests and gives a retry the first answer again, without
    /// repeating the work. An older one gets `Forgotten`, and one whose contents
    /// have changed gets `BadArgument`. A restarted program gets a new queue, and
    /// ids start again with it.
    pub id: u64,
    /// A `Call` number in a request, a `Status` number in a reply.
    pub code: u32,
    /// Must be zero for now. Anything else gets `BadArgument`, so that bits can
    /// be given a meaning later.
    pub flags: u32,
    /// A packed `Handle`, or zero.
    pub handle: u64,
    pub args: [u64; 3],
    /// Give up after this many microseconds. Zero means no limit.
    ///
    /// A length of time, not a time of day, because clocks on different
    /// machines never agree.
    pub time_limit_us: u64,
}

/// How many past requests the kernel remembers for each queue.
pub const REMEMBERED: usize = crate::ring::SLOTS;

/// Size of a message in 8-byte words.
pub const WORDS: usize = 7;

const _: () = assert!(size_of::<Message>() == WORDS * 8);

impl Message {
    pub const fn new(id: u64, code: u32, args: [u64; 3]) -> Self {
        Message { id, code, flags: 0, handle: 0, args, time_limit_us: 0 }
    }

    pub const fn to_words(&self) -> [u64; WORDS] {
        [
            self.id,
            self.code as u64 | (self.flags as u64) << 32,
            self.handle,
            self.args[0],
            self.args[1],
            self.args[2],
            self.time_limit_us,
        ]
    }

    pub const fn from_words(w: [u64; WORDS]) -> Self {
        Message {
            id: w[0],
            code: w[1] as u32,
            flags: (w[1] >> 32) as u32,
            handle: w[2],
            args: [w[3], w[4], w[5]],
            time_limit_us: w[6],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_survives_packing() {
        let m = Message {
            id: 1,
            code: 0xdead_beef,
            flags: 0x1234_5678,
            handle: 3,
            args: [4, 5, 6],
            time_limit_us: u64::MAX,
        };
        assert_eq!(Message::from_words(m.to_words()), m);
    }
}
