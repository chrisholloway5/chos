//! Decides which driver runs which device, and what that driver may touch.
//!
//! The job of Device Manager, driver installation and roll back, and Linux's
//! modules. It only decides: the helper tells it which devices there are, another
//! service loads, starts and stops the drivers it names, and the kernel hands out
//! the memory it grants. Nothing here touches hardware. See `docs/drivers.md`.
//!
//! Everything is one block of memory with no pointers. All zero bytes is a valid
//! empty start, and the same code runs on the GPU and on the processor.
#![cfg_attr(not(test), no_std)]

pub mod arrive;
mod choose;
pub mod device;
pub mod list;
pub mod package;
pub mod pci;
pub mod range;
pub mod run;
pub mod sample;
pub mod sha256;
pub mod state;
pub mod store;
pub mod storm;
pub mod text;
pub mod usb;
pub mod words;

#[cfg(test)]
mod tests;

/// Why a request was refused. Nothing changes when one is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Refusal {
    /// `set_up` must come first, and only once.
    NotSetUp = 1,
    AlreadySetUp,
    BadSetup,
    /// A table is full.
    Full,
    /// No such device, driver, key or approval.
    NotFound,
    /// Nothing answers at this place.
    NothingThere,
    /// Something else is already listed at this place.
    PlaceTaken,
    /// No bridge or hub leads there.
    NoPath,
    TooDeep,
    /// This driver run may not report that.
    NotAllowed,
    /// The run has ended, or never existed.
    OldRun,
    /// The run is at a different point.
    WrongTime,
    /// The package does not follow the format.
    BadPackage,
    WindowsDriver,
    LinuxModule,
    /// The driver file is not the one the package describes.
    WrongFile,
    NotApproved,
    /// Not signed by a trusted key of the maker it names.
    NotSigned,
    /// A maker's name is empty or too long.
    BadName,
    /// The name belongs to another maker's driver.
    OtherMaker,
    OlderVersion,
    /// This version was tried, failed, and was rolled back.
    FailedBefore,
    /// It is being removed right now.
    Busy,
    NothingToGoBackTo,
}
