//! Plain words for what devices are and what is wrong with them.

use crate::device::{Bus, Device, Stage, Why};

/// What kind of device this is. The numbers are from the PCI and USB standards.
pub fn kind(bus: Bus, class: u8, subclass: u8, protocol: u8) -> &'static [u8] {
    match bus {
        Bus::Usb | Bus::UsbPart => usb(bus, class, subclass, protocol),
        _ => pci(class, subclass, protocol),
    }
}

fn pci(class: u8, subclass: u8, protocol: u8) -> &'static [u8] {
    match (class, subclass, protocol) {
        (0x01, 0x06, _) => b"SATA drive controller",
        (0x01, 0x08, 0x02) => b"NVMe drive",
        (0x01, _, _) => b"Drive controller",
        (0x02, 0x00, _) => b"Wired network card",
        // Wi-Fi cards call themselves "other network".
        (0x02, _, _) => b"Network card, probably Wi-Fi",
        (0x03, _, _) => b"Graphics",
        (0x04, 0x01 | 0x03, _) => b"Sound",
        (0x04, _, _) => b"Video or sound",
        (0x05, _, _) => b"Memory",
        (0x06, 0x00, _) => b"Part of the processor",
        (0x06, 0x01, _) => b"Bridge to older parts",
        (0x06, 0x04, _) => b"PCI bridge",
        (0x06, _, _) => b"Bridge",
        (0x07, _, _) => b"Serial port or modem",
        (0x08, _, _) => b"Basic part of the board",
        (0x09, _, _) => b"Keyboard, mouse or pen",
        (0x0c, 0x03, 0x30) => b"USB controller",
        (0x0c, 0x03, 0x40) => b"USB4 controller",
        (0x0c, 0x03, _) => b"Older USB controller",
        (0x0c, 0x05, _) => b"Board sensors (SMBus)",
        (0x0d, _, _) => b"Wireless",
        (0x10, _, _) => b"Encryption",
        (0x12, _, _) => b"AI processor",
        _ => b"Unknown device",
    }
}

fn usb(bus: Bus, class: u8, subclass: u8, protocol: u8) -> &'static [u8] {
    match (class, subclass, protocol) {
        (0x00 | 0xef, _, _) if bus as u32 == Bus::Usb as u32 => b"USB device",
        (0x01, _, _) => b"Sound",
        (0x02 | 0x0a, _, _) => b"Network or modem",
        (0x03, 0x01, 0x01) => b"Keyboard",
        (0x03, 0x01, 0x02) => b"Mouse",
        (0x03, _, _) => b"Keyboard, mouse or other controls",
        (0x06, _, _) => b"Camera or phone photos",
        (0x07, _, _) => b"Printer",
        (0x08, _, _) => b"USB drive",
        (0x09, _, _) => b"USB hub",
        (0x0b, _, _) => b"Smart card reader",
        (0x0e, _, _) => b"Webcam",
        (0xe0, 0x01, _) => b"Bluetooth",
        (0xe0, _, _) => b"Wireless",
        (0xff, _, _) => b"Special device, only its maker says what it is",
        _ => b"Unknown USB device",
    }
}

/// The makers of the parts in this PC, and a few common ones. Empty if unknown:
/// the number is always shown as well.
pub fn maker(bus: Bus, vendor: u16) -> &'static [u8] {
    match bus {
        Bus::Pci => match vendor {
            0x1002 | 0x1022 => b"AMD",
            0x10de => b"NVIDIA",
            0x10ec => b"Realtek",
            0x1414 => b"Microsoft",
            0x144d => b"Samsung",
            0x15b7 => b"SanDisk",
            0x17cb => b"Qualcomm",
            0x1af4 => b"Virtual (virtio)",
            0x1b21 => b"ASMedia",
            0x1b36 => b"Virtual (QEMU)",
            0x1d6a => b"Marvell (Aquantia)",
            0x8086 => b"Intel",
            0xc0a9 => b"Micron (Crucial)",
            _ => b"",
        },
        Bus::Usb | Bus::UsbPart => match vendor {
            0x0489 => b"Foxconn",
            0x046d => b"Logitech",
            0x05e3 => b"Genesys Logic",
            0x0627 => b"Virtual (QEMU)",
            0x0b05 => b"ASUS",
            0x0bda => b"Realtek",
            0x0db0 => b"MSI",
            0x174c => b"ASMedia",
            _ => b"",
        },
        _ => b"",
    }
}

/// One or two words for the state of a device.
pub fn status(device: &Device) -> &'static [u8] {
    match device.stage {
        Stage::Running => b"Working",
        Stage::Resting => match device.why {
            Why::Nothing => b"Waiting",
            Why::NotNeeded => b"OK",
            Why::NoDriver => b"No driver",
            Why::Off => b"Off",
            _ => b"Problem",
        },
        Stage::MustLoad
        | Stage::Loading
        | Stage::MustStart
        | Stage::Starting
        | Stage::GettingReady => b"Starting",
        _ => b"Stopping",
    }
}

/// What is going on, in one sentence.
pub fn explain(why: Why) -> &'static [u8] {
    match why {
        Why::Nothing => b"chos is choosing a driver for it.",
        Why::NotNeeded => b"Needs no driver of its own.",
        Why::NoDriver => b"No installed driver fits this device.",
        Why::Off => b"You turned this device off.",
        Why::Damaged => b"What it says about itself makes no sense, so chos leaves it alone.",
        Why::OwnedByChos => b"chos itself runs on this. No driver may have it.",
        Why::TiedToChos => b"It can't be kept apart from the card chos runs on.",
        Why::OutOfPlace => b"It claims memory that doesn't lead to it.",
        Why::Overlap => b"It claims memory that belongs to another device.",
        Why::Unprotected => b"It could reach all memory. You can allow that for this device.",
        Why::DriverOff => b"You turned its driver off.",
        Why::NotApproved => b"You haven't approved its driver.",
        Why::KeyWithdrawn => b"Its driver's maker is no longer trusted.",
        Why::Altered => b"Its driver's file was changed. Install the driver again.",
        Why::Lacking => b"Its driver asks for more than this device can be given.",
        Why::GaveUp => b"Its driver kept failing.",
    }
}
