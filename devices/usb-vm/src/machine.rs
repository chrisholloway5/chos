//! The virtual PC: its ports, its firmware, its PCI bus, and the one USB
//! controller on it, as a [`Bus`] for the driver.
//!
//! All unsafe code of this test program is here.

use chos_bus::{Bus, BusError};
use chos_usb::MEMORY_MIN;
use core::arch::{asm, x86_64};
use core::fmt;
use core::ptr;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Size of the window of QEMU's controller.
pub const WINDOW_LEN: u32 = 0x4000;
/// The driver's own needs, and a few pages more for the controller.
const MEMORY_LEN: u32 = MEMORY_MIN + 64 * 4096;

const SERIAL: u16 = 0x3f8;
/// QEMU's `isa-debug-exit` device. It exits with `value * 2 + 1`.
const QEMU_EXIT: u16 = 0xf4;

// Found once at the start.
static WINDOW: AtomicU64 = AtomicU64::new(0);
static MEMORY: AtomicU64 = AtomicU64::new(0);
static TICKS_PER_MS: AtomicU64 = AtomicU64::new(0);

macro_rules! say {
    ($($part:tt)*) => {{
        use core::fmt::Write;
        let _ = writeln!($crate::machine::Serial, $($part)*);
    }};
}
pub(crate) use say;

pub struct Serial;

impl fmt::Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            while in8(SERIAL + 5) & 0x20 == 0 {}
            out8(SERIAL, byte);
        }
        Ok(())
    }
}

/// A byte from the test script, if there is one.
pub fn hear() -> Option<u8> {
    (in8(SERIAL + 5) & 1 != 0).then(|| in8(SERIAL))
}

pub fn exit(code: u8) -> ! {
    out8(QEMU_EXIT, code);
    loop {
        // SAFETY: only rests. Interrupts are off, so it never wakes up.
        unsafe { asm!("cli", "hlt") };
    }
}

// SAFETY for all port functions: ports have no effect on our memory, and this
// program only runs inside QEMU, where no port reaches real hardware.
fn out8(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nostack)) }
}
fn in8(port: u16) -> u8 {
    let value;
    unsafe { asm!("in al, dx", in("dx") port, out("al") value, options(nostack)) };
    value
}
fn out16(port: u16, value: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") value, options(nostack)) }
}
fn out32(port: u16, value: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") value, options(nostack)) }
}
fn in32(port: u16) -> u32 {
    let value;
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") value, options(nostack)) };
    value
}

/// Are we really inside QEMU? On a real PC the first check fails, before any port
/// is touched.
pub fn is_qemu() -> bool {
    if x86_64::__cpuid(1).ecx >> 31 == 0 {
        return false; // no virtual machine at all
    }
    out16(0x510, 0); // QEMU's own configuration device, entry 0: its name
    b"QEMU".iter().all(|&letter| in8(0x511) == letter)
}

fn config(device: u32, offset: u32) -> u32 {
    out32(0xcf8, 1 << 31 | device << 8 | offset);
    in32(0xcfc)
}
fn set_config(device: u32, offset: u32, value: u32) {
    out32(0xcf8, 1 << 31 | device << 8 | offset);
    out32(0xcfc, value);
}

/// Finds the one USB controller by what it is: serial bus (0c), USB (03), xHCI (30).
fn find_controller() -> Result<u32, &'static str> {
    let mut found = (0..0x1_0000).filter(|&device| config(device, 8) >> 8 == 0x0c_03_30);
    match (found.next(), found.next()) {
        (Some(device), None) => Ok(device),
        (None, _) => Err("no xHCI controller"),
        _ => Err("more than one xHCI controller"),
    }
}

type Call = usize;

/// Reads entry `offset` of one of the firmware's tables.
///
/// # Safety
/// `table` must be a UEFI table that has this entry.
unsafe fn entry(table: usize, offset: usize) -> usize {
    unsafe { ptr::read((table + offset) as *const usize) }
}

/// Prints on the firmware's own screen. Only for saying no on a real PC.
pub fn refuse(system: usize) {
    const TEXT: &[u16] = &{
        let text = b"This test only runs inside QEMU.\r\n\0";
        let mut wide = [0u16; 35];
        let mut i = 0;
        while i < text.len() {
            wide[i] = text[i] as u16;
            i += 1;
        }
        wide
    };
    // SAFETY: the firmware gave us its system table. The console is at 64 and its
    // print function at 8, as the UEFI specification says. The text ends with 0.
    unsafe {
        let console = entry(system, 64);
        if console != 0 {
            let print: extern "efiapi" fn(usize, *const u16) -> Call =
                core::mem::transmute(entry(console, 8));
            print(console, TEXT.as_ptr());
        }
    }
}

/// Gets memory, sends the firmware away, and finds the controller. After this,
/// nothing but our driver touches any device.
pub fn take_over(image: usize, system: usize) -> Result<(), &'static str> {
    // SAFETY: the firmware gave us its system table. Boot services are at 96, and
    // the functions in there are where the UEFI specification says. The memory map
    // is thrown away: only its key matters, and it must be the latest one.
    unsafe {
        let boot = entry(system, 96);
        let allocate: extern "efiapi" fn(u32, u32, usize, *mut u64) -> Call =
            core::mem::transmute(entry(boot, 40));
        let get_map: extern "efiapi" fn(
            *mut usize,
            *mut u8,
            *mut usize,
            *mut usize,
            *mut u32,
        ) -> Call = core::mem::transmute(entry(boot, 56));
        let leave: extern "efiapi" fn(usize, usize) -> Call =
            core::mem::transmute(entry(boot, 232));

        let mut memory = 0;
        if allocate(0, 2, MEMORY_LEN as usize / 4096, &mut memory) != 0 {
            return Err("no memory");
        }
        ptr::write_bytes(memory as *mut u8, 0, MEMORY_LEN as usize);
        MEMORY.store(memory, Relaxed);

        let mut map = 0;
        const MAP_LEN: usize = 16 * 4096;
        if allocate(0, 2, MAP_LEN / 4096, &mut map) != 0 {
            return Err("no memory for the map");
        }
        let mut left = false;
        for _ in 0..3 {
            let (mut len, mut key, mut item, mut version) = (MAP_LEN, 0, 0, 0);
            if get_map(&mut len, map as *mut u8, &mut key, &mut item, &mut version) == 0
                && leave(image, key) == 0
            {
                left = true;
                break;
            }
        }
        if !left {
            return Err("the firmware does not let go");
        }
        asm!("cli");
    }

    // The old timer chip ticks 1,193,182 times a second. Count 10 ms with it.
    out8(0x61, in8(0x61) & !2 | 1);
    out8(0x43, 0xb0);
    out8(0x42, (11_932u16 & 0xff) as u8);
    out8(0x42, (11_932u16 >> 8) as u8);
    let start = ticks();
    while in8(0x61) & 0x20 == 0 {}
    TICKS_PER_MS.store(((ticks() - start) / 10).max(1), Relaxed);

    let device = find_controller()?;
    let command = config(device, 4) & 0xffff;
    set_config(device, 4, command & !7); // off while we measure its window
    let base = config(device, 0x10) as u64 & !15 | (config(device, 0x14) as u64) << 32;
    set_config(device, 0x10, u32::MAX);
    let len = !(config(device, 0x10) & !15) as u64 + 1;
    set_config(device, 0x10, base as u32);
    if base == 0 || len != WINDOW_LEN as u64 {
        return Err("the controller has no window, or one of the wrong size");
    }
    // Answer to memory, use memory, and no interrupts.
    set_config(device, 4, command | 1 << 10 | 6);
    WINDOW.store(base, Relaxed);
    Ok(())
}

fn ticks() -> u64 {
    // SAFETY: reading the time has no effect on memory.
    unsafe {
        x86_64::_mm_lfence();
        x86_64::_rdtsc()
    }
}

pub fn now_us() -> u64 {
    (ticks() as u128 * 1_000 / TICKS_PER_MS.load(Relaxed) as u128) as u64
}

/// The controller and its memory.
pub struct Controller;

fn inside(offset: u32, len: u32) -> Result<u64, BusError> {
    if offset.is_multiple_of(4) && offset < len {
        Ok(offset as u64)
    } else {
        Err(BusError::OutOfRange)
    }
}

// SAFETY for all four: `inside` has checked that the 4 bytes are aligned and lie in
// the controller's window or in memory that was set aside for this alone.
impl Bus for Controller {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let at = WINDOW.load(Relaxed) + inside(offset, if window == 0 { WINDOW_LEN } else { 0 })?;
        Ok(unsafe { ptr::read_volatile(at as *const u32) })
    }
    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        let at = WINDOW.load(Relaxed) + inside(offset, if window == 0 { WINDOW_LEN } else { 0 })?;
        unsafe { ptr::write_volatile(at as *mut u32, value) };
        Ok(())
    }
    fn memory_size(&self) -> u32 {
        MEMORY_LEN
    }
    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        if offset < MEMORY_LEN {
            Ok(MEMORY.load(Relaxed) + offset as u64)
        } else {
            Err(BusError::OutOfRange)
        }
    }
    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        let at = MEMORY.load(Relaxed) + inside(offset, MEMORY_LEN)?;
        Ok(unsafe { ptr::read_volatile(at as *const u32) })
    }
    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        let at = MEMORY.load(Relaxed) + inside(offset, MEMORY_LEN)?;
        unsafe { ptr::write_volatile(at as *mut u32, value) };
        Ok(())
    }
    fn barrier(&mut self) {
        // SAFETY: only puts earlier reads and writes before later ones.
        unsafe { x86_64::_mm_mfence() };
    }
    fn now_us(&mut self) -> u64 {
        now_us()
    }
}
