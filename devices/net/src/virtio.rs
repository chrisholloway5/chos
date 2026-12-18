//! The virtio network card, which virtual PCs have.
//!
//! Written from "Virtual I/O Device (VIRTIO) Version 1.2" by OASIS: sections 2.7
//! (queues), 3.1 (starting), 4.1 (PCI) and 5.1 (network). Only the modern kind.

use chos_bus::Bus;

use crate::card::{
    BUFFER, Cable, FRAME, Fault, HEADER, RX_BUFFERS, RX_LIST, Room, SLOTS, Step, TX_BUFFERS,
    TX_LIST, get, put,
};

/// Add one of these to a window's number to read or write only one or two bytes of
/// it. virtio forbids doing that with four, and `chos_bus` only has four. Whoever
/// provides the bus must know about this. If not, it refuses and the card fails
/// cleanly.
pub const ONE_BYTE: u32 = 1 << 8;
pub const TWO_BYTES: u32 = 1 << 9;
const FOUR_BYTES: u32 = 0;

// The card's common settings.
const FEATURE_SELECT: u32 = 0x00;
const FEATURE: u32 = 0x04;
const WANTED_SELECT: u32 = 0x08;
const WANTED: u32 = 0x0c;
const QUEUE_COUNT: u32 = 0x12;
const STATUS: u32 = 0x14;
const QUEUE_SELECT: u32 = 0x16;
const QUEUE_SIZE: u32 = 0x18;
const QUEUE_ON: u32 = 0x1c;
const QUEUE_NOTIFY: u32 = 0x1e;
const QUEUE_LISTS: u32 = 0x20;
const COMMON_LENGTH: u32 = 0x38;

// Bits of `STATUS`.
const SEEN: u32 = 1;
const DRIVER: u32 = 2;
const DRIVER_OK: u32 = 4;
const FEATURES_OK: u32 = 8;
const NEEDS_RESET: u32 = 64;

// Features: the first two are in the low word, the others in the high word.
const HAS_ADDRESS: u32 = 1 << 5;
const HAS_CABLE: u32 = 1 << 16;
const VERSION_1: u32 = 1 << 0;
/// The card uses the addresses we give it, and not the PC's real ones.
const TRANSLATED: u32 = 1 << 1;

/// In front of every frame. All zero means: no shortcuts with checksums or sizes.
const NET_HEADER: u32 = 12;

/// Where a queue's second and third list start within its page.
const OFFERS: u32 = 2048;
const ANSWERS: u32 = 2560;
/// The card may write to this buffer.
const WRITABLE: u32 = 2;
/// Do not send interrupts.
const QUIET: u32 = 1;

/// A part of one window.
#[derive(Clone, Copy)]
#[repr(C)]
struct Place {
    window: u32,
    offset: u32,
    length: u32,
}

const NOWHERE: Place = Place { window: 0, offset: 0, length: 0 };

/// One queue. The counters go on for ever and wrap around.
#[derive(Clone, Copy)]
#[repr(C)]
struct Queue {
    page: u32,
    size: u32,
    given: u16,
    /// What the card has been told about `given`.
    told: u16,
    taken: u16,
    /// How far the card has got, as last read.
    seen: u16,
    /// Which buffers the card has, one bit each. It can only hand back those.
    with_card: [u32; (SLOTS / 32) as usize],
    /// The slots on the list we give the card. The list itself is in memory that the
    /// card could change.
    list: [u8; SLOTS as usize],
    /// Where to knock when there is something new.
    notify: u32,
}

impl Queue {
    const fn new(page: u32) -> Queue {
        Queue {
            page,
            size: 0,
            given: 0,
            told: 0,
            taken: 0,
            seen: 0,
            with_card: [0; (SLOTS / 32) as usize],
            list: [0; SLOTS as usize],
            notify: 0,
        }
    }

    fn outstanding(&self) -> u16 {
        self.given.wrapping_sub(self.taken)
    }

    fn card_has(&self, slot: u32) -> bool {
        self.with_card[(slot / 32) as usize] >> (slot % 32) & 1 != 0
    }

    /// Tells the card where a slot's buffer is. Used after the next `give`.
    fn describe<B: Bus>(
        &self,
        bus: &mut B,
        slot: u32,
        buffer: u32,
        length: u32,
        flags: u32,
    ) -> Result<(), Fault> {
        let at = self.page + slot * 16;
        let address = bus.device_address(buffer)?;
        bus.store64(at, address)?;
        bus.store32(at + 8, length)?;
        bus.store32(at + 12, flags)?;
        Ok(())
    }

    /// Puts a buffer on the list. The card learns about it in `tell`.
    fn give<B: Bus>(&mut self, bus: &mut B, slot: u32) -> Result<(), Fault> {
        let place = self.given as u32 % self.size;
        self.list[place as usize] = slot as u8;
        // Two entries share a word.
        let first = (place & !1) as usize;
        let word = self.list[first] as u32 | (self.list[first + 1] as u32) << 16;
        bus.store32(self.page + OFFERS + 4 + first as u32 * 2, word)?;
        self.with_card[(slot / 32) as usize] |= 1 << (slot % 32);
        self.given = self.given.wrapping_add(1);
        Ok(())
    }

    /// The next buffer the card is done with: its slot and how much was written.
    fn take<B: Bus>(&mut self, bus: &mut B) -> Result<Option<(u32, u32)>, Fault> {
        if self.taken == self.seen {
            let seen = (bus.load32(self.page + ANSWERS)? >> 16) as u16;
            if seen.wrapping_sub(self.taken) > self.outstanding() {
                return Err(Fault::Nonsense);
            }
            self.seen = seen;
            if self.taken == seen {
                return Ok(None);
            }
            // The entries are only valid once the count has been read.
            bus.barrier();
        }
        let at = self.page + ANSWERS + 4 + self.taken as u32 % self.size * 8;
        let slot = bus.load32(at)?;
        let length = bus.load32(at + 4)?;
        if slot >= self.size || !self.card_has(slot) {
            return Err(Fault::Nonsense);
        }
        self.with_card[(slot / 32) as usize] &= !(1 << (slot % 32));
        self.taken = self.taken.wrapping_add(1);
        Ok(Some((slot, length)))
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Virtio {
    common: Place,
    notify: Place,
    notify_step: u32,
    net: Place,
    pub(crate) address: [u8; 6],
    reset_sent: bool,
    knows_cable: bool,
    rx: Queue,
    tx: Queue,
}

impl Virtio {
    pub(crate) const fn new() -> Virtio {
        Virtio {
            common: NOWHERE,
            notify: NOWHERE,
            notify_step: 0,
            net: NOWHERE,
            address: [0; 6],
            reset_sent: false,
            knows_cable: false,
            rx: Queue::new(RX_LIST),
            tx: Queue::new(TX_LIST),
        }
    }

    /// Reads where the card keeps its registers. False if something is missing or
    /// makes no sense.
    pub(crate) fn find(&mut self, settings: &[u32; 64]) -> bool {
        // A chain of blocks, each with the place of the next one. More than 48 do not
        // fit, so then the chain goes in circles.
        let mut at = settings[0x34 / 4] & 0xfc;
        let mut blocks = 0;
        while at >= 0x40 && blocks < 48 {
            blocks += 1;
            let i = (at / 4) as usize;
            let word = settings[i];
            at = word >> 8 & 0xfc;
            // 9 means that the maker decides what is inside.
            if word & 0xff != 9 || i + 4 >= settings.len() {
                continue;
            }
            let place = Place {
                window: settings[i + 1] & 0xff,
                offset: settings[i + 2],
                length: settings[i + 3],
            };
            if place.window >= 6 || !place.offset.is_multiple_of(4) {
                continue;
            }
            // The first block of each type counts.
            match word >> 24 {
                1 if self.common.length == 0 => self.common = place,
                2 if self.notify.length == 0 => {
                    self.notify = place;
                    self.notify_step = settings[i + 4];
                }
                4 if self.net.length == 0 => self.net = place,
                _ => {}
            }
        }
        self.common.length >= COMMON_LENGTH && self.notify.length >= 2 && self.net.length >= 8
    }

    fn read<B: Bus>(&self, bus: &mut B, at: u32, size: u32) -> Result<u32, Fault> {
        let offset = self.common.offset.checked_add(at).ok_or(Fault::OutOfRange)?;
        Ok(bus.read32(self.common.window + size, offset)?)
    }

    fn write<B: Bus>(&self, bus: &mut B, at: u32, size: u32, value: u32) -> Result<(), Fault> {
        let offset = self.common.offset.checked_add(at).ok_or(Fault::OutOfRange)?;
        Ok(bus.write32(self.common.window + size, offset, value)?)
    }

    /// The part of the settings that only a network card has.
    fn read_net<B: Bus>(&self, bus: &mut B, at: u32, size: u32) -> Result<u32, Fault> {
        let offset = self.net.offset.checked_add(at).ok_or(Fault::OutOfRange)?;
        Ok(bus.read32(self.net.window + size, offset)?)
    }

    pub(crate) fn restart(&mut self) {
        self.reset_sent = false;
        self.rx = Queue::new(RX_LIST);
        self.tx = Queue::new(TX_LIST);
    }

    pub(crate) fn stop<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        self.write(bus, STATUS, ONE_BYTE, 0)
    }

    pub(crate) fn start<B: Bus>(&mut self, bus: &mut B, _now: u64) -> Result<Step, Fault> {
        if !self.reset_sent {
            self.write(bus, STATUS, ONE_BYTE, 0)?;
            self.reset_sent = true;
            return Ok(Step::Wait);
        }
        // Until it says zero, it may still write to our memory.
        match self.read(bus, STATUS, ONE_BYTE)? & 0xff {
            0 => {}
            0xff => return Err(Fault::Gone),
            _ => return Ok(Step::Wait),
        }
        self.write(bus, STATUS, ONE_BYTE, SEEN)?;
        self.write(bus, STATUS, ONE_BYTE, SEEN | DRIVER)?;

        self.write(bus, FEATURE_SELECT, FOUR_BYTES, 0)?;
        let low = self.read(bus, FEATURE, FOUR_BYTES)? & (HAS_ADDRESS | HAS_CABLE);
        self.write(bus, FEATURE_SELECT, FOUR_BYTES, 1)?;
        let high = self.read(bus, FEATURE, FOUR_BYTES)? & (VERSION_1 | TRANSLATED);
        if low & HAS_ADDRESS == 0 || high & VERSION_1 == 0 {
            return Err(Fault::NotSupported);
        }
        self.write(bus, WANTED_SELECT, FOUR_BYTES, 0)?;
        self.write(bus, WANTED, FOUR_BYTES, low)?;
        self.write(bus, WANTED_SELECT, FOUR_BYTES, 1)?;
        self.write(bus, WANTED, FOUR_BYTES, high)?;
        self.write(bus, STATUS, ONE_BYTE, SEEN | DRIVER | FEATURES_OK)?;
        if self.read(bus, STATUS, ONE_BYTE)? & FEATURES_OK == 0 {
            return Err(Fault::NotSupported);
        }
        self.knows_cable = low & HAS_CABLE != 0;

        let mut i = 0;
        while i < 6 {
            self.address[i as usize] = self.read_net(bus, i, ONE_BYTE)? as u8;
            i += 1;
        }
        if self.read(bus, QUEUE_COUNT, TWO_BYTES)? & 0xffff < 2 {
            return Err(Fault::NotSupported);
        }
        let mut rx = self.start_queue(bus, 0, RX_LIST)?;
        let mut slot = 0;
        while slot < rx.size {
            rx.describe(bus, slot, RX_BUFFERS + slot * BUFFER, BUFFER, WRITABLE)?;
            rx.give(bus, slot)?;
            slot += 1;
        }
        self.rx = rx;
        self.tx = self.start_queue(bus, 1, TX_LIST)?;
        self.write(bus, STATUS, ONE_BYTE, SEEN | DRIVER | FEATURES_OK | DRIVER_OK)?;
        self.flush(bus)?;
        Ok(Step::Done)
    }

    fn start_queue<B: Bus>(&self, bus: &mut B, number: u32, page: u32) -> Result<Queue, Fault> {
        let mut queue = Queue::new(page);
        let mut at = page;
        while at < page + 4096 {
            bus.store32(at, 0)?;
            at += 4;
        }
        bus.store32(page + OFFERS, QUIET)?;
        bus.barrier();

        self.write(bus, QUEUE_SELECT, TWO_BYTES, number)?;
        // The card says how many it can handle. We may use fewer, a power of two.
        let most = self.read(bus, QUEUE_SIZE, TWO_BYTES)? & 0xffff;
        queue.size = SLOTS;
        while queue.size > most {
            queue.size /= 2;
        }
        if queue.size < 4 {
            return Err(Fault::NotSupported);
        }
        self.write(bus, QUEUE_SIZE, TWO_BYTES, queue.size)?;
        for (list, at) in [(0, 0), (8, OFFERS), (16, ANSWERS)] {
            let address = bus.device_address(page + at)?;
            self.write(bus, QUEUE_LISTS + list, FOUR_BYTES, address as u32)?;
            self.write(bus, QUEUE_LISTS + list + 4, FOUR_BYTES, (address >> 32) as u32)?;
        }
        let which = self.read(bus, QUEUE_NOTIFY, TWO_BYTES)? & 0xffff;
        let offset = which.checked_mul(self.notify_step).ok_or(Fault::Nonsense)?;
        if offset > self.notify.length - 2 || !offset.is_multiple_of(2) {
            return Err(Fault::Nonsense);
        }
        queue.notify = self.notify.offset.checked_add(offset).ok_or(Fault::Nonsense)?;
        self.write(bus, QUEUE_ON, TWO_BYTES, 1)?;
        Ok(queue)
    }

    pub(crate) fn look<B: Bus>(&mut self, bus: &mut B) -> Result<Cable, Fault> {
        let status = self.read(bus, STATUS, ONE_BYTE)? & 0xff;
        if status == 0xff {
            return Err(Fault::Gone);
        }
        if status & NEEDS_RESET != 0 || status & DRIVER_OK == 0 {
            return Err(Fault::Nonsense);
        }
        if !self.knows_cable || self.read_net(bus, 6, TWO_BYTES)? & 1 != 0 {
            Ok(Cable::In)
        } else {
            Ok(Cable::Out)
        }
    }

    /// Takes back sent buffers and returns how many frames have not left yet.
    pub(crate) fn waiting<B: Bus>(&mut self, bus: &mut B) -> Result<u32, Fault> {
        let mut i = 0;
        while i < SLOTS {
            if self.tx.take(bus)?.is_none() {
                break;
            }
            i += 1;
        }
        Ok(self.tx.outstanding() as u32)
    }

    /// Changes whenever a frame has left.
    pub(crate) fn oldest(&self) -> u32 {
        self.tx.taken as u32
    }

    pub(crate) fn room<B: Bus>(&mut self, bus: &mut B) -> Result<Room, Fault> {
        // Slots are used in turn. The card may finish them in any order, so what counts
        // is whether the very next one is free.
        let slot = self.tx.given as u32 % self.tx.size;
        if self.tx.card_has(slot) {
            self.waiting(bus)?;
        }
        Ok(if self.tx.card_has(slot) { Room::No } else { Room::Yes })
    }

    pub(crate) fn send<B: Bus>(&mut self, bus: &mut B, frame: &[u8]) -> Result<(), Fault> {
        let slot = self.tx.given as u32 % self.tx.size;
        if self.tx.card_has(slot) {
            return Ok(()); // No room. `room` said so.
        }
        let at = TX_BUFFERS + slot * BUFFER;
        bus.store64(at, 0)?;
        bus.store32(at + 8, 0)?;
        put(bus, at + NET_HEADER, frame)?;
        self.tx.describe(bus, slot, at, NET_HEADER + frame.len() as u32, 0)?;
        self.tx.give(bus, slot)
    }

    pub(crate) fn receive<B: Bus>(
        &mut self,
        bus: &mut B,
        frame: &mut [u8; FRAME],
    ) -> Result<usize, Fault> {
        // Skips a few useless frames in a row, so that they do not look like the end.
        for _ in 0..8 {
            let Some((slot, written)) = self.rx.take(bus)? else {
                return Ok(0);
            };
            if written > BUFFER {
                return Err(Fault::Nonsense);
            }
            let length = written.saturating_sub(NET_HEADER) as usize;
            let usable = (HEADER..=FRAME).contains(&length);
            if usable {
                get(bus, RX_BUFFERS + slot * BUFFER + NET_HEADER, &mut frame[..length])?;
            }
            self.rx.give(bus, slot)?;
            if usable {
                return Ok(length);
            }
        }
        Ok(0)
    }

    pub(crate) fn flush<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        if self.rx.told != self.rx.given {
            let rx = self.rx;
            self.tell(bus, &rx, 0)?;
            self.rx.told = rx.given;
        }
        if self.tx.told != self.tx.given {
            let tx = self.tx;
            self.tell(bus, &tx, 1)?;
            self.tx.told = tx.given;
        }
        Ok(())
    }

    fn tell<B: Bus>(&self, bus: &mut B, queue: &Queue, number: u32) -> Result<(), Fault> {
        // The entries first, then the count, then the knock.
        bus.barrier();
        bus.store32(queue.page + OFFERS, (queue.given as u32) << 16 | QUIET)?;
        bus.barrier();
        // The card can ask not to be disturbed while it is busy anyway.
        if bus.load32(queue.page + ANSWERS)? & 1 == 0 {
            bus.write32(self.notify.window + TWO_BYTES, queue.notify, number)?;
        }
        Ok(())
    }
}
