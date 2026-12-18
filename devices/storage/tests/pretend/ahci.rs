//! A pretend SATA drive behind an AHCI controller, written from the specification
//! and not from the driver. It stops the test if the driver breaks the rules.

use crate::world::{Core, Event, Handle, Model};
use chos_storage::{Ahci, Drive};

/// Not the first port, so that a mistake in finding its registers shows.
const PORT: u32 = 3;
const PORT_AT: u32 = 0x100 + PORT * 0x80;

const START: u32 = 1;
const RECEIVE: u32 = 1 << 4;
const READY: u32 = 0x50;
const ERROR: u32 = 0x51;

#[derive(Default)]
pub struct PretendAhci {
    control: u32,
    list: u64,
    received: u64,
    events: u32,
    command: u32,
    running: bool,
    task: u32,
    link_control: u32,
    link_up: bool,
    errors: u32,
    active: u32,
    issue: u32,
    /// Slots the drive works on.
    open: Vec<u32>,
    /// After a queued command failed: which one, and why. The drive then refuses
    /// everything until it is asked.
    failed: Option<(u32, u32)>,
}

struct Command {
    code: u32,
    feature: u32,
    count: u32,
    first: u64,
    /// Addresses and lengths.
    pieces: Vec<(u64, u32)>,
}

impl Command {
    fn is_write(&self) -> bool {
        [0x35, 0x61].contains(&self.code)
    }

    fn is_queued(&self) -> bool {
        [0x60, 0x61].contains(&self.code)
    }

    fn blocks(&self) -> u32 {
        if self.is_queued() { self.feature } else { self.count }
    }

    fn bytes(&self) -> u32 {
        self.pieces.iter().map(|piece| piece.1).sum()
    }
}

impl PretendAhci {
    fn clear(&mut self) {
        self.open.clear();
        self.active = 0;
        self.issue = 0;
    }

    fn set_command(&mut self, core: &mut Core, value: u32) {
        let value = value & !0xc000; // these two only report
        if value & START != 0 && self.command & START == 0 {
            assert!(value & RECEIVE != 0, "started without a place for answers");
            assert!(!core.honest() || !self.running && self.link_up, "started too early");
            self.running = true;
        }
        if value & START == 0 && self.command & START != 0 {
            let stuck = core.script.never_stops || core.script.stops_after_reset;
            if !stuck {
                self.running = false;
                self.clear();
            }
        }
        if value & RECEIVE == 0 && self.command & RECEIVE != 0 {
            assert!(!self.running, "took away the place for answers too early");
        }
        self.command = value;
    }

    fn set_link(&mut self, core: &mut Core, value: u32) {
        let (was, is) = (self.link_control & 0xf, value & 0xf);
        self.link_control = value;
        if is == 1 {
            self.link_up = false;
            self.task = 0x7f;
            self.failed = None;
            self.clear();
            core.allowed = None;
            core.events.push(Event::Stopped);
            if !core.script.never_stops {
                self.running = false;
            }
        }
        if was == 1 && is == 0 {
            self.link_up = !core.script.never_starts;
            self.events |= 1 << 6;
            self.errors |= 1 << 26;
        }
    }

    /// Reads a command from memory.
    fn take(&self, core: &Core, slot: u32) -> Command {
        let entry = self.list + slot as u64 * 32;
        let word = core.load(entry);
        assert_eq!(word & 0x1f, 5, "a message of the wrong length");
        assert_eq!(word & 0xffa0, 0, "unexpected flags");
        let table = core.load(entry + 8) as u64 | (core.load(entry + 12) as u64) << 32;
        assert_eq!(table % 128, 0);
        let message: [u32; 5] = std::array::from_fn(|i| core.load(table + 4 * i as u64));
        assert_eq!(message[0] & 0xffff, 0x8027, "not a command message");
        assert_eq!(message[1] >> 24, 0x40, "not by block number");
        let pieces = (0..(word >> 16) as u64).map(|i| {
            let at = table + 0x80 + 16 * i;
            let length = core.load(at + 12);
            assert_eq!(length >> 22, 0, "unexpected flags");
            (core.load(at) as u64 | (core.load(at + 4) as u64) << 32, length + 1)
        });
        let command = Command {
            code: message[0] >> 16 & 0xff,
            feature: message[0] >> 24 | message[2] >> 24 << 8,
            count: message[3] & 0xffff,
            first: (message[1] & 0xff_ffff) as u64 | ((message[2] & 0xff_ffff) as u64) << 24,
            pieces: pieces.collect(),
        };
        assert_eq!(word >> 6 & 1, command.is_write() as u32, "the wrong direction");
        command
    }

    /// Looks at a command the moment it arrives.
    fn check(&self, core: &mut Core, slot: u32) {
        let command = self.take(core, slot);
        // A liar may have said that this slot's last command is finished when it is not.
        let queued = self.active >> slot & 1 == 1;
        let matches = queued == command.is_queued();
        assert!(!core.honest() || matches, "queued, or not, by mistake");
        if command.is_queued() {
            assert!(!core.honest() || slot < core.script.depth, "more than the drive can queue");
            assert_eq!(command.count, slot << 3, "the wrong number for a queued command");
        }
        match command.code {
            0x25 | 0x35 | 0x60 | 0x61 => {
                core.check_blocks(command.is_write(), command.first, command.blocks());
                for (address, length) in &command.pieces {
                    core.check_buffer(*address, *length);
                }
                if core.honest() {
                    assert_eq!(command.bytes(), command.blocks() * core.script.block_bytes);
                }
            }
            0xea => core.events.push(Event::Flush),
            0xe0 => core.events.push(Event::ShutDown),
            0xb0 => {
                assert_eq!(command.first, 0xc2_4f00);
                assert!([0xd0, 0xda].contains(&command.feature), "forbidden SMART command");
            }
            0x2f => assert_eq!((command.first, command.count), (0x10, 1), "the wrong log"),
            0xec => {}
            code => panic!("forbidden command {code:#x}"),
        }
    }

    fn set_issue(&mut self, core: &mut Core, value: u32) {
        if !self.running {
            assert!(!core.honest(), "sent a command to a port that is stopped");
            return;
        }
        for slot in (0..32).filter(|slot| value >> slot & 1 == 1) {
            let queued = self.active >> slot & 1 == 1;
            if core.honest() {
                assert_eq!(self.issue >> slot & 1, 0, "used a slot that is still open");
                let others = self.open.iter().any(|&slot| self.active >> slot & 1 != queued as u32);
                assert!(!others, "mixed queued commands with others");
                assert!(queued || self.open.is_empty(), "two commands that cannot be queued");
            }
            self.check(core, slot);
            self.issue |= 1 << slot;
            self.open.push(slot);
        }
    }

    fn identity(&self, core: &Core) -> Vec<u8> {
        let mut page = vec![0u8; 512];
        let mut set = |i: usize, value: u32| {
            page[2 * i..2 * i + 2].copy_from_slice(&(value as u16).to_le_bytes());
        };
        for i in 0..10 {
            let [a, b] = [core.script.serial[2 * i], core.script.serial[2 * i + 1]];
            set(10 + i, (a as u32) << 8 | b as u32);
        }
        for i in 0..20 {
            set(27 + i, 0x2020);
        }
        let depth = core.script.depth;
        set(75, depth.saturating_sub(1));
        set(76, ((depth > 0) as u32) << 8);
        set(83, 1 << 14 | 1 << 13 | 1 << 10);
        set(85, 1 << 5 | 1);
        for i in 0..4 {
            set(100 + i, (core.script.blocks >> (16 * i)) as u32);
        }
        if core.script.block_bytes == 512 {
            set(106, 1 << 14 | 1 << 13 | 3); // the usual: 4,096 inside, 512 outside
        } else {
            set(106, 1 << 14 | 1 << 12);
            set(117, core.script.block_bytes / 2);
        }
        set(255, 0xa5);
        seal(page)
    }

    /// Returns the error, or zero.
    fn carry_out(&mut self, core: &mut Core, slot: u32) -> u32 {
        let command = self.take(core, slot);
        let address = command.pieces.first().map_or(0, |piece| piece.0);
        match command.code {
            0xec => core.answer_page(0xec, address, self.identity(core)),
            0x25 | 0x35 | 0x60 | 0x61 => {
                if core.is_bad(command.first, command.blocks()) {
                    return 1 << 6;
                }
                let pages: Vec<u64> = command.pieces.iter().map(|piece| piece.0).collect();
                if core.honest() {
                    core.transfer(command.is_write(), command.first, command.blocks(), &pages);
                }
            }
            0xea if core.script.fail_flush => return 1 << 2,
            0x2f => {
                let Some((slot, why)) = self.failed.filter(|_| !core.script.no_error_log) else {
                    return 1 << 2;
                };
                let mut page = vec![0; 512];
                page[0] = slot as u8;
                page[2] = ERROR as u8;
                page[3] = why as u8;
                self.failed = None;
                core.answer_page(0x2f, address, seal(page));
            }
            0xb0 if command.feature == 0xda => {
                let key = core.say(if core.script.failing { 0x2c_f400 } else { 0xc2_4f00 });
                core.store(self.received + 0x44, key);
            }
            0xb0 => {
                let mut page = vec![0; 512];
                let figures = [(194, 0x2a00_0000_0025u64), (9, 1234), (12, 56), (5, 3), (197, 2)];
                for (i, (which, value)) in figures.into_iter().enumerate() {
                    let at = 2 + 12 * i;
                    page[at] = which;
                    page[at + 5..at + 11].copy_from_slice(&value.to_le_bytes()[..6]);
                }
                core.answer_page(0xb0, address, seal(page));
            }
            _ => {}
        }
        // For queued commands the specification leaves this open.
        let count = if command.is_queued() { 0x77 } else { core.say(command.bytes()) };
        core.store(self.list + slot as u64 * 32 + 4, count);
        0
    }

    fn finish(&mut self, core: &mut Core, slot: u32) {
        let queued = self.active >> slot & 1 == 1;
        // In this state the drive answers only the question of what went wrong.
        let refuses = self.failed.is_some() && self.take(core, slot).code != 0x2f;
        let mut error = if refuses { 1 << 2 } else { self.carry_out(core, slot) };
        if core.random.chance(core.script.chaos) {
            error = core.random.next() as u32 & 0xff;
        }
        if error == 0 {
            self.task = READY;
            self.issue &= !(1 << slot);
            self.active &= !(1 << slot);
            self.events |= if queued { 1 << 3 } else { 1 };
            if core.script.false_alarm {
                self.events |= 1 << 30;
            }
            return;
        }
        if queued {
            self.failed = Some((slot, error));
        }
        self.open.clear(); // the drive drops all others
        self.task = ERROR | error << 8;
        self.events |= 1 << 30;
    }
}

/// Makes the 512 bytes add up to zero.
fn seal(mut page: Vec<u8>) -> Vec<u8> {
    page[511] = 0;
    page[511] = page.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)).wrapping_neg();
    page
}

impl Model for PretendAhci {
    type Hardware = Ahci;
    const WINDOW: u32 = 5;
    const STEADY: u32 = u32::MAX; // there is none

    fn driver(bus: Handle<Self>, limit_us: u64) -> Drive<Handle<Self>, Ahci> {
        chos_storage::sata(bus, PORT, limit_us)
    }

    fn read(&mut self, core: &Core, offset: u32) -> u32 {
        match offset {
            // Queued commands, 32 slots, 6 ports, and normally 64-bit addresses.
            0x00 => return (!core.script.narrow as u32) << 31 | 1 << 30 | 31 << 8 | 5,
            0x04 => return self.control,
            0x0c => return 0b11_1111,
            0x24 => return 1,
            0x28 => return 0,
            _ => {}
        }
        assert!((PORT_AT..PORT_AT + 0x80).contains(&offset), "read of register {offset:#x}");
        match offset - PORT_AT {
            0x10 => self.events,
            0x18 => {
                let receiving = self.command & RECEIVE != 0;
                self.command | (receiving as u32) << 14 | (self.running as u32) << 15
            }
            0x20 => self.task,
            0x24 => 0x101,
            0x28 => self.link_up as u32 * 0x123,
            0x34 => self.active,
            0x38 => self.issue,
            other => panic!("read of port register {other:#x}"),
        }
    }

    fn write(&mut self, core: &mut Core, offset: u32, value: u32) {
        let low = |wide: u64| wide & !0xffff_ffff | value as u64;
        let high = |wide: u64| wide & 0xffff_ffff | (value as u64) << 32;
        if offset == 0x04 {
            // Resetting the whole controller would hurt the other ports.
            assert!(value & 1 == 0 && value >> 31 == 1, "reset the whole controller");
            self.control = value;
            return;
        }
        if offset == 0x28 && !core.honest() {
            return; // it was told that the firmware still owns the controller
        }
        assert!((PORT_AT..PORT_AT + 0x80).contains(&offset), "touched another port: {offset:#x}");
        let register = offset - PORT_AT;
        if register < 0x10 {
            assert!(!self.running && self.command & RECEIVE == 0, "moved memory in use");
        }
        match register {
            0x00 => self.list = low(self.list),
            0x04 => self.list = high(self.list),
            0x08 => self.received = low(self.received),
            0x0c => self.received = high(self.received),
            0x10 => self.events &= !value,
            0x14 => assert_eq!(value, 0, "asked for interrupts"),
            0x18 => self.set_command(core, value),
            0x2c => self.set_link(core, value),
            0x30 => self.errors &= !value,
            0x34 => self.active |= value,
            0x38 => self.set_issue(core, value),
            _ => panic!("write to port register {register:#x}"),
        }
    }

    fn swap(&mut self) {
        self.events |= 1 << 6 | 1 << 22;
        self.errors |= 1 << 26 | 1 << 16;
    }

    fn forget(&mut self) {
        *self = PretendAhci { task: READY, link_up: true, ..PretendAhci::default() };
    }

    fn tick(&mut self, core: &mut Core) {
        // The drive reports for duty once the driver has cleared the link's news.
        if self.link_up && self.task == 0x7f && self.errors == 0 {
            self.task = READY;
        }
        while !self.open.is_empty() && !core.script.mute && core.random.below(3) > 0 {
            // Queued commands end in any order.
            let n = core.random.below(self.open.len() as u64) as usize;
            let slot = self.open.remove(n);
            if !core.random.chance(core.script.chaos) {
                self.finish(core, slot);
            }
        }
    }
}
