//! Reads the first 256 bytes of a PCI device's settings ("configuration space").
//!
//! The device writes these itself, so every field may be a lie. Anything that
//! makes no sense means the device gets no driver.

use crate::device::{Bridge, Hardware};
use crate::range::Range;
use crate::text::{u16_at, u32_at};

/// The whole list of extra features fits in this, one entry every 4 bytes.
pub const CONFIG: usize = 256;

/// What the helper read from one device.
#[repr(C)]
pub struct Answers {
    pub config: [u8; CONFIG],
    /// What each address register read back after writing all ones to it. That is
    /// how PCI tells the size of a memory window.
    pub sizes: [u32; 6],
}

/// Fills in what the device says about itself. False if it makes no sense; the
/// ids are filled in even then, so that the device can still be listed.
#[must_use]
pub fn read(answers: &Answers, out: &mut Hardware) -> bool {
    let config = &answers.config;
    out.ids.vendor = u16_at(config, 0x00);
    out.ids.device = u16_at(config, 0x02);
    out.ids.revision = config[0x08] as u16;
    out.ids.protocol = config[0x09];
    out.ids.subclass = config[0x0a];
    out.ids.class = config[0x0b];

    let registers = match config[0x0e] & 0x7f {
        0 => {
            out.ids.sub_vendor = u16_at(config, 0x2c);
            out.ids.sub_device = u16_at(config, 0x2e);
            6
        }
        // Only a bridge may look like one. Otherwise it could also get a driver.
        1 if out.ids.class == 6 => {
            out.bridge = read_bridge(config);
            2
        }
        _ => return false,
    };
    read_windows(answers, registers, out) && read_features(config, out)
}

/// Finds the memory windows. Old-style ports are skipped: chos does not hand
/// those out.
fn read_windows(answers: &Answers, registers: usize, out: &mut Hardware) -> bool {
    let mut i = 0;
    while i < registers {
        let (value, size) = (u32_at(&answers.config, 0x10 + i * 4), answers.sizes[i]);
        if size == 0 || value & 1 == 1 {
            i += 1;
            continue;
        }
        // The low four bits say what kind of window this is, and never change.
        if (value ^ size) & 15 != 0 {
            return false;
        }
        let (mut start, mut mask) = ((value & !15) as u64, (size & !15) as u64);
        let wide = match value >> 1 & 3 {
            0 => false,
            2 => true,
            _ => return false,
        };
        if wide {
            if i + 1 == registers {
                return false;
            }
            start |= (u32_at(&answers.config, 0x14 + i * 4) as u64) << 32;
            mask |= (answers.sizes[i + 1] as u64) << 32;
        } else {
            mask |= 0xffff_ffff << 32;
        }
        // A real size is a power of two, and the window starts at a multiple of it.
        let length = (!mask).wrapping_add(1);
        if !length.is_power_of_two() || start & (length - 1) != 0 {
            return false;
        }
        // At 0 it has not been given a place yet, so there is nothing to hand out.
        if start != 0 {
            let Some(window) = Range::new(start, length) else { return false };
            let mut other = 0;
            while other < i {
                if out.windows[other].shares_page(window) {
                    return false;
                }
                other += 1;
            }
            out.windows[i] = window;
        }
        i += if wide { 2 } else { 1 };
    }
    true
}

fn read_bridge(config: &[u8; CONFIG]) -> Bridge {
    let window = |base: u64, limit: u64| {
        // A bridge closes a window by putting its end before its start.
        if base == 0 || limit < base {
            return Range::EMPTY;
        }
        match Range::new(base, limit - base + 1) {
            Some(range) => range,
            None => Range::EMPTY,
        }
    };
    let part = |at: usize| ((u16_at(config, at) & 0xfff0) as u64) << 16;
    let (mut base, mut limit) = (part(0x24), part(0x26) | 0xf_ffff);
    if config[0x24] & 15 == 1 {
        base |= (u32_at(config, 0x28) as u64) << 32;
        limit |= (u32_at(config, 0x2c) as u64) << 32;
    }
    Bridge {
        first_bus: config[0x19],
        last_bus: config[0x1a],
        memory: [window(part(0x20), part(0x22) | 0xf_ffff), window(base, limit)],
    }
}

const MESSAGES: u8 = 0x05;
const MESSAGES_X: u8 = 0x11;

/// Walks the list of extra features for the number of interrupts. Each entry
/// points to the next, so a hostile device could send us round in circles.
fn read_features(config: &[u8; CONFIG], out: &mut Hardware) -> bool {
    if config[0x06] & 0x10 == 0 {
        return true; // There is no list.
    }
    let mut seen = 0u64;
    let mut at = (config[0x34] & !3) as usize;
    while at != 0 {
        if at < 0x40 || seen >> (at / 4) & 1 == 1 {
            return false;
        }
        seen |= 1 << (at / 4);
        let count = match config[at] {
            MESSAGES => 1 << (config[at + 2] >> 1 & 7),
            MESSAGES_X => (u16_at(config, at + 2) & 0x7ff) + 1,
            _ => 0,
        };
        if config[at] == MESSAGES && count > 32 {
            return false;
        }
        if count > out.interrupts {
            out.interrupts = count;
        }
        at = (config[at + 1] & !3) as usize;
    }
    true
}
