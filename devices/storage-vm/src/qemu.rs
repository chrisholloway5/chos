//! Talking to QEMU: is it really there, what should we do, and how did it go.

use core::arch::asm;
use core::arch::x86_64::__cpuid;
use core::fmt::{self, Write};

pub const PASSED: u8 = 0x10;
pub const FAILED: u8 = 0x11;

const SERIAL: u16 = 0x3f8;
/// QEMU's `isa-debug-exit` device. It exits with `value * 2 + 1`.
const EXIT: u16 = 0xf4;
/// QEMU's `fw_cfg` device: choose an item, then read its bytes one by one.
const CHOOSE: u16 = 0x510;
const ITEM: u16 = 0x511;
const ITEM_SIGNATURE: u16 = 0;
const ITEM_LIST: u16 = 0x19;
const OPTION: &[u8] = b"opt/chos/test";

macro_rules! say {
    ($($part:tt)*) => { $crate::qemu::show(format_args!($($part)*)) };
}
pub(crate) use say;

/// Both signs must be there: a processor that says it belongs to a virtual PC,
/// and the device that only QEMU has. A real PC has neither.
pub fn is_here() -> bool {
    if __cpuid(1).ecx >> 31 & 1 == 0 {
        return false;
    }
    let name = __cpuid(0x4000_0000);
    let name = [name.ebx, name.ecx, name.edx].map(u32::to_le_bytes);
    let name = name.as_flattened();
    if name != b"KVMKVMKVM\0\0\0" && name != b"TCGTCGTCGTCG" {
        return false;
    }
    choose(ITEM_SIGNATURE);
    [next(), next(), next(), next()] == *b"QEMU"
}

fn choose(item: u16) {
    // SAFETY: this port has no effect on memory.
    unsafe { asm!("out dx, ax", in("dx") CHOOSE, in("ax") item, options(nomem, nostack)) };
}

fn next() -> u8 {
    // SAFETY: as above.
    unsafe { read_port(ITEM) }
}

/// The test that was asked for, from `-fw_cfg name=opt/chos/test,string=...`
pub fn option(text: &mut [u8]) -> &str {
    choose(ITEM_LIST);
    let count = u32::from_be_bytes([next(), next(), next(), next()]);
    for _ in 0..count.min(1000) {
        let len = u32::from_be_bytes([next(), next(), next(), next()]) as usize;
        let item = u16::from_be_bytes([next(), next()]);
        let mut name = [0; 58]; // two unused bytes, then the name
        name.fill_with(next);
        if name[2..].starts_with(OPTION) && name[2 + OPTION.len()] == 0 {
            choose(item);
            let len = len.min(text.len());
            text[..len].fill_with(next);
            return core::str::from_utf8(&text[..len]).unwrap_or("");
        }
    }
    ""
}

pub fn show(line: fmt::Arguments) {
    let _ = writeln!(Serial, "chos storage: {line}");
}

struct Serial;

impl Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            // SAFETY: the serial port has no effect on memory.
            unsafe {
                for _ in 0..100_000 {
                    if read_port(SERIAL + 5) & 0x20 != 0 {
                        break;
                    }
                }
                write_port(SERIAL, byte);
            }
        }
        Ok(())
    }
}

unsafe fn write_port(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack)) }
}

unsafe fn read_port(port: u16) -> u8 {
    let value;
    unsafe { asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack)) }
    value
}

pub fn stop(code: u8) -> ! {
    // SAFETY: switches QEMU off.
    unsafe { write_port(EXIT, code) };
    loop {
        // SAFETY: only rests.
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) };
    }
}
