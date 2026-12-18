//! What is remembered about each device.

use crate::range::Range;

/// The most devices at once. This PC has about 90.
pub const DEVICES: usize = 192;
/// "No device" or "no driver", where a number is expected.
pub const NONE: u32 = u32::MAX;
/// The most bridges and hubs between the processor and a device.
pub const DEPTH: u32 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Bus {
    #[default]
    None = 0,
    Pci,
    /// A whole USB device. Its parts are listed below it and get the drivers.
    Usb,
    UsbPart,
    /// Built into the board, and described by the firmware (ACPI).
    Fixed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Ids {
    pub vendor: u16,
    pub device: u16,
    pub sub_vendor: u16,
    pub sub_device: u16,
    pub revision: u16,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    /// Which part of a USB device.
    pub part: u8,
}

impl Ids {
    /// The firmware's name of a fixed device, such as `PNP0303`.
    pub fn fixed_name(&self) -> [u8; 8] {
        let mut name = [0; 8];
        let numbers = [self.vendor, self.device, self.sub_vendor, self.sub_device];
        let mut i = 0;
        while i < 8 {
            name[i] = (numbers[i / 2] >> (8 * (i % 2))) as u8;
            i += 1;
        }
        name
    }
}

/// Where a PCI bridge leads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Bridge {
    /// 0 if it leads nowhere yet.
    pub first_bus: u8,
    pub last_bus: u8,
    /// The only addresses it passes on.
    pub memory: [Range; 2],
}

/// What a device says about itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Hardware {
    pub ids: Ids,
    pub bridge: Bridge,
    pub windows: [Range; 6],
    /// How many separate interrupts it can send.
    pub interrupts: u16,
    /// USB pipes, as bits: into the PC, and out of it.
    pub pipes_in: u16,
    pub pipes_out: u16,
}

/// Whether the IOMMU limits which memory the device can reach.
///
/// A plain number and not an enum, because the GPU compiler turns a look at an
/// enum inside a big table into a copy of the whole table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct Protection(u64);

impl Protection {
    /// The device could read and write all memory.
    pub const NONE: Protection = Protection(0);

    /// Limited to what its driver is granted. Devices with the same group number
    /// cannot be kept apart from each other.
    pub const fn group(number: u32) -> Protection {
        Protection(number as u64 + 1)
    }

    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    /// True if the IOMMU cannot keep these two apart.
    pub const fn is_shared_with(self, other: Protection) -> bool {
        self.0 != 0 && self.0 == other.0
    }
}

/// Why a device has no working driver right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Why {
    #[default]
    Nothing = 0,
    /// Bridges, hubs and whole USB devices.
    NotNeeded,
    NoDriver,
    /// The owner turned the device off.
    Off,
    /// What it says about itself makes no sense.
    Damaged,
    /// Its memory belongs to chos: the card chos runs on.
    OwnedByChos,
    /// The IOMMU cannot keep it apart from the card chos runs on.
    TiedToChos,
    /// It claims addresses that do not lead to it.
    OutOfPlace,
    /// It claims the same memory as another device.
    Overlap,
    /// The IOMMU does not limit it, and the owner has not accepted that.
    Unprotected,
    // A driver fits, but cannot be used.
    DriverOff,
    NotApproved,
    KeyWithdrawn,
    Altered,
    /// It needs something this device does not have.
    Lacking,
    /// It kept failing on this device.
    GaveUp,
}

/// Where a driver run is. `Must` stages wait for `poll` to hand out the request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Stage {
    /// No driver is running.
    #[default]
    Resting = 0,
    MustLoad,
    Loading,
    MustStart,
    Starting,
    /// Started, but has not said it is ready.
    GettingReady,
    Running,
    MustStop,
    Stopping,
    MustKill,
    Killing,
}

impl Stage {
    const fn number(self) -> u32 {
        self as u32
    }

    /// Somebody else holds the driver's file or its process, and has to hand it
    /// back before anything new can happen.
    pub const fn is_out(self) -> bool {
        self.number() >= Stage::Loading.number()
    }

    pub const fn is_ending(self) -> bool {
        self.number() >= Stage::MustStop.number()
    }

    pub const fn has_started(self) -> bool {
        self.number() >= Stage::Starting.number() && self.number() <= Stage::Running.number()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Device {
    /// Goes up each time the row is freed, so old ids stop working.
    pub(crate) generation: u32,
    pub(crate) bus: Bus,
    /// For PCI: segment, bus, device and function. For USB: the port of the hub,
    /// or the number of the part.
    pub(crate) place: u32,
    pub(crate) parent: u32,
    pub(crate) depth: u32,
    /// 0 once it was unplugged. The row stays until its driver has ended.
    pub(crate) present: u32,
    pub(crate) off: u32,
    /// The owner accepts that the IOMMU does not limit it.
    pub(crate) accepted: u32,
    pub(crate) protection: Protection,
    pub(crate) hardware: Hardware,
    /// A lasting problem with the device itself.
    pub(crate) blocked: Why,
    pub(crate) why: Why,

    pub(crate) stage: Stage,
    /// Something changed, so the choice of driver must be made again.
    pub(crate) review: u32,
    pub(crate) driver: u32,
    /// The number of this run. Never used twice.
    pub(crate) run: u64,
    /// Digest of the version that runs, and the hash of its file.
    pub(crate) digest: [u8; 32],
    pub(crate) version: [u16; 4],
    pub(crate) file_sha256: [u8; 32],
    /// 1 once the file in memory was found to be the right one.
    pub(crate) checked: u32,
    /// What the run was granted.
    pub(crate) windows: u32,
    pub(crate) dma: Range,
    pub(crate) first_interrupt: u32,
    pub(crate) interrupts: u32,
    /// When the current stage takes too long.
    pub(crate) deadline: u64,
    pub(crate) ready_at: u64,
    /// Do not start a driver before this time.
    pub(crate) pause_until: u64,
    /// How many of the last failures still count, and when the first two were.
    pub(crate) failures: u32,
    pub(crate) failed_at: [u64; 2],
    /// Drivers that kept failing on this device, one bit each.
    pub(crate) given_up: u32,
}

impl Device {
    pub fn in_use(&self) -> bool {
        self.bus as u32 != Bus::None as u32
    }
    pub fn present(&self) -> bool {
        self.present != 0
    }
    pub fn bus(&self) -> Bus {
        self.bus
    }
    pub fn place(&self) -> u32 {
        self.place
    }
    /// The row of the bridge, hub or controller it hangs on, or [`NONE`].
    pub fn parent(&self) -> u32 {
        self.parent
    }
    pub fn hardware(&self) -> &Hardware {
        &self.hardware
    }
    pub fn protection(&self) -> Protection {
        self.protection
    }
    pub fn stage(&self) -> Stage {
        self.stage
    }
    /// Only means something while no driver is running.
    pub fn why(&self) -> Why {
        self.why
    }
    /// The row of its driver, or [`NONE`].
    pub fn driver(&self) -> u32 {
        self.driver
    }
    pub fn is_off(&self) -> bool {
        self.off != 0
    }

    pub(crate) fn is_pci(&self) -> bool {
        self.bus as u32 == Bus::Pci as u32
    }
    pub(crate) fn is_blocked(&self) -> bool {
        self.blocked as u32 != Why::Nothing as u32
    }
    pub(crate) fn is_bridge(&self) -> bool {
        self.is_pci() && self.hardware.ids.class == 6
    }
    /// Bridges, hubs and whole USB devices work without a driver of their own. A
    /// hub is run by its controller's driver, so nobody else may have its pipe.
    pub(crate) fn needs_no_driver(&self) -> bool {
        let hub = self.bus as u32 == Bus::UsbPart as u32 && self.hardware.ids.class == 9;
        hub || self.is_bridge() || self.bus as u32 == Bus::Usb as u32
    }
    pub(crate) fn is_usb_controller(&self) -> bool {
        self.is_pci() && self.hardware.ids.class == 0x0c && self.hardware.ids.subclass == 3
    }
}
