//! What a driver package looks like.
//!
//! A package is a 512 byte description, a 64 byte signature over it, and the
//! driver file. Numbers are little-endian.
//!
//! | Bytes | Field |
//! |---|---|
//! | 0 to 7 | [`MAGIC`] |
//! | 8 to 11 | [`FORMAT`] |
//! | 12 | which memory windows it needs, one bit each |
//! | 13 | how many interrupts it needs, at most 8 |
//! | 14 | how many entries of the device list are used |
//! | 15 | zero |
//! | 16 to 47 | name, filled up with zeros |
//! | 48 to 79 | maker, filled up with zeros |
//! | 80 to 87 | version, four numbers |
//! | 88 to 95 | length of the driver file |
//! | 96 to 127 | SHA-256 of the driver file |
//! | 128 to 131 | how many bytes it needs to share with the device (DMA) |
//! | 132 to 159 | zero |
//! | 160 to 415 | device list, 16 entries of 16 bytes |
//! | 416 to 511 | zero |
//!
//! The signature covers the hash, so it covers the driver file as well.

use crate::Refusal;
use crate::device::{Bus, Ids};
use crate::sha256::{Sha256, sha256};
use crate::text::{copy, same, trim, u16_at, u32_at, u64_at};

pub const MAGIC: [u8; 8] = *b"chos-drv";
pub const FORMAT: u32 = 1;
pub const DESCRIPTION: usize = 512;
/// The description with its signature.
pub const PACKAGE: usize = DESCRIPTION + 64;
pub const NAME: usize = 32;
pub const MATCHES: usize = 16;
/// The most interrupts one driver can get.
pub const INTERRUPTS: u32 = 8;

/// Which devices an entry is for. **The order is the ranking:** the lowest kind
/// that fits wins, so a driver made for exactly this device beats a general one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Kind {
    /// Not used.
    #[default]
    None = 0,
    /// This model, made by this company, in this revision.
    BoardRevision = 1,
    /// This model, made by this company. For USB: this part of this model.
    Board = 2,
    ModelRevision = 3,
    Model = 4,
    /// Everything of this class, such as NVMe drives.
    Class = 5,
    /// The same, but less exact: all solid-state drives.
    WideClass = 6,
}

/// No entry fits.
pub const NO_RANK: u32 = u32::MAX;

/// One entry of the device list, 16 bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Match {
    pub kind: Kind,
    /// 1 for PCI, 2 for a part of a USB device, 3 for a fixed device.
    pub bus: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    /// Which part of a USB device, for [`Kind::Board`] and [`Kind::BoardRevision`].
    pub part: u8,
    pub revision: u16,
    pub vendor: u16,
    pub device: u16,
    pub sub_vendor: u16,
    pub sub_device: u16,
}

impl Match {
    fn read(bytes: &[u8], at: usize) -> Option<Match> {
        let kind = match bytes[at] {
            1 => Kind::BoardRevision,
            2 => Kind::Board,
            3 => Kind::ModelRevision,
            4 => Kind::Model,
            5 => Kind::Class,
            6 => Kind::WideClass,
            _ => return None,
        };
        let bus = bytes[at + 1];
        if bus == 0 || bus > 3 || (bus == 3 && kind as u8 != Kind::Model as u8) {
            return None;
        }
        Some(Match {
            kind,
            bus,
            class: bytes[at + 2],
            subclass: bytes[at + 3],
            protocol: bytes[at + 4],
            part: bytes[at + 5],
            revision: u16_at(bytes, at + 6),
            vendor: u16_at(bytes, at + 8),
            device: u16_at(bytes, at + 10),
            sub_vendor: u16_at(bytes, at + 12),
            sub_device: u16_at(bytes, at + 14),
        })
    }

    pub fn write(&self, bytes: &mut [u8]) {
        bytes[0] = self.kind as u8;
        bytes[1] = self.bus;
        bytes[2] = self.class;
        bytes[3] = self.subclass;
        bytes[4] = self.protocol;
        bytes[5] = self.part;
        let numbers = [self.revision, self.vendor, self.device, self.sub_vendor, self.sub_device];
        let mut i = 0;
        while i < 5 {
            copy(&mut bytes[6 + i * 2..], &numbers[i].to_le_bytes());
            i += 1;
        }
    }

    fn fits(&self, bus: Bus, ids: &Ids) -> bool {
        let right_bus = match bus {
            Bus::Pci => self.bus == 1,
            Bus::UsbPart => self.bus == 2,
            Bus::Fixed => self.bus == 3,
            _ => false,
        };
        if !right_bus {
            return false;
        }
        let model = self.vendor == ids.vendor && self.device == ids.device;
        let revision = self.revision == ids.revision;
        let board = if self.bus == 2 {
            self.part == ids.part
        } else {
            self.sub_vendor == ids.sub_vendor && self.sub_device == ids.sub_device
        };
        let class = self.class == ids.class && self.subclass == ids.subclass;
        match self.kind {
            Kind::None => false,
            Kind::BoardRevision => model && board && revision,
            Kind::Board => model && board,
            Kind::ModelRevision => model && revision,
            // A fixed device has one 8 letter name, spread over all four numbers.
            Kind::Model => model && (self.bus != 3 || board),
            Kind::Class => class && self.protocol == ids.protocol,
            Kind::WideClass => class,
        }
    }
}

/// What a driver must be given to do its work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Needs {
    pub windows: u32,
    pub interrupts: u32,
    /// Bytes of memory shared with the device.
    pub dma: u32,
}

/// One version of a driver, as described by its package.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Version {
    /// 1 if this slot holds a version.
    pub used: u32,
    /// Which trusted key signed it.
    pub key: u32,
    /// 1 once it has started properly at least once.
    pub was_ready: u32,
    /// 1 once it has worked long enough to be the one to go back to.
    pub proven: u32,
    /// 1 if the file was found to be different from what was signed.
    pub altered: u32,
    pub matches_used: u32,
    pub needs: Needs,
    pub number: [u16; 4],
    pub file_length: u64,
    pub file_sha256: [u8; 32],
    /// SHA-256 of the description. This is what the owner approves.
    pub digest: [u8; 32],
    pub matches: [Match; MATCHES],
}

impl Version {
    /// The best rank any entry gives this device, or [`NO_RANK`].
    pub fn rank(&self, bus: Bus, ids: &Ids) -> u32 {
        let mut best = NO_RANK;
        let mut i = 0;
        while i < self.matches_used as usize {
            let entry = &self.matches[i];
            if (entry.kind as u32) < best && entry.fits(bus, ids) {
                best = entry.kind as u32;
            }
            i += 1;
        }
        best
    }

    pub fn is_newer_than(&self, other: &Version) -> bool {
        let mut i = 0;
        while i < 4 {
            if self.number[i] != other.number[i] {
                return self.number[i] > other.number[i];
            }
            i += 1;
        }
        false
    }
}

/// What the owner sees before approving, and what the engine reads to install.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Description {
    pub name: [u8; NAME],
    pub maker: [u8; NAME],
    pub version: Version,
}

impl Description {
    /// Checks an untrusted description. Says nothing about who wrote it.
    pub fn read(bytes: &[u8; DESCRIPTION], out: &mut Description) -> Result<(), Refusal> {
        let zeros = |from: usize, to: usize| {
            let mut i = from;
            while i < to && bytes[i] == 0 {
                i += 1;
            }
            i == to
        };
        let (interrupts, used) = (bytes[13] as u32, bytes[14] as usize);
        if !same(&bytes[..8], &MAGIC)
            || u32_at(bytes, 8) != FORMAT
            || bytes[12] & 0xc0 != 0
            || interrupts > INTERRUPTS
            || used == 0
            || used > MATCHES
            || !zeros(15, 16)
            || !zeros(132, 160)
            || !zeros(160 + used * 16, DESCRIPTION)
            || !good_text(&bytes[16..48], true)
            || !good_text(&bytes[48..80], false)
        {
            return Err(Refusal::BadPackage);
        }
        copy(&mut out.name, &bytes[16..48]);
        copy(&mut out.maker, &bytes[48..80]);
        let version = &mut out.version;
        *version = Version::default();
        version.used = 1;
        version.needs = Needs { windows: bytes[12] as u32, interrupts, dma: u32_at(bytes, 128) };
        let mut i = 0;
        while i < 4 {
            version.number[i] = u16_at(bytes, 80 + i * 2);
            i += 1;
        }
        version.file_length = u64_at(bytes, 88);
        copy(&mut version.file_sha256, &bytes[96..128]);
        version.digest = sha256(bytes);
        i = 0;
        while i < used {
            let Some(entry) = Match::read(bytes, 160 + i * 16) else {
                return Err(Refusal::BadPackage);
            };
            version.matches[i] = entry;
            i += 1;
        }
        version.matches_used = used as u32;
        Ok(())
    }

    pub fn write(&self) -> [u8; DESCRIPTION] {
        let version = &self.version;
        let mut bytes = [0; DESCRIPTION];
        copy(&mut bytes, &MAGIC);
        copy(&mut bytes[8..], &FORMAT.to_le_bytes());
        bytes[12] = version.needs.windows as u8;
        bytes[13] = version.needs.interrupts as u8;
        bytes[14] = version.matches_used as u8;
        copy(&mut bytes[16..48], &self.name);
        copy(&mut bytes[48..80], &self.maker);
        let mut i = 0;
        while i < 4 {
            copy(&mut bytes[80 + i * 2..], &version.number[i].to_le_bytes());
            i += 1;
        }
        copy(&mut bytes[88..], &version.file_length.to_le_bytes());
        copy(&mut bytes[96..], &version.file_sha256);
        copy(&mut bytes[128..], &version.needs.dma.to_le_bytes());
        i = 0;
        while i < version.matches_used as usize {
            version.matches[i].write(&mut bytes[160 + i * 16..]);
            i += 1;
        }
        bytes
    }
}

/// Names end up on the screen, so only plain characters are allowed, and after
/// the first zero there must be nothing hidden.
pub(crate) fn good_text(text: &[u8], strict: bool) -> bool {
    let length = trim(text).len();
    let mut i = 0;
    while i < text.len() {
        let byte = text[i];
        let good = if i >= length {
            byte == 0
        } else if strict {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
        } else {
            (b' '..=b'~').contains(&byte)
        };
        if !good {
            return false;
        }
        i += 1;
    }
    length > 0
}

/// What a file turned out to be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum FileKind {
    /// Nothing we know. A chos driver looks like this, and so does anything else.
    #[default]
    Unknown = 0,
    Windows = 1,
    Linux = 2,
}

impl FileKind {
    /// Looks at the name and the first bytes.
    pub fn of(name: &[u8], start: &[u8]) -> FileKind {
        let starts = |with: &[u8]| start.len() >= with.len() && same(&start[..with.len()], with);
        if starts(b"MZ") || ends(name, b".sys") || ends(name, b".inf") || ends(name, b".cat") {
            return FileKind::Windows;
        }
        // NVIDIA uses the same wrapper for GPU programs, as machine type 190.
        let wrapped = starts(b"\x7fELF") && (start.len() < 20 || u16_at(start, 18) != 190);
        let module = ends(name, b".ko")
            || ends(name, b".ko.gz")
            || ends(name, b".ko.xz")
            || ends(name, b".ko.zst");
        if wrapped || module { FileKind::Linux } else { FileKind::Unknown }
    }

    /// What to tell the owner, or nothing if there is no problem.
    pub fn explain(self) -> &'static [u8] {
        match self {
            FileKind::Unknown => b"",
            FileKind::Windows => {
                b"This is a Windows driver. It only works inside Windows, so chos can't load it. \
                  The device needs a driver made for chos."
            }
            FileKind::Linux => {
                b"This is a Linux driver. It only works inside Linux, so chos can't load it. \
                  Running such drivers in a small Linux beside chos is planned, but not built."
            }
        }
    }
}

/// Compares the end of a name, ignoring capitals.
fn ends(name: &[u8], with: &[u8]) -> bool {
    if name.len() < with.len() {
        return false;
    }
    let from = name.len() - with.len();
    let mut i = 0;
    while i < with.len() {
        if name[from + i].to_ascii_lowercase() != with[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The most bytes [`FileCheck::feed`] takes at once.
pub const PIECE: usize = 4096;

/// Reads a driver file piece by piece.
#[repr(C)]
pub struct FileCheck {
    hash: Sha256,
    start: [u8; 20],
}

impl FileCheck {
    pub const fn new() -> Self {
        FileCheck { hash: Sha256::new(), start: [0; 20] }
    }

    /// Takes the next bytes and says how many it took.
    pub fn feed(&mut self, bytes: &[u8]) -> usize {
        let count = if bytes.len() < PIECE { bytes.len() } else { PIECE };
        let before = self.hash.length();
        if before < self.start.len() as u64 {
            copy(&mut self.start[before as usize..], bytes);
        }
        self.hash.update(&bytes[..count]);
        count
    }

    pub fn finish(self, name: &[u8]) -> File {
        let length = self.hash.length();
        let known = if length < 20 { length as usize } else { 20 };
        let kind = FileKind::of(name, &self.start[..known]);
        File { kind, length, sha256: self.hash.finish() }
    }
}

impl Default for FileCheck {
    fn default() -> Self {
        Self::new()
    }
}

/// What is known about a driver file. Only [`FileCheck`] can make one, so nobody
/// can claim a hash without having read the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct File {
    kind: FileKind,
    length: u64,
    sha256: [u8; 32],
}

impl File {
    pub fn kind(&self) -> FileKind {
        self.kind
    }

    pub fn length(&self) -> u64 {
        self.length
    }

    pub fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }
}
