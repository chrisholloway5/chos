//! Everything the engine remembers, and the requests of the owner.

use crate::Refusal;
use crate::device::{DEVICES, Device, NONE, Stage};
use crate::package::{NAME, Version};
use crate::range::{PAGE, Range};
use crate::text::{same, trim};

pub const DRIVERS: usize = 32;
pub const KEYS: usize = 8;
pub const APPROVALS: usize = 64;
pub const SPACES: usize = 4;
pub const KEPT: usize = 16;

/// The facts about this PC that everything else is checked against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Setup {
    /// Where devices show their memory. Ordinary memory must not be in here.
    pub spaces: [Range; SPACES],
    /// Never given to any driver: the kernel, and all of the card chos runs on,
    /// with its firmware. There must be at least one.
    pub kept: [Range; KEPT],
    /// Ordinary memory set aside for drivers to share with their devices.
    pub dma: Range,
}

/// Someone whose drivers the owner trusts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Key {
    /// 0 if the row is free, 1 if trusted, 2 if withdrawn.
    pub(crate) state: u32,
    pub(crate) public: [u8; 32],
    pub(crate) owner: [u8; NAME],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Driver {
    pub(crate) used: u32,
    pub(crate) off: u32,
    pub(crate) removing: u32,
    /// Counts up, so that of two equal matches the one installed first wins.
    pub(crate) order: u32,
    pub(crate) name: [u8; NAME],
    pub(crate) maker: [u8; NAME],
    pub(crate) current: Version,
    /// The one to go back to.
    pub(crate) previous: Version,
    /// The version that was rolled back because it kept failing. All zeros if none.
    pub(crate) bad: [u8; 32],
    pub(crate) bad_number: [u16; 4],
    pub(crate) went_back: u32,
}

impl Driver {
    pub fn in_use(&self) -> bool {
        self.used != 0
    }
    pub fn is_off(&self) -> bool {
        self.off != 0
    }
    pub fn is_being_removed(&self) -> bool {
        self.removing != 0
    }
    pub fn name(&self) -> &[u8] {
        trim(&self.name)
    }
    pub fn maker(&self) -> &[u8] {
        trim(&self.maker)
    }
    pub fn current(&self) -> &Version {
        &self.current
    }
    pub fn previous(&self) -> Option<&Version> {
        if self.previous.used != 0 { Some(&self.previous) } else { None }
    }
    /// The number of the version that was dropped because it kept failing.
    pub fn went_back_from(&self) -> Option<[u16; 4]> {
        if self.went_back != 0 { Some(self.bad_number) } else { None }
    }
}

/// Names one device. Stops working once the device is gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct DeviceId {
    pub row: u32,
    pub generation: u32,
}

/// The whole engine. All zero bytes is a valid empty start.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Drivers {
    /// Milliseconds since the PC started. Never goes back.
    pub(crate) now: u64,
    /// The number of the last driver run.
    pub(crate) runs: u64,
    /// Where `poll` looks next.
    pub(crate) cursor: u32,
    pub(crate) installs: u32,
    pub(crate) is_set_up: u32,
    pub(crate) approvals: u32,
    pub(crate) setup: Setup,
    pub(crate) keys: [Key; KEYS],
    pub(crate) approved: [[u8; 32]; APPROVALS],
    pub(crate) drivers: [Driver; DRIVERS],
    pub(crate) devices: [Device; DEVICES],
}

impl Drivers {
    /// Comes first, once, before any device.
    pub fn set_up(&mut self, setup: &Setup) -> Result<(), Refusal> {
        if self.is_set_up != 0 {
            return Err(Refusal::AlreadySetUp);
        }
        if !setup.dma.start().is_multiple_of(PAGE)
            || setup.dma.length() / DEVICES as u64 / PAGE == 0
        {
            return Err(Refusal::BadSetup);
        }
        // The shared memory must not be the kernel's, nor something a device owns.
        // And a list of nothing to keep back can only be a mistake.
        let mut kept = 0;
        let mut i = 0;
        while i < KEPT + SPACES {
            let other = if i < KEPT { setup.kept[i] } else { setup.spaces[i - KEPT] };
            kept += (i < KEPT && !other.is_empty()) as u32;
            if other.shares_page(setup.dma) {
                return Err(Refusal::BadSetup);
            }
            i += 1;
        }
        if kept == 0 {
            return Err(Refusal::BadSetup);
        }
        self.setup = *setup;
        self.is_set_up = 1;
        Ok(())
    }

    pub fn devices(&self) -> &[Device; DEVICES] {
        &self.devices
    }

    pub fn drivers(&self) -> &[Driver; DRIVERS] {
        &self.drivers
    }

    pub fn device(&self, id: DeviceId) -> Option<&Device> {
        match self.row(id) {
            Ok(row) => Some(&self.devices[row]),
            Err(_) => None,
        }
    }

    pub fn id(&self, row: usize) -> DeviceId {
        DeviceId { row: row as u32, generation: self.devices[row].generation }
    }

    /// The row of a driver, by its name.
    pub fn find(&self, name: &[u8]) -> Option<usize> {
        let mut i = 0;
        while i < DRIVERS {
            if self.drivers[i].used != 0 && same(self.drivers[i].name(), name) {
                return Some(i);
            }
            i += 1;
        }
        None
    }

    /// Turns a device on or off. Off means no driver touches it.
    pub fn set_device_on(&mut self, id: DeviceId, on: bool) -> Result<(), Refusal> {
        let row = self.row(id)?;
        self.devices[row].off = !on as u32;
        self.devices[row].review = 1;
        Ok(())
    }

    /// Allows a driver for a device that the IOMMU does not limit. Only the owner
    /// may decide this, because such a device can reach all memory.
    pub fn accept_unprotected(&mut self, id: DeviceId, accept: bool) -> Result<(), Refusal> {
        let row = self.row(id)?;
        self.devices[row].accepted = accept as u32;
        self.devices[row].review = 1;
        Ok(())
    }

    /// Finds the row of a device that is still there.
    pub(crate) fn row(&self, id: DeviceId) -> Result<usize, Refusal> {
        let row = id.row as usize;
        if row >= DEVICES {
            return Err(Refusal::NotFound);
        }
        let device = &self.devices[row];
        if !device.in_use() || device.present == 0 || device.generation != id.generation {
            return Err(Refusal::NotFound);
        }
        Ok(row)
    }

    pub(crate) fn tick(&mut self, now: u64) {
        // Far past any real time, so that adding a few seconds never overflows.
        let now = if now > u64::MAX / 2 { u64::MAX / 2 } else { now };
        if now > self.now {
            self.now = now;
        }
    }

    /// Asks `poll` to choose again for every device, one at a time.
    pub(crate) fn review_all(&mut self) {
        let mut i = 0;
        while i < DEVICES {
            self.devices[i].review = 1;
            i += 1;
        }
    }

    /// Empties the row of a device that is gone and has no driver left. Its memory
    /// is free again, which may help another device, so review all of them after.
    pub(crate) fn clear(&mut self, row: usize) {
        let generation = self.devices[row].generation.saturating_add(1);
        self.devices[row] = Device::default();
        self.devices[row].generation = generation;
        self.devices[row].parent = NONE;
        self.devices[row].driver = NONE;
    }

    /// Whether any run still uses this driver.
    pub(crate) fn is_used(&self, driver: usize) -> bool {
        let mut i = 0;
        while i < DEVICES {
            let device = &self.devices[i];
            if device.driver == driver as u32 && device.stage as u32 != Stage::Resting as u32 {
                return true;
            }
            i += 1;
        }
        false
    }
}
