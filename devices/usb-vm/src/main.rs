//! Runs the USB driver inside a virtual PC. For QEMU only: anywhere else it stops
//! before touching anything.
//!
//! It prints every event on the serial port, and takes commands from there. The
//! script `vm.py` gives the commands and judges the results.
#![cfg_attr(target_os = "uefi", no_std, no_main)]

#[cfg(not(target_os = "uefi"))]
fn main() {
    println!("This is a test for a virtual PC. Run tools/check-usb.sh");
}

#[cfg(target_os = "uefi")]
mod machine;
#[cfg(target_os = "uefi")]
mod test;

#[cfg(target_os = "uefi")]
#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(image: usize, system: usize) -> usize {
    if !machine::is_qemu() {
        machine::refuse(system);
        return 1 << 63 | 3; // "not supported"
    }
    if let Err(why) = machine::take_over(image, system) {
        machine::say!("cannot start: {why}");
        machine::exit(0x21);
    }
    test::run()
}

#[cfg(target_os = "uefi")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    machine::say!("PANIC: {info}");
    machine::exit(0x11)
}
