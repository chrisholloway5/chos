//! One ring of sound in shared memory that the device plays from or records to.

use super::{Fault, WINDOW, reg};
use crate::{BLOCK, Block, SILENCE};
use chos_bus::Bus;

/// Frames in a ring. A frame takes 4 bytes. This is 683 ms, far more than we
/// keep waiting: if the whole PC stalls, the device plays silence until it gets
/// back to sound that it has already played.
pub const RING: u32 = 32_768;
const RING_BYTES: u32 = RING * 4;
/// The device is told about the ring in this many equal pieces.
const PIECES: u32 = 8;
/// After this long without a look, the device may have gone all the way round.
const ROUND_US: u64 = 600_000;
/// A device that has not moved for this long has stopped.
const STUCK_US: u64 = 500_000;
/// The device fetches a little ahead of where it says it is.
pub const MARGIN: u32 = 256;
/// And what it recorded last may not have reached memory yet.
const RECORD_MARGIN: u32 = 128;

const RUN: u32 = 1 << 1;
/// The device could not read our list of pieces.
const BAD_LIST: u32 = 1 << 28;
/// A stream takes 40 us to stop. This is far more.
const STOP_US: u64 = 100_000;

pub struct Stream {
    /// Where its registers start, its ring, and the list of pieces.
    base: u32,
    ring: u32,
    list: u32,
    number: u32,
    pub on: bool,
    set_up: bool,
    /// The frame the device is at, as of `seen_us`.
    at: u32,
    seen_us: u64,
    still_us: u64,
    /// Frames from `at` on that are ours: waiting to be played, or if this
    /// records, frames up to `at` that have not been collected.
    pub waiting: u32,
    /// Playing: times the sound ran out. Recording: frames lost.
    pub missed: u32,
}

impl Stream {
    pub const fn new() -> Self {
        Stream {
            base: 0,
            ring: 0,
            list: 0,
            number: 0,
            on: false,
            set_up: false,
            at: 0,
            seen_us: 0,
            still_us: 0,
            waiting: 0,
            missed: 0,
        }
    }

    /// `index` is the device's number for it, `number` the one the codec knows.
    pub fn place(&mut self, index: u32, number: u32, ring: u32, list: u32) {
        self.base = reg::STREAMS + index * reg::STREAM_LEN;
        (self.number, self.ring, self.list) = (number, ring, list);
        (self.on, self.set_up, self.waiting) = (false, false, 0);
    }

    /// Starts it, or goes on from where it was. Does nothing yet if the device
    /// is still busy stopping it: the specification says to wait for that.
    pub fn run<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        if self.set_up && bus.read32(WINDOW, self.base)? & RUN != 0 {
            let late = bus.now_us().saturating_sub(self.seen_us) > STOP_US;
            return if late { Err(Fault::Stopped) } else { Ok(()) };
        }
        if !self.set_up {
            for piece in 0..PIECES {
                let len = RING_BYTES / PIECES;
                let address = bus.device_address(self.ring + piece * len)?;
                bus.store64(self.list + piece * 16, address)?;
                bus.store32(self.list + piece * 16 + 8, len)?;
                bus.store32(self.list + piece * 16 + 12, 0)?;
            }
            let list = bus.device_address(self.list)?;
            bus.write32(WINDOW, self.base, self.number << 20)?;
            bus.write32(WINDOW, self.base + reg::LENGTH, RING_BYTES)?;
            bus.write32(WINDOW, self.base + reg::LAST_PIECE, PIECES - 1)?;
            bus.write32(WINDOW, self.base + reg::FORMAT, super::codec::FORMAT << 16)?;
            bus.write64(WINDOW, self.base + reg::LIST, list)?;
            self.set_up = true;
        }
        self.at = self.position(bus)?;
        (self.seen_us, self.still_us, self.waiting) = (bus.now_us(), 0, 0);
        bus.barrier();
        bus.write32(WINDOW, self.base, self.number << 20 | RUN)?;
        self.on = true;
        Ok(())
    }

    pub fn stop<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        (self.on, self.waiting, self.seen_us) = (false, 0, bus.now_us());
        Ok(bus.write32(WINDOW, self.base, self.number << 20)?)
    }

    fn position<B: Bus>(&self, bus: &mut B) -> Result<u32, Fault> {
        match bus.read32(WINDOW, self.base + reg::POSITION)? {
            u32::MAX => Err(Fault::Gone),
            bytes if bytes > RING_BYTES => Err(Fault::Nonsense),
            bytes => Ok(bytes / 4 % RING),
        }
    }

    /// Whether the device still runs this stream without trouble.
    pub fn check<B: Bus>(&self, bus: &mut B) -> Result<(), Fault> {
        if !self.on {
            return Ok(());
        }
        match bus.read32(WINDOW, self.base)? {
            u32::MAX => Err(Fault::Gone),
            state if state & BAD_LIST != 0 || state & RUN == 0 => Err(Fault::Stopped),
            _ => Ok(()),
        }
    }

    /// Sees how far the device has come. The answer is in frames.
    fn follow<B: Bus>(&mut self, bus: &mut B) -> Result<u32, Fault> {
        let now = bus.now_us();
        let passed = now.saturating_sub(self.seen_us);
        let at = self.position(bus)?;
        let mut moved = at.wrapping_sub(self.at) % RING;
        if passed >= ROUND_US {
            moved = RING;
        } else if moved == 0 {
            // If we were late ourselves, that is not the device's fault.
            self.still_us += passed.min(20_000);
            if self.still_us > STUCK_US {
                return Err(Fault::Stopped);
            }
        } else {
            self.still_us = 0;
        }
        (self.at, self.seen_us) = (at, now);
        Ok(moved)
    }

    pub fn follow_playing<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let from = self.at;
        let moved = self.follow(bus)?;
        if self.waiting == 0 {
            return Ok(());
        }
        // Wipe what has been played, so that it is not heard a second time.
        for i in 0..moved.min(self.waiting) {
            bus.store32(self.frame(from + i), 0)?;
        }
        if moved >= self.waiting {
            self.missed = self.missed.saturating_add(1);
        }
        self.waiting = self.waiting.saturating_sub(moved);
        Ok(())
    }

    pub fn follow_recording<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        self.waiting += self.follow(bus)?;
        if self.waiting > RING - MARGIN {
            // Some has been written over, so none of it can be trusted.
            self.missed = self.missed.saturating_add(self.waiting);
            self.waiting = 0;
        }
        Ok(())
    }

    /// Adds a block after what is waiting.
    pub fn play<B: Bus>(&mut self, bus: &mut B, block: &Block) -> Result<(), Fault> {
        let start = self.waiting == 0;
        if start {
            self.waiting = MARGIN; // silence, because that has all been wiped
        }
        for (i, frame) in block.iter().enumerate() {
            // After silence, do not start with a jump.
            let part = if start { i as i32 + 1 } else { BLOCK as i32 };
            let [left, right] = frame.map(|side| (side as i32 * part / BLOCK as i32) as u32);
            let word = left & 0xffff | right << 16;
            bus.store32(self.frame(self.at + self.waiting + i as u32), word)?;
        }
        bus.barrier();
        self.waiting += BLOCK as u32;
        Ok(())
    }

    /// Frames that can be collected now.
    pub fn collectable(&self) -> u32 {
        self.waiting.saturating_sub(RECORD_MARGIN)
    }

    pub fn record<B: Bus>(&mut self, bus: &mut B, block: &mut Block) -> Result<(), Fault> {
        *block = SILENCE;
        bus.barrier();
        for (i, frame) in block.iter_mut().enumerate() {
            let word = bus.load32(self.frame(self.at + RING - self.waiting + i as u32))?;
            *frame = [word as i16, (word >> 16) as i16];
        }
        self.waiting -= BLOCK as u32;
        Ok(())
    }

    fn frame(&self, index: u32) -> u32 {
        self.ring + index % RING * 4
    }
}
