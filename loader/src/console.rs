//! Messages for people: on the screen, and on the serial port for our tests.

use core::arch::asm;
use core::fmt::{self, Write};

const SERIAL: u16 = 0x3f8;
/// QEMU's `isa-debug-exit` device. It exits with `value * 2 + 1`.
const QEMU_EXIT: u16 = 0xf4;

/// Shows one line, like `println!`.
macro_rules! say {
    ($($part:tt)*) => { $crate::console::show(format_args!($($part)*)) };
}
pub(crate) use say;

pub fn show(line: fmt::Arguments) {
    let _ = writeln!(Serial, "chos loader: {line}");
    let Some(table) = uefi::table::system_table_raw() else { return };
    // SAFETY: the firmware keeps its table valid for as long as we run.
    if !unsafe { table.as_ref() }.stdout.is_null() {
        let _ = uefi::system::with_stdout(|screen| writeln!(screen, "chos loader: {line}"));
    }
}

struct Serial;

impl Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            // SAFETY: the serial port has no effect on memory.
            unsafe {
                // Wait for room, but never for ever if no port is fitted.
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
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
    }
}

unsafe fn read_port(port: u16) -> u8 {
    let value;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags))
    }
    value
}

/// Ends the run. Without QEMU, the last message simply stays on the screen.
pub fn stop(code: u8) -> ! {
    // Otherwise the firmware restarts the PC after five minutes.
    let _ = uefi::boot::set_watchdog_timer(0, 0x1_0000, None);
    // SAFETY: switches QEMU off; does nothing if the device is missing.
    unsafe { write_port(QEMU_EXIT, code) };
    loop {
        // SAFETY: only rests until the next interrupt.
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}
