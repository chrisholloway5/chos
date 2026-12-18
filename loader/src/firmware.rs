//! Small helpers around the PC's own firmware (UEFI).

use chos_loader::stop::Stop;
use uefi::boot::{self, AllocateType, MemoryType, OpenProtocolAttributes, OpenProtocolParams};
use uefi::boot::{PAGE_SIZE, ScopedProtocol};
use uefi::proto::ProtocolPointer;
use uefi::{Handle, Result, Status};

/// Shares an interface with the firmware's own drivers. Asking for it alone
/// would shut those drivers down, and we need them.
pub fn share<P: ProtocolPointer + ?Sized>(handle: Handle) -> Result<ScopedProtocol<P>> {
    let params = OpenProtocolParams { handle, agent: boot::image_handle(), controller: None };
    // SAFETY: nothing is unplugged or shut down while the loader runs: it is the
    // only program, and it never disconnects a driver.
    let shared = unsafe { boot::open_protocol::<P>(params, OpenProtocolAttributes::GetProtocol)? };
    // The wrapper panics when used if the firmware gave us nothing.
    if shared.get().is_some() { Ok(shared) } else { Err(Status::UNSUPPORTED.into()) }
}

/// Gets zeroed memory, aligned to 4096 bytes. It is never given back, because the
/// loader runs once.
pub fn memory(len: usize) -> core::result::Result<&'static mut [u8], Stop> {
    let pages = len.div_ceil(PAGE_SIZE);
    let start = boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, pages)
        .map_err(|_| Stop::NotEnoughMemory)?;
    // SAFETY: the firmware just gave us these pages, and nobody else has them.
    unsafe {
        start.write_bytes(0, pages * PAGE_SIZE);
        Ok(core::slice::from_raw_parts_mut(start.as_ptr(), len))
    }
}
