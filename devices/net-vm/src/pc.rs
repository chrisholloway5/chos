//! The virtual PC: its ports, its clock, and the only way to its network card.

use core::arch::asm;
use core::arch::x86_64::{__cpuid, _mm_mfence, _rdtsc};
use core::fmt::{self, Write};
use core::sync::atomic::{Ordering, compiler_fence};

use chos_bus::{Bus, BusError};
use chos_net::{ONE_BYTE, TWO_BYTES};

const SERIAL: u16 = 0x3f8;
/// QEMU's `isa-debug-exit` device. It exits with `value * 2 + 1`.
const QEMU_EXIT: u16 = 0xf4;
/// Where QEMU lets the virtual PC read what was given to it on the command line.
const GIVEN_SELECT: u16 = 0x510;
const GIVEN_DATA: u16 = 0x511;
const PCI_ADDRESS: u16 = 0xcf8;
const PCI_DATA: u16 = 0xcfc;
/// Network card, Ethernet.
const ETHERNET: u32 = 0x02_00_00;

/// Shows one line, like `println!`.
macro_rules! say {
    ($($part:tt)*) => { $crate::pc::show(format_args!($($part)*)) };
}
pub(crate) use say;

pub fn show(line: fmt::Arguments) {
    let _ = writeln!(Serial, "chos net: {line}");
}

pub fn write_text(text: &[u8]) {
    for byte in text {
        // SAFETY: the serial port has no effect on memory.
        unsafe {
            for _ in 0..100_000 {
                if in8(SERIAL + 5) & 0x20 != 0 {
                    break;
                }
            }
            out8(SERIAL, *byte);
        }
    }
}

struct Serial;

impl Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        write_text(text.as_bytes());
        Ok(())
    }
}

unsafe fn out8(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack)) }
}
unsafe fn in8(port: u16) -> u8 {
    let value;
    unsafe { asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack)) }
    value
}
unsafe fn out16(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack)) }
}
unsafe fn out32(port: u16, value: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") value, options(nostack)) }
}
unsafe fn in32(port: u16) -> u32 {
    let value;
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") value, options(nostack)) }
    value
}

/// True only inside QEMU. This program must never touch a real PC's hardware.
pub fn is_qemu() -> bool {
    // First ask the processor, which is safe anywhere: is this a virtual PC, and by KVM
    // or by QEMU itself?
    let known = __cpuid(1).ecx >> 31 == 1 && {
        let name = __cpuid(0x4000_0000);
        [*b"KVMK", *b"TCGT"].contains(&name.ebx.to_le_bytes())
    };
    // Only then ask QEMU, through a port that other PCs may not have.
    known && {
        let mut name = [0; 4];
        given(0, &mut name);
        name == *b"QEMU"
    }
}

fn given(item: u16, bytes: &mut [u8]) {
    // SAFETY: `is_qemu` has checked the processor first.
    unsafe {
        out16(GIVEN_SELECT, item);
        for byte in bytes {
            *byte = in8(GIVEN_DATA);
        }
    }
}

/// Reads a text given to QEMU with `-fw_cfg name=NAME,string=...`. Returns its length.
pub fn read_given(name: &str, text: &mut [u8]) -> usize {
    let mut count = [0; 4];
    given(0x19, &mut count); // the list of files
    for _ in 0..u32::from_be_bytes(count) {
        let mut file = [0; 64];
        // SAFETY: carries on reading the same list.
        file.iter_mut().for_each(|byte| *byte = unsafe { in8(GIVEN_DATA) });
        if file[8..].starts_with(name.as_bytes()) && file[8 + name.len()] == 0 {
            let length = u32::from_be_bytes([file[0], file[1], file[2], file[3]]) as usize;
            let length = length.min(text.len());
            given(u16::from_be_bytes([file[4], file[5]]), &mut text[..length]);
            return length;
        }
    }
    0
}

/// Ends the virtual PC.
pub fn stop(code: u8) -> ! {
    // SAFETY: `is_qemu` was checked, or else this port does nothing.
    unsafe { out8(QEMU_EXIT, code) };
    loop {
        // SAFETY: only rests.
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}

pub fn ticks() -> u64 {
    // SAFETY: every processor of this kind has it.
    unsafe { _rdtsc() }
}

/// The network card's PCI settings.
pub struct Settings {
    place: u32,
    pub words: [u32; 64],
}

impl Settings {
    /// The first network card, by its class.
    pub fn find() -> Option<Settings> {
        for number in 0..256 * 8 {
            let place = 1 << 31 | number << 8;
            if read_pci(place) != u32::MAX && read_pci(place + 8) >> 8 == ETHERNET {
                let words = core::array::from_fn(|i| read_pci(place + i as u32 * 4));
                return Some(Settings { place, words });
            }
        }
        None
    }

    /// Finds the windows, and lets the card answer and use memory.
    fn open(&self) -> [Window; 6] {
        const NONE: Window = Window { start: 0, length: 0 };
        let mut windows = [NONE; 6];
        write_pci(self.place + 4, 0);
        let mut i = 0;
        while i < 6 {
            let at = self.place + 0x10 + i as u32 * 4;
            let low = read_pci(at);
            let is_long = low & 7 == 4;
            if low & 1 == 0 && low & !15 != 0 || is_long {
                // The card answers with zeros in the bits it decides itself.
                write_pci(at, u32::MAX);
                let size = (!(read_pci(at) & !15)).wrapping_add(1);
                write_pci(at, low);
                let high = if is_long { read_pci(at + 4) } else { 0 };
                windows[i] =
                    Window { start: (high as u64) << 32 | (low & !15) as u64, length: size };
            }
            i += if is_long { 2 } else { 1 };
        }
        // Registers, its own memory access, and no interrupts.
        write_pci(self.place + 4, 1 << 1 | 1 << 2 | 1 << 10);
        windows
    }
}

fn read_pci(at: u32) -> u32 {
    // SAFETY: reading PCI settings changes nothing.
    unsafe {
        out32(PCI_ADDRESS, at);
        in32(PCI_DATA)
    }
}

fn write_pci(at: u32, value: u32) {
    // SAFETY: only used on the network card of a virtual PC.
    unsafe {
        out32(PCI_ADDRESS, at);
        out32(PCI_DATA, value);
    }
}

#[derive(Clone, Copy)]
struct Window {
    start: u64,
    length: u32,
}

/// The bus for one card: its windows and one block of memory. Checks every offset.
pub struct CardBus {
    windows: [Window; 6],
    memory: *mut u8,
    length: u32,
    ticks_per_us: u64,
}

impl CardBus {
    /// # Safety
    ///
    /// `memory` must be `length` bytes that nobody else uses, starting on a page, and
    /// the firmware must no longer use the card.
    pub unsafe fn new(
        settings: &Settings,
        memory: *mut u8,
        length: u32,
        ticks_per_us: u64,
    ) -> CardBus {
        CardBus { windows: settings.open(), memory, length, ticks_per_us }
    }

    /// The register's address, and how many bytes to use.
    fn register(&self, window: u32, offset: u32) -> Result<(u64, u32), BusError> {
        let size = match window & !0xff {
            0 => 4,
            TWO_BYTES => 2,
            ONE_BYTE => 1,
            _ => return Err(BusError::OutOfRange),
        };
        let window = self.windows.get(window as usize & 0xff).ok_or(BusError::OutOfRange)?;
        let end = offset.checked_add(size).ok_or(BusError::OutOfRange)?;
        if !offset.is_multiple_of(size) || end > window.length {
            return Err(BusError::OutOfRange);
        }
        Ok((window.start + offset as u64, size))
    }

    fn word(&self, offset: u32) -> Result<*mut u32, BusError> {
        let end = offset.checked_add(4).ok_or(BusError::OutOfRange)?;
        if !offset.is_multiple_of(4) || end > self.length {
            return Err(BusError::OutOfRange);
        }
        Ok(self.memory.wrapping_add(offset as usize).cast())
    }
}

impl Bus for CardBus {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let (at, size) = self.register(window, offset)?;
        // SAFETY: `register` checked that this lies inside the card's window.
        Ok(unsafe {
            match size {
                1 => (at as *const u8).read_volatile() as u32,
                2 => (at as *const u16).read_volatile() as u32,
                _ => (at as *const u32).read_volatile(),
            }
        })
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        let (at, size) = self.register(window, offset)?;
        // SAFETY: as above.
        unsafe {
            match size {
                1 => (at as *mut u8).write_volatile(value as u8),
                2 => (at as *mut u16).write_volatile(value as u16),
                _ => (at as *mut u32).write_volatile(value),
            }
        }
        Ok(())
    }

    fn memory_size(&self) -> u32 {
        self.length
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        // The firmware maps memory one to one, and QEMU has no IOMMU here.
        if offset < self.length {
            Ok(self.memory as u64 + offset as u64)
        } else {
            Err(BusError::OutOfRange)
        }
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        // SAFETY: `word` checked that this lies inside our memory.
        Ok(unsafe { self.word(offset)?.read_volatile() })
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        // SAFETY: as above.
        unsafe { self.word(offset)?.write_volatile(value) };
        Ok(())
    }

    fn barrier(&mut self) {
        compiler_fence(Ordering::SeqCst);
        // SAFETY: every 64-bit processor has it.
        unsafe { _mm_mfence() };
        compiler_fence(Ordering::SeqCst);
    }

    fn now_us(&mut self) -> u64 {
        // As if this PC had been on for an hour. Otherwise a time limit that starts
        // counting at zero would only show on a slow day.
        3_600_000_000 + ticks() / self.ticks_per_us
    }
}
