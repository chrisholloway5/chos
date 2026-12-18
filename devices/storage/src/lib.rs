//! Drivers for drives: NVMe, which nearly all modern SSDs use, and SATA through
//! an AHCI controller.
//!
//! Both are used in the same way, through [`Drive`]. It owns the bus, so a caller
//! cannot reach the hardware except by asking it. Every drive starts read-only.
//! Writing needs [`Drive::unlock`] with the drive's serial number and the blocks
//! to be written, and everything outside those blocks is refused. See `gate.rs`.
//!
//! A caller can neither take the bus out of a `Drive`, nor make a controller that
//! has no gate in front of it:
//!
//! ```compile_fail,E0616
//! fn steal<B, H>(drive: chos_storage::Drive<B, H>) -> B { drive.bus }
//! ```
//! ```compile_fail,E0624
//! let controller = chos_storage::Nvme::new();
//! ```
//! ```compile_fail,E0603
//! use chos_storage::gate::Permit;
//! ```
//!
//! There is no code here to format, erase or update the firmware of a drive.
//!
//! Written from the public NVMe, AHCI, Serial ATA and ATA command set
//! specifications. No driver code was copied.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

mod ahci;
mod drive;
mod gate;
mod hardware;
mod nvme;

pub use ahci::{Ahci, ports};
pub use drive::{Drive, NvmeDrive, Progress, SataDrive, Slot, State, nvme, sata};
pub use hardware::{Error, Hardware, Health, Identity, MEMORY_BYTES, SLOT_BYTES, SLOTS, trim};
pub use nvme::Nvme;

/// How long a request may take on a real drive. A hard disk that is asleep
/// needs about ten seconds to start turning.
pub const NORMAL_LIMIT_US: u64 = 30_000_000;
