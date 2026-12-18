//! The boot loader. For now it only proves that our code starts on a bare
//! (virtual) PC: it prints a line to the serial port and switches QEMU off.
#![no_std]
#![no_main]

use core::arch::asm;
use core::fmt::{self, Write};

const SERIAL: u16 = 0x3f8;
/// QEMU's `isa-debug-exit` device. It exits with `value * 2 + 1`.
const QEMU_EXIT: u16 = 0xf4;
const EXIT_OK: u8 = 0x10;
const EXIT_PANIC: u8 = 0x11;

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

fn stop(code: u8) -> ! {
    loop {
        // SAFETY: switches QEMU off; does nothing if the device is missing.
        unsafe {
            write_port(QEMU_EXIT, code);
            asm!("hlt", options(nomem, nostack));
        }
    }
}

#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(_image: *const (), _system_table: *const ()) -> usize {
    let _ = writeln!(Serial, "\nchos loader: started, format version {}", chos_abi::ABI_VERSION);
    stop(EXIT_OK)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let _ = writeln!(Serial, "\nchos loader: {info}");
    stop(EXIT_PANIC)
}
