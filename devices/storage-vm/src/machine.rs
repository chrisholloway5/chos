//! The virtual PC's hardware: finding a device, and the `Bus` that a driver uses.
//! This is the only part with pointers. It checks every offset.

use chos_bus::{Bus, BusError};
use chos_storage::MEMORY_BYTES;
use core::arch::asm;
use core::sync::atomic::{Ordering, fence};
use uefi::boot::{self, AllocateType, MemoryType, PAGE_SIZE};

pub const NVME: u32 = 0x01_08_02;
pub const AHCI: u32 = 0x01_06_01;

/// Drivers that can run at the same time, each with its own memory.
pub const DRIVERS: usize = 2;

pub fn ticks() -> u64 {
    // SAFETY: only reads the processor's clock.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Memory for the drivers, taken from the firmware before it goes.
#[derive(Clone, Copy)]
pub struct Memory(usize);

impl Memory {
    pub fn take() -> Option<Self> {
        let pages = MEMORY_BYTES as usize * DRIVERS / PAGE_SIZE;
        let start = boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, pages);
        let start = start.ok()?;
        // SAFETY: the firmware just gave us these pages.
        unsafe { start.write_bytes(0, pages * PAGE_SIZE) };
        Some(Memory(start.as_ptr() as usize))
    }
}

#[derive(Clone, Copy)]
struct Window {
    start: usize,
    bytes: u32,
}

pub struct Device {
    windows: [Window; 6],
    memory: usize,
    ticks_per_us: u64,
    last_us: u64,
}

fn config(device: u32, offset: u32) -> u32 {
    let value;
    // SAFETY: the two ports for PCI settings. They have no effect on memory.
    unsafe {
        asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") 1 << 31 | device | offset, options(nomem, nostack));
        asm!("in eax, dx", in("dx") 0xcfcu16, out("eax") value, options(nomem, nostack));
    }
    value
}

fn set_config(device: u32, offset: u32, value: u32) {
    // SAFETY: as above. Switches this device on and off, and measures its windows.
    unsafe {
        asm!("out dx, eax", in("dx") 0xcf8u16, in("eax") 1 << 31 | device | offset, options(nomem, nostack));
        asm!("out dx, eax", in("dx") 0xcfcu16, in("eax") value, options(nomem, nostack));
    }
}

/// Finds the first device of this class, and gives it driver memory `number`.
pub fn find(class: u32, memory: Memory, number: usize, ticks_per_us: u64) -> Option<Device> {
    assert!(number < DRIVERS);
    let found = |&device: &u32| config(device, 0) != u32::MAX && config(device, 8) >> 8 == class;
    let device = (0..256).map(|n| n << 8).find(found)?; // all of bus 0
    let command = config(device, 4) & 0xffff;
    // Off while its windows are measured: no memory (2), no reach of its own (4).
    set_config(device, 4, command & !6);
    let mut windows = [Window { start: 0, bytes: 0 }; 6];
    let mut n = 0;
    while n < 6 {
        let register = 0x10 + 4 * n as u32;
        let low = config(device, register);
        set_config(device, register, u32::MAX);
        let mask = config(device, register);
        set_config(device, register, low);
        let wide = low & 7 == 4;
        if low & 1 == 0 && mask != 0 {
            let high = if wide { config(device, register + 4) } else { 0 };
            let start = (high as u64) << 32 | (low & !0xf) as u64;
            windows[n] = Window { start: start as usize, bytes: !(mask & !0xf) + 1 };
        }
        n += if wide { 2 } else { 1 };
    }
    // On, and without old-style interrupts (bit 10).
    set_config(device, 4, command | 6 | 1 << 10);
    let memory = memory.0 + number * MEMORY_BYTES as usize;
    Some(Device { windows, memory, ticks_per_us, last_us: 0 })
}

impl Device {
    fn register(&self, window: u32, offset: u32) -> Result<*mut u32, BusError> {
        let window = self.windows.get(window as usize).ok_or(BusError::OutOfRange)?;
        if !offset.is_multiple_of(4) || offset >= window.bytes {
            return Err(BusError::OutOfRange);
        }
        Ok((window.start + offset as usize) as *mut u32)
    }

    fn word(&self, offset: u32) -> Result<*mut u32, BusError> {
        if !offset.is_multiple_of(4) || offset >= MEMORY_BYTES {
            return Err(BusError::OutOfRange);
        }
        Ok((self.memory + offset as usize) as *mut u32)
    }
}

impl Bus for Device {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let at = self.register(window, offset)?;
        // SAFETY: inside one of this device's windows, which the firmware's page
        // tables still map one to one.
        Ok(unsafe { at.read_volatile() })
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        let at = self.register(window, offset)?;
        // SAFETY: as above.
        unsafe { at.write_volatile(value) };
        Ok(())
    }

    fn memory_size(&self) -> u32 {
        MEMORY_BYTES
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        if offset < MEMORY_BYTES {
            Ok(self.memory as u64 + offset as u64)
        } else {
            Err(BusError::OutOfRange)
        }
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        let at = self.word(offset)?;
        // SAFETY: inside the memory that only this driver and its device use.
        Ok(unsafe { at.read_volatile() })
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        let at = self.word(offset)?;
        // SAFETY: as above.
        unsafe { at.write_volatile(value) };
        Ok(())
    }

    fn barrier(&mut self) {
        fence(Ordering::SeqCst);
    }

    fn now_us(&mut self) -> u64 {
        self.last_us = self.last_us.max(ticks() / self.ticks_per_us);
        self.last_us
    }
}
