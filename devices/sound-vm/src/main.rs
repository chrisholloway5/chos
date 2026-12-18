//! Tests the sound driver and the mixer in a virtual PC. Several pretend
//! programs play tones, QEMU writes what comes out of its sound chip to a file,
//! and `tools/check-sound.sh` measures that file.
//!
//! Only for QEMU. Anywhere else it does nothing.
#![cfg_attr(target_os = "uefi", no_std, no_main)]

#[cfg(not(target_os = "uefi"))]
fn main() {}

#[cfg(target_os = "uefi")]
mod machine;
#[cfg(target_os = "uefi")]
mod tests;

#[cfg(target_os = "uefi")]
#[uefi::entry]
fn main() -> uefi::Status {
    if !machine::is_qemu() {
        uefi::println!("This is a test for the QEMU virtual PC. It does nothing here.");
        return uefi::Status::UNSUPPORTED;
    }
    tests::run()
}

#[cfg(target_os = "uefi")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    machine::say!("FAILED: {info}");
    machine::stop(0x11)
}
