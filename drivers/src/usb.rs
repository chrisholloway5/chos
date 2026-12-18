//! Reads the descriptors a USB device sends about itself. All of it may be a lie.

use crate::device::Ids;
use crate::text::u16_at;

/// The most separate parts ("interfaces") one device may have.
pub const PARTS: usize = 16;
/// The longest description we look at.
pub const LONGEST: usize = 2048;

/// One function of a device, such as the microphone of a headset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Part {
    pub number: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    /// The data pipes it uses, as bits: into the PC, and out of it.
    pub pipes_in: u16,
    pub pipes_out: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Parts {
    pub count: u32,
    pub items: [Part; PARTS],
}

/// Reads the 18 byte device descriptor. False if it makes no sense.
#[must_use]
pub fn read_device(bytes: &[u8], ids: &mut Ids) -> bool {
    if bytes.len() != 18 {
        return false;
    }
    ids.class = bytes[4];
    ids.subclass = bytes[5];
    ids.protocol = bytes[6];
    ids.vendor = u16_at(bytes, 8);
    ids.device = u16_at(bytes, 10);
    ids.revision = u16_at(bytes, 12);
    bytes[0] == 18 && bytes[1] == 1 && bytes[17] > 0
}

/// Reads a configuration descriptor and everything behind it.
///
/// Stricter than Windows and Linux: each pipe may belong to one part only,
/// because the parts get different drivers that must not disturb each other.
#[must_use]
pub fn read_parts(bytes: &[u8], parts: &mut Parts) -> bool {
    parts.count = 0;
    if bytes.len() < 9 || bytes.len() > LONGEST || bytes[0] != 9 || bytes[1] != 2 {
        return false;
    }
    if u16_at(bytes, 2) as usize != bytes.len() {
        return false;
    }
    let promised = bytes[4];
    let mut at = 9;
    let mut current = PARTS; // No part yet.
    while at < bytes.len() {
        let left = bytes.len() - at;
        let length = bytes[at] as usize;
        if length < 2 || length > left {
            return false;
        }
        match bytes[at + 1] {
            4 => {
                if length < 9 {
                    return false;
                }
                let mut found = 0;
                while found < parts.count as usize && parts.items[found].number != bytes[at + 2] {
                    found += 1;
                }
                let is_new = found == parts.count as usize;
                // The first mention is setting 0. Later ones are other settings.
                if is_new != (bytes[at + 3] == 0) || found == PARTS {
                    return false;
                }
                if is_new {
                    parts.items[found] = Part {
                        number: bytes[at + 2],
                        class: bytes[at + 5],
                        subclass: bytes[at + 6],
                        protocol: bytes[at + 7],
                        pipes_in: 0,
                        pipes_out: 0,
                    };
                    parts.count += 1;
                }
                current = found;
            }
            5 => {
                if length < 7 || current == PARTS {
                    return false;
                }
                let pipe = bytes[at + 2];
                // Pipe 0 is the control pipe, which every device has anyway.
                if pipe & 15 == 0 || pipe & 0x70 != 0 {
                    return false;
                }
                let bit = 1 << (pipe & 15);
                let into = pipe & 0x80 != 0;
                let mut i = 0;
                while i < parts.count as usize {
                    let part = &parts.items[i];
                    let used = if into { part.pipes_in } else { part.pipes_out };
                    if i != current && used & bit != 0 {
                        return false;
                    }
                    i += 1;
                }
                let part = &mut parts.items[current];
                if into {
                    part.pipes_in |= bit;
                } else {
                    part.pipes_out |= bit;
                }
            }
            _ => {}
        }
        at += length;
    }
    parts.count > 0 && parts.count == promised as u32
}
