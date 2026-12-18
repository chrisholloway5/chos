//! The only way a driver can reach hardware.
//!
//! A driver is plain logic. It never holds a pointer and cannot name an address.
//! It asks a [`Bus`] to read or write one of its own device's registers, or its
//! own block of shared memory, by offset. Whoever provides the bus checks every
//! offset, so a faulty driver can reach its own device and nothing else.
//!
//! The same driver therefore runs unchanged in unit tests (a pretend device), in
//! the virtual PC, and later on the GPU, where the helper carries out the reads
//! and writes the GPU cannot make itself.
//!
//! Rules for drivers:
//! - Never wait. Do a bounded amount of work and return; the caller calls again.
//! - Never trust the device. Copy a value once, check it, then use the copy.
//! - Read and write in batches where possible, because each trip is slow.
#![cfg_attr(not(test), no_std)]

/// Why a request was refused. The bus has not touched the hardware.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BusError {
    /// Outside the window or the shared memory, or not aligned to its size.
    OutOfRange = 1,
    /// The device has been unplugged, or the driver has been stopped.
    Gone = 2,
}

/// One device, as its driver sees it.
///
/// `window` is the device's register area, numbered as its PCI BARs are. Memory
/// is one block shared with the device, all zero at the start.
pub trait Bus {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError>;
    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError>;

    /// Size of the shared memory in bytes. It starts on a 4,096-byte boundary.
    fn memory_size(&self) -> u32;
    /// Where the device finds the byte at `offset`. Give this to the device only.
    fn device_address(&self, offset: u32) -> Result<u64, BusError>;
    fn load32(&mut self, offset: u32) -> Result<u32, BusError>;
    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError>;
    /// Makes every earlier store visible to the device before any later register
    /// write, and every later load see what the device wrote before now.
    fn barrier(&mut self);

    /// Microseconds since an arbitrary start. Never goes backwards.
    fn now_us(&mut self) -> u64;

    fn read64(&mut self, window: u32, offset: u32) -> Result<u64, BusError> {
        let low = self.read32(window, offset)? as u64;
        let high = self.read32(window, offset.checked_add(4).ok_or(BusError::OutOfRange)?)?;
        Ok(low | (high as u64) << 32)
    }

    /// Two 32-bit writes, low half first, as NVMe and xHCI both allow.
    fn write64(&mut self, window: u32, offset: u32, value: u64) -> Result<(), BusError> {
        self.write32(window, offset, value as u32)?;
        let high = offset.checked_add(4).ok_or(BusError::OutOfRange)?;
        self.write32(window, high, (value >> 32) as u32)
    }

    fn load64(&mut self, offset: u32) -> Result<u64, BusError> {
        let low = self.load32(offset)? as u64;
        let high = self.load32(offset.checked_add(4).ok_or(BusError::OutOfRange)?)?;
        Ok(low | (high as u64) << 32)
    }

    fn store64(&mut self, offset: u32, value: u64) -> Result<(), BusError> {
        self.store32(offset, value as u32)?;
        self.store32(offset.checked_add(4).ok_or(BusError::OutOfRange)?, (value >> 32) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Memory([u32; 4]);

    impl Bus for Memory {
        fn read32(&mut self, _: u32, offset: u32) -> Result<u32, BusError> {
            self.load32(offset)
        }
        fn write32(&mut self, _: u32, offset: u32, value: u32) -> Result<(), BusError> {
            self.store32(offset, value)
        }
        fn memory_size(&self) -> u32 {
            16
        }
        fn device_address(&self, offset: u32) -> Result<u64, BusError> {
            if offset < 16 { Ok(offset as u64) } else { Err(BusError::OutOfRange) }
        }
        fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
            let word = self.0.get(offset as usize / 4).ok_or(BusError::OutOfRange)?;
            if offset.is_multiple_of(4) { Ok(*word) } else { Err(BusError::OutOfRange) }
        }
        fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
            self.load32(offset)?;
            self.0[offset as usize / 4] = value;
            Ok(())
        }
        fn barrier(&mut self) {}
        fn now_us(&mut self) -> u64 {
            0
        }
    }

    #[test]
    fn long_values_keep_both_halves_and_their_limits() {
        let mut m = Memory([0; 4]);
        m.write64(0, 8, 0x1122_3344_5566_7788).unwrap();
        assert_eq!(m.0, [0, 0, 0x5566_7788, 0x1122_3344]);
        assert_eq!(m.read64(0, 8), Ok(0x1122_3344_5566_7788));
        m.store64(0, u64::MAX - 1).unwrap();
        assert_eq!(m.load64(0), Ok(u64::MAX - 1));
        for offset in [2, 12, 16, u32::MAX - 3] {
            assert_eq!(m.load64(offset), Err(BusError::OutOfRange));
            assert_eq!(m.read64(0, offset), Err(BusError::OutOfRange));
        }
    }
}
