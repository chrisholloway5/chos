//! Queues through which the controller takes work. Entries are called TRBs
//! (transfer request blocks) and are 16 bytes long.
//!
//! One bit in each entry, the cycle bit, says whether it is new. Its meaning
//! swaps on every lap, so entries never need to be cleaned up.

use crate::layout::TRB;
use chos_bus::{Bus, BusError};

/// No entry.
pub(crate) const NONE: u16 = u16::MAX;

// The kinds of entry, already in their place in the last word.
pub(crate) const NORMAL: u32 = 1 << 10;
pub(crate) const SETUP: u32 = 2 << 10;
pub(crate) const DATA: u32 = 3 << 10;
pub(crate) const STATUS: u32 = 4 << 10;
pub(crate) const TIMED: u32 = 5 << 10;
const LINK: u32 = 6 << 10;

// Flags in the last word.
const CYCLE: u32 = 1;
const SWAP_CYCLE: u32 = 1 << 1;
pub(crate) const TELL_IF_SHORT: u32 = 1 << 2;
pub(crate) const CHAIN: u32 = 1 << 4;
pub(crate) const TELL: u32 = 1 << 5;
/// The data is in the entry itself.
pub(crate) const INSIDE: u32 = 1 << 6;

#[derive(Clone, Copy)]
pub(crate) struct Ring {
    base: u32,
    len: u16,
    next: u16,
    cycle: u32,
}

impl Ring {
    pub const EMPTY: Ring = Ring { base: 0, len: 0, next: 0, cycle: 1 };

    /// Makes an empty queue of `len` entries. The last one leads back to the start.
    pub fn reset<B: Bus>(&mut self, bus: &mut B, base: u32, len: u16) -> Result<(), BusError> {
        *self = Ring { base, len, next: 0, cycle: CYCLE };
        zero(bus, base, len as u32 * TRB)
    }

    /// Where the controller starts reading, with the cycle bit it should expect.
    pub fn start<B: Bus>(&self, bus: &B) -> Result<u64, BusError> {
        Ok(bus.device_address(self.base)? | CYCLE as u64)
    }

    pub fn push<B: Bus>(&mut self, bus: &mut B, words: [u32; 4]) -> Result<u16, BusError> {
        self.write(bus, words, 0)
    }

    /// Adds the first entry of a longer job, without letting the controller see
    /// it yet. Otherwise it could start on a job that is half written.
    pub fn push_held<B: Bus>(&mut self, bus: &mut B, words: [u32; 4]) -> Result<u16, BusError> {
        self.write(bus, words, CYCLE)
    }

    /// Shows the controller a job that began with `push_held`.
    pub fn release<B: Bus>(&self, bus: &mut B, first: u16) -> Result<(), BusError> {
        let at = self.base + first as u32 * TRB + 12;
        let word = bus.load32(at)?;
        bus.barrier();
        bus.store32(at, word ^ CYCLE)
    }

    fn write<B: Bus>(&mut self, bus: &mut B, w: [u32; 4], held: u32) -> Result<u16, BusError> {
        let index = self.next;
        self.put(bus, index, [w[0], w[1], w[2], w[3] | (self.cycle ^ held)])?;
        self.next += 1;
        if self.next + 1 >= self.len {
            let to = bus.device_address(self.base)?;
            let last = LINK | SWAP_CYCLE | (w[3] & CHAIN) | self.cycle;
            self.put(bus, self.next, [to as u32, (to >> 32) as u32, 0, last])?;
            self.next = 0;
            self.cycle ^= CYCLE;
        }
        Ok(index)
    }

    fn put<B: Bus>(&self, bus: &mut B, index: u16, words: [u32; 4]) -> Result<(), BusError> {
        let at = self.base + index as u32 * TRB;
        bus.store32(at, words[0])?;
        bus.store32(at + 4, words[1])?;
        bus.store32(at + 8, words[2])?;
        // The last word makes the entry live, so it goes last.
        bus.barrier();
        bus.store32(at + 12, words[3])
    }

    /// The entry that follows `index`.
    pub fn after(&self, index: u16) -> u16 {
        if index + 2 >= self.len { 0 } else { index + 1 }
    }

    /// Which entry the controller means, or `NONE` if it is not one of ours.
    pub fn position<B: Bus>(&self, bus: &B, pointer: u64) -> Result<u16, BusError> {
        let distance = pointer.wrapping_sub(bus.device_address(self.base)?);
        let usable = self.len.saturating_sub(1) as u64 * TRB as u64;
        if distance < usable && distance.is_multiple_of(TRB as u64) {
            Ok((distance / TRB as u64) as u16)
        } else {
            Ok(NONE)
        }
    }
}

pub(crate) fn zero<B: Bus>(bus: &mut B, start: u32, len: u32) -> Result<(), BusError> {
    let mut at = 0;
    while at < len {
        bus.store32(start + at, 0)?;
        at += 4;
    }
    Ok(())
}
