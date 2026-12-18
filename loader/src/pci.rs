//! Cards on the PCI bus: the stand-in for video memory, and waking NVMe drives.

use crate::firmware::share;
use chos_loader::stop::Stop;
use core::ffi::c_void;
use core::ptr;
use uefi::boot::{self, ScopedProtocol};
use uefi::proto::unsafe_protocol;
use uefi::{Result, StatusExt};
use uefi_raw::protocol::pci::io::{
    PciIoProtocol, PciIoProtocolAttributeOperation, PciIoProtocolAttributes, PciIoProtocolWidth,
};

/// QEMU's `ivshmem-plain` device: vendor 1af4, device 1110.
const STAND_IN: u32 = 0x1110_1af4;
/// Storage (01), solid state (08), NVMe (02).
const NVME_CLASS: u32 = 0x01_08_02;
/// The window through which the card shows its memory.
const MEMORY_BAR: u8 = 2;

#[repr(transparent)]
#[unsafe_protocol(PciIoProtocol::GUID)]
struct Card(PciIoProtocol);

impl Card {
    fn config(&mut self, offset: u32) -> Result<u32> {
        let mut value = 0u32;
        let read = self.0.pci.read;
        let out = ptr::from_mut(&mut value).cast();
        // SAFETY: `out` has room for the one 4-byte value we ask for.
        unsafe { read(&mut self.0, PciIoProtocolWidth::UINT32, offset, 1, out) }
            .to_result_with_val(|| value)
    }

    /// Size in bytes of the memory window.
    fn window_len(&mut self) -> Result<u64> {
        let mut found: *mut c_void = ptr::null_mut();
        let ask = self.0.get_bar_attributes;
        // SAFETY: both are places for an answer, and the first may be left out.
        unsafe { ask(&mut self.0, MEMORY_BAR, ptr::null_mut(), &mut found) }.to_result()?;
        let found = found.cast::<u8>();
        // The answer is an ACPI address descriptor: 0x8a, then its length at 38.
        // SAFETY: on success the firmware returns at least one whole descriptor,
        // 46 bytes long, or an end mark, which starts with a different byte.
        let len = unsafe {
            if found.is_null() || found.read() != 0x8a {
                0
            } else {
                found.add(38).cast::<u64>().read_unaligned()
            }
        };
        Ok(len)
    }
}

fn cards() -> impl Iterator<Item = (uefi::Handle, ScopedProtocol<Card>)> {
    let handles = boot::find_handles::<Card>().unwrap_or_default();
    handles.into_iter().filter_map(|handle| Some((handle, share::<Card>(handle).ok()?)))
}

/// Firmware in a hurry only wakes the drive it starts from, so wake the others.
///
/// Only the drive itself, not what is on it (the `false`). Otherwise the firmware
/// also looks at the partitions, and if a partition table is damaged it repairs
/// it by writing to the drive. We must never cause that.
pub fn wake_nvme_drives() {
    for (handle, mut card) in cards() {
        if card.config(8).is_ok_and(|class| class >> 8 == NVME_CLASS) {
            // An error here means it was awake already, or will be found missing.
            let _ = boot::connect_controller(handle, &[], None, false);
        }
    }
}

pub struct VideoMemory {
    card: ScopedProtocol<Card>,
    pub len: u64,
}

impl VideoMemory {
    /// With two cards we would have to guess, so there must be exactly one.
    pub fn find() -> core::result::Result<Self, Stop> {
        let mut found = cards().filter_map(|(_, mut card)| {
            card.config(0).is_ok_and(|id| id == STAND_IN).then_some(card)
        });
        let (Some(mut card), None) = (found.next(), found.next()) else {
            return Err(Stop::NoVideoMemory);
        };
        let len = card.window_len().map_err(|_| Stop::VideoMemoryError)?;
        let switch = card.0.attributes;
        // SAFETY: this only lets the card answer at the address it already has.
        unsafe {
            switch(
                &mut card.0,
                PciIoProtocolAttributeOperation::ENABLE,
                PciIoProtocolAttributes::MEMORY,
                ptr::null_mut(),
            )
        }
        .to_result()
        .map_err(|_| Stop::VideoMemoryError)?;
        Ok(VideoMemory { card, len })
    }

    /// `at` must be a multiple of 8, which a card needs for 8-byte steps.
    pub fn write(&mut self, at: u64, bytes: &[u8]) -> core::result::Result<(), Stop> {
        self.check(at, bytes.len())?;
        let (words, rest) = bytes.split_at(bytes.len() & !7);
        let write = self.card.0.mem.write;
        for (width, size, at, part) in [
            (PciIoProtocolWidth::UINT64, 8, at, words),
            (PciIoProtocolWidth::UINT8, 1, at + words.len() as u64, rest),
        ] {
            let (count, from) = (part.len() / size, part.as_ptr().cast());
            if count == 0 {
                continue; // the firmware calls an empty write an error
            }
            // SAFETY: `from` holds exactly `count` values of this width, and the
            // range was checked to lie inside the window.
            unsafe { write(&mut self.card.0, width, MEMORY_BAR, at, count, from) }
                .to_result()
                .map_err(|_| Stop::VideoMemoryError)?;
        }
        Ok(())
    }

    /// The same rules as `write`.
    pub fn read(&mut self, at: u64, bytes: &mut [u8]) -> core::result::Result<(), Stop> {
        self.check(at, bytes.len())?;
        let (words, rest) = bytes.split_at_mut(bytes.len() & !7);
        let read = self.card.0.mem.read;
        let rest_at = at + words.len() as u64;
        for (width, size, at, part) in [
            (PciIoProtocolWidth::UINT64, 8, at, words),
            (PciIoProtocolWidth::UINT8, 1, rest_at, rest),
        ] {
            let (count, to) = (part.len() / size, part.as_mut_ptr().cast());
            if count == 0 {
                continue; // the firmware calls an empty read an error
            }
            // SAFETY: `to` has room for exactly `count` values of this width, and
            // the range was checked to lie inside the window.
            unsafe { read(&mut self.card.0, width, MEMORY_BAR, at, count, to) }
                .to_result()
                .map_err(|_| Stop::VideoMemoryError)?;
        }
        Ok(())
    }

    fn check(&self, at: u64, len: usize) -> core::result::Result<(), Stop> {
        let inside = at.checked_add(len as u64).is_some_and(|end| end <= self.len);
        if inside && at.is_multiple_of(8) { Ok(()) } else { Err(Stop::VideoMemoryError) }
    }
}
