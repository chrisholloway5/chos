//! One port of an AHCI controller with a SATA drive on it, from Intel's AHCI
//! specification 1.3.1 and the public ATA command set.
//!
//! The controller has 32 command slots per port. We describe a command in shared
//! memory and set its bit. The controller clears the bit when it has finished.
//! Reads and writes are "queued" if the drive can do that, so several run at
//! once. Other commands need the drive to themselves.
//!
//! Only this port is ever reset, never the whole controller, because the other
//! ports may have drives that are working.

use crate::hardware::*;
use chos_bus::Bus;

// Registers, all in window 5. The first few are for the whole controller.
const WINDOW: u32 = 5;
const CAP: u32 = 0x00;
const CONTROL: u32 = 0x04;
const PORTS: u32 = 0x0c;
const CAP2: u32 = 0x24;
const HANDOFF: u32 = 0x28;
const PORT_FIRST: u32 = 0x100;
const PORT_BYTES: u32 = 0x80;

// The registers of one port.
const COMMANDS: u32 = 0x00;
const RECEIVED: u32 = 0x08;
const EVENTS: u32 = 0x10;
const EVENTS_WANTED: u32 = 0x14;
const COMMAND: u32 = 0x18;
const TASK: u32 = 0x20;
const SIGNATURE: u32 = 0x24;
const LINK: u32 = 0x28;
const LINK_CONTROL: u32 = 0x2c;
const LINK_ERRORS: u32 = 0x30;
const ACTIVE: u32 = 0x34;
const ISSUE: u32 = 0x38;

const CAP_64_BIT: u32 = 1 << 31;
const CAP_QUEUED: u32 = 1 << 30;
const CONTROL_AHCI: u32 = 1 << 31;
const CONTROL_INTERRUPTS: u32 = 1 << 1;
const CONTROL_RESET: u32 = 1;
const CAP2_HANDOFF: u32 = 1;
const FIRMWARE_OWNS: u32 = 1;
const WE_OWN: u32 = 1 << 1;

const START: u32 = 1;
const SPIN_UP: u32 = 1 << 1;
const POWER_UP: u32 = 1 << 2;
const RECEIVE: u32 = 1 << 4;
const RECEIVING: u32 = 1 << 14;
const RUNNING: u32 = 1 << 15;
const LINK_AWAKE: u32 = 1 << 28;
const LINK_AWAKE_MASK: u32 = 0xf << 28;

/// Holds the link in reset. Sleep states (3 << 8) stay off.
const LINK_RESET: u32 = 0x301;
const LINK_NORMAL: u32 = 0x300;
const LINK_UP: u32 = 3;

const EVENT_ERROR: u32 = 1 << 30;
/// Plugged or unplugged (6, 22), too much data (24), and errors of the link or
/// the memory that the controller could not repair (27 to 29).
const EVENTS_FATAL: u32 = 1 << 6 | 1 << 22 | 1 << 24 | 7 << 27;

const STATUS_ERROR: u32 = 1;
const STATUS_WANTS_DATA: u32 = 1 << 3;
const STATUS_FAULT: u32 = 1 << 5;
const STATUS_BUSY: u32 = 1 << 7;

const SATA_DRIVE: u32 = 0x0000_0101;
const ABSENT: u32 = u32::MAX;

// Every command this driver can send. Nothing that formats or erases is here.
const IDENTIFY: u32 = 0xec;
const READ: u32 = 0x25;
const WRITE: u32 = 0x35;
const READ_QUEUED: u32 = 0x60;
const WRITE_QUEUED: u32 = 0x61;
const FLUSH: u32 = 0xea;
const STANDBY: u32 = 0xe0;
const READ_LOG: u32 = 0x2f;
const SMART: u32 = 0xb0;

const SMART_DATA: u32 = 0xd0;
const SMART_STATUS: u32 = 0xda;
/// SMART commands carry this in the block number, as a safety catch.
const SMART_KEY: u64 = 0xc24f00;
const SMART_KEY_FAILING: u32 = 0x2cf400;
/// The log that says which queued command failed.
const QUEUED_ERROR_LOG: u64 = 0x10;

// Page 0 holds the command list, then what the drive sends back. Page 1 holds one
// table per command, and page 2 what we ask the drive about itself.
const LIST_AT: u32 = 0;
const RECEIVED_AT: u32 = 0x400;
const LAST_ANSWER_AT: u32 = RECEIVED_AT + 0x40;
const TABLES_AT: u32 = PAGE;
const TABLE_BYTES: u32 = 256;
const ANSWER_AT: u32 = 2 * PAGE;

/// The specification gives the controller half a second to stop.
const STOP_US: u64 = 500_000;
const HANDOFF_US: u64 = 2_000_000;
/// At least one millisecond is required.
const RESET_US: u64 = 2_000;
const LINK_US: u64 = 1_000_000;
/// A hard disk must first turn at full speed.
const SPIN_UP_US: u64 = 30_000_000;

const NOBODY: u32 = u32::MAX;
/// The command slot for everything that needs the drive to itself.
const ALONE: u32 = 0;
/// What `alone` holds during one of our own commands.
const OURSELVES: u32 = SLOTS as u32;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Idle = 0,
    // Stopping.
    Handoff,
    Halting,
    ForcingReset,
    HaltingAfterReset,
    StoppingReceive,
    Stopped,
    // Starting.
    Resetting,
    Linking,
    SpinningUp,
    Identifying,
    // Working.
    Running,
    /// Stopping briefly, because a command failed.
    Recovering,
    /// Asking which of the queued commands it was.
    ReadingLog,
    // Shutting down.
    Flushing,
    GoingToSleep,
}

pub struct Ahci {
    port: u32,
    stage: Stage,
    deadline: u64,
    /// Whether the controller can use addresses of 64 bits.
    wide: bool,
    /// How many queued commands the drive takes. Zero if it has no such commands.
    depth: u32,
    /// Set when the drive could not say which queued command failed. From then on
    /// it gets one command at a time, so that we know.
    one_by_one: bool,
    /// One bit for each queued command that is open.
    queued: u32,
    /// Whose command has the drive to itself: a slot, `OURSELVES` or `NOBODY`.
    alone: u32,
    /// How much data that command should bring.
    expected: u32,
    /// Queued commands that have ended, but that `collect` has not reported yet.
    good: u32,
    dropped: u32,
    /// The status of the command that failed.
    failure: u32,
    /// `Command::Health` takes two commands. This is set during the first.
    asking_status: bool,
    failing: bool,
}

/// A command in the drive's own terms.
struct Task {
    command: u32,
    feature: u32,
    first: u64,
    count: u32,
    data_at: u32,
    bytes: u32,
    write: bool,
}

/// One that moves no data.
const fn simple(command: u32) -> Task {
    Task { command, feature: 0, first: 0, count: 0, data_at: 0, bytes: 0, write: false }
}

/// Which ports this controller has, as one bit each. A drive may be on any of them.
pub fn ports<B: Bus>(bus: &mut B) -> Result<u32, Error> {
    if bus.read32(WINDOW, CAP)? == ABSENT {
        return Err(Error::NoDrive);
    }
    Ok(bus.read32(WINDOW, PORTS)?)
}

impl Ahci {
    pub(crate) const fn new(port: u32) -> Self {
        Ahci {
            port,
            stage: Stage::Idle,
            deadline: 0,
            wide: false,
            depth: 0,
            one_by_one: false,
            queued: 0,
            alone: NOBODY,
            expected: 0,
            good: 0,
            dropped: 0,
            failure: 0,
            asking_status: false,
            failing: false,
        }
    }

    fn at(&self, register: u32) -> u32 {
        PORT_FIRST + self.port * PORT_BYTES + register
    }

    fn read<B: Bus>(&self, bus: &mut B, register: u32) -> Result<u32, Error> {
        Ok(bus.read32(WINDOW, self.at(register))?)
    }

    fn write<B: Bus>(&self, bus: &mut B, register: u32, value: u32) -> Result<(), Error> {
        Ok(bus.write32(WINDOW, self.at(register), value)?)
    }

    /// Where the controller finds this part of our memory. Old controllers cannot
    /// reach beyond the first 4 GB.
    fn address<B: Bus>(&self, bus: &mut B, offset: u32) -> Result<u64, Error> {
        let address = bus.device_address(offset)?;
        if self.wide || address >> 32 == 0 { Ok(address) } else { Err(Error::Unsupported) }
    }

    fn enter<B: Bus>(&mut self, bus: &mut B, stage: Stage, limit_us: u64) -> Result<Step, Error> {
        self.stage = stage;
        self.deadline = bus.now_us().saturating_add(limit_us);
        Ok(Step::Again)
    }

    fn time_is_up<B: Bus>(&self, bus: &mut B) -> bool {
        bus.now_us() > self.deadline
    }

    fn check_time<B: Bus>(&self, bus: &mut B) -> Result<Step, Error> {
        if self.time_is_up(bus) { Err(Error::TimedOut) } else { Ok(Step::Again) }
    }

    /// Checks the controller and makes it ours. The other ports' drivers do the
    /// same, which is harmless.
    fn begin_stop<B: Bus>(&mut self, bus: &mut B) -> Result<Step, Error> {
        if self.port >= 32 || ports(bus)? >> self.port & 1 == 0 {
            return Err(Error::NoDrive);
        }
        let control = bus.read32(WINDOW, CONTROL)?;
        let control = control & !(CONTROL_RESET | CONTROL_INTERRUPTS) | CONTROL_AHCI;
        bus.write32(WINDOW, CONTROL, control)?;
        if bus.read32(WINDOW, CAP2)? & CAP2_HANDOFF != 0 {
            let owner = bus.read32(WINDOW, HANDOFF)?;
            if owner & FIRMWARE_OWNS != 0 {
                bus.write32(WINDOW, HANDOFF, owner | WE_OWN)?;
                return self.enter(bus, Stage::Handoff, HANDOFF_US);
            }
        }
        self.halt(bus, Stage::Halting)
    }

    /// Asks the controller to stop taking commands from this port's list.
    fn halt<B: Bus>(&mut self, bus: &mut B, stage: Stage) -> Result<Step, Error> {
        let command = self.read(bus, COMMAND)?;
        if command == ABSENT {
            return Err(Error::NoDrive);
        }
        self.write(bus, COMMAND, command & !START)?;
        self.enter(bus, stage, STOP_US)
    }

    fn is_running<B: Bus>(&self, bus: &mut B) -> Result<bool, Error> {
        match self.read(bus, COMMAND)? {
            ABSENT => Err(Error::NoDrive),
            command => Ok(command & RUNNING != 0),
        }
    }

    /// Gives the port its memory, and resets the link to the drive.
    fn begin_start<B: Bus>(&mut self, bus: &mut B) -> Result<Step, Error> {
        let cap = bus.read32(WINDOW, CAP)?;
        self.wide = cap & CAP_64_BIT != 0;
        let list = self.address(bus, LIST_AT)?;
        let received = self.address(bus, RECEIVED_AT)?;
        // The controller's part of the answer. The drive's comes in `learn`.
        self.depth = if cap & CAP_QUEUED != 0 { (cap >> 8 & 0x1f) + 1 } else { 0 };
        self.queued = 0;
        self.alone = NOBODY;
        self.good = 0;
        self.dropped = 0;
        self.asking_status = false;

        zero(bus, LIST_AT, RECEIVED_AT + 256)?;
        bus.barrier();
        bus.write64(WINDOW, self.at(COMMANDS), list)?;
        bus.write64(WINDOW, self.at(RECEIVED), received)?;
        self.write(bus, EVENTS_WANTED, 0)?;
        let command = self.read(bus, COMMAND)? & !(START | LINK_AWAKE_MASK);
        let command = command | RECEIVE | SPIN_UP | POWER_UP | LINK_AWAKE;
        self.write(bus, COMMAND, command)?;
        self.write(bus, LINK_CONTROL, LINK_RESET)?;
        self.enter(bus, Stage::Resetting, RESET_US)
    }

    /// Something that makes the whole port useless, such as another drive plugged
    /// in, ends here. The controller remembers it until we clear it.
    fn events<B: Bus>(&self, bus: &mut B) -> Result<u32, Error> {
        match self.read(bus, EVENTS)? {
            ABSENT => Err(Error::NoDrive),
            events if events & EVENTS_FATAL != 0 => Err(Error::Broken),
            events => Ok(events),
        }
    }

    /// A controller that was reset by someone else has no open commands either. That
    /// must not look as if they had all worked.
    fn check_started<B: Bus>(&self, bus: &mut B) -> Result<(), Error> {
        if self.read(bus, COMMAND)? & START != 0 { Ok(()) } else { Err(Error::Broken) }
    }

    fn clear_events<B: Bus>(&self, bus: &mut B) -> Result<(), Error> {
        // Writing ones back clears them.
        self.write(bus, LINK_ERRORS, u32::MAX)?;
        self.write(bus, EVENTS, u32::MAX)
    }

    /// Describes a command in memory and hands it to the controller.
    fn issue<B: Bus>(
        &mut self,
        bus: &mut B,
        user: u32,
        task: &Task,
        queued: bool,
    ) -> Result<(), Error> {
        if task.write {
            // The gate was opened for one drive. If that one was swapped for another
            // since the last command, we would not have noticed yet.
            self.events(bus)?;
        }
        let index = if queued { user } else { ALONE };
        let table = TABLES_AT + index * TABLE_BYTES;
        let (low, high) = (task.first as u32, (task.first >> 24) as u32);
        // Queued commands swap two fields: the count goes where the feature was,
        // and the slot number goes where the count was.
        let (feature, count) =
            if queued { (task.count, index << 3) } else { (task.feature, task.count) };
        // The message to the drive: type 27 hex, with a command in it (80).
        bus.store32(table, 0x8027 | task.command << 16 | (feature & 0xff) << 24)?;
        bus.store32(table + 4, low & 0xff_ffff | 0x40 << 24)?; // 40: block numbers
        bus.store32(table + 8, high & 0xff_ffff | (feature >> 8) << 24)?;
        bus.store32(table + 12, count)?;
        bus.store32(table + 16, 0)?;

        // Where the data is, one piece for each page.
        let mut pieces = 0;
        while pieces * PAGE < task.bytes {
            let done = pieces * PAGE;
            let piece = table + 0x80 + pieces * 16;
            let address = self.address(bus, task.data_at + done)?;
            bus.store64(piece, address)?;
            bus.store32(piece + 8, 0)?;
            bus.store32(piece + 12, (task.bytes - done).min(PAGE) - 1)?;
            pieces += 1;
        }

        // The entry in the command list: the message is 5 words long.
        let entry = LIST_AT + index * 32;
        bus.store32(entry, 5 | (task.write as u32) << 6 | pieces << 16)?;
        bus.store32(entry + 4, 0)?; // the controller counts the bytes here
        let address = self.address(bus, table)?;
        bus.store64(entry + 8, address)?;

        // Complete in memory before the controller hears of it.
        bus.barrier();
        if queued {
            self.queued |= 1 << index;
            self.write(bus, ACTIVE, 1 << index)?;
        } else {
            self.alone = user;
            self.expected = if task.write { 0 } else { task.bytes };
        }
        self.write(bus, ISSUE, 1 << index)
    }

    /// Sends one of our own commands, with the answer going to `ANSWER_AT`.
    fn ask<B: Bus>(
        &mut self,
        bus: &mut B,
        task: &Task,
        stage: Stage,
        limit_us: u64,
    ) -> Result<Step, Error> {
        // So that an old answer cannot be mistaken for this one.
        zero(bus, ANSWER_AT, task.bytes)?;
        self.issue(bus, OURSELVES, task, false)?;
        self.enter(bus, stage, limit_us)
    }

    /// Checks on the command that has the drive to itself. `None` while it is
    /// busy, then the status: zero is success.
    fn check_alone<B: Bus>(&mut self, bus: &mut B) -> Result<Option<u32>, Error> {
        // In this order: a command that fails after the first look still has its
        // error seen by the second.
        let open = self.read(bus, ISSUE)?;
        let failed = self.events(bus)? & EVENT_ERROR != 0;
        if open >> ALONE & 1 != 0 && !failed {
            return Ok(None);
        }
        self.check_started(bus)?;
        let task = self.read(bus, TASK)?;
        if failed || task & (STATUS_ERROR | STATUS_FAULT) != 0 {
            return Ok(Some(task | STATUS_ERROR));
        }
        // What it wrote came before the bit was cleared. Make sure we see it.
        bus.barrier();
        if self.expected != 0 && bus.load32(LIST_AT + ALONE * 32 + 4)? != self.expected {
            return Err(Error::BadAnswer);
        }
        self.alone = NOBODY;
        Ok(Some(0))
    }

    /// Takes the events of the queued commands. They end in any order.
    fn check_queued<B: Bus>(&mut self, bus: &mut B) -> Result<(), Error> {
        let open = self.read(bus, ACTIVE)? | self.read(bus, ISSUE)?;
        let events = self.events(bus)?;
        if self.queued & !open != 0 {
            self.check_started(bus)?;
        }
        bus.barrier();
        self.good |= self.queued & !open;
        self.queued &= open;
        if events & EVENT_ERROR != 0 {
            self.halt(bus, Stage::Recovering)?;
        }
        Ok(())
    }

    /// After an error the controller has to be stopped and started again.
    fn recover<B: Bus>(&mut self, bus: &mut B) -> Result<Option<Finished>, Error> {
        if self.is_running(bus)? {
            self.check_time(bus)?;
            return Ok(None);
        }
        if self.read(bus, TASK)? & (STATUS_BUSY | STATUS_WANTS_DATA) != 0 {
            return Err(Error::Broken);
        }
        self.clear_events(bus)?;
        let command = self.read(bus, COMMAND)?;
        self.write(bus, COMMAND, command | RECEIVE | START)?;
        self.stage = Stage::Running;
        if self.alone != NOBODY {
            let index = self.alone;
            self.alone = NOBODY;
            return Ok(Some(Finished { index, ending: bad(self.failure >> 8) }));
        }
        // The drive refuses everything until this log has been read.
        let log = Task {
            first: QUEUED_ERROR_LOG,
            count: 1,
            data_at: ANSWER_AT,
            bytes: 512,
            ..simple(READ_LOG)
        };
        // The requests that are open limit the time, so this needs no limit.
        self.ask(bus, &log, Stage::ReadingLog, 0)?;
        Ok(None)
    }

    fn read_log<B: Bus>(&mut self, bus: &mut B) -> Result<Option<Finished>, Error> {
        match self.check_alone(bus)? {
            None => return Ok(None),
            Some(0) => {}
            Some(_) => {
                // All of them are in doubt, and only a reset makes it work again.
                self.one_by_one = true;
                return Err(Error::Broken);
            }
        }
        let word = bus.load32(ANSWER_AT)?;
        let index = word & 0x1f;
        let not_queued = word & 0x80 != 0;
        if not_queued || self.queued >> index & 1 == 0 || !sums_to_zero(bus, ANSWER_AT)? {
            return Err(Error::BadAnswer);
        }
        // The drive has dropped all the others, and they can simply be sent again.
        self.dropped = self.queued & !(1 << index);
        self.queued = 0;
        self.stage = Stage::Running;
        Ok(Some(Finished { index, ending: bad(word >> 24) }))
    }

    fn learn<B: Bus>(&mut self, bus: &mut B, found: &mut Identity) -> Result<(), Error> {
        // The answer is 256 pairs of bytes.
        let pair = |bus: &mut B, i: u32| load16(bus, ANSWER_AT + 2 * i);
        let has_checksum = pair(bus, 255)? & 0xff == 0xa5;
        if has_checksum && !sums_to_zero(bus, ANSWER_AT)? {
            return Err(Error::BadAnswer);
        }
        // Text has the two bytes of each pair swapped.
        for (first, text) in
            [(10, &mut found.serial[..]), (27, &mut found.model[..]), (23, &mut found.firmware[..])]
        {
            for (i, byte) in text.iter_mut().enumerate() {
                *byte = load8(bus, ANSWER_AT + 2 * first + (i as u32 ^ 1))? as u8;
            }
        }
        // Bit 14 set and 15 clear means that these fields are filled in.
        let commands = pair(bus, 83)?;
        let large_drives = commands >> 14 == 1 && commands >> 10 & 1 == 1;
        let not_ata = pair(bus, 0)? >> 15 == 1;
        if not_ata || !large_drives {
            return Err(Error::Unsupported);
        }
        let sizes = pair(bus, 106)?;
        found.block_bytes = 512;
        if sizes >> 14 == 1 && sizes >> 12 & 1 == 1 {
            let low = pair(bus, 117)?;
            found.block_bytes = match (low, pair(bus, 118)?) {
                (256, 0) => 512,
                (2048, 0) => 4096,
                _ => return Err(Error::Unsupported),
            };
        }
        found.blocks = bus.load64(ANSWER_AT + 200)?;
        // A block number has 48 bits.
        if found.blocks == 0 || found.blocks > 1 << 48 {
            return Err(Error::BadAnswer);
        }
        found.max_blocks = SLOT_BYTES / found.block_bytes;

        let queueing = pair(bus, 76)?;
        // All ones means that the field is not filled in.
        let can_queue = queueing != 0xffff && queueing >> 8 & 1 == 1;
        let depth = if can_queue { (pair(bus, 75)? & 0x1f) + 1 } else { 0 };
        self.depth = self.depth.min(depth).min(SLOTS as u32);
        found.at_once = self.depth.max(1);
        if self.one_by_one {
            self.depth = 0;
        }

        let features = pair(bus, 85)?;
        found.has_health = features & 1 == 1;
        found.write_cache = features >> 5 & 1 == 1;
        Ok(())
    }

    fn ask_smart<B: Bus>(&mut self, bus: &mut B, index: u32, status: bool) -> Result<(), Error> {
        let mut task = Task {
            feature: SMART_STATUS,
            first: SMART_KEY,
            data_at: buffer_at(index),
            ..simple(SMART)
        };
        if !status {
            task.feature = SMART_DATA;
            task.bytes = HEALTH_BYTES;
        }
        self.asking_status = status;
        self.issue(bus, index, &task, false)
    }
}

impl Hardware for Ahci {
    fn stop<B: Bus>(&mut self, bus: &mut B) -> Result<Step, Error> {
        match self.stage {
            Stage::Handoff => {
                if bus.read32(WINDOW, HANDOFF)? & FIRMWARE_OWNS != 0 {
                    return self.check_time(bus);
                }
                self.halt(bus, Stage::Halting)
            }
            Stage::Halting | Stage::HaltingAfterReset => {
                if self.is_running(bus)? {
                    if !self.time_is_up(bus) {
                        return Ok(Step::Again);
                    }
                    if self.stage == Stage::HaltingAfterReset {
                        return Err(Error::TimedOut);
                    }
                    // Resetting the link frees a controller that is stuck.
                    self.write(bus, LINK_CONTROL, LINK_RESET)?;
                    return self.enter(bus, Stage::ForcingReset, RESET_US);
                }
                let command = self.read(bus, COMMAND)?;
                // What was just read may be a lie, so clear both bits.
                self.write(bus, COMMAND, command & !(RECEIVE | START))?;
                self.enter(bus, Stage::StoppingReceive, STOP_US)
            }
            Stage::ForcingReset => {
                if !self.time_is_up(bus) {
                    return Ok(Step::Again);
                }
                self.write(bus, LINK_CONTROL, LINK_NORMAL)?;
                self.halt(bus, Stage::HaltingAfterReset)
            }
            Stage::StoppingReceive => {
                if self.read(bus, COMMAND)? & RECEIVING != 0 {
                    return self.check_time(bus);
                }
                self.stage = Stage::Stopped;
                Ok(Step::Done)
            }
            _ => self.begin_stop(bus),
        }
    }

    fn start<B: Bus>(
        &mut self,
        bus: &mut B,
        limit_us: u64,
        found: &mut Identity,
    ) -> Result<Step, Error> {
        match self.stage {
            Stage::Stopped => self.begin_start(bus),
            Stage::Resetting => {
                if !self.time_is_up(bus) {
                    return Ok(Step::Again);
                }
                self.write(bus, LINK_CONTROL, LINK_NORMAL)?;
                self.enter(bus, Stage::Linking, LINK_US)
            }
            Stage::Linking => {
                if self.read(bus, LINK)? & 0xf != LINK_UP {
                    // An empty port looks like this too.
                    return self.check_time(bus).map_err(|_| Error::NoDrive);
                }
                // The controller passes on no news until these are cleared.
                self.clear_events(bus)?;
                self.enter(bus, Stage::SpinningUp, SPIN_UP_US)
            }
            Stage::SpinningUp => {
                if self.read(bus, TASK)? & (STATUS_BUSY | STATUS_WANTS_DATA) != 0 {
                    return self.check_time(bus);
                }
                // Such as a DVD drive, or a box with several drives in it.
                if self.read(bus, SIGNATURE)? != SATA_DRIVE {
                    return Err(Error::Unsupported);
                }
                self.clear_events(bus)?;
                let command = self.read(bus, COMMAND)?;
                self.write(bus, COMMAND, command | RECEIVE | START)?;
                let task = Task { data_at: ANSWER_AT, bytes: 512, ..simple(IDENTIFY) };
                self.ask(bus, &task, Stage::Identifying, limit_us)
            }
            _ => match self.check_alone(bus)? {
                None => self.check_time(bus),
                Some(0) => {
                    self.learn(bus, found)?;
                    self.stage = Stage::Running;
                    Ok(Step::Done)
                }
                Some(_) => Err(Error::Refused),
            },
        }
    }

    fn send<B: Bus>(
        &mut self,
        bus: &mut B,
        index: u32,
        command: &Command,
        bytes: u32,
    ) -> Result<Step, Error> {
        let (first, count, write) = match command {
            Command::Read { first, blocks } => (*first, *blocks, false),
            Command::Write(permit) => (permit.first(), permit.blocks(), true),
            Command::Flush | Command::Health => (0, 0, false),
        };
        // A slot beyond what the drive can queue has to wait for its own turn.
        let queued = index < self.depth && count > 0;
        let others = self.queued | self.good | self.dropped;
        let busy = self.alone != NOBODY || (!queued && others != 0);
        if busy || self.stage != Stage::Running {
            return Ok(Step::Again);
        }
        let command = match (command, queued) {
            (Command::Read { .. }, true) => READ_QUEUED,
            (Command::Read { .. }, false) => READ,
            (Command::Write(_), true) => WRITE_QUEUED,
            (Command::Write(_), false) => WRITE,
            (Command::Flush, _) => FLUSH,
            (Command::Health, _) => {
                self.ask_smart(bus, index, true)?;
                return Ok(Step::Done);
            }
        };
        let data_at = buffer_at(index);
        let task = Task { command, feature: 0, first, count, data_at, bytes, write };
        self.issue(bus, index, &task, queued)?;
        Ok(Step::Done)
    }

    fn collect<B: Bus>(&mut self, bus: &mut B) -> Result<Option<Finished>, Error> {
        match self.stage {
            Stage::Recovering => return self.recover(bus),
            Stage::ReadingLog => return self.read_log(bus),
            _ => {}
        }
        if self.alone != NOBODY {
            let index = self.alone;
            let Some(status) = self.check_alone(bus)? else { return Ok(None) };
            if status != 0 {
                self.failure = status;
                self.halt(bus, Stage::Recovering)?;
                return Ok(None);
            }
            if self.asking_status {
                // The drive answers by leaving the key as it was, or changing it.
                let key = bus.load32(LAST_ANSWER_AT + 4)? & 0xff_ff00;
                self.failing = key == SMART_KEY_FAILING;
                if key != SMART_KEY as u32 && !self.failing {
                    return Err(Error::BadAnswer);
                }
                self.ask_smart(bus, index, false)?;
                return Ok(None);
            }
            return Ok(Some(Finished { index, ending: Ending::Good }));
        }
        if self.good | self.dropped == 0 && self.queued != 0 {
            self.check_queued(bus)?;
        }
        let ending = if self.good != 0 { Ending::Good } else { Ending::Dropped };
        let list = if self.good != 0 { &mut self.good } else { &mut self.dropped };
        if *list == 0 {
            return Ok(None);
        }
        let index = list.trailing_zeros();
        *list &= !(1 << index);
        Ok(Some(Finished { index, ending }))
    }

    fn shut_down<B: Bus>(&mut self, bus: &mut B, _: bool, limit_us: u64) -> Result<Step, Error> {
        match self.stage {
            Stage::Flushing | Stage::GoingToSleep => match self.check_alone(bus)? {
                None => self.check_time(bus),
                Some(0) if self.stage == Stage::Flushing => {
                    self.ask(bus, &simple(STANDBY), Stage::GoingToSleep, limit_us)
                }
                Some(0) => Ok(Step::Done),
                Some(_) => Err(Error::Refused),
            },
            Stage::Running => self.ask(bus, &simple(FLUSH), Stage::Flushing, limit_us),
            _ => Err(Error::Broken), // in the middle of an error
        }
    }

    fn health<B: Bus>(&self, bus: &mut B, index: u32) -> Result<Health, Error> {
        let at = buffer_at(index);
        if !sums_to_zero(bus, at)? {
            return Err(Error::BadAnswer);
        }
        let mut health = Health {
            failing: self.failing,
            celsius: None,
            used_percent: None,
            power_on_hours: None,
            power_cycles: None,
            bytes_written: None,
            bad_blocks: None,
        };
        // Up to 30 figures of 12 bytes: a number that says which, and at 5 a value
        // of 6 bytes. No standard fixes them, so we use only those on which nearly
        // all makers agree.
        for i in 0..30 {
            let entry = at + 2 + 12 * i;
            let low = load16(bus, entry + 6)? << 8 | load8(bus, entry + 5)?;
            let value = low as u64 | (load8(bus, entry + 8)? as u64) << 24;
            match load8(bus, entry)? {
                9 => health.power_on_hours = Some(value & 0xff_ffff),
                12 => health.power_cycles = Some(value),
                194 => health.celsius = Some(low as i32 & 0xff),
                // Replaced, waiting to be replaced, and lost.
                5 | 197 | 198 => {
                    health.bad_blocks = Some(health.bad_blocks.unwrap_or(0) + value);
                }
                _ => {}
            }
        }
        Ok(health)
    }
}

/// Whether the 512 bytes of an answer add up to zero, as their last one ensures.
fn sums_to_zero<B: Bus>(bus: &mut B, at: u32) -> Result<bool, Error> {
    let mut sum = 0u32;
    for i in 0..HEALTH_BYTES / 4 {
        let word = bus.load32(at + 4 * i)?;
        sum += (word & 0xff) + (word >> 8 & 0xff) + (word >> 16 & 0xff) + (word >> 24);
    }
    Ok(sum & 0xff == 0)
}

/// Explains a drive's error byte.
fn bad(error: u32) -> Ending {
    // Could not read (bit 6), or could not find the block (bit 4).
    let damaged = error & (1 << 6 | 1 << 4) != 0;
    Ending::Bad(if damaged { Error::Damaged } else { Error::Refused })
}
