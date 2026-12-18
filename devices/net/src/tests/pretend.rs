//! Pretend network cards, which can misbehave in every way the drivers must survive.
//!
//! They also watch the driver: whatever it asks for outside its card or its memory ends
//! up in `mistakes`, and so does a buffer the card would find at a wrong address.

use std::collections::{BTreeMap, VecDeque};

use chos_bus::{Bus, BusError};

use crate::card::{Card, MEMORY, SLOTS};
use crate::virtio::{ONE_BYTE, TWO_BYTES};

/// Where the card finds our memory. Above 4 GiB, so that a lost upper half shows.
const BASE: u64 = 0x12_3456_7000;
pub const ADDRESS: [u8; 6] = [0x52, 0x54, 0, 0, 0, 0x0a];

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Virtio,
    I82574,
    I82576,
}

pub const KINDS: [Kind; 3] = [Kind::Virtio, Kind::I82574, Kind::I82576];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    None,
    /// Every register reads as all ones, as when a card is pulled out.
    Gone,
    NeverResets,
    NeverSends,
    NoCable,
    /// Says it wrote 65535 bytes.
    HugeFrame,
    /// Hands back buffers in the wrong order. virtio allows that.
    OtherOrder,
    /// Hands back a buffer it never had, or the same one twice.
    WrongSlot,
    /// Hands back the neighbour of the buffer it used.
    OtherSlot,
    SameSlotTwice,
    /// Says it finished a thousand buffers more than it was given.
    CountJumps,
    AsksForReset,
    /// Has a group's address as its own.
    BadAddress,
}

pub struct Pretend {
    pub kind: Kind,
    pub address: [u8; 6],
    pub trouble: Trouble,
    pub now: u64,
    /// How much time passes each time somebody looks at the clock.
    pub tick: u64,
    /// Frames on their way to the PC, and from it.
    pub inbox: VecDeque<Vec<u8>>,
    pub sent: Vec<Vec<u8>>,
    pub mistakes: Vec<String>,
    /// Reads and writes so far, to see that every call does a bounded amount of work.
    pub operations: u64,
    /// One answer in this many is random. Zero for never.
    pub garbage: u64,
    /// Sends only one frame, and only every so many looks at the clock. Zero: at once.
    pub slow: u32,
    looks: u32,
    pub random: Random,
    pub random_answers: u64,
    memory: Vec<u32>,
    registers: BTreeMap<u32, u32>,
    reset_at: u64,
    queues: [Queue; 2],
    /// Something was stored that the card has not been made to see.
    unseen: bool,
}

#[derive(Clone, Copy, Default)]
struct Queue {
    size: u32,
    on: bool,
    lists: [u64; 3],
    seen: u16,
    used: u16,
    /// A slot held back so that the next one overtakes it.
    held: Option<(u32, u32)>,
}

// Where the pretend virtio card keeps things. Window 4, like QEMU's.
const COMMON: u32 = 4 << 16;
const NET: u32 = 4 << 16 | 0x2000;
const NOTIFY: u32 = 4 << 16 | 0x3000;

/// The PCI settings of such a card.
pub fn settings(kind: Kind) -> [u32; 64] {
    let mut words = [0; 64];
    words[0] = match kind {
        Kind::Virtio => 0x1041_1af4,
        Kind::I82574 => 0x10d3_8086,
        Kind::I82576 => 0x10c9_8086,
    };
    if kind == Kind::Virtio {
        words[0x34 / 4] = 0x40;
        // Type, then the window, the offset and the length.
        let blocks =
            [(1, 0, 0x38), (3, 0x1000, 4), (4, 0x2000, 16), (5, 0, 0), (2, 0x3000, 0x1000)];
        for (i, (number, offset, length)) in blocks.into_iter().enumerate() {
            let at = 0x40 / 4 + i * 5;
            let next = if i == 4 { 0 } else { (at as u32 + 5) * 4 };
            words[at] = number << 24 | 20 << 16 | next << 8 | 9;
            words[at + 1] = 4;
            words[at + 2] = offset;
            words[at + 3] = length;
        }
        words[0x40 / 4 + 4 * 5 + 4] = 4;
    }
    words
}

impl Pretend {
    pub fn new(kind: Kind) -> Pretend {
        Pretend {
            kind,
            address: ADDRESS,
            trouble: Trouble::None,
            now: 1_000_000,
            tick: 10,
            inbox: VecDeque::new(),
            sent: Vec::new(),
            mistakes: Vec::new(),
            operations: 0,
            garbage: 0,
            slow: 0,
            looks: 0,
            random: Random(1),
            random_answers: 0,
            // What was there before must not matter.
            memory: vec![0xa5a5_a5a5; MEMORY as usize / 4],
            registers: BTreeMap::new(),
            reset_at: 0,
            queues: [Queue::default(); 2],
            unseen: false,
        }
    }

    pub fn card(&self) -> Card {
        Card::recognise(&settings(self.kind)).expect("a driver for it")
    }

    fn mistake(&mut self, what: String) -> BusError {
        if self.mistakes.len() < 10 {
            self.mistakes.push(what);
        }
        BusError::OutOfRange
    }

    fn get(&self, register: u32) -> u32 {
        self.registers.get(&register).copied().unwrap_or(0)
    }

    fn answer(&mut self, right: u32) -> u32 {
        if self.garbage == 0 || self.random.below(self.garbage) != 0 {
            return right;
        }
        self.random_answers += 1;
        let random = self.random.next() as u32;
        match self.random.below(6) {
            0 => u32::MAX,
            1 => 0,
            2 => random % 256,
            3 => random & 0xffff_0000,
            4 => right ^ 1 << (random % 32),
            _ => random,
        }
    }

    // What the card itself does with memory.

    fn word(&mut self, address: u64) -> Option<usize> {
        let offset = address.wrapping_sub(BASE);
        if offset < MEMORY as u64 && offset.is_multiple_of(4) {
            return Some(offset as usize / 4);
        }
        self.mistake(format!("the card was sent to address {address:x}"));
        None
    }

    fn load(&mut self, address: u64) -> u32 {
        self.word(address).map_or(0, |at| self.memory[at])
    }

    fn store(&mut self, address: u64, value: u32) {
        if let Some(at) = self.word(address) {
            self.memory[at] = value;
        }
    }

    fn load_long(&mut self, address: u64) -> u64 {
        self.load(address) as u64 | (self.load(address + 4) as u64) << 32
    }

    fn load_bytes(&mut self, address: u64, length: u32) -> Vec<u8> {
        let words = length.div_ceil(4);
        let mut bytes: Vec<u8> =
            (0..words).flat_map(|i| self.load(address + i as u64 * 4).to_le_bytes()).collect();
        bytes.truncate(length as usize);
        bytes
    }

    fn store_bytes(&mut self, address: u64, bytes: &[u8]) {
        for (i, piece) in bytes.chunks(4).enumerate() {
            let mut word = [0xee; 4];
            word[..piece.len()].copy_from_slice(piece);
            self.store(address + i as u64 * 4, u32::from_le_bytes(word));
        }
    }

    fn knock(&mut self) {
        if self.unseen {
            self.mistake("a knock before the card could see what is new".into());
        }
        self.work(true);
    }

    /// Receives and sends whatever is possible now. A virtio card only looks for frames
    /// to send when somebody knocks.
    fn work(&mut self, knocked: bool) {
        let mut may_send = if self.slow == 0 { u32::MAX } else { 0 };
        if self.slow > 0 && !knocked {
            self.looks += 1;
            may_send = self.looks.is_multiple_of(self.slow) as u32;
        }
        match self.kind {
            Kind::Virtio if self.slow == 0 && !knocked => self.work_virtio(0),
            Kind::Virtio => self.work_virtio(may_send),
            _ => self.work_intel(may_send),
        }
    }

    fn is_resetting(&self) -> bool {
        self.trouble == Trouble::NeverResets && self.reset_at != 0
            || self.now < self.reset_at + 1000 && self.reset_at != 0
    }

    fn work_virtio(&mut self, mut may_send: u32) {
        if self.get(COMMON + 0x14) & 4 == 0 {
            return;
        }
        while let Some(frame) = self.inbox.front().cloned() {
            let Some((slot, address, room, flags)) = self.next_slot(0) else { break };
            if flags & 0xffff != 2 || room < 12 + 1514 {
                self.mistake(format!("a bad buffer for receiving: {room} {flags:x}"));
            }
            self.inbox.pop_front();
            let whole = [&[0; 12][..], &frame].concat();
            let length = whole.len().min(room as usize);
            self.store_bytes(address, &whole[..length]);
            let huge = self.trouble == Trouble::HugeFrame;
            self.hand_back(0, slot, if huge { 65535 } else { length as u32 });
        }
        while may_send > 0 && self.trouble != Trouble::NeverSends {
            may_send -= 1;
            let Some((slot, address, length, flags)) = self.next_slot(1) else { break };
            if flags != 0 || !(12 + 14..=12 + 1514).contains(&length) {
                self.mistake(format!("a bad buffer for sending: {length} {flags:x}"));
                break;
            }
            let bytes = self.load_bytes(address, length);
            if bytes[..12] != [0; 12] {
                self.mistake("a header that asks for something".into());
            }
            self.sent.push(bytes[12..].to_vec());
            self.hand_back(1, slot, 0);
        }
        // Nothing may wait for ever.
        for queue in 0..2 {
            if let Some((slot, length)) = self.queues[queue].held.take() {
                self.put_back(queue, slot, length);
            }
        }
    }

    /// The next buffer the driver gave us: slot, address, length, and flags.
    fn next_slot(&mut self, number: usize) -> Option<(u32, u64, u32, u32)> {
        let queue = self.queues[number];
        if !queue.on {
            return None;
        }
        let given = (self.load(queue.lists[1]) >> 16) as u16;
        if given == queue.seen {
            return None;
        }
        // A card that lied about how many it finished gets more of them back.
        let honest = self.garbage == 0 && self.trouble != Trouble::SameSlotTwice;
        if given.wrapping_sub(queue.seen) as u32 > queue.size && honest {
            self.mistake("more buffers than fit".into());
            return None;
        }
        let place = queue.seen as u32 % queue.size;
        let word = self.load(queue.lists[1] + 4 + place as u64 / 2 * 4);
        let slot = word >> (place % 2 * 16) & 0xffff;
        if slot >= queue.size {
            self.mistake(format!("slot {slot} does not exist"));
            return None;
        }
        self.queues[number].seen = queue.seen.wrapping_add(1);
        let at = queue.lists[0] + slot as u64 * 16;
        Some((slot, self.load_long(at), self.load(at + 8), self.load(at + 12)))
    }

    fn hand_back(&mut self, queue: usize, slot: u32, length: u32) {
        if self.trouble == Trouble::OtherOrder {
            match self.queues[queue].held.take() {
                None => self.queues[queue].held = Some((slot, length)),
                Some(held) => {
                    self.put_back(queue, slot, length);
                    self.put_back(queue, held.0, held.1);
                }
            }
            return;
        }
        self.put_back(queue, slot, length);
        if self.trouble == Trouble::SameSlotTwice {
            self.put_back(queue, slot, length);
        }
    }

    fn put_back(&mut self, number: usize, slot: u32, length: u32) {
        let queue = &mut self.queues[number];
        let place = queue.used as u32 % queue.size;
        queue.used = queue.used.wrapping_add(1);
        let (used, list) = (queue.used, queue.lists[2]);
        let slot = match self.trouble {
            Trouble::WrongSlot => slot + 1000,
            Trouble::OtherSlot => slot ^ 1,
            _ => slot,
        };
        self.store(list + 4 + place as u64 * 8, slot);
        self.store(list + 8 + place as u64 * 8, length);
        let jump = if self.trouble == Trouble::CountJumps { 1000 } else { 0 };
        self.store(list, (used.wrapping_add(jump) as u32) << 16);
    }

    /// The registers of the queues for receiving and sending.
    fn intel_queues(&self) -> [u32; 2] {
        if self.kind == Kind::I82574 { [0x2800, 0x3800] } else { [0xc000, 0xe000] }
    }

    fn work_intel(&mut self, mut may_send: u32) {
        if self.is_resetting() {
            return;
        }
        let [rx, tx] = self.intel_queues();
        let list =
            |card: &Pretend, queue| card.get(queue) as u64 | (card.get(queue + 4) as u64) << 32;
        let new = self.kind == Kind::I82576;
        let is_on = |card: &Pretend, queue| !new || card.get(queue + 0x28) >> 25 & 1 != 0;
        while self.get(0x100) & 2 != 0 && is_on(self, rx) && !self.inbox.is_empty() {
            let head = self.get(rx + 0x10);
            if head == self.get(rx + 0x18) {
                break;
            }
            let at = list(self, rx) + head as u64 * 16;
            let address = self.load_long(at);
            if new && self.load_long(at + 8) != 0 {
                self.mistake("a buffer for headers that nobody asked for".into());
            }
            let frame = self.inbox.pop_front().expect("a frame");
            let length = frame.len().min(2048);
            self.store_bytes(address, &frame[..length]);
            let huge = self.trouble == Trouble::HugeFrame;
            let length = if huge { 65535 } else { length as u32 };
            let (length_at, marks_at) = if new { (at + 12, at + 8) } else { (at + 8, at + 12) };
            self.store(length_at, length);
            self.store(marks_at, 3);
            self.registers.insert(rx + 0x10, (head + 1) % SLOTS);
        }
        let sends = self.get(0x400) & 2 != 0 && self.trouble != Trouble::NeverSends;
        while sends && is_on(self, tx) && may_send > 0 {
            may_send -= 1;
            let head = self.get(tx + 0x10);
            if head == self.get(tx + 0x18) {
                break;
            }
            let at = list(self, tx) + head as u64 * 16;
            let (address, command) = (self.load_long(at), self.load(at + 8));
            let length = command & 0xffff;
            let total = self.load(at + 12);
            let right = if new {
                command >> 16 == 0x2b30 && total == length << 14
            } else {
                command >> 16 == 0x0b00 && total == 0
            };
            if !right || !(14..=1514).contains(&length) {
                self.mistake(format!("a bad entry for sending: {command:x} {total:x}"));
                break;
            }
            let frame = self.load_bytes(address, length);
            self.sent.push(frame);
            self.store(at + 12, 1);
            self.registers.insert(tx + 0x10, (head + 1) % SLOTS);
        }
    }

    /// Checks that a register exists, with this size. `register` includes the window.
    fn exists(&self, register: u32, size: u32) -> bool {
        if self.kind != Kind::Virtio {
            let queue = |start: u32| {
                let last = if self.kind == Kind::I82576 { 0x28 } else { 0x18 };
                (start..=start + last).contains(&register)
            };
            let new = self.kind == Kind::I82576;
            return size == 4
                && register.is_multiple_of(4)
                && match register {
                    0 | 8 | 0x10 | 0x100 | 0x400 | 0x5400 | 0x5404 => true,
                    0xd8 => !new,
                    0x20 | 0x150c | 0x1528 => new,
                    _ => self.intel_queues().into_iter().any(queue),
                };
        }
        match register.wrapping_sub(COMMON) {
            0 | 4 | 8 | 0xc | 0x20..0x38 => size == 4 && register.is_multiple_of(4),
            0x12 | 0x16 | 0x18 | 0x1c | 0x1e => size == 2,
            0x14 => size == 1,
            0x2000..0x2006 => size == 1,
            0x2006 => size == 2,
            // The card says where to knock. If it lies, any place in this part is fine.
            0x3000 | 0x3004 => size == 2,
            0x3000..0x4000 => size == 2 && self.garbage > 0,
            _ => false,
        }
    }

    fn locate(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let size = match window & (ONE_BYTE | TWO_BYTES) {
            0 => 4,
            ONE_BYTE => 1,
            _ => 2,
        };
        let window = window & 0xff;
        let register = window << 16 | offset & 0xffff;
        if window >= 6 || offset > 0xffff || !self.exists(register, size) {
            let what = format!("register {offset:x} of window {window}, {size} bytes");
            return Err(self.mistake(what));
        }
        Ok(register)
    }

    fn read_virtio(&self, register: u32) -> u32 {
        let queue = self.queues.get(self.get(COMMON + 0x16) as usize).copied().unwrap_or_default();
        match register {
            r if r == COMMON + 4 => match self.get(COMMON) {
                0 => 1 << 5 | 1 << 16 | 0xff,
                1 => 3,
                _ => 0,
            },
            r if r == COMMON + 0x12 => 3,
            r if r == COMMON + 0x18 => 256,
            r if r == COMMON + 0x1e => self.get(COMMON + 0x16),
            r if r == COMMON + 0x14 && self.trouble == Trouble::AsksForReset => {
                let status = self.get(r);
                if status & 4 != 0 { status | 64 } else { status }
            }
            r if r == COMMON + 0x1c => queue.on as u32,
            r if r == NET + 6 => (self.trouble != Trouble::NoCable) as u32,
            NET..0x4_2006 => {
                let byte = self.address[(register - NET) as usize] as u32;
                if self.trouble == Trouble::BadAddress { byte | 1 } else { byte }
            }
            r => self.get(r),
        }
    }

    fn write_virtio(&mut self, register: u32, value: u32) {
        let number = self.get(COMMON + 0x16) as usize;
        let mut value = value;
        match register - COMMON {
            0x14 if value == 0 => {
                if self.trouble == Trouble::NeverResets {
                    value = 0x80;
                }
                self.queues = [Queue::default(); 2];
            }
            0x18 => self.queues[number].size = value,
            0x1c => self.queues[number].on = value == 1,
            at @ 0x20..0x38 => {
                let list = &mut self.queues[number].lists[(at as usize - 0x20) / 8];
                let shift = at % 8 * 8;
                *list = *list & !(0xffff_ffff << shift) | (value as u64) << shift;
            }
            0x3000 | 0x3004 => {
                if value != (register - NOTIFY) / 4 && self.garbage == 0 {
                    self.mistake("a knock on the wrong door".into());
                }
                return self.knock();
            }
            _ => {}
        }
        self.registers.insert(register, value);
    }

    fn read_intel(&self, register: u32) -> u32 {
        match register {
            0 if self.is_resetting() => self.get(0) | 1 << 26,
            8 => {
                let link = if self.trouble == Trouble::NoCable { 0 } else { 2 };
                let busy = if self.get(0) & 4 == 0 { 1 << 19 } else { 0 };
                link | busy
            }
            0x10 => 1 << 9,
            0x5400 => {
                u32::from_le_bytes([
                    self.address[0],
                    self.address[1],
                    self.address[2],
                    self.address[3],
                ]) | (self.trouble == Trouble::BadAddress) as u32
            }
            0x5404 => 1 << 31 | (self.address[5] as u32) << 8 | self.address[4] as u32,
            _ => self.get(register),
        }
    }

    fn write_intel(&mut self, register: u32, value: u32) {
        if register == 0 && value >> 26 & 1 != 0 {
            self.registers.clear();
            self.reset_at = self.now;
            return;
        }
        self.registers.insert(register, value);
        let [rx, tx] = self.intel_queues();
        if register == rx + 0x18 || register == tx + 0x18 {
            if value >= SLOTS {
                self.mistake(format!("entry {value} does not exist"));
                self.registers.insert(register, 0);
            }
            self.knock();
        }
    }
}

impl Bus for Pretend {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        self.operations += 1;
        let register = self.locate(window, offset)?;
        if self.trouble == Trouble::Gone {
            return Ok(u32::MAX);
        }
        let right = match self.kind {
            Kind::Virtio => self.read_virtio(register),
            _ => self.read_intel(register),
        };
        Ok(self.answer(right))
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        self.operations += 1;
        let register = self.locate(window, offset)?;
        if self.trouble != Trouble::Gone {
            match self.kind {
                Kind::Virtio => self.write_virtio(register, value),
                _ => self.write_intel(register, value),
            }
        }
        Ok(())
    }

    fn memory_size(&self) -> u32 {
        MEMORY
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        if offset < MEMORY { Ok(BASE + offset as u64) } else { Err(BusError::OutOfRange) }
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        self.operations += 1;
        if offset >= MEMORY || !offset.is_multiple_of(4) {
            return Err(self.mistake(format!("memory at {offset:x}")));
        }
        let right = self.memory[offset as usize / 4];
        Ok(self.answer(right))
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        self.operations += 1;
        if offset >= MEMORY || !offset.is_multiple_of(4) {
            return Err(self.mistake(format!("memory at {offset:x}")));
        }
        // The card may look at a queue's count at any moment, so what it counts must
        // already be visible.
        let is_count = self.queues.iter().any(|q| q.on && q.lists[1] == BASE + offset as u64);
        if is_count && self.unseen {
            self.mistake("a count before the card could see the entries".into());
        }
        self.unseen = true;
        self.memory[offset as usize / 4] = value;
        Ok(())
    }

    fn barrier(&mut self) {
        self.unseen = false;
    }

    fn now_us(&mut self) -> u64 {
        self.now += self.tick;
        self.work(false);
        self.now
    }
}
