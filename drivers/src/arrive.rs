//! Devices that come and go.

use crate::Refusal;
use crate::device::{Bus, DEPTH, DEVICES, Hardware, Ids, NONE, Protection, Stage, Why};
use crate::pci::{self, Answers};
use crate::range::Range;
use crate::run::Run;
use crate::state::{DeviceId, Drivers, KEPT, SPACES};
use crate::text::u16_at;
use crate::usb::{self, Parts};

/// Where a PCI device sits: segment, bus, device and function.
pub const fn pci_place(segment: u16, bus: u8, device: u8, function: u8) -> u32 {
    (segment as u32) << 16 | (bus as u32) << 8 | ((device & 31) as u32) << 3 | (function & 7) as u32
}

impl Drivers {
    /// The helper found a PCI device. Report bridges before what is behind them.
    ///
    /// A device that makes no sense is still listed, but never gets a driver.
    pub fn pci_arrived(
        &mut self,
        place: u32,
        answers: &Answers,
        protection: Protection,
        now: u64,
    ) -> Result<DeviceId, Refusal> {
        self.tick(now);
        let vendor = u16_at(&answers.config, 0);
        if vendor == 0xffff || vendor == 0 {
            return Err(Refusal::NothingThere);
        }
        let bus = (place >> 8) as u8;
        let parent = if bus == 0 { NONE } else { self.bridge_to(place >> 16, bus)? };
        let row = self.new_row(Bus::Pci, place, parent)?;
        self.devices[row].protection = protection;
        let good = pci::read(answers, &mut self.devices[row].hardware) && self.good_bridge(row);
        let found = self.check_place(row);
        if found as u32 == Why::OwnedByChos as u32 {
            // Even if it makes no sense otherwise. Devices tied to it must lose
            // their drivers.
            self.devices[row].blocked = found;
            self.review_all();
        } else if good {
            self.devices[row].blocked = found;
        } else {
            self.refuse_device(row);
        }
        Ok(self.id(row))
    }

    /// The firmware listed a device that is built into the board. `name` is its
    /// ACPI name, and `class` says what it is in PCI terms.
    pub fn fixed_arrived(
        &mut self,
        name: &[u8; 8],
        class: [u8; 2],
        windows: &[Range; 2],
        interrupts: u16,
        now: u64,
    ) -> Result<DeviceId, Refusal> {
        self.tick(now);
        // Two with the same name are told apart by their place in the list.
        let mut place = 0;
        let mut i = 0;
        while i < DEVICES {
            let device = &self.devices[i];
            if device.bus as u32 == Bus::Fixed as u32 && device.place >= place {
                place = device.place + 1;
            }
            i += 1;
        }
        let row = self.new_row(Bus::Fixed, place, NONE)?;
        let hardware = &mut self.devices[row].hardware;
        hardware.ids = Ids {
            vendor: u16_at(name, 0),
            device: u16_at(name, 2),
            sub_vendor: u16_at(name, 4),
            sub_device: u16_at(name, 6),
            class: class[0],
            subclass: class[1],
            ..Ids::default()
        };
        hardware.windows[0] = windows[0];
        hardware.windows[1] = windows[1];
        hardware.interrupts = interrupts;
        if windows[0].shares_page(windows[1]) {
            self.refuse_device(row);
        } else {
            self.devices[row].blocked = self.check_place(row);
        }
        Ok(self.id(row))
    }

    /// The driver of a USB controller found a device. `by` is that driver's own
    /// run: it can only speak for what is plugged into its own controller.
    /// `parent` is the controller itself or a hub.
    pub fn usb_arrived(
        &mut self,
        by: Run,
        parent: DeviceId,
        port: u8,
        device: &[u8],
        settings: &[u8],
        now: u64,
    ) -> Result<DeviceId, Refusal> {
        self.tick(now);
        let parent_row = self.row(parent)?;
        self.check_usb_source(by, parent_row)?;
        let above = &self.devices[parent_row];
        let is_hub = above.bus as u32 == Bus::Usb as u32
            && above.hardware.ids.class == 9
            && !above.is_blocked();
        if parent_row != by.device as usize && !is_hub {
            return Err(Refusal::NoPath);
        }
        let mut parts = Parts::default();
        let mut ids = Ids::default();
        let good = usb::read_device(device, &mut ids) && usb::read_parts(settings, &mut parts);
        // Make sure all of it fits first, so that a device is never half listed.
        let wanted = if good { 1 + parts.count } else { 1 };
        if self.free_rows() < wanted {
            return Err(Refusal::Full);
        }
        if above.depth + 2 >= DEPTH {
            return Err(Refusal::TooDeep);
        }
        let whole = self.new_row(Bus::Usb, port as u32, parent_row as u32)?;
        self.devices[whole].hardware.ids = ids;
        if !good {
            self.refuse_device(whole);
            return Ok(self.id(whole));
        }
        let mut i = 0;
        while i < parts.count as usize {
            let part = parts.items[i];
            let row = self.new_row(Bus::UsbPart, part.number as u32, whole as u32)?;
            let hardware = &mut self.devices[row].hardware;
            hardware.ids = Ids {
                class: part.class,
                subclass: part.subclass,
                protocol: part.protocol,
                part: part.number,
                ..ids
            };
            hardware.pipes_in = part.pipes_in;
            hardware.pipes_out = part.pipes_out;
            i += 1;
        }
        Ok(self.id(whole))
    }

    /// A PCI or fixed device is gone, with everything behind it.
    pub fn device_gone(&mut self, id: DeviceId, now: u64) -> Result<(), Refusal> {
        self.tick(now);
        let row = self.row(id)?;
        let bus = self.devices[row].bus as u32;
        if bus == Bus::Usb as u32 || bus == Bus::UsbPart as u32 {
            return Err(Refusal::NotAllowed); // Use `usb_gone`.
        }
        self.drop_below(row, true);
        Ok(())
    }

    /// A USB device was unplugged, with everything behind it.
    pub fn usb_gone(&mut self, by: Run, id: DeviceId, now: u64) -> Result<(), Refusal> {
        self.tick(now);
        let row = self.row(id)?;
        if self.devices[row].bus as u32 != Bus::Usb as u32 {
            return Err(Refusal::NotAllowed);
        }
        self.check_usb_source(by, row)?;
        self.drop_below(row, true);
        Ok(())
    }

    /// Checks that `by` is the working driver of the USB controller above `row`.
    fn check_usb_source(&self, by: Run, row: usize) -> Result<(), Refusal> {
        let source = self.run_row(by)?;
        let device = &self.devices[source];
        if device.stage as u32 != Stage::Running as u32 {
            return Err(Refusal::WrongTime);
        }
        if !device.is_usb_controller() || !self.is_below(row, source) {
            return Err(Refusal::NotAllowed);
        }
        Ok(())
    }

    /// True if `row` is `top`, or hangs somewhere below it.
    fn is_below(&self, row: usize, top: usize) -> bool {
        let mut at = row;
        let mut steps = 0;
        while steps < DEPTH {
            if at == top {
                return true;
            }
            let parent = self.devices[at].parent;
            if parent == NONE {
                return false;
            }
            at = parent as usize;
            steps += 1;
        }
        false
    }

    /// Marks everything below `top` as gone, and `top` as well if `with_top`.
    pub(crate) fn drop_below(&mut self, top: usize, with_top: bool) {
        let mut gone = [false; DEVICES];
        let mut i = 0;
        while i < DEVICES {
            gone[i] = self.devices[i].in_use()
                && self.devices[i].present != 0
                && (i != top || with_top)
                && self.is_below(i, top);
            i += 1;
        }
        i = 0;
        while i < DEVICES {
            if gone[i] {
                let device = &mut self.devices[i];
                device.present = 0;
                // Its parent's row may soon belong to something else.
                device.parent = NONE;
                if device.stage.is_out() {
                    if !device.stage.is_ending() {
                        device.stage = Stage::MustKill;
                    }
                } else {
                    self.clear(i);
                }
            }
            i += 1;
        }
        self.review_all();
    }

    /// The bridge that leads to this bus.
    fn bridge_to(&self, segment: u32, bus: u8) -> Result<u32, Refusal> {
        let mut i = 0;
        while i < DEVICES {
            let device = &self.devices[i];
            if device.is_pci()
                && device.present != 0
                && !device.is_blocked()
                && device.place >> 16 == segment
                && device.hardware.bridge.first_bus == bus
            {
                return Ok(i as u32);
            }
            i += 1;
        }
        Err(Refusal::NoPath)
    }

    /// A bridge may only lead to buses and addresses that its own bridge leads to,
    /// and to no bus that a neighbour already claims.
    fn good_bridge(&self, row: usize) -> bool {
        let device = &self.devices[row];
        let bridge = &device.hardware.bridge;
        if bridge.first_bus == 0 {
            return true; // Not a bridge, or one that leads nowhere yet.
        }
        let own_bus = (device.place >> 8) as u8;
        if bridge.first_bus <= own_bus || bridge.last_bus < bridge.first_bus {
            return false;
        }
        let mut i = 0;
        while i < 2 {
            if !bridge.memory[i].is_empty() && !self.leads_to(device.parent, bridge.memory[i]) {
                return false;
            }
            i += 1;
        }
        if device.parent != NONE {
            let above = &self.devices[device.parent as usize].hardware.bridge;
            if bridge.last_bus > above.last_bus {
                return false;
            }
        }
        i = 0;
        while i < DEVICES {
            let other = &self.devices[i];
            if i != row
                && other.is_pci()
                && other.present != 0
                && !other.is_blocked()
                && other.parent == device.parent
                && other.place >> 16 == device.place >> 16
                && other.hardware.bridge.first_bus != 0
                && other.hardware.bridge.first_bus <= bridge.last_bus
                && bridge.first_bus <= other.hardware.bridge.last_bus
            {
                return false;
            }
            i += 1;
        }
        true
    }

    /// Whether addresses in `range` reach what is behind `parent`.
    fn leads_to(&self, parent: u32, range: Range) -> bool {
        if parent != NONE {
            let memory = &self.devices[parent as usize].hardware.bridge.memory;
            return memory[0].contains(range) || memory[1].contains(range);
        }
        let mut i = 0;
        while i < SPACES {
            if self.setup.spaces[i].contains(range) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Checks the memory a device claims. **Of two devices that claim the same
    /// memory, the one that was there first keeps it.** So the windows of all
    /// devices that are not blocked never overlap, and neither do their drivers'.
    pub(crate) fn check_place(&self, row: usize) -> Why {
        let device = &self.devices[row];
        let mut found = Why::Nothing;
        let mut w = 0;
        while w < 6 {
            let window = device.hardware.windows[w];
            w += 1;
            if window.is_empty() {
                continue;
            }
            // First, so that a device elsewhere can't pass for chos's own card and
            // take the drivers away from everything in its protection group.
            if !self.leads_to(device.parent, window) {
                found = Why::OutOfPlace;
                continue;
            }
            let mut i = 0;
            while i < KEPT {
                if self.setup.kept[i].shares_page(window) {
                    return Why::OwnedByChos;
                }
                i += 1;
            }
            i = 0;
            while i < DEVICES {
                let other = &self.devices[i];
                // Also counts devices that were unplugged but whose driver runs.
                if i != row && other.in_use() && !other.is_blocked() {
                    let mut o = 0;
                    while o < 6 {
                        if other.hardware.windows[o].shares_page(window) {
                            found = Why::Overlap;
                        }
                        o += 1;
                    }
                }
                i += 1;
            }
        }
        found
    }

    fn refuse_device(&mut self, row: usize) {
        let device = &mut self.devices[row];
        device.blocked = Why::Damaged;
        device.hardware = Hardware { ids: device.hardware.ids, ..Hardware::default() };
    }

    fn free_rows(&self) -> u32 {
        let mut count = 0;
        let mut i = 0;
        while i < DEVICES {
            count += self.is_free(i) as u32;
            i += 1;
        }
        count
    }

    /// A row whose numbers have run out is never used again.
    fn is_free(&self, row: usize) -> bool {
        !self.devices[row].in_use() && self.devices[row].generation != u32::MAX
    }

    fn new_row(&mut self, bus: Bus, place: u32, parent: u32) -> Result<usize, Refusal> {
        if self.is_set_up == 0 {
            return Err(Refusal::NotSetUp);
        }
        let depth = if parent == NONE { 0 } else { self.devices[parent as usize].depth + 1 };
        if depth >= DEPTH {
            return Err(Refusal::TooDeep);
        }
        let mut free = DEVICES;
        let mut i = DEVICES;
        while i > 0 {
            i -= 1;
            let device = &self.devices[i];
            if self.is_free(i) {
                free = i;
            } else if device.present != 0
                && device.bus as u32 == bus as u32
                && device.place == place
                && (device.is_pci() || device.parent == parent)
            {
                return Err(Refusal::PlaceTaken);
            }
        }
        if free == DEVICES {
            return Err(Refusal::Full);
        }
        let device = &mut self.devices[free];
        device.bus = bus;
        device.place = place;
        device.parent = parent;
        device.depth = depth;
        device.present = 1;
        device.driver = NONE;
        device.review = 1;
        Ok(free)
    }
}
