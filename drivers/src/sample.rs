//! Made-up and borrowed data for tests: the devices of a real PC, USB devices,
//! and driver packages. Nothing here is a working driver.
//!
//! The places, ids, bridges and memory windows are those of the PC chos is built
//! on, as Windows reports them. Windows does not show everything, so the sizes of
//! a few windows, the number of interrupts and the protection groups are invented.

use ed25519_compact::{KeyPair, Seed};

use crate::arrive::pci_place;
use crate::device::Protection;
use crate::package::{
    DESCRIPTION, Description, File, FileCheck, Kind, Match, NAME, Needs, PACKAGE, Version,
};
use crate::pci::Answers;
use crate::range::Range;
use crate::state::Setup;
use crate::text::copy;

/// One device in short form.
struct Short {
    place: u32,
    ids: [u16; 4],
    revision: u8,
    class: [u8; 3],
    /// Register, start and size. A start above 4 GiB takes up two registers.
    windows: &'static [(u8, u64, u64)],
    /// First bus, last bus, and the first and last address it passes on.
    bridge: (u8, u8, u64, u64),
    group: u32,
}

const NO_BRIDGE: (u8, u8, u64, u64) = (0, 0, 0, 0);

const fn part(
    place: (u8, u8, u8),
    ids: [u16; 4],
    revision: u8,
    class: [u8; 3],
    windows: &'static [(u8, u64, u64)],
    group: u32,
) -> Short {
    let place = pci_place(0, place.0, place.1, place.2);
    Short { place, ids, revision, class, windows, bridge: NO_BRIDGE, group }
}

const fn bridge(
    place: (u8, u8, u8),
    ids: [u16; 2],
    buses: (u8, u8),
    memory: (u64, u64),
    group: u32,
) -> Short {
    let place = pci_place(0, place.0, place.1, place.2);
    let bridge = (buses.0, buses.1, memory.0, memory.1);
    let ids = [ids[0], ids[1], 0, 0];
    Short { place, ids, revision: 0, class: [6, 4, 0], windows: &[], bridge, group }
}

const AMD: u16 = 0x1022;
const MSI: u16 = 0x1462;
const K: u64 = 1024;
const M: u64 = 1024 * K;
/// Everything behind the two chips on the board shares this group.
const BOARD: u32 = 20;

pub const DEVICES: usize = 44;

static PC: [Short; DEVICES] = [
    part((0, 0, 0), [AMD, 0x14d8, MSI, 0x7e48], 0, [6, 0, 0], &[], 0),
    bridge((0, 1, 1), [AMD, 0x14db], (0x01, 0x01), (0xd800_0000, 0xdc0f_ffff), 1),
    bridge((0, 1, 2), [AMD, 0x14db], (0x02, 0x02), (0xddc0_0000, 0xddcf_ffff), 2),
    bridge((0, 2, 1), [AMD, 0x14db], (0x03, 0x13), (0xdc40_0000, 0xdd1f_ffff), 3),
    bridge((0, 2, 2), [AMD, 0x14db], (0x14, 0x19), (0xa400_0000, 0xd47f_ffff), 4),
    bridge((0, 3, 5), [AMD, 0x14db], (0x78, 0x78), (0xddb0_0000, 0xddbf_ffff), 5),
    bridge((0, 8, 1), [AMD, 0x14dd], (0x79, 0x79), (0xdd40_0000, 0xdd9f_ffff), 6),
    bridge((0, 8, 3), [AMD, 0x14dd], (0x7a, 0x7a), (0xdda0_0000, 0xddaf_ffff), 7),
    part((0, 0x14, 0), [AMD, 0x790b, MSI, 0x7e48], 0x71, [0x0c, 5, 0], &[], 8),
    part((0, 0x14, 3), [AMD, 0x790e, MSI, 0x7e48], 0x51, [6, 1, 0], &[], 8),
    // The card chos runs on, and the sound part of the same card.
    part(
        (1, 0, 0),
        [0x10de, 0x2bb1, 0x10de, 0x204b],
        0xa1,
        [3, 0, 0],
        &[(0, 0xd800_0000, 64 * M)],
        10,
    ),
    part((1, 0, 1), [0x10de, 0x22e8, 0x10de, 0], 0xa1, [4, 3, 0], &[(0, 0xdc0f_c000, 16 * K)], 10),
    part(
        (2, 0, 0),
        [0xc0a9, 0x542b, 0xc0a9, 0x2b00],
        0,
        [1, 8, 2],
        &[(0, 0xddc0_0000, 16 * K)],
        11,
    ),
    bridge((3, 0, 0), [AMD, 0x43f4], (0x04, 0x13), (0xdc40_0000, 0xdd1f_ffff), BOARD),
    bridge((4, 0, 0), [AMD, 0x43f5], (0x05, 0x05), (0, 0), BOARD),
    bridge((4, 4, 0), [AMD, 0x43f5], (0x06, 0x06), (0xdc40_0000, 0xdc8f_ffff), BOARD),
    bridge((4, 6, 0), [AMD, 0x43f5], (0x07, 0x07), (0, 0), BOARD),
    bridge((4, 8, 0), [AMD, 0x43f5], (0x08, 0x11), (0xdca0_0000, 0xdcff_ffff), BOARD),
    bridge((4, 12, 0), [AMD, 0x43f5], (0x12, 0x12), (0xdd10_0000, 0xdd1f_ffff), BOARD),
    bridge((4, 13, 0), [AMD, 0x43f5], (0x13, 0x13), (0xdd00_0000, 0xdd0f_ffff), BOARD),
    part(
        (6, 0, 0),
        [0x1d6a, 0x94c0, MSI, 0x7e48],
        3,
        [2, 0, 0],
        &[(0, 0xdc80_0000, 512 * K), (2, 0xdc8a_0000, 4 * K), (4, 0xdc40_0000, 4 * M)],
        BOARD,
    ),
    bridge((8, 0, 0), [AMD, 0x43f4], (0x09, 0x11), (0xdca0_0000, 0xdcff_ffff), BOARD),
    bridge((9, 4, 0), [AMD, 0x43f5], (0x0b, 0x0b), (0xdca0_0000, 0xdcbf_ffff), BOARD),
    bridge((9, 5, 0), [AMD, 0x43f5], (0x0c, 0x0c), (0xdcf0_0000, 0xdcff_ffff), BOARD),
    bridge((9, 12, 0), [AMD, 0x43f5], (0x10, 0x10), (0xdce0_0000, 0xdcef_ffff), BOARD),
    bridge((9, 13, 0), [AMD, 0x43f5], (0x11, 0x11), (0xdcc0_0000, 0xdcdf_ffff), BOARD),
    part(
        (0x0b, 0, 0),
        [0x17cb, 0x1107, 0x105b, 0xe0f7],
        1,
        [2, 0x80, 0],
        &[(0, 0xdca0_0000, 2 * M)],
        BOARD,
    ),
    part(
        (0x0c, 0, 0),
        [0x10ec, 0x8126, MSI, 0x7e48],
        1,
        [2, 0, 0],
        &[(2, 0xdcff_0000, 64 * K), (4, 0xdcfe_c000, 16 * K)],
        BOARD,
    ),
    part(
        (0x10, 0, 0),
        [AMD, 0x43fd, 0x1b21, 0x1142],
        1,
        [0x0c, 3, 0x30],
        &[(0, 0xdce0_0000, 32 * K)],
        BOARD,
    ),
    part((0x11, 0, 0), [AMD, 0x43f6, 0x1b21, 0x1062], 1, [1, 6, 1], &[(5, 0xdcc8_0000, K)], BOARD),
    part(
        (0x12, 0, 0),
        [AMD, 0x43fd, 0x1b21, 0x1142],
        1,
        [0x0c, 3, 0x30],
        &[(0, 0xdd10_0000, 32 * K)],
        BOARD,
    ),
    part((0x13, 0, 0), [AMD, 0x43f6, 0x1b21, 0x1062], 1, [1, 6, 1], &[(5, 0xdd08_0000, K)], BOARD),
    bridge((0x14, 0, 0), [0x1b21, 0x2421], (0x15, 0x19), (0xa400_0000, 0xd47f_ffff), BOARD),
    bridge((0x15, 2, 0), [0x1b21, 0x2423], (0x18, 0x18), (0xd430_0000, 0xd43f_ffff), BOARD),
    bridge((0x15, 3, 0), [0x1b21, 0x2423], (0x19, 0x19), (0xd470_0000, 0xd47f_ffff), BOARD),
    part(
        (0x18, 0, 0),
        [0x1b21, 0x2426, 0x1b21, 0x2426],
        1,
        [0x0c, 3, 0x30],
        &[(0, 0xd43f_8000, 32 * K)],
        BOARD,
    ),
    part(
        (0x19, 0, 0),
        [0x1b21, 0x2425, 0x1b21, 0x2425],
        1,
        [0x0c, 3, 0x40],
        &[(0, 0xd47c_0000, 256 * K), (2, 0xd47b_0000, 64 * K)],
        BOARD,
    ),
    part(
        (0x78, 0, 0),
        [0xc0a9, 0x542b, 0xc0a9, 0x2b00],
        0,
        [1, 8, 2],
        &[(0, 0xddb0_0000, 16 * K)],
        12,
    ),
    part(
        (0x79, 0, 0),
        [0x1002, 0x13c0, MSI, 0x7e48],
        0xc1,
        [3, 0, 0],
        &[(5, 0xdd90_0000, 512 * K)],
        13,
    ),
    part(
        (0x79, 0, 1),
        [0x1002, 0x1640, MSI, 0x7e48],
        0,
        [4, 3, 0],
        &[(0, 0xdd9f_8000, 16 * K)],
        14,
    ),
    part((0x79, 0, 3), [AMD, 0x15b6, MSI, 0x7e48], 0, [0x0c, 3, 0x30], &[(0, 0xdd70_0000, M)], 15),
    part((0x79, 0, 4), [AMD, 0x15b7, MSI, 0x7e48], 0, [0x0c, 3, 0x30], &[(0, 0xdd60_0000, M)], 16),
    part((0x79, 0, 6), [AMD, 0x15e3, MSI, 0xee49], 0, [4, 3, 0], &[(0, 0xdd9f_0000, 32 * K)], 17),
    part((0x7a, 0, 0), [AMD, 0x15b8, MSI, 0x7e48], 0, [0x0c, 3, 0x30], &[(0, 0xdda0_0000, M)], 18),
];

/// Writes the settings a device in short form would show.
fn answers(short: &Short) -> Answers {
    let mut config = [0; 256];
    let mut sizes = [0; 6];
    for i in 0..2 {
        copy(&mut config[i * 2..], &short.ids[i].to_le_bytes());
    }
    config[0x06] = 0x10; // It has a list of extra features.
    config[0x08] = short.revision;
    config[0x09] = short.class[2];
    config[0x0a] = short.class[1];
    config[0x0b] = short.class[0];
    for &(register, start, size) in short.windows {
        let at = 0x10 + register as usize * 4;
        copy(&mut config[at..], &(start as u32).to_le_bytes());
        sizes[register as usize] = !(size as u32 - 1);
    }
    let (first, last, from, to) = short.bridge;
    if first != 0 {
        config[0x0e] = 1;
        config[0x18] = (short.place >> 8) as u8;
        config[0x19] = first;
        config[0x1a] = last;
        // Closed windows end before they start.
        let closed = [0xf0, 0xff, 0, 0];
        copy(&mut config[0x20..], &closed);
        copy(&mut config[0x24..], &closed);
        if to != 0 {
            copy(&mut config[0x20..], &((from >> 16) as u16).to_le_bytes());
            copy(&mut config[0x22..], &((to >> 16) as u16 & 0xfff0).to_le_bytes());
        }
    } else {
        copy(&mut config[0x2c..], &short.ids[2].to_le_bytes());
        copy(&mut config[0x2e..], &short.ids[3].to_le_bytes());
    }
    // Power, then interrupts (MSI-X with 16), then PCI Express.
    config[0x34] = 0x40;
    copy(&mut config[0x40..], &[0x01, 0x70]);
    copy(&mut config[0x70..], &[0x11, 0xa0, 15, 0]);
    copy(&mut config[0xa0..], &[0x10, 0x00]);
    Answers { config, sizes }
}

pub const USB: usize = 8;

/// A USB device and everything it says about itself.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Usb {
    pub device: [u8; 18],
    pub length: u32,
    pub settings: [u8; 128],
}

impl Usb {
    pub fn settings(&self) -> &[u8] {
        &self.settings[..self.length as usize]
    }
}

/// The first five were recorded from QEMU's virtual devices: keyboard, pen
/// tablet, sound, hub and drive. The others have the ids and the classes of
/// devices in this PC: hub, Bluetooth, and sound with volume keys.
fn usb() -> [Usb; USB] {
    let all: [([u8; 18], &[u8]); USB] = [
        (
            *b"\x12\x01\x00\x02\x00\x00\x00\x40\x27\x06\x01\x00\x00\x00\x01\x04\x0b\x01",
            b"\x09\x02\x22\x00\x01\x01\x08\xa0\x32\x09\x04\x00\x00\x01\x03\x01\x01\x00\x09\x21\
              \x11\x01\x00\x01\x22\x3f\x00\x07\x05\x81\x03\x08\x00\x07",
        ),
        (
            *b"\x12\x01\x00\x02\x00\x00\x00\x40\x27\x06\x01\x00\x00\x00\x01\x03\x0a\x01",
            b"\x09\x02\x22\x00\x01\x01\x07\xa0\x32\x09\x04\x00\x00\x01\x03\x00\x00\x00\x09\x21\
              \x01\x00\x00\x01\x22\x4a\x00\x07\x05\x81\x03\x08\x00\x04",
        ),
        (
            *b"\x12\x01\x00\x01\x00\x00\x00\x40\xf4\x46\x02\x00\x00\x00\x01\x02\x03\x01",
            b"\x09\x02\x71\x00\x02\x01\x04\xc0\x32\x09\x04\x00\x00\x00\x01\x01\x00\x04\x09\x24\
              \x01\x00\x01\x2b\x00\x01\x01\x0c\x24\x02\x01\x01\x01\x00\x02\x03\x00\x00\x00\x0d\
              \x24\x06\x02\x01\x02\x01\x00\x02\x00\x02\x00\x07\x09\x24\x03\x03\x01\x03\x00\x02\
              \x00\x09\x04\x01\x00\x00\x01\x02\x00\x00\x09\x04\x01\x01\x01\x01\x02\x00\x0a\x07\
              \x24\x01\x01\x00\x01\x00\x0b\x24\x02\x01\x02\x02\x10\x01\x80\xbb\x00\x09\x05\x01\
              \x0d\xc0\x00\x01\x00\x00\x07\x25\x01\x00\x00\x00\x00",
        ),
        (
            *b"\x12\x01\x10\x01\x09\x00\x00\x08\x09\x04\xaa\x55\x01\x01\x01\x02\x03\x01",
            b"\x09\x02\x19\x00\x01\x01\x00\xe0\x00\x09\x04\x00\x00\x01\x09\x00\x00\x00\x07\x05\
              \x81\x03\x02\x00\xff",
        ),
        (
            *b"\x12\x01\x00\x02\x00\x00\x00\x08\xf4\x46\x01\x00\x00\x00\x01\x02\x03\x01",
            b"\x09\x02\x20\x00\x01\x01\x04\xc0\x00\x09\x04\x00\x00\x02\x08\x06\x50\x00\x07\x05\
              \x81\x02\x40\x00\x00\x07\x05\x02\x02\x40\x00\x00",
        ),
        (
            *b"\x12\x01\x00\x02\x09\x00\x01\x40\xe3\x05\x08\x06\x70\x60\x00\x00\x00\x01",
            b"\x09\x02\x19\x00\x01\x01\x00\xe0\x32\x09\x04\x00\x00\x01\x09\x00\x00\x00\x07\x05\
              \x81\x03\x01\x00\x0c",
        ),
        (
            *b"\x12\x01\x01\x02\xe0\x01\x01\x40\x89\x04\x0a\xe1\x01\x00\x00\x00\x00\x01",
            b"\x09\x02\x47\x00\x02\x01\x00\xe0\x32\x09\x04\x00\x00\x03\xe0\x01\x01\x00\x07\x05\
              \x81\x03\x10\x00\x01\x07\x05\x82\x02\x40\x00\x00\x07\x05\x02\x02\x40\x00\x00\x09\
              \x04\x01\x00\x00\xe0\x01\x01\x00\x09\x04\x01\x01\x02\xe0\x01\x01\x00\x07\x05\x83\
              \x01\x09\x00\x01\x07\x05\x03\x01\x09\x00\x01",
        ),
        (
            *b"\x12\x01\x00\x02\x00\x00\x00\x40\xb0\x0d\xc3\xe5\x06\x00\x00\x00\x00\x01",
            b"\x09\x02\x22\x00\x02\x01\x00\x80\x32\x09\x04\x00\x00\x00\x01\x00\x20\x00\x09\x04\
              \x07\x00\x01\x03\x00\x00\x00\x07\x05\x87\x03\x10\x00\x04",
        ),
    ];
    all.map(|(device, bytes)| {
        let mut settings = [0; 128];
        copy(&mut settings, bytes);
        Usb { device, length: bytes.len() as u32, settings }
    })
}

/// A package as it would be downloaded, and what its file turned out to be.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Package {
    pub bytes: [u8; PACKAGE],
    pub file: File,
    pub digest: [u8; 32],
}

/// The first 24 are fine: 8 drivers in versions 1.0, 1.1 and 2.0. The rest are
/// the ones that must never be used.
pub const PACKAGES: usize = 30;
pub const GOOD: usize = 24;

pub const NAMES: [&[u8]; 8] = [
    b"nvme",
    b"crucial-nvme",
    b"usb-controller",
    b"marvell-10g",
    b"usb-input",
    b"usb-sound",
    b"sata",
    b"sound",
];

pub const MAKERS: [&[u8]; 2] = [b"chos project", b"Second Maker"];

pub fn key(maker: u8) -> KeyPair {
    KeyPair::from_seed(Seed::new([maker + 1; 32]))
}

/// Which of [`MAKERS`] made this driver.
pub fn maker_of(driver: usize) -> usize {
    (driver == 1 || driver == 3) as usize
}

/// What the file of a sample driver contains.
pub fn file_bytes(driver: usize, version: usize) -> [u8; 300] {
    let mut bytes = [(driver * 8 + version) as u8; 300];
    copy(&mut bytes, b"sample, not a driver");
    bytes
}

pub fn read_file(bytes: &[u8], name: &[u8]) -> File {
    let mut check = FileCheck::new();
    let mut at = 0;
    while at < bytes.len() {
        at += check.feed(&bytes[at..]);
    }
    check.finish(name)
}

pub fn describe(driver: usize, version: usize) -> Description {
    let pci = |kind, class, subclass, protocol| Match {
        kind,
        bus: 1,
        class,
        subclass,
        protocol,
        ..Match::default()
    };
    let model = |kind, vendor, device, sub_vendor, sub_device| Match {
        kind,
        bus: 1,
        vendor,
        device,
        sub_vendor,
        sub_device,
        ..Match::default()
    };
    let (entry, windows, interrupts, dma) = match driver {
        0 => (pci(Kind::Class, 1, 8, 2), 1, 2, 1 << 20),
        1 => (model(Kind::Board, 0xc0a9, 0x542b, 0xc0a9, 0x2b00), 1, 2, 1 << 20),
        2 => (pci(Kind::Class, 0x0c, 3, 0x30), 1, 1, 100_000),
        3 => (model(Kind::Model, 0x1d6a, 0x94c0, 0, 0), 0b10101, 8, 8 << 20),
        4 => (Match { bus: 2, ..pci(Kind::WideClass, 3, 0, 0) }, 0, 0, 0),
        5 => (Match { bus: 2, ..pci(Kind::WideClass, 1, 1, 0) }, 0, 0, 0),
        6 => (pci(Kind::Class, 1, 6, 1), 1 << 5, 1, 65_536),
        _ => (pci(Kind::WideClass, 4, 3, 0), 1, 1, 65_536),
    };
    let mut version = Version {
        used: 1,
        number: [[1, 0, 0, 0], [1, 1, 0, 0], [2, 0, 0, 0]][version],
        needs: Needs { windows, interrupts, dma },
        file_length: 300,
        file_sha256: crate::sha256::sha256(&file_bytes(driver, version)),
        matches_used: 1,
        ..Version::default()
    };
    version.matches[0] = entry;
    if driver == 4 || driver == 5 {
        // Keyboards and sound controls come in two subclasses each, 0 and 1.
        version.matches[1] = Match { subclass: 1 - entry.subclass, ..entry };
        version.matches_used = 2;
    }
    let mut out = Description { version, ..Description::default() };
    copy(&mut out.name, NAMES[driver]);
    copy(&mut out.maker, MAKERS[maker_of(driver)]);
    out
}

/// Signs a description the way a maker would.
pub fn sign(description: &Description, with: &KeyPair, file: File) -> Package {
    let text = description.write();
    let mut bytes = [0; PACKAGE];
    copy(&mut bytes, &text);
    copy(&mut bytes[DESCRIPTION..], &with.sk.sign(text, None)[..]);
    Package { bytes, file, digest: crate::sha256::sha256(&text) }
}

fn package(number: usize) -> Package {
    let file = |driver, version| read_file(&file_bytes(driver, version), b"");
    if number < GOOD {
        let (driver, version) = (number / 3, number % 3);
        let maker = key(maker_of(driver) as u8);
        return sign(&describe(driver, version), &maker, file(driver, version));
    }
    let mut description = describe(0, 2);
    description.version.number = [9, number as u16, 0, 0];
    let good = file(0, 2);
    match number - GOOD {
        // Signed by a stranger.
        0 => sign(&description, &key(7), good),
        // A damaged signature.
        1 => {
            let mut package = sign(&description, &key(0), good);
            package.bytes[DESCRIPTION + 5] ^= 1;
            package
        }
        // Asks for more than what was signed.
        2 => {
            let mut package = sign(&description, &key(0), good);
            package.bytes[13] = 8;
            let mut text = [0; DESCRIPTION];
            copy(&mut text, &package.bytes);
            package.digest = crate::sha256::sha256(&text);
            package
        }
        // Comes with another file.
        3 => sign(&description, &key(0), file(1, 1)),
        // Signed by one maker in the name of the other.
        4 => sign(&description, &key(1), good),
        // Properly signed, but the file is a Windows driver.
        _ => {
            let windows = read_file(b"MZ and the rest of a Windows driver", b"storage.sys");
            description.version.file_length = windows.length();
            description.version.file_sha256 = *windows.sha256();
            sign(&description, &key(0), windows)
        }
    }
}

/// Everything a test run needs. Made on the processor, also for GPU tests.
#[repr(C)]
pub struct Kit {
    pub setup: Setup,
    pub places: [u32; DEVICES],
    pub groups: [u32; DEVICES],
    pub answers: [Answers; DEVICES],
    pub usb: [Usb; USB],
    pub packages: [Package; PACKAGES],
    pub keys: [[u8; 32]; 2],
    pub makers: [[u8; NAME]; 2],
}

pub fn setup() -> Setup {
    let range = |start, length| Range::new(start, length).unwrap_or(Range::EMPTY);
    let mut setup = Setup { dma: range(0x10_0000_0000, 0x6000_0000), ..Setup::default() };
    setup.spaces[0] = range(0xa400_0000, 0x3c00_0000);
    setup.spaces[1] = range(0x90_0000_0000, 0x60_0000_0000);
    // Both memory windows of the card chos runs on.
    setup.kept[0] = range(0xd800_0000, 64 * M);
    setup.kept[1] = range(0xa0_0000_0000, 32 * M);
    setup
}

impl Kit {
    pub fn new() -> Kit {
        let mut makers = [[0; NAME]; 2];
        for i in 0..2 {
            copy(&mut makers[i], MAKERS[i]);
        }
        Kit {
            setup: setup(),
            places: core::array::from_fn(|i| PC[i].place),
            groups: core::array::from_fn(|i| PC[i].group),
            answers: core::array::from_fn(|i| answers(&PC[i])),
            usb: usb(),
            packages: core::array::from_fn(package),
            keys: [*key(0).pk, *key(1).pk],
            makers,
        }
    }

    pub fn protection(&self, device: usize) -> Protection {
        Protection::group(self.groups[device])
    }
}

impl Default for Kit {
    fn default() -> Self {
        Self::new()
    }
}
