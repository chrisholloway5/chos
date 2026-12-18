//! The NVMe controller, from the NVM Express Base Specification.
//!
//! It has two pairs of queues: one for managing the drive and one for requests.
//! We write a command into a queue and ring its doorbell. The drive writes an
//! answer into the matching answer queue, which we read from memory.

use crate::hardware::*;
use chos_bus::Bus;

// Registers, all in window 0.
const WINDOW: u32 = 0;
const CAP: u32 = 0x00;
const INTERRUPTS_OFF: u32 = 0x0c;
const CC: u32 = 0x14;
const CSTS: u32 = 0x1c;
const QUEUE_SIZES: u32 = 0x24;
const ADMIN_COMMANDS: u32 = 0x28;
const ADMIN_ANSWERS: u32 = 0x30;
const DOORBELLS: u32 = 0x1000;

const CC_ENABLE: u32 = 1;
/// Commands of 64 bytes (2^6), answers of 16 (2^4), pages of 4,096.
const CC_SIZES: u32 = 6 << 16 | 4 << 20;
const CC_SHUT_DOWN: u32 = 1 << 14;
const CC_SHUT_DOWN_MASK: u32 = 3 << 14;
const CSTS_READY: u32 = 1;
const CSTS_FATAL: u32 = 1 << 1;
const CSTS_SHUT_DOWN_MASK: u32 = 3 << 2;
const CSTS_SHUT_DOWN_DONE: u32 = 2 << 2;
/// What every register reads as when the device is not there.
const ABSENT: u32 = u32::MAX;

// Every command this driver can send. Nothing that formats or erases is here.
const FLUSH: u32 = 0x00;
const WRITE: u32 = 0x01;
const READ: u32 = 0x02;
const MAKE_COMMAND_QUEUE: u32 = 0x01;
const GET_LOG: u32 = 0x02;
const MAKE_ANSWER_QUEUE: u32 = 0x05;
const IDENTIFY: u32 = 0x06;
const SET_FEATURE: u32 = 0x09;

const HEALTH_LOG: u32 = 0x02;
const QUEUE_COUNT: u32 = 0x07;
const ALL_NAMESPACES: u32 = u32::MAX;

// Four pages of queues, one of address lists, one for answers about the drive.
const LISTS_AT: u32 = 4 * PAGE;
const ANSWER_AT: u32 = 5 * PAGE;
/// Room for the address of every page in one slot.
const LIST_BYTES: u32 = 8 * (SLOT_BYTES / PAGE);

/// A queue holds one entry fewer than its size. With more entries than slots,
/// ours can never be full.
const ENTRIES: u32 = 2 * SLOTS as u32;

/// Added to the time the drive says it needs to start or stop, in case it claims
/// to need none at all.
const EXTRA_US: u64 = 1_000_000;

const NOBODY: u32 = u32::MAX;
/// The slot number of our own commands.
const OURSELVES: u32 = SLOTS as u32;
/// How many low bits of a command's number say whose it is.
const SLOT_BITS: u32 = 5;

struct Queue {
    id: u32,
    tail: u32,
    head: u32,
    /// The drive flips this bit in its answers each time it goes round the queue.
    phase: u32,
}

impl Queue {
    const fn new(id: u32) -> Self {
        Queue { id, tail: 0, head: 0, phase: 1 }
    }

    fn commands_at(&self) -> u32 {
        self.id * 2 * PAGE
    }

    fn answers_at(&self) -> u32 {
        self.commands_at() + PAGE
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Idle = 0,
    /// Waiting until a controller that is still starting can be stopped.
    Settling,
    Stopping,
    Stopped,
    Enabling,
    AskController,
    AskQueueCount,
    AskNamespaces,
    AskNamespace,
    MakeAnswerQueue,
    MakeCommandQueue,
    Running,
    Flushing,
    ShuttingDown,
}

pub struct Nvme {
    stage: Stage,
    deadline: u64,
    ready_us: u64,
    /// Bytes between doorbells.
    stride: u32,
    admin: Queue,
    requests: Queue,
    namespace: u32,
    /// The number each slot's command was sent under, or 0. An answer with any
    /// other number is stale, repeated or invented. The last one is for ourselves.
    sent: [u32; SLOTS + 1],
    counter: u32,
    /// The slot whose command is in the admin queue, or `NOBODY`.
    admin_user: u32,
    admin_sent: u32,
    /// The flush before shutting down did not work.
    save_failed: bool,
}

/// The parts of a command that differ. The rest of its 64 bytes are zero.
struct Entry {
    opcode: u32,
    namespace: u32,
    /// Where in shared memory the data is, if there is any.
    data_at: u32,
    bytes: u32,
    words: [u32; 3],
}

impl Nvme {
    pub(crate) const fn new() -> Self {
        Nvme {
            stage: Stage::Idle,
            deadline: 0,
            ready_us: 0,
            stride: 4,
            admin: Queue::new(0),
            requests: Queue::new(1),
            namespace: 0,
            sent: [0; SLOTS + 1],
            counter: 0,
            admin_user: NOBODY,
            admin_sent: 0,
            save_failed: false,
        }
    }

    fn enter<B: Bus>(&mut self, bus: &mut B, stage: Stage, limit_us: u64) -> Result<Step, Error> {
        self.stage = stage;
        self.deadline = bus.now_us().saturating_add(limit_us);
        Ok(Step::Again)
    }

    fn check_time<B: Bus>(&self, bus: &mut B) -> Result<Step, Error> {
        if bus.now_us() > self.deadline { Err(Error::TimedOut) } else { Ok(Step::Again) }
    }

    fn status<B: Bus>(bus: &mut B) -> Result<u32, Error> {
        match bus.read32(WINDOW, CSTS)? {
            ABSENT => Err(Error::NoDrive),
            status => Ok(status),
        }
    }

    fn disable<B: Bus>(&mut self, bus: &mut B) -> Result<Step, Error> {
        // Also clears the shut-down bits, or the next start would not work.
        let config = bus.read32(WINDOW, CC)? & !(CC_ENABLE | CC_SHUT_DOWN_MASK);
        bus.write32(WINDOW, CC, config)?;
        self.enter(bus, Stage::Stopping, self.ready_us)
    }

    /// Checks that we can use this controller, and switches it on.
    fn enable<B: Bus>(&mut self, bus: &mut B) -> Result<Step, Error> {
        let cap = bus.read64(WINDOW, CAP)?;
        let largest_queue = (cap & 0xffff) as u32 + 1;
        let ordinary_commands = cap >> 37 & 1 == 1;
        let small_pages = cap >> 48 & 0xf == 0;
        if largest_queue < ENTRIES || !ordinary_commands || !small_pages {
            return Err(Error::Unsupported);
        }
        self.stride = 4 << (cap >> 32 & 0xf);
        self.admin = Queue::new(0);
        self.requests = Queue::new(1);
        self.sent = [0; SLOTS + 1];
        self.admin_user = NOBODY;
        self.save_failed = false;
        // The phase bit marks a new answer, so old answers must go.
        zero(bus, self.admin.answers_at(), ENTRIES * 16)?;
        zero(bus, self.requests.answers_at(), ENTRIES * 16)?;
        bus.barrier();

        bus.write32(WINDOW, INTERRUPTS_OFF, u32::MAX)?;
        bus.write32(WINDOW, QUEUE_SIZES, (ENTRIES - 1) << 16 | (ENTRIES - 1))?;
        let commands = bus.device_address(self.admin.commands_at())?;
        bus.write64(WINDOW, ADMIN_COMMANDS, commands)?;
        let answers = bus.device_address(self.admin.answers_at())?;
        bus.write64(WINDOW, ADMIN_ANSWERS, answers)?;
        bus.write32(WINDOW, CC, CC_SIZES)?;
        bus.write32(WINDOW, CC, CC_SIZES | CC_ENABLE)?;
        self.enter(bus, Stage::Enabling, self.ready_us)
    }

    /// Puts a command in a queue and tells the drive. There is room: see `ENTRIES`.
    fn push<B: Bus>(
        &mut self,
        bus: &mut B,
        admin: bool,
        slot: u32,
        entry: &Entry,
    ) -> Result<(), Error> {
        // Recognises the answer. Never zero, and fits in 16 bits.
        self.counter = self.counter % 0x7ff + 1;
        let number = self.counter << SLOT_BITS | slot;

        let queue = if admin { &mut self.admin } else { &mut self.requests };
        let at = queue.commands_at() + queue.tail * 64;
        bus.store32(at, entry.opcode | number << 16)?;
        bus.store32(at + 4, entry.namespace)?;
        zero(bus, at + 8, 56)?;
        // The address of the first page goes in the command. A second one fits
        // beside it. With more pages, a list of the others goes there instead.
        let pages = entry.bytes.div_ceil(PAGE);
        if pages > 0 {
            let address = bus.device_address(entry.data_at)?;
            bus.store64(at + 24, address)?;
        }
        if pages == 2 {
            let address = bus.device_address(entry.data_at + PAGE)?;
            bus.store64(at + 32, address)?;
        } else if pages > 2 {
            let list = LISTS_AT + slot * LIST_BYTES;
            for page in 1..pages {
                let address = bus.device_address(entry.data_at + page * PAGE)?;
                bus.store64(list + (page - 1) * 8, address)?;
            }
            let address = bus.device_address(list)?;
            bus.store64(at + 32, address)?;
        }
        for (i, word) in entry.words.iter().enumerate() {
            bus.store32(at + 40 + 4 * i as u32, *word)?;
        }
        queue.tail = (queue.tail + 1) % ENTRIES;
        let (tail, doorbell) = (queue.tail, DOORBELLS + 2 * queue.id * self.stride);
        if admin {
            self.admin_user = slot;
            self.admin_sent = number;
        } else {
            self.sent[slot as usize] = number;
        }
        // The command must be complete in memory before the drive hears of it.
        bus.barrier();
        bus.write32(WINDOW, doorbell, tail)?;
        Ok(())
    }

    /// Takes the next answer from a queue: the command's number and its status.
    fn pop<B: Bus>(&mut self, bus: &mut B, admin: bool) -> Result<Option<(u32, u32)>, Error> {
        let queue = if admin { &mut self.admin } else { &mut self.requests };
        // This one word holds all we need. The others say how far the drive has
        // read our commands, which does not matter because our queue is never full.
        let word = bus.load32(queue.answers_at() + queue.head * 16 + 12)?;
        if word >> 16 & 1 != queue.phase {
            return Ok(None);
        }
        // The data came before the answer. Make sure we see it.
        bus.barrier();
        queue.head += 1;
        if queue.head == ENTRIES {
            queue.head = 0;
            queue.phase ^= 1;
        }
        bus.write32(WINDOW, DOORBELLS + (2 * queue.id + 1) * self.stride, queue.head)?;
        Ok(Some((word & 0xffff, word >> 17)))
    }

    /// Takes the answer to the one command in the admin queue.
    fn pop_admin<B: Bus>(&mut self, bus: &mut B) -> Result<Option<Finished>, Error> {
        if self.admin_user == NOBODY {
            return Ok(None);
        }
        let Some((number, status)) = self.pop(bus, true)? else { return Ok(None) };
        if number != self.admin_sent {
            return Err(Error::BadAnswer);
        }
        let index = self.admin_user;
        self.admin_user = NOBODY;
        Ok(Some(Finished { index, ending: ending(status) }))
    }

    /// Takes the answer to one request. They come in any order.
    fn pop_request<B: Bus>(&mut self, bus: &mut B) -> Result<Option<Finished>, Error> {
        let Some((number, status)) = self.pop(bus, false)? else { return Ok(None) };
        let index = number & ((1 << SLOT_BITS) - 1);
        match self.sent.get_mut(index as usize) {
            // Zero is what a slot with nothing open holds, not a real number.
            Some(sent) if number != 0 && *sent == number => *sent = 0,
            _ => return Err(Error::BadAnswer),
        }
        Ok(Some(Finished { index, ending: ending(status) }))
    }

    /// Sends the question for one stage of the start-up.
    fn ask<B: Bus>(&mut self, bus: &mut B, stage: Stage, limit_us: u64) -> Result<Step, Error> {
        let size_and_id = (ENTRIES - 1) << 16 | 1;
        let (mut namespace, mut data_at, mut bytes) = (0, ANSWER_AT, PAGE);
        let (opcode, words) = match stage {
            Stage::AskController => (IDENTIFY, [1, 0, 0]),
            Stage::AskQueueCount => {
                // One pair of queues for requests, counted from zero. Not saved.
                bytes = 0;
                (SET_FEATURE, [QUEUE_COUNT, 0, 0])
            }
            Stage::AskNamespaces => (IDENTIFY, [2, 0, 0]),
            Stage::AskNamespace => {
                namespace = self.namespace;
                (IDENTIFY, [0, 0, 0])
            }
            // Each in one piece of memory (1), without interrupts.
            Stage::MakeAnswerQueue => {
                data_at = self.requests.answers_at();
                (MAKE_ANSWER_QUEUE, [size_and_id, 1, 0])
            }
            _ => {
                data_at = self.requests.commands_at();
                (MAKE_COMMAND_QUEUE, [size_and_id, 1 << 16 | 1, 0])
            }
        };
        // If the drive says "done" without answering, we must not take the answer
        // to an earlier question for this one.
        if data_at == ANSWER_AT {
            zero(bus, ANSWER_AT, PAGE)?;
        }
        self.push(bus, true, OURSELVES, &Entry { opcode, namespace, data_at, bytes, words })?;
        self.enter(bus, stage, limit_us)
    }

    fn learn_controller<B: Bus>(&self, bus: &mut B, found: &mut Identity) -> Result<(), Error> {
        copy_text(bus, ANSWER_AT + 4, &mut found.serial)?;
        copy_text(bus, ANSWER_AT + 24, &mut found.model)?;
        copy_text(bus, ANSWER_AT + 64, &mut found.firmware)?;
        // The smallest command and answer it accepts must be the normal ones.
        let sizes = load16(bus, ANSWER_AT + 512)?;
        if sizes & 0xf != 6 || sizes >> 8 & 0xf != 4 {
            return Err(Error::Unsupported);
        }
        // The largest transfer, as a power of two in pages. Zero means no limit.
        let power = load8(bus, ANSWER_AT + 77)?;
        // In bytes for now. Turned into blocks once we know their size.
        found.max_blocks = if power == 0 || power > 3 { SLOT_BYTES } else { PAGE << power };
        found.write_cache = load8(bus, ANSWER_AT + 525)? & 1 == 1;
        found.at_once = SLOTS as u32;
        found.has_health = true;
        Ok(())
    }

    fn learn_namespace<B: Bus>(&self, bus: &mut B, found: &mut Identity) -> Result<(), Error> {
        let blocks = bus.load64(ANSWER_AT)?;
        let last_format = load8(bus, ANSWER_AT + 25)?;
        let choice = load8(bus, ANSWER_AT + 26)?;
        let format = (choice & 0xf) | (choice >> 5 & 3) << 4;
        if format > last_format {
            return Err(Error::BadAnswer);
        }
        let protection = load8(bus, ANSWER_AT + 29)? & 7;
        let word = bus.load32(ANSWER_AT + 128 + 4 * format)?;
        let (extra_bytes, power) = (word & 0xffff, word >> 16 & 0xff);
        // Some company drives keep extra bytes with each block. We do not.
        if protection != 0 || extra_bytes != 0 || (power != 9 && power != 12) {
            return Err(Error::Unsupported);
        }
        // The size in bytes must fit in 64 bits too.
        if blocks == 0 || blocks > u64::MAX >> power {
            return Err(Error::BadAnswer);
        }
        found.blocks = blocks;
        found.block_bytes = 1 << power;
        found.max_blocks >>= power;
        Ok(())
    }
}

impl Hardware for Nvme {
    fn stop<B: Bus>(&mut self, bus: &mut B) -> Result<Step, Error> {
        match self.stage {
            Stage::Settling => {
                let settled = Self::status(bus)? & (CSTS_READY | CSTS_FATAL) != 0;
                if settled || self.check_time(bus).is_err() {
                    return self.disable(bus);
                }
                Ok(Step::Again)
            }
            Stage::Stopping => {
                if Self::status(bus)? & CSTS_READY != 0 {
                    return self.check_time(bus);
                }
                self.stage = Stage::Stopped;
                Ok(Step::Done)
            }
            _ => {
                let cap = bus.read64(WINDOW, CAP)?;
                if cap as u32 == ABSENT {
                    return Err(Error::NoDrive);
                }
                // The drive gives its limit in half seconds.
                self.ready_us = (cap >> 24 & 0xff) * 500_000 + EXTRA_US;
                let enabled = bus.read32(WINDOW, CC)? & CC_ENABLE != 0;
                let status = Self::status(bus)?;
                if enabled && status & (CSTS_READY | CSTS_FATAL) == 0 {
                    return self.enter(bus, Stage::Settling, self.ready_us);
                }
                self.disable(bus)
            }
        }
    }

    fn start<B: Bus>(
        &mut self,
        bus: &mut B,
        limit_us: u64,
        found: &mut Identity,
    ) -> Result<Step, Error> {
        match self.stage {
            Stage::Stopped => return self.enable(bus),
            Stage::Enabling => {
                let status = Self::status(bus)?;
                if status & CSTS_FATAL != 0 {
                    return Err(Error::Broken);
                }
                if status & CSTS_READY == 0 {
                    return self.check_time(bus);
                }
                return self.ask(bus, Stage::AskController, limit_us);
            }
            _ => {}
        }
        let Some(answer) = self.pop_admin(bus)? else { return self.check_time(bus) };
        if answer.ending != Ending::Good {
            return Err(Error::Refused);
        }
        let next = match self.stage {
            Stage::AskController => {
                self.learn_controller(bus, found)?;
                Stage::AskQueueCount
            }
            Stage::AskQueueCount => Stage::AskNamespaces,
            Stage::AskNamespaces => {
                // A list of their numbers that ends with a zero.
                self.namespace = bus.load32(ANSWER_AT)?;
                found.divided = bus.load32(ANSWER_AT + 4)? != 0;
                match self.namespace {
                    0 => return Err(Error::NoDrive),
                    ALL_NAMESPACES => return Err(Error::BadAnswer),
                    _ => Stage::AskNamespace,
                }
            }
            Stage::AskNamespace => {
                self.learn_namespace(bus, found)?;
                Stage::MakeAnswerQueue
            }
            Stage::MakeAnswerQueue => Stage::MakeCommandQueue,
            _ => {
                self.stage = Stage::Running;
                return Ok(Step::Done);
            }
        };
        self.ask(bus, next, limit_us)
    }

    fn send<B: Bus>(
        &mut self,
        bus: &mut B,
        index: u32,
        command: &Command,
        bytes: u32,
    ) -> Result<Step, Error> {
        let admin = matches!(command, Command::Health);
        // One question at a time is enough for the admin queue.
        if admin && self.admin_user != NOBODY {
            return Ok(Step::Again);
        }
        let range = |first: u64, blocks: u32| [first as u32, (first >> 32) as u32, blocks - 1];
        let (opcode, words) = match command {
            Command::Read { first, blocks } => (READ, range(*first, *blocks)),
            Command::Write(permit) => (WRITE, range(permit.first(), permit.blocks())),
            Command::Flush => (FLUSH, [0, 0, 0]),
            Command::Health => {
                // The length is in words, less one.
                (GET_LOG, [(HEALTH_BYTES / 4 - 1) << 16 | HEALTH_LOG, 0, 0])
            }
        };
        let namespace = if admin { ALL_NAMESPACES } else { self.namespace };
        let entry = Entry { opcode, namespace, data_at: buffer_at(index), bytes, words };
        self.push(bus, admin, index, &entry)?;
        Ok(Step::Done)
    }

    fn collect<B: Bus>(&mut self, bus: &mut B) -> Result<Option<Finished>, Error> {
        if let Some(finished) = self.pop_admin(bus)? {
            return Ok(Some(finished));
        }
        self.pop_request(bus)
    }

    fn shut_down<B: Bus>(
        &mut self,
        bus: &mut B,
        unsaved: bool,
        limit_us: u64,
    ) -> Result<Step, Error> {
        if self.stage == Stage::Running && unsaved {
            // The shut-down below also makes the drive save its cache, but it has no
            // way to say that this went wrong. A flush does.
            let (opcode, namespace) = (FLUSH, self.namespace);
            let entry = Entry { opcode, namespace, data_at: 0, bytes: 0, words: [0; 3] };
            self.push(bus, false, OURSELVES, &entry)?;
            return self.enter(bus, Stage::Flushing, limit_us);
        }
        if self.stage == Stage::Flushing {
            let Some(answer) = self.pop_request(bus)? else { return self.check_time(bus) };
            // Shut down all the same, to save what can be saved.
            self.save_failed = answer.ending != Ending::Good;
        }
        if self.stage != Stage::ShuttingDown {
            bus.write32(WINDOW, CC, CC_SIZES | CC_ENABLE | CC_SHUT_DOWN)?;
            return self.enter(bus, Stage::ShuttingDown, limit_us);
        }
        let status = Self::status(bus)?;
        if status & CSTS_FATAL != 0 {
            return Err(Error::Broken);
        }
        if status & CSTS_SHUT_DOWN_MASK != CSTS_SHUT_DOWN_DONE {
            return self.check_time(bus);
        }
        if self.save_failed { Err(Error::Refused) } else { Ok(Step::Done) }
    }

    fn health<B: Bus>(&self, bus: &mut B, index: u32) -> Result<Health, Error> {
        let at = buffer_at(index);
        let first = bus.load32(at)?;
        let (warnings, kelvin) = (first & 0xff, first >> 8 & 0xffff);
        Ok(Health {
            // Spare blocks low (bit 0), unreliable (2), read-only (3), or the
            // power reserve of its cache has failed (4). Bit 1 only means hot.
            failing: warnings & 0b11101 != 0,
            celsius: if kelvin == 0 { None } else { Some(kelvin as i32 - 273) },
            used_percent: Some(load8(bus, at + 5)?),
            power_on_hours: Some(load_big(bus, at + 128)?),
            power_cycles: Some(load_big(bus, at + 112)?),
            // Counted in thousands of 512 bytes.
            bytes_written: Some(load_big(bus, at + 48)?.saturating_mul(512_000)),
            bad_blocks: Some(load_big(bus, at + 160)?),
        })
    }
}

/// Reads a 128-bit counter. One too big for us shows as the largest we have.
fn load_big<B: Bus>(bus: &mut B, at: u32) -> Result<u64, Error> {
    let low = bus.load64(at)?;
    Ok(if bus.load64(at + 8)? == 0 { low } else { u64::MAX })
}

fn copy_text<B: Bus>(bus: &mut B, at: u32, text: &mut [u8]) -> Result<(), Error> {
    for (i, byte) in text.iter_mut().enumerate() {
        *byte = load8(bus, at + i as u32)? as u8;
    }
    Ok(())
}

/// What a status means, with the phase bit already removed.
fn ending(status: u32) -> Ending {
    let (kind, code) = (status >> 8 & 7, status & 0xff);
    match (kind, code) {
        (0, 0) => Ending::Good,
        // Kind 2 is trouble with the blocks themselves: it could not write them
        // (80), could not read them (81), or they failed one of its own checks.
        (2, 0x80..=0x85 | 0x87) => Ending::Bad(Error::Damaged),
        _ => Ending::Bad(Error::Refused),
    }
}
