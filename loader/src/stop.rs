//! Every reason to refuse to start, each with its own exit code.

use chos_abi::ABI_VERSION;
use chos_abi::image::{HeaderError, IMAGE_VERSION, SIGNATURE_LEN};
use core::fmt;

/// The loader never guesses and never tries something else: it stops with one
/// of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    NoList,
    BadList(usize),
    NoDrives,
    NotApproved,
    SeveralApproved,
    DriveError,
    BadPartitionTable,
    NoPartition,
    WrongPartitionType,
    NotAnImage,
    WrongVersion(u32),
    BadLength(u64),
    DamagedImage,
    NoVideoMemory,
    VideoMemoryTooSmall,
    NotEnoughMemory,
    VideoMemoryError,
    VideoMemoryMismatch,
    WrongAbi(u32),
    NotSigned,
    BadSignatureLength(u32),
    SignatureTooLong,
    UnknownKey([u8; 16]),
    BadPostQuantum,
    BadClassic,
    BadSignatures,
    TooOld { version: u64, lowest: u64 },
}

impl Stop {
    /// The number given to QEMU, which then exits with `code * 2 + 1`.
    pub const fn code(self) -> u8 {
        match self {
            Stop::NoList => 0x20,
            Stop::BadList(_) => 0x21,
            Stop::NoDrives => 0x22,
            Stop::NotApproved => 0x23,
            Stop::SeveralApproved => 0x24,
            Stop::DriveError => 0x25,
            Stop::BadPartitionTable => 0x26,
            Stop::NoPartition => 0x27,
            Stop::WrongPartitionType => 0x28,
            Stop::NotAnImage => 0x29,
            Stop::WrongVersion(_) => 0x2a,
            Stop::BadLength(_) => 0x2b,
            Stop::DamagedImage => 0x2c,
            Stop::NoVideoMemory => 0x2d,
            Stop::VideoMemoryTooSmall => 0x2e,
            Stop::NotEnoughMemory => 0x2f,
            Stop::VideoMemoryError => 0x30,
            Stop::VideoMemoryMismatch => 0x31,
            Stop::WrongAbi(_) => 0x32,
            Stop::NotSigned => 0x33,
            Stop::BadSignatureLength(_) => 0x34,
            Stop::SignatureTooLong => 0x35,
            Stop::UnknownKey(_) => 0x36,
            Stop::BadPostQuantum => 0x37,
            Stop::BadClassic => 0x38,
            Stop::BadSignatures => 0x39,
            Stop::TooOld { .. } => 0x3a,
        }
    }
}

impl From<HeaderError> for Stop {
    fn from(error: HeaderError) -> Self {
        match error {
            HeaderError::NotAnImage | HeaderError::NotZero => Stop::NotAnImage,
            HeaderError::WrongVersion(version) => Stop::WrongVersion(version),
            HeaderError::WrongAbi(version) => Stop::WrongAbi(version),
            HeaderError::BadLength(length) => Stop::BadLength(length),
            HeaderError::NotSigned => Stop::NotSigned,
            HeaderError::BadSignatureLength(length) => Stop::BadSignatureLength(length),
            HeaderError::SignatureTooLong => Stop::SignatureTooLong,
        }
    }
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stop::NoList => f.write_str("cannot read the approved list, EFI\\chos\\approved.txt"),
            Stop::BadList(line) => write!(f, "line {line} of the approved list is not valid"),
            Stop::NoDrives => f.write_str("found no NVMe drive"),
            Stop::NotApproved => f.write_str("no drive here is on the approved list"),
            Stop::SeveralApproved => f.write_str("more than one match for the approved list"),
            Stop::DriveError => f.write_str("the drive could not be read"),
            Stop::BadPartitionTable => f.write_str("the drive's partition table is damaged"),
            Stop::NoPartition => f.write_str("the approved partition is not on the drive"),
            Stop::WrongPartitionType => {
                f.write_str("the approved partition is not marked as a chos partition")
            }
            Stop::NotAnImage => f.write_str("the OS image header is missing or damaged"),
            Stop::WrongVersion(version) => {
                write!(f, "the OS image uses format version {version}, we need {IMAGE_VERSION}")
            }
            Stop::BadLength(length) => {
                write!(f, "an OS image of {length} bytes is empty or does not fit its partition")
            }
            Stop::DamagedImage => f.write_str("the OS image is damaged"),
            Stop::NoVideoMemory => f.write_str("did not find exactly one card with video memory"),
            Stop::VideoMemoryTooSmall => f.write_str("the OS image does not fit in video memory"),
            Stop::NotEnoughMemory => f.write_str("not enough ordinary memory for the OS image"),
            Stop::VideoMemoryError => f.write_str("video memory could not be reached"),
            Stop::VideoMemoryMismatch => {
                f.write_str("video memory does not hold what was written to it")
            }
            Stop::WrongAbi(version) => {
                write!(f, "the OS was built for shared formats {version}, we need {ABI_VERSION}")
            }
            Stop::NotSigned => f.write_str("the OS image is not signed"),
            Stop::BadSignatureLength(length) => {
                write!(f, "the OS image has {length} bytes of signatures, not {SIGNATURE_LEN}")
            }
            Stop::SignatureTooLong => f.write_str("something is stored after the signatures"),
            Stop::UnknownKey(name) => {
                write!(f, "this loader does not know the key {}", KeyName(*name))
            }
            Stop::BadPostQuantum => f.write_str("the ML-DSA-65 signature is wrong"),
            Stop::BadClassic => f.write_str("the Ed25519 signature is wrong"),
            Stop::BadSignatures => f.write_str("both signatures are wrong"),
            Stop::TooOld { version, lowest } => {
                write!(f, "version {version} of the OS is too old, the lowest allowed is {lowest}")
            }
        }
    }
}

/// Shows the name of a key as 32 letters and digits.
pub struct KeyName(pub [u8; 16]);

impl fmt::Display for KeyName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}
