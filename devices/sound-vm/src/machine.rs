//! The virtual PC: its serial port, clock, settings and sound device.
//!
//! All the unsafe code of this test is here. It runs only in QEMU.

use chos_bus::{Bus, BusError};
use core::arch::asm;
use core::arch::x86_64::{__cpuid, _mm_mfence, _rdtsc};
use core::fmt::{self, Write};
use core::ptr;
use uefi::boot::{self, AllocateType, MemoryType};

const SERIAL: u16 = 0x3f8;
/// QEMU's `isa-debug-exit` device. It exits with `value * 2 + 1`.
const QEMU_EXIT: u16 = 0xf4;
/// QEMU's settings, which the test script fills in.
const SETTINGS: u16 = 0x510;

/// Writes one line to the serial port, like `println!`.
macro_rules! say {
    ($($part:tt)*) => { $crate::machine::show(format_args!($($part)*)) };
}
pub(crate) use say;

pub fn show(line: fmt::Arguments) {
    let _ = writeln!(Serial, "{line}");
}

struct Serial;

impl Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            for _ in 0..100_000 {
                if read8(SERIAL + 5) & 0x20 != 0 {
                    break;
                }
            }
            write8(SERIAL, byte);
        }
        Ok(())
    }
}

fn write8(port: u16, value: u8) {
    // SAFETY: none of the ports we use change memory.
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
    }
}

fn read8(port: u16) -> u8 {
    let value;
    // SAFETY: as above.
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags))
    }
    value
}

fn write16(port: u16, value: u16) {
    // SAFETY: as above.
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags))
    }
}

fn write32(port: u16, value: u32) {
    // SAFETY: as above.
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags))
    }
}

fn read32(port: u16) -> u32 {
    let value;
    // SAFETY: as above.
    unsafe {
        asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags))
    }
    value
}

pub fn stop(code: u8) -> ! {
    write8(QEMU_EXIT, code);
    loop {
        // SAFETY: only rests.
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}

/// Whether this is QEMU. Touches no hardware until the processor itself says
/// that it is a virtual one.
pub fn is_qemu() -> bool {
    if __cpuid(1).ecx >> 31 == 0 {
        return false;
    }
    let name = __cpuid(0x4000_0000);
    let known = [*b"KVMKVMKVM\0\0\0", *b"TCGTCGTCGTCG"];
    let mut found = [0; 12];
    for (i, part) in [name.ebx, name.ecx, name.edx].into_iter().enumerate() {
        found[i * 4..i * 4 + 4].copy_from_slice(&part.to_le_bytes());
    }
    if !known.contains(&found) {
        return false;
    }
    write16(SETTINGS, 0);
    [(); 4].map(|_| read8(SETTINGS + 1)) == *b"QEMU"
}

/// Reads one of the settings that the test script gave to QEMU.
pub fn setting<'a>(name: &str, value: &'a mut [u8]) -> &'a str {
    let next = || read8(SETTINGS + 1);
    write16(SETTINGS, 0x19); // the list of settings
    let count = u32::from_be_bytes([(); 4].map(|_| next()));
    for _ in 0..count.min(200) {
        let len = u32::from_be_bytes([(); 4].map(|_| next())) as usize;
        let number = u16::from_be_bytes([(); 2].map(|_| next()));
        let _ = [(); 2].map(|_| next());
        let found = [(); 56].map(|_| next());
        if found.starts_with(name.as_bytes()) && found[name.len()] == 0 {
            write16(SETTINGS, number);
            let value = &mut value[..];
            let len = len.min(value.len());
            for byte in &mut value[..len] {
                *byte = next();
            }
            return core::str::from_utf8(&value[..len]).unwrap_or("");
        }
    }
    ""
}

fn config(device: u32, offset: u32) -> u32 {
    write32(0xcf8, 1 << 31 | device << 8 | offset);
    read32(0xcfc)
}

/// The sound device, as its driver sees it.
pub struct Device {
    registers: u64,
    registers_len: u32,
    memory: u64,
    memory_len: u32,
    ticks_per_us: u64,
    /// The test can pretend that the device has been unplugged.
    pub gone: bool,
}

impl Device {
    /// Finds it by its class: multimedia (04), High Definition Audio (03).
    /// Must be called before `leave_firmware`.
    pub fn find(memory_len: u32) -> Option<Device> {
        let device = (0..256)
            .find(|&device| config(device, 0) != u32::MAX && config(device, 8) >> 16 == 0x0403)?;
        let low = config(device, 0x10);
        if low & 1 != 0 {
            return None; // not memory
        }
        let high = if low & 0b110 == 0b100 { config(device, 0x14) } else { 0 };
        let registers = (high as u64) << 32 | (low & !0xf) as u64;
        // Let it answer at its address, and reach memory.
        let command = config(device, 4) & 0xffff | 0b110;
        write32(0xcfc, command);

        let pages = memory_len.div_ceil(4096) as usize;
        let memory =
            boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, pages).ok()?;
        // SAFETY: we were just given this many whole pages.
        unsafe { ptr::write_bytes(memory.as_ptr(), 0, pages * 4096) };

        // SAFETY: only reads the processor's clock.
        let before = unsafe { _rdtsc() };
        boot::stall(core::time::Duration::from_millis(20));
        // SAFETY: as above.
        let ticks_per_us = ((unsafe { _rdtsc() } - before) / 20_000).max(1);
        Some(Device {
            registers,
            registers_len: 0x4000,
            memory: memory.as_ptr() as u64,
            memory_len,
            ticks_per_us,
            gone: false,
        })
    }

    fn register(&self, window: u32, offset: u32) -> Result<u64, BusError> {
        if self.gone {
            return Err(BusError::Gone);
        }
        if window != 0 || !offset.is_multiple_of(4) || offset >= self.registers_len {
            return Err(BusError::OutOfRange);
        }
        Ok(self.registers + offset as u64)
    }

    fn place(&self, offset: u32) -> Result<*mut u32, BusError> {
        if !offset.is_multiple_of(4) || offset >= self.memory_len {
            return Err(BusError::OutOfRange);
        }
        Ok((self.memory + offset as u64) as *mut u32)
    }
}

/// How one 32-bit register is really made up, as offset and length in bytes.
///
/// On a real device, one 32-bit access reaches all the registers in it. QEMU
/// 8.2 only reaches the first one, so here we split the access as the wires
/// would. The upper ones go first: a stream's number must be there before the
/// lowest byte starts it.
fn pieces(offset: u32) -> &'static [(u64, u32)] {
    match offset {
        0x00 => &[(3, 1), (2, 1), (0, 2)],
        0x04 | 0x0c | 0x48 | 0x58 => &[(2, 2), (0, 2)],
        0x4c | 0x5c => &[(2, 1), (1, 1), (0, 1)],
        0x80.. => match offset % 0x20 {
            0x00 => &[(3, 1), (2, 1), (0, 2)],
            0x0c | 0x10 => &[(2, 2), (0, 2)],
            _ => &[(0, 4)],
        },
        _ => &[(0, 4)],
    }
}

impl Bus for Device {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let at = self.register(window, offset)?;
        let mut value = 0;
        for &(part, len) in pieces(offset) {
            let at = at + part;
            // SAFETY: inside the device's registers, aligned, and the firmware
            // has mapped them at the same address.
            let found = unsafe {
                match len {
                    1 => ptr::read_volatile(at as *const u8) as u32,
                    2 => ptr::read_volatile(at as *const u16) as u32,
                    _ => ptr::read_volatile(at as *const u32),
                }
            };
            value |= found << (part * 8);
        }
        Ok(value)
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        let at = self.register(window, offset)?;
        for &(part, len) in pieces(offset) {
            if offset == 0x48 && part == 2 {
                continue; // how far the device is: read-only, but not in QEMU
            }
            let (at, value) = (at + part, value >> (part * 8));
            // SAFETY: as in `read32`.
            unsafe {
                match len {
                    1 => ptr::write_volatile(at as *mut u8, value as u8),
                    2 => ptr::write_volatile(at as *mut u16, value as u16),
                    _ => ptr::write_volatile(at as *mut u32, value),
                }
            }
        }
        Ok(())
    }

    fn memory_size(&self) -> u32 {
        self.memory_len
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        if offset < self.memory_len {
            Ok(self.memory + offset as u64)
        } else {
            Err(BusError::OutOfRange)
        }
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        let at = self.place(offset)?;
        // SAFETY: inside our own pages, and aligned.
        Ok(unsafe { ptr::read_volatile(at) })
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        let at = self.place(offset)?;
        // SAFETY: as above.
        unsafe { ptr::write_volatile(at, value) };
        Ok(())
    }

    fn barrier(&mut self) {
        // SAFETY: every 64-bit processor has this.
        unsafe { _mm_mfence() };
    }

    fn now_us(&mut self) -> u64 {
        // SAFETY: only reads the processor's clock.
        unsafe { _rdtsc() / self.ticks_per_us }
    }
}

/// Switches the firmware's services off, so that only our driver is left.
pub fn leave_firmware() {
    // SAFETY: nothing here uses the firmware's services after this.
    unsafe {
        let _ = boot::exit_boot_services(None);
        asm!("cli", options(nomem, nostack));
    }
}
