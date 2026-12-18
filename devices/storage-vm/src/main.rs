//! Tests the drive drivers in a virtual PC, with files as drives.
//!
//! It refuses to run anywhere but in QEMU. It ends the firmware's services before
//! it touches a drive, so that only our own driver is in use. Which test to run
//! comes from QEMU: see `tools/check-storage.sh`.
#![cfg_attr(target_os = "uefi", no_std, no_main)]

#[cfg(target_os = "uefi")]
mod machine;
#[cfg(target_os = "uefi")]
mod qemu;
#[cfg(target_os = "uefi")]
mod tests;

#[cfg(not(target_os = "uefi"))]
fn main() {
    println!("This only runs in a virtual PC: see tools/check-storage.sh");
}

#[cfg(target_os = "uefi")]
#[uefi::entry]
fn main() -> uefi::Status {
    use core::time::Duration;
    use uefi::boot;

    if !qemu::is_here() {
        let text = uefi::cstr16!("chos storage test: only runs in QEMU. Nothing was touched.\r\n");
        let _ = uefi::system::with_stdout(|screen| screen.output_string(text));
        return uefi::Status::UNSUPPORTED;
    }
    let Some(memory) = machine::Memory::take() else { qemu::stop(qemu::FAILED) };
    let start = machine::ticks();
    boot::stall(Duration::from_millis(10));
    let ticks_per_us = (machine::ticks() - start) / 10_000;
    let mut text = [0; 200];
    let option = qemu::option(&mut text);
    if option.contains("after-firmware") {
        wake_firmware_drivers();
    }
    // SAFETY: from here on nothing uses the firmware.
    let _ = unsafe { boot::exit_boot_services(None) };

    let result = tests::run(option, memory, ticks_per_us.max(1));
    match result {
        Ok(()) => {
            qemu::say!("passed");
            qemu::stop(qemu::PASSED)
        }
        Err(why) => {
            qemu::say!("FAILED: {why}");
            qemu::stop(qemu::FAILED)
        }
    }
}

/// In a real PC the firmware has used the drive before us, and leaves it in some
/// state. Here it only does that when asked. It looks at the drives themselves but
/// not at what is on them (the `false`), so it has no reason to write.
#[cfg(target_os = "uefi")]
fn wake_firmware_drivers() {
    use uefi::boot::{self, SearchType};
    if let Ok(handles) = boot::locate_handle_buffer(SearchType::AllHandles) {
        for handle in handles.iter() {
            let _ = boot::connect_controller(*handle, &[], None, false);
        }
    }
}

#[cfg(target_os = "uefi")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    qemu::say!("FAILED: {info}");
    qemu::stop(qemu::FAILED)
}
