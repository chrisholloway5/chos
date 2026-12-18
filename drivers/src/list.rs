//! The lists the Terminal shows. They only read, and write one line at a time.
//!
//! Start with a cursor of 0 and call [`line`] until it says there is no more.

use crate::device::{Bus, DEVICES, Device, NONE, Stage, Why};
use crate::state::{DRIVERS, Driver, Drivers};
use crate::text::{Line, trim};
use crate::words;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// PCI devices, like `lspci -nn`.
    Lspci,
    /// The same with the driver and any problem, like `lspci -k`.
    LspciDrivers,
    /// USB devices, like `lsusb`.
    Lsusb,
    /// Drivers and how many devices use them, like `lsmod`.
    Lsmod,
    /// Drivers with version, maker and state, like `driverquery`.
    Driverquery,
    /// Every device in full, like `pnputil /enum-devices`.
    Pnputil,
    /// Only the ones that don't work, like `pnputil /enum-devices /problem`.
    PnputilProblems,
}

/// Writes the next line and moves the cursor. False at the end.
pub fn line(state: &Drivers, list: List, cursor: &mut u64, out: &mut Line) -> bool {
    out.clear();
    match list {
        List::Lspci => lspci(state, false, cursor, out),
        List::LspciDrivers => lspci(state, true, cursor, out),
        List::Lsusb => lsusb(state, cursor, out),
        List::Lsmod | List::Driverquery => drivers(state, list, cursor, out),
        List::Pnputil => pnputil(state, false, cursor, out),
        List::PnputilProblems => pnputil(state, true, cursor, out),
    }
}

/// In order of place. The cursor is twice the next place, plus one for the second
/// line of a device. If that device left in between, its second line is skipped.
fn lspci(state: &Drivers, with_drivers: bool, cursor: &mut u64, out: &mut Line) -> bool {
    let from = *cursor / 2;
    let mut found = DEVICES;
    let mut i = 0;
    while i < DEVICES {
        let device = &state.devices[i];
        if device.is_pci()
            && device.present()
            && device.place as u64 >= from
            && (found == DEVICES || device.place < state.devices[found].place)
        {
            found = i;
        }
        i += 1;
    }
    if found == DEVICES {
        return false;
    }
    let device = &state.devices[found];
    let place = device.place as u64;
    if *cursor % 2 == 1 && place == from {
        out.add(b"        ");
        add_state(state, device, out);
        *cursor = (place + 1) * 2;
        return true;
    }
    if place >> 16 != 0 {
        out.hex(place >> 16, 4);
        out.push(b':');
    }
    add_place(place, out);
    out.push(b' ');
    let ids = &device.hardware.ids;
    out.add(words::kind(Bus::Pci, ids.class, ids.subclass, ids.protocol));
    out.add(b" [");
    out.hex((ids.class as u64) << 8 | ids.subclass as u64, 4);
    out.add(b"]: ");
    add_maker(device, out);
    out.push(b'[');
    add_model(device, out);
    out.add(b"] (rev ");
    out.hex(ids.revision as u64, 2);
    out.push(b')');
    *cursor = if with_drivers { place * 2 + 1 } else { (place + 1) * 2 };
    true
}

/// The bus is the row of the controller, and the device number is its own row.
fn lsusb(state: &Drivers, cursor: &mut u64, out: &mut Line) -> bool {
    let mut row = *cursor as usize;
    while row < DEVICES {
        let device = &state.devices[row];
        if device.bus as u32 == Bus::Usb as u32 && device.present() {
            let mut top = device;
            while top.parent != NONE && !top.is_pci() {
                top = &state.devices[top.parent as usize];
            }
            out.add(b"Bus ");
            out.hex((top.place >> 8 & 0xff) as u64, 2);
            out.push(b'.');
            out.number((top.place & 7) as u64, 1);
            out.add(b" Device ");
            out.number(row as u64, 3);
            out.add(b": ID ");
            add_model(device, out);
            out.push(b' ');
            add_maker(device, out);
            let ids = &device.hardware.ids;
            out.add(words::kind(Bus::Usb, ids.class, ids.subclass, ids.protocol));
            *cursor = row as u64 + 1;
            return true;
        }
        row += 1;
    }
    false
}

fn drivers(state: &Drivers, list: List, cursor: &mut u64, out: &mut Line) -> bool {
    let wide = matches!(list, List::Driverquery);
    if *cursor == 0 {
        *cursor = 1;
        out.add(if wide { b"Name" as &[u8] } else { b"Module" });
        out.column(24);
        out.add(if wide { b"Version" as &[u8] } else { b"Size" });
        out.column(36);
        out.add(if wide { b"Maker                State" as &[u8] } else { b"Used by" });
        return true;
    }
    let mut row = *cursor as usize - 1;
    while row < DRIVERS {
        let driver = &state.drivers[row];
        // Like `lsmod`, show only what is in use.
        let users = users(state, row);
        if driver.in_use() && (wide || users > 0) {
            out.add(driver.name());
            out.column(24);
            if wide {
                out.version(&driver.current.number);
                out.column(36);
                out.add(driver.maker());
                out.column(57);
                add_driver_state(state, driver, users, out);
            } else {
                out.number(driver.current.file_length, 1);
                out.column(36);
                out.number(users, 1);
            }
            *cursor = row as u64 + 2;
            return true;
        }
        row += 1;
    }
    false
}

fn users(state: &Drivers, driver: usize) -> u64 {
    let mut count = 0;
    let mut i = 0;
    while i < DEVICES {
        let device = &state.devices[i];
        if device.driver == driver as u32 && device.stage.has_started() {
            count += 1;
        }
        i += 1;
    }
    count
}

fn add_driver_state(state: &Drivers, driver: &Driver, users: u64, out: &mut Line) {
    let version = &driver.current;
    out.add(if driver.is_being_removed() {
        b"Being removed" as &[u8]
    } else if driver.is_off() {
        b"Off"
    } else if version.altered != 0 {
        b"File was changed"
    } else if !state.is_allowed(version) {
        b"Not allowed"
    } else if users > 0 {
        b"Running"
    } else {
        b"Not in use"
    });
    if let Some(number) = driver.went_back_from() {
        out.add(b", went back from ");
        out.version(&number);
    }
}

/// How many lines one device takes. The cursor is the row times this, plus the
/// line. Above that is the row's generation, so that the lines of a device that
/// left never continue with those of another.
const LINES: u64 = 8;

fn pnputil(state: &Drivers, problems: bool, cursor: &mut u64, out: &mut Line) -> bool {
    let mut row = (*cursor as u32 as u64 / LINES) as usize;
    let mut at = *cursor % LINES;
    if at > 0 && row < DEVICES && state.devices[row].generation as u64 != *cursor >> 32 {
        at = 0;
    }
    while row < DEVICES {
        let device = &state.devices[row];
        let working = matches!(device.stage, Stage::Running)
            || (device.stage as u32 == Stage::Resting as u32
                && device.why as u32 == Why::NotNeeded as u32);
        if device.in_use() && device.present() && !(problems && working) {
            break;
        }
        row += 1;
        at = 0;
    }
    if row == DEVICES {
        return false;
    }
    let device = &state.devices[row];
    let ids = &device.hardware.ids;
    let mut label = |text: &[u8]| {
        out.add(text);
        out.column(20);
    };
    match at {
        0 => {
            label(b"Instance ID:");
            add_instance(device, out);
        }
        1 => {
            label(b"Description:");
            out.add(words::kind(device.bus, ids.class, ids.subclass, ids.protocol));
        }
        2 => {
            label(b"Maker:");
            let name = words::maker(device.bus, ids.vendor);
            out.add(if name.is_empty() { b"Not known by name" } else { name });
        }
        3 => {
            label(b"Status:");
            out.add(words::status(device));
        }
        4 => {
            label(b"Driver:");
            add_state(state, device, out);
        }
        5 => {
            label(b"Protection:");
            add_protection(state, row, out);
        }
        _ => {} // An empty line between two devices.
    }
    let next = if at >= 6 { (row as u64 + 1) * LINES } else { row as u64 * LINES + at + 1 };
    *cursor = (device.generation as u64) << 32 | next;
    true
}

/// The name of the driver, or the reason why there is none.
fn add_state(state: &Drivers, device: &Device, out: &mut Line) {
    if device.driver == NONE || device.stage as u32 == Stage::Resting as u32 {
        out.add(words::explain(device.why));
        return;
    }
    let driver = &state.drivers[device.driver as usize];
    out.add(driver.name());
    out.push(b' ');
    out.version(&device.version);
    out.add(b" (");
    out.add(words::status(device));
    out.push(b')');
}

fn add_protection(state: &Drivers, row: usize, out: &mut Line) {
    let device = &state.devices[row];
    match device.bus {
        Bus::Usb | Bus::UsbPart => {
            return out.add(b"Reaches memory only through its controller");
        }
        Bus::Fixed => return out.add(b"Not limited: it may be able to reach all memory"),
        _ => {}
    }
    if device.protection.is_none() {
        return out.add(b"NONE: this device could read and change all memory");
    }
    let mut others = 0;
    let mut i = 0;
    while i < DEVICES {
        let other = &state.devices[i];
        if i != row
            && other.present()
            && !other.is_bridge()
            && other.protection.is_shared_with(device.protection)
        {
            others += 1;
        }
        i += 1;
    }
    if others == 0 {
        out.add(b"Reaches only its driver's memory");
    } else {
        out.add(b"Shared: not kept apart from ");
        out.number(others, 1);
        out.add(if others == 1 { b" other device" as &[u8] } else { b" other devices" });
    }
}

fn add_place(place: u64, out: &mut Line) {
    out.hex(place >> 8 & 0xff, 2);
    out.push(b':');
    out.hex(place >> 3 & 31, 2);
    out.push(b'.');
    out.hex(place & 7, 1);
}

fn add_maker(device: &Device, out: &mut Line) {
    let name = words::maker(device.bus, device.hardware.ids.vendor);
    if !name.is_empty() {
        out.add(name);
        out.push(b' ');
    }
}

fn add_model(device: &Device, out: &mut Line) {
    out.hex(device.hardware.ids.vendor as u64, 4);
    out.push(b':');
    out.hex(device.hardware.ids.device as u64, 4);
}

/// The way Windows names a device, so that it can be looked up.
fn add_instance(device: &Device, out: &mut Line) {
    let ids = &device.hardware.ids;
    match device.bus {
        Bus::Fixed => {
            out.add(b"ACPI\\");
            let name = ids.fixed_name();
            // The firmware's name could hold anything, so show plain letters only.
            let letters = trim(&name);
            let mut i = 0;
            while i < letters.len() {
                let letter = letters[i];
                out.push(if letter.is_ascii_alphanumeric() { letter } else { b'?' });
                i += 1;
            }
            out.push(b'\\');
            out.number(device.place as u64, 1);
        }
        Bus::Pci => {
            out.add(b"PCI\\VEN_");
            out.hex_big(ids.vendor as u64, 4);
            out.add(b"&DEV_");
            out.hex_big(ids.device as u64, 4);
            out.add(b"&SUBSYS_");
            out.hex_big(ids.sub_device as u64, 4);
            out.hex_big(ids.sub_vendor as u64, 4);
            out.add(b"&REV_");
            out.hex_big(ids.revision as u64, 2);
            out.add(b" at ");
            add_place(device.place as u64, out);
        }
        _ => {
            out.add(b"USB\\VID_");
            out.hex_big(ids.vendor as u64, 4);
            out.add(b"&PID_");
            out.hex_big(ids.device as u64, 4);
            if device.bus as u32 == Bus::UsbPart as u32 {
                out.add(b"&MI_");
                out.hex_big(ids.part as u64, 2);
            }
        }
    }
}
