//! Starting, watching and stopping drivers.
//!
//! [`Drivers::poll`] hands out one request at a time. Whoever carries them out
//! reports back with the facts below. Each start is a new [`Run`], so a late
//! report about an earlier one is recognised and ignored.

use chos_abi::capability::{Capability, Issuer, Rights};

use crate::Refusal;
use crate::device::{Bus, DEVICES, NONE, Stage};
use crate::range::Range;
use crate::state::{DRIVERS, Drivers};
use crate::text::same;

/// How long each step may take, in milliseconds.
pub const LOAD_TIME: u64 = 10_000;
pub const START_TIME: u64 = 5_000;
pub const READY_TIME: u64 = 10_000;
/// A running driver must report at least this often.
pub const HEARTBEAT: u64 = 5_000;
/// How long a driver gets to stop by itself before it is ended by force.
pub const STOP_TIME: u64 = 5_000;

/// After this many failures within any [`WATCH_TIME`] a driver is given up.
pub const FAILURES: u32 = 3;
/// A version that works this long without failing is the one to go back to.
pub const WATCH_TIME: u64 = 600_000;
/// The wait after the first failure. It doubles each time.
pub const PAUSE: u64 = 1_000;

/// The most devices [`Drivers::poll`] chooses a driver for in one call. With every
/// table full, all 192 at once would keep the GPU busy for far too long.
const REVIEWS: u32 = 16;

/// One start of one driver for one device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Run {
    pub device: u32,
    /// Never used twice. 0 is never used at all.
    pub number: u64,
}

/// What to do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing until a fact arrives or time passes. Ask again within a second.
    Idle,
    /// There is more to decide. Ask again at once.
    Again,
    /// Read the driver's file into memory and report its SHA-256 with `loaded`.
    /// Hash the copy in memory, and do not run anything yet.
    Load { run: Run, driver: u32, file_sha256: [u8; 32] },
    /// Run the copy that was checked, with exactly the rights from `grant`.
    Start { run: Run },
    /// Ask it to stop, or with `force` end it now. Then cancel its rights, switch
    /// off the device's own access to memory, wipe the memory they shared, and only
    /// then report `ended`. The next driver of this device gets the same memory.
    Stop { run: Run, force: bool },
}

/// One thing a driver may touch. It gets nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    /// The device's own memory. `window` is its number on the device.
    Window {
        window: u32,
        range: Range,
    },
    /// Memory shared with the device, and the only ordinary memory the IOMMU may
    /// let the device reach. **Devices in one protection group share that limit**,
    /// so they reach each other's shared memory as well.
    Shared {
        range: Range,
    },
    Interrupts {
        first: u32,
        count: u32,
    },
    /// Messages to one part of a USB device, sent through the controller's driver.
    /// `device` is the row of the whole USB device.
    Usb {
        device: u32,
        part: u8,
        pipes_in: u16,
        pipes_out: u16,
    },
}

impl Grant {
    /// The kernel's record for this grant. `object` is the kernel's number for
    /// device memory, shared memory or interrupts. It has no place in a table yet,
    /// so it cannot be used until the kernel gives it one. USB has none: there the
    /// right is a channel to the controller's driver.
    pub fn capability(&self, issuer: Issuer, object: u64) -> Option<Capability> {
        let (start, length, rights) = match *self {
            Grant::Window { range, .. } | Grant::Shared { range } => {
                (range.start(), range.length(), Rights::READ.or(Rights::WRITE))
            }
            Grant::Interrupts { first, count } => (first as u64, count as u64, Rights::READ),
            Grant::Usb { .. } => return None,
        };
        Some(Capability { issuer, object, start, length, generation: 0, rights })
    }
}

impl Drivers {
    /// Says what to do next. Call it until it answers [`Step::Idle`].
    ///
    /// When the PC starts, first report every device there is. A device that is tied
    /// to the card chos runs on is only recognised once that card is listed.
    pub fn poll(&mut self, now: u64) -> Step {
        self.tick(now);
        let mut reviews = 0;
        let mut seen = 0;
        while seen < DEVICES {
            let row = self.cursor as usize % DEVICES;
            if self.needs_review(row) {
                if reviews == REVIEWS {
                    return Step::Again;
                }
                reviews += 1;
            }
            self.cursor = (row as u32 + 1) % DEVICES as u32;
            seen += 1;
            if !self.devices[row].in_use() {
                continue;
            }
            let step = self.poll_device(row);
            if !matches!(step, Step::Idle) {
                return step;
            }
        }
        self.finish_removing();
        Step::Idle
    }

    fn needs_review(&self, row: usize) -> bool {
        let device = &self.devices[row];
        device.in_use()
            && device.review != 0
            && !device.stage.is_ending()
            && self.now >= device.pause_until
    }

    fn poll_device(&mut self, row: usize) -> Step {
        let now = self.now;
        if self.needs_review(row) {
            self.devices[row].review = 0;
            if self.choose(row) {
                return Step::Again;
            }
        }
        let device = &mut self.devices[row];
        let run = Run { device: row as u32, number: device.run };
        let late = now >= device.deadline;
        match device.stage {
            Stage::Resting => Step::Idle,
            Stage::MustLoad => {
                device.stage = Stage::Loading;
                device.deadline = now + LOAD_TIME;
                Step::Load { run, driver: device.driver, file_sha256: device.file_sha256 }
            }
            Stage::MustStart => {
                device.stage = Stage::Starting;
                device.deadline = now + START_TIME;
                Step::Start { run }
            }
            Stage::MustStop => {
                device.stage = Stage::Stopping;
                device.deadline = now + STOP_TIME;
                Step::Stop { run, force: false }
            }
            Stage::MustKill => {
                device.stage = Stage::Killing;
                device.deadline = now + STOP_TIME;
                Step::Stop { run, force: true }
            }
            _ if !late => Step::Idle,
            // Its rights cannot be handed on until it has really ended, so keep
            // asking for that.
            Stage::Stopping | Stage::Killing => {
                device.stage = Stage::MustKill;
                Step::Again
            }
            Stage::Loading | Stage::Starting | Stage::GettingReady | Stage::Running => {
                device.stage = Stage::MustKill;
                self.failed(row);
                Step::Again
            }
        }
    }

    /// Takes back everything a run had.
    pub(crate) fn rest(&mut self, row: usize) {
        let device = &mut self.devices[row];
        device.stage = Stage::Resting;
        device.driver = NONE;
        device.windows = 0;
        device.dma = Range::EMPTY;
        device.interrupts = 0;
    }

    /// Counts a failure, and decides whether to try again, go back to the previous
    /// version, or give up.
    fn failed(&mut self, row: usize) {
        let now = self.now;
        let device = &mut self.devices[row];
        let used = device.driver as usize;
        device.review = 1;
        device.pause_until = now + PAUSE;
        if used >= DRIVERS || !same(&self.drivers[used].current.digest, &device.digest) {
            return; // That version has been replaced already.
        }
        // Forget those that are too long ago. There are never more than two here.
        while device.failures > 0 && now - device.failed_at[0] > WATCH_TIME {
            device.failed_at[0] = device.failed_at[1];
            device.failures -= 1;
        }
        if device.failures < FAILURES - 1 {
            device.failed_at[device.failures as usize] = now;
        }
        device.failures += 1;
        device.pause_until = now + (PAUSE << (device.failures - 1));
        let failures = device.failures;

        let version = &self.drivers[used].current;
        let (altered, proven, number) = (version.altered != 0, version.proven != 0, version.number);
        let can_go_back = self.is_allowed(&self.drivers[used].previous);
        // A new version that has never worked goes at once.
        let never_worked = version.was_ready == 0 && can_go_back;
        if !altered && !never_worked && failures < FAILURES {
            return;
        }
        let device = &mut self.devices[row];
        device.pause_until = now;
        device.failures = 0;
        if can_go_back && (altered || !proven) {
            let driver = &mut self.drivers[used];
            driver.went_back = 1;
            driver.bad_number = number;
            // An altered file can be repaired by installing it again.
            driver.bad = if altered { [0; 32] } else { driver.current.digest };
            self.go_back(used);
        } else {
            device.given_up |= 1 << used;
        }
    }

    /// Finds the device of a run that is still going.
    pub(crate) fn run_row(&self, run: Run) -> Result<usize, Refusal> {
        let row = run.device as usize;
        if row >= DEVICES {
            return Err(Refusal::OldRun);
        }
        let device = &self.devices[row];
        if device.in_use() && device.run == run.number && device.stage.is_out() {
            Ok(row)
        } else {
            Err(Refusal::OldRun)
        }
    }

    /// The file is in memory, and this is its SHA-256. Nothing runs yet. If it is
    /// not the file that was signed, it never will: `poll` asks to drop it.
    pub fn loaded(&mut self, run: Run, file_sha256: &[u8; 32], now: u64) -> Result<(), Refusal> {
        let Some(row) = self.expect(run, Stage::Loading, now)? else { return Ok(()) };
        let device = &mut self.devices[row];
        if same(file_sha256, &device.file_sha256) {
            device.stage = Stage::MustStart;
            device.checked = 1;
            return Ok(());
        }
        device.stage = Stage::MustStop;
        let driver = &mut self.drivers[device.driver as usize];
        if same(&driver.current.digest, &device.digest) {
            driver.current.altered = 1;
        }
        self.failed(row);
        self.review_all();
        Ok(())
    }

    /// The driver's program has started.
    pub fn started(&mut self, run: Run, now: u64) -> Result<(), Refusal> {
        if let Some(row) = self.expect(run, Stage::Starting, now)? {
            self.devices[row].stage = Stage::GettingReady;
            self.devices[row].deadline = self.now + READY_TIME;
        }
        Ok(())
    }

    /// The driver says its device works.
    pub fn ready(&mut self, run: Run, now: u64) -> Result<(), Refusal> {
        if let Some(row) = self.expect(run, Stage::GettingReady, now)? {
            let device = &mut self.devices[row];
            device.stage = Stage::Running;
            device.deadline = self.now + HEARTBEAT;
            device.ready_at = self.now;
            let driver = &mut self.drivers[device.driver as usize];
            if same(&driver.current.digest, &device.digest) {
                driver.current.was_ready = 1;
            }
        }
        Ok(())
    }

    /// The driver says it is still working.
    pub fn heartbeat(&mut self, run: Run, now: u64) -> Result<(), Refusal> {
        if let Some(row) = self.expect(run, Stage::Running, now)? {
            let device = &mut self.devices[row];
            device.deadline = self.now + HEARTBEAT;
            if self.now - device.ready_at >= WATCH_TIME {
                device.failures = 0;
                let driver = &mut self.drivers[device.driver as usize];
                if same(&driver.current.digest, &device.digest) {
                    driver.current.proven = 1;
                }
            }
        }
        Ok(())
    }

    /// The driver is gone, its rights are cancelled and its device is quiet.
    pub fn ended(&mut self, run: Run, now: u64) -> Result<(), Refusal> {
        self.tick(now);
        let row = self.run_row(run)?;
        if !self.devices[row].stage.is_ending() {
            self.failed(row); // Nobody asked it to stop.
        }
        self.rest(row);
        self.devices[row].review = 1;
        if self.devices[row].is_usb_controller() {
            // Nobody can reach what is plugged into it any more. The next run
            // reports everything again.
            self.drop_below(row, false);
        }
        if self.devices[row].present == 0 {
            self.clear(row);
            self.review_all();
        }
        Ok(())
    }

    /// Checks that a report fits. `None` means it came too late to matter, because
    /// the run is being stopped.
    fn expect(&mut self, run: Run, stage: Stage, now: u64) -> Result<Option<usize>, Refusal> {
        self.tick(now);
        let row = self.run_row(run)?;
        let device = &self.devices[row];
        if device.stage.is_ending() {
            Ok(None)
        } else if device.stage as u32 == stage as u32 {
            Ok(Some(row))
        } else {
            Err(Refusal::WrongTime)
        }
    }

    /// What a run may touch. Count `n` up from 0 until there is no more. The list
    /// is empty before the file was checked and after the run has ended.
    pub fn grant(&self, run: Run, n: u32) -> Option<Grant> {
        let Ok(row) = self.run_row(run) else { return None };
        let device = &self.devices[row];
        if device.checked == 0 {
            return None;
        }
        let hardware = &device.hardware;
        let mut left = n;
        let mut window = 0;
        while window < 6 {
            if device.windows >> window & 1 == 1 {
                if left == 0 {
                    let range = hardware.windows[window as usize];
                    return Some(Grant::Window { window, range });
                }
                left -= 1;
            }
            window += 1;
        }
        if !device.dma.is_empty() {
            if left == 0 {
                return Some(Grant::Shared { range: device.dma });
            }
            left -= 1;
        }
        if device.interrupts > 0 {
            if left == 0 {
                let (first, count) = (device.first_interrupt, device.interrupts);
                return Some(Grant::Interrupts { first, count });
            }
            left -= 1;
        }
        if device.bus as u32 == Bus::UsbPart as u32 && left == 0 && device.present != 0 {
            return Some(Grant::Usb {
                device: device.parent,
                part: hardware.ids.part,
                pipes_in: hardware.pipes_in,
                pipes_out: hardware.pipes_out,
            });
        }
        None
    }
}
