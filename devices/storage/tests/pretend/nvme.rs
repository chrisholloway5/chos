//! A pretend NVMe drive, written from the specification and not from the driver.
//! It stops the test if the driver breaks the rules.

use crate::world::{Core, Event, Handle, Model};
use chos_storage::{Drive, Nvme};

#[derive(Default, Clone, Copy)]
struct Queue {
    commands: u64,
    answers: u64,
    size: u32,
    /// The next command to take.
    head: u32,
    /// The next answer to give, and the mark that says it is new.
    tail: u32,
    phase: u32,
    /// How far the driver has read the answers.
    read: u32,
}

#[derive(Default)]
pub struct PretendNvme {
    config: u32,
    ready: bool,
    shut_down: bool,
    sizes: u32,
    admin: [u32; 4],
    queues: [Queue; 2],
    open: Vec<(usize, [u32; 16])>,
}

impl PretendNvme {
    fn stop(&mut self, core: &mut Core) {
        self.ready = false;
        self.shut_down = false;
        self.queues = [Queue::default(); 2];
        self.open.clear();
        core.allowed = None;
        core.events.push(Event::Stopped);
    }

    fn set_config(&mut self, core: &mut Core, value: u32) {
        let (was, is) = (self.config & 1, value & 1);
        self.config = value;
        if was == 1 && is == 0 && !core.script.never_stops {
            self.stop(core);
        }
        if was == 0 && is == 1 {
            assert_eq!(value >> 16 & 0xff, 0x46, "the wrong entry sizes");
            assert_eq!(value >> 4 & 0x3ff, 0, "not pages of 4,096 bytes and normal commands");
            let size = (self.sizes & 0xfff) + 1;
            assert_eq!(self.sizes >> 16, size - 1);
            let wide = |low: u32, high: u32| (high as u64) << 32 | low as u64;
            let commands = wide(self.admin[0], self.admin[1]);
            let answers = wide(self.admin[2], self.admin[3]);
            self.queues[0] = Queue { commands, answers, size, phase: 1, ..Queue::default() };
            self.ready = !core.script.never_starts;
        }
        if value >> 14 & 3 == 1 && !self.shut_down && self.ready {
            assert!(!core.honest() || self.open.is_empty(), "shut down with requests still open");
            self.shut_down = true;
            core.events.push(Event::ShutDown);
        }
    }

    fn ring(&mut self, core: &mut Core, doorbell: u32, value: u32) {
        let (id, answers) = ((doorbell / 2) as usize, doorbell % 2 == 1);
        let queue = &mut self.queues[id];
        if !self.ready || queue.size == 0 {
            assert!(!core.honest(), "rang the doorbell of a queue that is not there");
            return;
        }
        assert!(value < queue.size, "a doorbell value beyond the queue");
        if answers {
            queue.read = value;
            return;
        }
        while queue.head != value {
            let at = queue.commands + queue.head as u64 * 64;
            let command = std::array::from_fn(|i| core.load(at + 4 * i as u64));
            queue.head = (queue.head + 1) % queue.size;
            self.open.push((id, command));
            check(core, id, &command);
        }
        assert!(self.open.len() <= 17, "more commands open than there are slots");
    }

    fn answer(&mut self, core: &mut Core, id: usize, command: &[u32; 16], status: u32) {
        let queue = &mut self.queues[id];
        let next = (queue.tail + 1) % queue.size;
        if next == queue.read {
            assert!(!core.honest() || core.script.repeat, "the answer queue is full");
            return;
        }
        let mut number = command[0] >> 16;
        if core.random.chance(core.script.chaos) {
            number = core.random.nasty(number) & 0xffff;
        }
        let status = if core.random.chance(core.script.chaos) {
            core.random.next() as u32 & 0x7fff
        } else {
            status
        };
        let at = queue.answers + queue.tail as u64 * 16;
        // Junk where the driver should not look.
        core.store(at, 0x5555_5555);
        core.store(at + 8, u32::MAX);
        core.store(at + 12, number | queue.phase << 16 | status << 17);
        queue.tail = next;
        if next == 0 {
            queue.phase ^= 1;
        }
        core.answers += 1;
    }

    fn carry_out(&mut self, core: &mut Core, id: usize, command: &[u32; 16]) -> u32 {
        let opcode = command[0] & 0xff;
        if id == 0 {
            self.manage(core, opcode, command);
            return 0;
        }
        if opcode == 0 {
            return if core.script.fail_flush { 0x006 } else { 0 };
        }
        let (first, blocks) = range(command);
        if core.is_bad(first, blocks) {
            return if opcode == 1 { 0x280 } else { 0x281 };
        }
        // A liar may have given a false block size. Then there is no telling which
        // pages the driver meant.
        if core.honest() {
            let pages = pages(core, command, blocks * core.script.block_bytes);
            core.transfer(opcode == 1, first, blocks, &pages);
        }
        0
    }

    fn manage(&mut self, core: &mut Core, opcode: u32, command: &[u32; 16]) {
        let address = command[6] as u64 | (command[7] as u64) << 32;
        let mut page = vec![0; 4096];
        match (opcode, command[10] & 0xff) {
            (0x06, 1) => {
                page[4..24].copy_from_slice(&core.script.serial);
                page[24..64].fill(b' ');
                page[24..36].copy_from_slice(b"Pretend NVMe");
                page[64..72].copy_from_slice(b"1.0     ");
                page[77] = 3; // 8 pages at most
                page[512] = 0x66;
                page[513] = 0x44;
                page[525] = 1;
                core.answer_page(1, address, page);
            }
            (0x06, 2) => {
                page[0] = 1;
                core.answer_page(2, address, page);
            }
            (0x06, 0) => {
                page[..8].copy_from_slice(&core.script.blocks.to_le_bytes());
                page[25] = 1;
                page[26] = 1; // the second format
                page[128 + 2] = 99; // the first one is a trap
                page[132 + 2] = core.script.block_bytes.trailing_zeros() as u8;
                core.answer_page(0, address, page);
            }
            (0x02, 2) => {
                page.truncate(512);
                page[0] = if core.script.failing { 4 } else { 2 };
                page[1..3].copy_from_slice(&310u16.to_le_bytes());
                page[5] = 7;
                page[48..56].copy_from_slice(&1000u64.to_le_bytes());
                page[112] = 12;
                page[128] = 34;
                page[160] = 5;
                page[168] = 1; // more than fits in 64 bits
                core.check_buffer(address, 512);
                core.answer_page(100, address, page);
            }
            (0x09, 7) => assert_eq!(command[11], 0),
            (0x05, _) => {
                let size = (command[10] >> 16) + 1;
                self.queues[1] = Queue { answers: address, size, phase: 1, ..Queue::default() };
            }
            (0x01, _) => {
                assert_eq!(command[11], 1 << 16 | 1, "not joined to the answer queue");
                // A liar may have said that this queue exists when it does not.
                assert!(!core.honest() || self.queues[1].size == (command[10] >> 16) + 1);
                self.queues[1].commands = address;
            }
            _ => panic!("an unexpected question"),
        }
    }
}

fn range(command: &[u32; 16]) -> (u64, u32) {
    (command[10] as u64 | (command[11] as u64) << 32, (command[12] & 0xffff) + 1)
}

/// Follows the addresses in a command, as the specification says.
fn pages(core: &Core, command: &[u32; 16], bytes: u32) -> Vec<u64> {
    let wide = |i: usize| command[i] as u64 | (command[i + 1] as u64) << 32;
    let count = bytes.div_ceil(4096);
    let mut pages = vec![wide(6)];
    if count == 2 {
        pages.push(wide(8));
    }
    if count > 2 {
        for i in 0..count as u64 - 1 {
            let at = wide(8) + 8 * i;
            pages.push(core.load(at) as u64 | (core.load(at + 4) as u64) << 32);
        }
    }
    for (i, page) in pages.iter().enumerate() {
        assert_eq!(page % 4096, 0, "not the start of a page");
        core.check_buffer(*page, (bytes - 4096 * i as u32).min(4096));
    }
    pages
}

/// Looks at a command the moment it arrives.
fn check(core: &mut Core, id: usize, command: &[u32; 16]) {
    let opcode = command[0] & 0xff;
    assert_eq!(command[0] >> 8 & 0xff, 0, "unexpected flags");
    for i in [2, 3, 4, 5, 13, 14, 15] {
        assert_eq!(command[i], 0, "word {i} of a command should be empty");
    }
    if id == 0 {
        assert!([1, 2, 5, 6, 9].contains(&opcode), "forbidden management command {opcode:#x}");
        return;
    }
    match opcode {
        0 => core.events.push(Event::Flush),
        1 | 2 => {
            assert_eq!(command[12] >> 16, 0, "unexpected flags");
            let (first, blocks) = range(command);
            core.check_blocks(opcode == 1, first, blocks);
            if core.honest() {
                assert_eq!(command[1], 1, "the wrong namespace");
                pages(core, command, blocks * core.script.block_bytes);
            }
        }
        _ => panic!("forbidden command {opcode:#x}"),
    }
}

impl Model for PretendNvme {
    type Hardware = Nvme;
    const WINDOW: u32 = 0;
    /// Says where the doorbells are.
    const STEADY: u32 = 0x04;

    fn driver(bus: Handle<Self>, limit_us: u64) -> Drive<Handle<Self>, Nvme> {
        chos_storage::nvme(bus, limit_us)
    }

    fn read(&mut self, _: &Core, offset: u32) -> u32 {
        match offset {
            // Queues of 1,024, up to 2 s to start or stop, doorbells 8 bytes apart.
            0x00 => 1023 | 4 << 24,
            0x04 => 1 | 1 << 5,
            0x14 => self.config,
            0x1c => self.ready as u32 | (self.shut_down as u32) << 3,
            _ => panic!("read of register {offset:#x}"),
        }
    }

    fn write(&mut self, core: &mut Core, offset: u32, value: u32) {
        match offset {
            0x0c => assert_eq!(value, u32::MAX, "left interrupts on"),
            0x14 => self.set_config(core, value),
            0x24 => self.sizes = value,
            0x28..0x38 => {
                assert!(!self.ready, "moved the queues of a running drive");
                self.admin[(offset as usize - 0x28) / 4] = value;
            }
            0x1000..0x1020 if offset.is_multiple_of(8) => {
                self.ring(core, (offset - 0x1000) / 8, value);
            }
            _ => panic!("write to register {offset:#x}"),
        }
    }

    fn tick(&mut self, core: &mut Core) {
        if core.script.stray && self.queues[1].size > 0 {
            core.script.stray = false;
            self.answer(core, 1, &[0; 16], 0);
        }
        while !self.open.is_empty() && !core.script.mute && core.random.below(3) > 0 {
            // In any order it likes.
            let n = core.random.below(self.open.len() as u64) as usize;
            let (id, command) = self.open.remove(n);
            if core.random.chance(core.script.chaos) {
                continue; // forgotten
            }
            let status = self.carry_out(core, id, &command);
            self.answer(core, id, &command, status);
            if core.script.repeat || core.random.chance(core.script.chaos) {
                self.answer(core, id, &command, status);
            }
        }
    }
}
