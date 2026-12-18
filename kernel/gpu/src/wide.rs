//! Moving whole messages, 64 bytes at a time.
//!
//! Reading eight numbers of one message one by one from the PC's memory takes a GPU
//! thread 6 microseconds, because trips to the same 64 bytes wait for each other. If
//! neighbouring threads each read a part in the same instruction, the card makes it one
//! trip: 0.6 microseconds, and hardly more for eight messages at once.
//!
//! So 32 threads act together. Four of them hold one message, 16 bytes each.

use chos_abi::ring::Ring;
use chos_abi::ring::sealed::FACTORS;
use cuda_device::{ptx_asm, warp};

/// Two numbers of a message: what one thread holds.
#[derive(Clone, Copy)]
pub struct Part(pub u64, pub u64);

/// Which message this thread helps with, and which quarter of it it holds.
#[derive(Clone, Copy)]
pub struct Lane {
    pub message: usize,
    quarter: usize,
    factors: (u64, u64),
}

impl Lane {
    pub fn new(thread: usize) -> Self {
        let quarter = thread % 4;
        // The stamp must equal the sum of everything else, so subtract it.
        let first = if quarter == 0 { u64::MAX } else { FACTORS[2 * quarter] };
        Lane { message: thread / 4, quarter, factors: (first, FACTORS[2 * quarter + 1]) }
    }

    fn part_of(&self, ring: *const Ring, position: u64) -> u64 {
        // SAFETY: the queue stays inside its own memory for every position.
        let slot = unsafe { (*ring).slot_words(position) };
        core::ptr::from_ref(slot) as u64 + 16 * self.quarter as u64
    }

    /// Reads this thread's quarter of a slot. The thread must be followed by the others.
    pub fn read(&self, ring: *const Ring, position: u64) -> Part {
        let from = self.part_of(ring, position);
        let (a, b): (u64, u64);
        // SAFETY: the address is inside a queue, which is always good to read. Others may
        // write there at the same time, so it must not be a plain read.
        unsafe {
            ptx_asm!(
                "ld.relaxed.sys.global.v2.u64 {%0, %1}, [%2];",
                out("=l") a,
                out("=l") b,
                in("l") from,
                clobber("memory"),
            );
        }
        Part(a, b)
    }

    /// Writes this thread's quarter of a slot.
    pub fn write(&self, ring: *const Ring, position: u64, part: Part) {
        let to = self.part_of(ring, position);
        // SAFETY: as above, and only the one sender of a queue writes its slots.
        unsafe {
            ptx_asm!(
                "st.relaxed.sys.global.v2.u64 [%0], {%1, %2};",
                in("l") to,
                in("l") part.0,
                in("l") part.1,
                clobber("memory"),
            );
        }
    }

    /// Is the message that these four threads hold complete? All 32 must ask together.
    pub fn fits(&self, position: u64, part: Part) -> bool {
        let mut sum = part.0.wrapping_mul(self.factors.0);
        sum = sum.wrapping_add(part.1.wrapping_mul(self.factors.1));
        sum = sum.wrapping_add(warp::shuffle_xor_u64_sync(u32::MAX, sum, 1));
        sum = sum.wrapping_add(warp::shuffle_xor_u64_sync(u32::MAX, sum, 2));
        sum.wrapping_add((position + 1).wrapping_mul(FACTORS[0])) == 0
    }

    /// The bytes of this thread's quarter in a message that lies in the block's memory.
    pub fn quarter_of(&self, message: *mut u64) -> *mut Part {
        // SAFETY: a message with its stamp is four times 16 bytes.
        unsafe { message.add(2 * self.quarter).cast() }
    }
}

/// One bit for each of eight messages, from one for each of their 32 threads.
pub fn whole(each: bool) -> u32 {
    let threads = warp::ballot_sync(u32::MAX, each);
    let bits = threads & 0x1111_1111;
    let bits = (bits | bits >> 3) & 0x0303_0303;
    let bits = (bits | bits >> 6) & 0x000f_000f;
    (bits | bits >> 12) & 0xff
}
