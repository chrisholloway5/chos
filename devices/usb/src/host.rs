//! The xHCI controller itself: starting it, giving it commands and reading its
//! events. It knows nothing about particular devices.
//!
//! Written from the public specification, "eXtensible Host Controller Interface
//! for Universal Serial Bus", revision 1.2.

use crate::layout::*;
use crate::ring::{NONE, Ring, zero};
use chos_bus::{Bus, BusError};

/// Why the controller was reset, or given up on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Fault {
    /// Its registers make no sense, or lie outside its window.
    BadRegisters = 1,
    /// It wants more shared memory than it was given.
    NotEnoughMemory = 2,
    /// It cannot reach the shared memory, or does not support 4,096-byte pages.
    CannotReachMemory = 3,
    /// It did not stop, reset or start in time.
    NotStarting = 4,
    /// It reported an error of its own, or stopped by itself.
    Broken = 5,
    /// It did not answer a command in time.
    NoAnswer = 6,
    /// Its answers did not match what we asked.
    Nonsense = 7,
    /// It is no longer there.
    Gone = 8,
    /// The driver itself asked for something outside its limits: a bug.
    DriverBug = 9,
}

impl From<BusError> for Fault {
    fn from(error: BusError) -> Self {
        match error {
            BusError::OutOfRange => Fault::DriverBug,
            BusError::Gone => Fault::Gone,
        }
    }
}

const WINDOW: u32 = 0;

// Register offsets, from the start of their own group.
const COMMAND: u32 = 0x00;
const STATE: u32 = 0x04;
const PAGE_SIZES: u32 = 0x08;
const COMMAND_RING: u32 = 0x18;
const CONTEXT_LIST: u32 = 0x30;
const CONFIG: u32 = 0x38;
const PORTS: u32 = 0x400;
const EVENT_TABLE_LEN: u32 = 0x28;
const EVENT_TABLE_AT: u32 = 0x30;
const EVENT_NEXT: u32 = 0x38;

const RUN: u32 = 1;
const RESET: u32 = 1 << 1;
const HALTED: u32 = 1;
const HOST_ERROR: u32 = 1 << 2;
const NOT_READY: u32 = 1 << 11;
const CONTROLLER_ERROR: u32 = 1 << 12;

const FIRMWARE_OWNS: u32 = 1 << 16;
const WE_OWN: u32 = 1 << 24;

// Bits of a port's register.
pub(crate) const PORT_CONNECTED: u32 = 1;
pub(crate) const PORT_ENABLED: u32 = 1 << 1;
pub(crate) const PORT_RESET: u32 = 1 << 4;
pub(crate) const PORT_POWER: u32 = 1 << 9;
pub(crate) const PORT_CONNECT_CHANGED: u32 = 1 << 17;
pub(crate) const PORT_ENABLE_CHANGED: u32 = 1 << 18;
const PORT_CHANGES: u32 = 0x7f << 17;
pub(crate) const PORT_WARM_RESET: u32 = 1 << 31;
/// Writing back anything else could switch the port off.
const PORT_KEEP: u32 = PORT_POWER | 3 << 14 | 7 << 25;

const MS: u64 = 1_000;
const COMMAND_LIMIT: u64 = 5_000 * MS;
const EVENT_COUNT: u32 = PAGE / TRB;
/// More answers than this that match nothing mean that the controller is lost.
const MAX_STRAYS: u32 = 1_000;

// Commands.
pub(crate) const ENABLE_SLOT: u32 = 9 << 10;
pub(crate) const DISABLE_SLOT: u32 = 10 << 10;
pub(crate) const ADDRESS_DEVICE: u32 = 11 << 10;
pub(crate) const CONFIGURE: u32 = 12 << 10;
pub(crate) const EVALUATE: u32 = 13 << 10;
pub(crate) const RESET_ENDPOINT: u32 = 14 << 10;
pub(crate) const STOP_ENDPOINT: u32 = 15 << 10;
pub(crate) const MOVE_ENDPOINT: u32 = 16 << 10;

/// How a command or a transfer ended.
pub(crate) mod code {
    pub const SUCCESS: u32 = 1;
    pub const STALL: u32 = 6;
    pub const SLOT_NOT_ENABLED: u32 = 11;
    pub const SHORT: u32 = 13;
    pub const UNDERRUN: u32 = 14;
    pub const OVERRUN: u32 = 15;
    pub const MISSED: u32 = 23;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Off,
    Handover,
    Halting,
    Resetting,
    Clearing,
    Starting,
    Running,
    Failed,
    // Switched off because we were asked to.
    Stopping,
    Stopped,
}

/// One transfer the controller says it has finished.
#[derive(Clone, Copy)]
pub(crate) struct Transfer {
    pub device: usize,
    pub endpoint: u32,
    pub pointer: u64,
    pub code: u32,
    /// Bytes that were asked for but not moved.
    pub left: u32,
}

pub(crate) enum News {
    None,
    /// Handled here already.
    Other,
    Port(u32),
    Transfer(Transfer),
}

pub(crate) struct Host {
    window_len: u32,
    pub phase: Phase,
    not_before: u64,
    deadline: u64,
    operational: u32,
    runtime: u32,
    doorbells: u32,
    ownership: u32,
    long_addresses: u32,
    pub context_len: u32,
    pub slots: u32,
    pub ports: u32,
    /// One bit for each port that is wired for USB 3.
    usb3: [u32; 8],
    spare: u32,
    cleared: u32,
    event: u32,
    cycle: u32,
    commands: Ring,
    command: u16,
    /// The answer to the last command.
    pub code: u32,
    pub slot: u32,
    pub strays: u32,
}

impl Host {
    pub const fn new(window_len: u32) -> Self {
        Host {
            window_len,
            phase: Phase::Off,
            not_before: 0,
            deadline: 0,
            operational: 0,
            runtime: 0,
            doorbells: 0,
            ownership: 0,
            long_addresses: 0,
            context_len: 32,
            slots: 0,
            ports: 0,
            usb3: [0; 8],
            spare: 0,
            cleared: 0,
            event: 0,
            cycle: 1,
            commands: Ring::EMPTY,
            command: NONE,
            code: 0,
            slot: 0,
            strays: 0,
        }
    }

    fn read<B: Bus>(&self, bus: &mut B, offset: u32) -> Result<u32, Fault> {
        self.check(offset)?;
        Ok(bus.read32(WINDOW, offset)?)
    }

    fn write<B: Bus>(&self, bus: &mut B, offset: u32, value: u32) -> Result<(), Fault> {
        self.check(offset)?;
        Ok(bus.write32(WINDOW, offset, value)?)
    }

    fn write_long<B: Bus>(&self, bus: &mut B, offset: u32, value: u64) -> Result<(), Fault> {
        self.check(offset)?;
        self.check(offset.saturating_add(4))?;
        Ok(bus.write64(WINDOW, offset, value)?)
    }

    /// Offsets come from the controller, so they are checked before the bus sees them.
    fn check(&self, offset: u32) -> Result<(), Fault> {
        let inside = offset.is_multiple_of(4) && offset < self.window_len & !3;
        if inside { Ok(()) } else { Err(Fault::BadRegisters) }
    }

    /// Takes the next step towards running. Returns at once if it must wait.
    pub fn advance<B: Bus>(&mut self, bus: &mut B, now: u64) -> Result<(), Fault> {
        if now < self.not_before {
            return Ok(());
        }
        match self.phase {
            Phase::Off => {
                self.explore(bus)?;
                if self.ownership != 0 {
                    let word = self.read(bus, self.ownership)?;
                    self.write(bus, self.ownership, word | WE_OWN)?;
                }
                self.enter(Phase::Handover, now, 1_000 * MS);
            }
            Phase::Handover => {
                if self.ownership != 0 {
                    let word = self.read(bus, self.ownership)?;
                    // Old firmware may never let go. Then we take it.
                    if word & FIRMWARE_OWNS != 0 && now < self.deadline {
                        return Ok(());
                    }
                    let at = self.ownership + 4;
                    let word = self.read(bus, at)?;
                    // No more calls into the firmware, and forget the pending ones.
                    self.write(bus, at, (word & !0xe011) | 0xe000_0000)?;
                }
                self.halt(bus, now)?;
            }
            Phase::Halting => {
                if self.read_state(bus)? & HALTED != 0 {
                    self.write(bus, self.operational + COMMAND, RESET)?;
                    self.enter(Phase::Resetting, now, 5_000 * MS);
                    // Some controllers dislike being read right after a reset.
                    self.not_before = now + MS;
                } else if now >= self.deadline {
                    return Err(Fault::NotStarting);
                }
            }
            Phase::Resetting => {
                let busy = self.read(bus, self.operational + COMMAND)? & RESET != 0;
                if !busy && self.read_state(bus)? & NOT_READY == 0 {
                    // Read what it can do once more, in case it was ill before.
                    self.explore(bus)?;
                    self.cleared = 0;
                    self.enter(Phase::Clearing, now, 0);
                } else if now >= self.deadline {
                    return Err(Fault::NotStarting);
                }
            }
            Phase::Clearing => {
                if self.cleared < self.spare {
                    zero(bus, SPARE + self.cleared * PAGE, PAGE)?;
                    self.cleared += 1;
                } else {
                    self.configure(bus)?;
                    self.enter(Phase::Starting, now, 100 * MS);
                }
            }
            Phase::Starting => {
                if self.read_state(bus)? & HALTED == 0 {
                    self.phase = Phase::Running;
                } else if now >= self.deadline {
                    return Err(Fault::NotStarting);
                }
            }
            Phase::Stopping => {
                let state = self.read_state(bus)?;
                if state & HALTED != 0 && state & NOT_READY == 0 {
                    self.phase = Phase::Stopped;
                } else if now >= self.deadline {
                    return Err(Fault::NotStarting);
                }
            }
            Phase::Running | Phase::Failed | Phase::Stopped => {}
        }
        Ok(())
    }

    fn enter(&mut self, phase: Phase, now: u64, limit: u64) {
        self.phase = phase;
        self.deadline = now + limit;
    }

    /// Stops the controller, so that it no longer touches our memory. The next
    /// steps then reset it and start again.
    pub fn halt<B: Bus>(&mut self, bus: &mut B, now: u64) -> Result<(), Fault> {
        self.command = NONE;
        self.strays = 0;
        self.not_before = 0;
        self.enter(Phase::Halting, now, 100 * MS);
        self.write(bus, self.operational + COMMAND, 0)
    }

    /// Switches the controller off, whatever it is doing.
    pub fn stop<B: Bus>(&mut self, bus: &mut B, now: u64) -> Result<(), Fault> {
        match self.phase {
            Phase::Off => self.phase = Phase::Stopped, // it was never touched
            Phase::Failed | Phase::Stopping | Phase::Stopped => {}
            Phase::Resetting => {
                // Nothing may be written until the reset is over, and after it the
                // controller is off.
                self.enter(Phase::Stopping, now, 5_000 * MS);
            }
            _ => {
                self.halt(bus, now)?;
                self.phase = Phase::Stopping;
            }
        }
        Ok(())
    }

    /// Gives up for good, and leaves the controller switched off.
    pub fn fail<B: Bus>(&mut self, bus: &mut B) {
        if self.operational != 0 {
            // It may be beyond listening, and there is nothing else to try.
            let _ = self.write(bus, self.operational + COMMAND, 0);
        }
        self.command = NONE;
        self.phase = Phase::Failed;
    }

    fn explore<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let first = self.read(bus, 0)?;
        if first == u32::MAX {
            return Err(Fault::Gone);
        }
        let limits = self.read(bus, 0x04)?;
        let more = self.read(bus, 0x08)?;
        let abilities = self.read(bus, 0x10)?;
        let doorbells = self.read(bus, 0x14)? & !3;
        let runtime = self.read(bus, 0x18)? & !31;

        let operational = first & 0xff;
        self.slots = (limits & 0xff).min(MAX_DEVICES as u32);
        self.ports = limits >> 24;
        self.long_addresses = abilities & 1;
        self.context_len = if abilities & 4 != 0 { 64 } else { 32 };
        self.spare = (more >> 21 & 31) << 5 | more >> 27;
        if operational < 0x20 || self.slots == 0 || self.ports == 0 {
            return Err(Fault::BadRegisters);
        }
        // Check the far end of each group once, here.
        self.check(operational)?;
        self.check(operational + PORTS + self.ports * 16 - 4)?;
        self.check(doorbells.saturating_add(self.slots * 4))?;
        self.check(runtime.saturating_add(EVENT_NEXT + 4))?;
        self.operational = operational;
        self.doorbells = doorbells;
        self.runtime = runtime;
        if self.spare > MAX_SPARE || SPARE + self.spare * PAGE > bus.memory_size() {
            return Err(Fault::NotEnoughMemory);
        }

        self.ownership = 0;
        self.usb3 = [0; 8];
        let mut at = (abilities >> 16) * 4;
        let mut seen = 0;
        while at != 0 && seen < 64 && self.check(at.saturating_add(12)).is_ok() {
            let word = self.read(bus, at)?;
            match word & 0xff {
                1 => self.ownership = at,
                2 if word >> 24 == 3 => {
                    let range = self.read(bus, at + 8)?;
                    let (first, count) = (range & 0xff, range >> 8 & 0xff);
                    let mut port = first;
                    while port < first + count && port <= self.ports {
                        self.usb3[port as usize / 32] |= 1 << (port % 32);
                        port += 1;
                    }
                }
                _ => {}
            }
            let step = (word >> 8 & 0xff) * 4;
            at = if step == 0 { 0 } else { at + step };
            seen += 1;
        }
        Ok(())
    }

    fn configure<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let base = self.operational;
        let last = bus.device_address(SPARE + self.spare * PAGE - 4)?;
        let start = bus.device_address(0)?;
        let too_high = self.long_addresses == 0 && (last | start) >> 32 != 0;
        if too_high || self.read(bus, base + PAGE_SIZES)? & 1 == 0 {
            return Err(Fault::CannotReachMemory);
        }

        zero(bus, 0, EVENTS + PAGE)?;
        let mut i = 0;
        while i < self.spare {
            let page = bus.device_address(SPARE + i * PAGE)?;
            bus.store64(SPARE_LIST + i * 8, page)?;
            i += 1;
        }
        if self.spare != 0 {
            let list = bus.device_address(SPARE_LIST)?;
            bus.store64(CONTEXTS, list)?;
        }
        let events = bus.device_address(EVENTS)?;
        bus.store64(EVENT_TABLE, events)?;
        bus.store32(EVENT_TABLE + 8, EVENT_COUNT)?;
        self.event = 0;
        self.cycle = 1;
        self.command = NONE;
        self.commands.reset(bus, COMMANDS, RING_LEN)?;
        bus.barrier();

        self.write(bus, base + CONFIG, self.slots)?;
        self.write_long(bus, base + CONTEXT_LIST, start)?;
        let commands = self.commands.start(bus)?;
        self.write_long(bus, base + COMMAND_RING, commands)?;
        self.write(bus, self.runtime + EVENT_TABLE_LEN, 1)?;
        self.write_long(bus, self.runtime + EVENT_NEXT, events)?;
        let table = bus.device_address(EVENT_TABLE)?;
        self.write_long(bus, self.runtime + EVENT_TABLE_AT, table)?;
        // Interrupts stay off: we look at the event queue on every poll.
        self.write(bus, base + COMMAND, RUN)
    }

    fn read_state<B: Bus>(&self, bus: &mut B) -> Result<u32, Fault> {
        let state = self.read(bus, self.operational + STATE)?;
        if state == u32::MAX { Err(Fault::Gone) } else { Ok(state) }
    }

    /// Is it still well, and answering?
    pub fn check_health<B: Bus>(&mut self, bus: &mut B, now: u64) -> Result<(), Fault> {
        if self.read_state(bus)? & (HALTED | HOST_ERROR | CONTROLLER_ERROR) != 0 {
            return Err(Fault::Broken);
        }
        if self.command != NONE && now >= self.deadline {
            return Err(Fault::NoAnswer);
        }
        if self.strays > MAX_STRAYS { Err(Fault::Nonsense) } else { Ok(()) }
    }

    pub fn next_news<B: Bus>(&mut self, bus: &mut B) -> Result<News, Fault> {
        let at = EVENTS + self.event * TRB;
        bus.barrier();
        let last = bus.load32(at + 12)?;
        if last & 1 != self.cycle {
            return Ok(News::None);
        }
        // The rest was written before the cycle bit, so it may only be read after.
        bus.barrier();
        let pointer = bus.load64(at)?;
        let state = bus.load32(at + 8)?;
        self.event += 1;
        if self.event == EVENT_COUNT {
            self.event = 0;
            self.cycle ^= 1;
        }

        let (slot, code) = (last >> 24, state >> 24);
        match last >> 10 & 63 {
            32 if slot >= 1 && slot <= self.slots && last & 4 == 0 => {
                return Ok(News::Transfer(Transfer {
                    device: slot as usize - 1,
                    endpoint: last >> 16 & 31,
                    pointer,
                    code,
                    left: state & 0xff_ffff,
                }));
            }
            33 if self.command != NONE && self.commands.position(bus, pointer)? == self.command => {
                self.command = NONE;
                self.code = code;
                self.slot = slot;
            }
            34 => {
                let port = pointer as u32 >> 24;
                if port >= 1 && port <= self.ports {
                    return Ok(News::Port(port));
                }
                self.strays += 1;
            }
            // Its event queue overflowed, so we have missed something.
            37 => return Err(Fault::Broken),
            // Other notices that need no answer.
            35 | 36 | 38 | 39 => {}
            _ => self.strays += 1,
        }
        Ok(News::Other)
    }

    /// Tells the controller how far we have read.
    pub fn finish_news<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let at = bus.device_address(EVENTS + self.event * TRB)?;
        self.write_long(bus, self.runtime + EVENT_NEXT, at | 1 << 3)
    }

    /// Gives the controller a command. Only one at a time: check `is_idle` first.
    pub fn send<B: Bus>(
        &mut self,
        bus: &mut B,
        now: u64,
        pointer: u64,
        last: u32,
    ) -> Result<(), Fault> {
        self.code = 0;
        self.slot = 0;
        let words = [pointer as u32, (pointer >> 32) as u32, 0, last];
        self.command = self.commands.push(bus, words)?;
        self.deadline = now + COMMAND_LIMIT;
        self.knock(bus, 0, 0)
    }

    pub fn is_idle(&self) -> bool {
        self.command == NONE
    }

    /// Tells the controller to look at a queue. Slot 0 is the command queue.
    pub fn knock<B: Bus>(&self, bus: &mut B, slot: u32, endpoint: u32) -> Result<(), Fault> {
        bus.barrier();
        self.write(bus, self.doorbells + slot * 4, endpoint)
    }

    fn port_at(&self, port: u32) -> u32 {
        self.operational + PORTS + (port - 1) * 16
    }

    pub fn port<B: Bus>(&self, bus: &mut B, port: u32) -> Result<u32, Fault> {
        let value = self.read(bus, self.port_at(port))?;
        if value == u32::MAX { Err(Fault::Gone) } else { Ok(value) }
    }

    /// Sets `bits` and leaves the rest of the port as it is.
    pub fn set_port<B: Bus>(&self, bus: &mut B, port: u32, bits: u32) -> Result<(), Fault> {
        let value = self.port(bus, port)?;
        self.write(bus, self.port_at(port), value & PORT_KEEP | bits)
    }

    /// Reads a port and marks its changes as seen.
    pub fn take_port<B: Bus>(&self, bus: &mut B, port: u32) -> Result<u32, Fault> {
        let value = self.port(bus, port)?;
        if value & PORT_CHANGES != 0 {
            let seen = value & (PORT_KEEP | PORT_CHANGES);
            self.write(bus, self.port_at(port), seen)?;
        }
        Ok(value)
    }

    pub fn is_usb3(&self, port: u32) -> bool {
        self.usb3[port as usize / 32 % 8] >> (port % 32) & 1 != 0
    }
}
