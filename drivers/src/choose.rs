//! Which driver a device gets.
//!
//! The same facts always give the same answer: the best match wins, and of two
//! equal matches the one that was installed first. See [`crate::package::Kind`]
//! for the order.

use crate::device::{Bus, DEVICES, Stage, Why};
use crate::package::{INTERRUPTS, NO_RANK, Needs};
use crate::range::{PAGE, Range};
use crate::state::{DRIVERS, Drivers};
use crate::text::same;

impl Drivers {
    /// Makes sure the device has the right driver. True if something changed.
    ///
    /// Installing, updating, removing, turning off and withdrawing trust all work
    /// by changing the facts and letting this look again.
    pub(crate) fn choose(&mut self, row: usize) -> bool {
        if self.devices[row].blocked as u32 == Why::Overlap as u32 {
            // The other device may be gone by now.
            self.devices[row].blocked = self.check_place(row);
        }
        let best = self.best(row);
        let device = &mut self.devices[row];
        if device.stage as u32 == Stage::Resting as u32 {
            return match best {
                Ok(driver) => {
                    self.assign(row, driver);
                    true
                }
                Err(why) => {
                    device.why = why;
                    false
                }
            };
        }
        if let Ok(driver) = best
            && driver as u32 == device.driver
            && same(&self.drivers[driver].current.digest, &device.digest)
        {
            return false; // It already has the right one.
        }
        // Look again once this run is out of the way.
        device.review = 1;
        if device.stage.is_out() {
            device.stage = Stage::MustStop;
        } else {
            self.rest(row); // Nobody was told about this run yet.
        }
        true
    }

    /// Finds the best driver for a device, or the reason why there is none.
    fn best(&self, row: usize) -> Result<usize, Why> {
        let device = &self.devices[row];
        if device.is_blocked() {
            return Err(device.blocked);
        }
        if device.off != 0 {
            return Err(Why::Off);
        }
        if device.needs_no_driver() {
            return Err(Why::NotNeeded);
        }
        // The same for every driver, so look only once.
        let reach = self.reach(row);
        let mut why = Why::NoDriver;
        let mut best = DRIVERS;
        let mut best_rank = NO_RANK;
        let mut i = 0;
        while i < DRIVERS {
            let driver = &self.drivers[i];
            let rank = driver.current.rank(device.bus, &device.hardware.ids);
            if driver.used != 0 && driver.removing == 0 && rank != NO_RANK {
                let problem = self.problem(row, i, reach);
                if problem as u32 != Why::Nothing as u32 {
                    why = problem;
                } else if rank < best_rank
                    || (rank == best_rank && driver.order < self.drivers[best].order)
                {
                    best = i;
                    best_rank = rank;
                }
            }
            i += 1;
        }
        if best == DRIVERS { Err(why) } else { Ok(best) }
    }

    /// Why a driver that fits this device cannot be used for it. `reach` is what
    /// is wrong with the memory the device can reach by itself.
    fn problem(&self, row: usize, driver: usize, reach: Why) -> Why {
        let version = &self.drivers[driver].current;
        if self.drivers[driver].off != 0 {
            Why::DriverOff
        } else if version.altered != 0 {
            Why::Altered
        } else if self.keys[version.key as usize].state != 1 {
            Why::KeyWithdrawn
        } else if !self.is_approved(&version.digest) {
            Why::NotApproved
        } else if !self.has(row, &version.needs) {
            Why::Lacking
        } else if self.devices[row].given_up >> driver & 1 == 1 {
            Why::GaveUp
        } else if !self.devices[row].is_pci()
            && version.needs.windows == 0
            && version.needs.dma == 0
        {
            // With none of its memory, a driver can't give a fixed device orders.
            Why::Nothing
        } else {
            reach
        }
    }

    /// Whether the device has everything the driver needs.
    fn has(&self, row: usize, needs: &Needs) -> bool {
        let hardware = &self.devices[row].hardware;
        let mut i = 0;
        while i < 6 {
            if needs.windows >> i & 1 == 1 && hardware.windows[i].is_empty() {
                return false;
            }
            i += 1;
        }
        // A USB device shares memory through its controller, not by itself.
        let usb = self.devices[row].bus as u32 == Bus::UsbPart as u32;
        needs.interrupts <= hardware.interrupts as u32
            && needs.dma as u64 <= if usb { 0 } else { self.dma_share() }
    }

    /// Whether the device could reach memory that is not its driver's. Assume that
    /// it can, whatever a driver says. Only USB devices go through their controller.
    fn reach(&self, row: usize) -> Why {
        let device = &self.devices[row];
        if device.bus as u32 == Bus::UsbPart as u32 {
            return Why::Nothing;
        }
        if device.protection.is_none() {
            return if device.accepted != 0 { Why::Nothing } else { Why::Unprotected };
        }
        let mut i = 0;
        while i < DEVICES {
            let other = &self.devices[i];
            if other.in_use()
                && other.blocked as u32 == Why::OwnedByChos as u32
                && other.protection.is_shared_with(device.protection)
            {
                return Why::TiedToChos;
            }
            i += 1;
        }
        Why::Nothing
    }

    /// Every row has its own piece of the shared memory, so two never overlap.
    fn dma_share(&self) -> u64 {
        self.setup.dma.length() / DEVICES as u64 / PAGE * PAGE
    }

    fn assign(&mut self, row: usize, driver: usize) {
        let shared_at = self.setup.dma.start() + row as u64 * self.dma_share();
        let version = &self.drivers[driver].current;
        self.runs += 1;
        let device = &mut self.devices[row];
        device.why = Why::Nothing;
        device.driver = driver as u32;
        device.run = self.runs;
        if !same(&device.digest, &version.digest) {
            device.failures = 0; // Those were another driver's.
        }
        device.digest = version.digest;
        device.version = version.number;
        device.file_sha256 = version.file_sha256;
        device.checked = 0;
        device.windows = version.needs.windows;
        let pages = (version.needs.dma as u64).div_ceil(PAGE);
        device.dma = match Range::new(shared_at, pages * PAGE) {
            Some(range) => range,
            None => Range::EMPTY,
        };
        device.first_interrupt = row as u32 * INTERRUPTS;
        device.interrupts = version.needs.interrupts;
        device.stage = Stage::MustLoad;
    }
}
