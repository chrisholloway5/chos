//! Two of Intel's network cards: the 82574 ("e1000e") and the 82576 ("igb").
//!
//! Written from Intel's public datasheets: "82574 GbE Controller Family" (chapters 4,
//! 7 and 10) and "82576EB Gigabit Ethernet Controller" (chapters 4, 7 and 8). The two
//! share most registers. They differ in where the queues are, and in the form of the
//! entries in the lists.

use chos_bus::Bus;

use crate::card::{
    BUFFER, Cable, FRAME, Fault, HEADER, RX_BUFFERS, RX_LIST, Room, SLOTS, Step, TX_BUFFERS,
    TX_LIST, get, put,
};

const CONTROL: u32 = 0x0000;
const STATUS: u32 = 0x0008;
const MEMORY_CHIP: u32 = 0x0010;
/// For talking to the chip that drives the cable.
const CABLE_CHIP: u32 = 0x0020;
const RX_CONTROL: u32 = 0x0100;
const TX_CONTROL: u32 = 0x0400;
const ADDRESS_LOW: u32 = 0x5400;
const ADDRESS_HIGH: u32 = 0x5404;

// Bits of `CONTROL`.
const STOP_MEMORY_ACCESS: u32 = 1 << 2;
const LINK_UP: u32 = 1 << 6;
const RESET: u32 = 1 << 26;
// Bits of `STATUS`.
const HAS_LINK: u32 = 1 << 1;
const USES_MEMORY: u32 = 1 << 19;
/// In `MEMORY_CHIP`: the card has read its settings, such as its address.
const SETTINGS_READ: u32 = 1 << 9;
/// In `CABLE_CHIP`: write to chip 1, setting 0, "agree on a speed with the other end"
/// (bits 12 and 9, as in every chip of this kind).
const AGREE_ON_SPEED: u32 = 1 << 26 | 1 << 21 | 1 << 12 | 1 << 9;
/// In `RX_CONTROL` and `TX_CONTROL`.
const ON: u32 = 1 << 1;
/// Pass on frames for every group. IPv6 needs several groups, and the firewall drops
/// what nobody wants.
const ALL_GROUPS: u32 = 1 << 4;
const BROADCASTS: u32 = 1 << 15;
const CUT_CHECKSUM: u32 = 1 << 26;
/// In `TX_CONTROL`: make short frames long enough.
const PAD: u32 = 1 << 3;

// Within a queue's registers.
const LIST_LOW: u32 = 0x00;
const LIST_HIGH: u32 = 0x04;
const LIST_LENGTH: u32 = 0x08;
const FORM: u32 = 0x0c;
const HEAD: u32 = 0x10;
const TAIL: u32 = 0x18;
const QUEUE_CONTROL: u32 = 0x28;
const QUEUE_ON: u32 = 1 << 25;

/// The card is done with this entry.
const DONE: u32 = 1;
/// This entry holds the end of a frame. Ours always fit in one entry.
const WHOLE: u32 = 2;

/// All registers are in this window.
const WINDOW: u32 = 0;
/// How long to wait for the card to stop using memory, and after a reset.
const QUIET_US: u64 = 100_000;
const RESET_US: u64 = 10_000;
const SETTINGS_US: u64 = 100_000;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Model {
    I82574 = 0,
    I82576 = 1,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Phase {
    Quiet = 0,
    Reset = 1,
    Set = 2,
    QueuesOn = 3,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Intel {
    model: Model,
    phase: Phase,
    since: u64,
    pub(crate) address: [u8; 6],
    asked_for_speed: bool,
    /// The next entry the card will fill.
    rx_next: u32,
    rx_told: u32,
    /// The next entry to send with, and the oldest one that has not left.
    tx_next: u32,
    tx_oldest: u32,
    tx_told: u32,
}

impl Intel {
    pub(crate) const fn new(model: Model) -> Intel {
        Intel {
            model,
            phase: Phase::Quiet,
            since: 0,
            address: [0; 6],
            asked_for_speed: false,
            rx_next: 0,
            rx_told: 0,
            tx_next: 0,
            tx_oldest: 0,
            tx_told: 0,
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        match self.model {
            Model::I82574 => "Intel 82574 network card",
            Model::I82576 => "Intel 82576 network card",
        }
    }

    /// The registers of the first queue for receiving, and for sending.
    fn rx(&self) -> u32 {
        if self.model == Model::I82574 { 0x2800 } else { 0xc000 }
    }

    fn tx(&self) -> u32 {
        if self.model == Model::I82574 { 0x3800 } else { 0xe000 }
    }

    pub(crate) fn restart(&mut self) {
        *self = Intel { address: self.address, ..Intel::new(self.model) };
    }

    pub(crate) fn stop<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        self.no_interrupts(bus)?;
        bus.write32(WINDOW, RX_CONTROL, 0)?;
        bus.write32(WINDOW, TX_CONTROL, 0)?;
        bus.write32(WINDOW, CONTROL, STOP_MEMORY_ACCESS)?;
        bus.write32(WINDOW, CONTROL, RESET)?;
        Ok(())
    }

    /// We look at the card ourselves, so it must not interrupt anybody.
    fn no_interrupts<B: Bus>(&self, bus: &mut B) -> Result<(), Fault> {
        if self.model == Model::I82574 {
            bus.write32(WINDOW, 0x00d8, u32::MAX)?;
        } else {
            bus.write32(WINDOW, 0x150c, u32::MAX)?;
            bus.write32(WINDOW, 0x1528, u32::MAX)?;
        }
        Ok(())
    }

    pub(crate) fn start<B: Bus>(&mut self, bus: &mut B, now: u64) -> Result<Step, Fault> {
        let passed = now.saturating_sub(self.since);
        match self.phase {
            Phase::Quiet => {
                if bus.read32(WINDOW, STATUS)? == u32::MAX {
                    return Err(Fault::Gone);
                }
                self.no_interrupts(bus)?;
                bus.write32(WINDOW, RX_CONTROL, 0)?;
                bus.write32(WINDOW, TX_CONTROL, 0)?;
                let control = bus.read32(WINDOW, CONTROL)?;
                bus.write32(WINDOW, CONTROL, control | STOP_MEMORY_ACCESS)?;
                self.next(Phase::Reset, now);
            }
            Phase::Reset => {
                // If it never goes quiet, a reset is still the best we can do.
                let busy = bus.read32(WINDOW, STATUS)? & USES_MEMORY != 0;
                if !busy || passed > QUIET_US {
                    let control = bus.read32(WINDOW, CONTROL)?;
                    bus.write32(WINDOW, CONTROL, control | RESET)?;
                    self.next(Phase::Set, now);
                }
            }
            Phase::Set => {
                // Nobody may touch the registers right after a reset.
                if passed < RESET_US || bus.read32(WINDOW, CONTROL)? & RESET != 0 {
                    return Ok(Step::Wait);
                }
                // Some (QEMU's 82576) never say that they have read their settings. After
                // a while, go by the address instead: `set` checks that there is one.
                let told = bus.read32(WINDOW, MEMORY_CHIP)? & SETTINGS_READ != 0;
                if told || passed > SETTINGS_US {
                    self.set(bus)?;
                    self.next(Phase::QueuesOn, now);
                }
            }
            Phase::QueuesOn => {
                if self.model == Model::I82576 {
                    let rx = bus.read32(WINDOW, self.rx() + QUEUE_CONTROL)?;
                    let tx = bus.read32(WINDOW, self.tx() + QUEUE_CONTROL)?;
                    if rx & tx & QUEUE_ON == 0 {
                        return Ok(Step::Wait);
                    }
                }
                // One entry always stays empty, so that full and empty differ.
                self.rx_told = SLOTS - 1;
                bus.write32(WINDOW, self.rx() + TAIL, self.rx_told)?;
                return Ok(Step::Done);
            }
        }
        Ok(Step::Wait)
    }

    fn next(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.since = now;
    }

    fn set<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        self.no_interrupts(bus)?;
        let low = bus.read32(WINDOW, ADDRESS_LOW)?.to_le_bytes();
        let high = bus.read32(WINDOW, ADDRESS_HIGH)?;
        if high >> 31 == 0 {
            return Err(Fault::NotSupported); // The card does not know its own address.
        }
        let high = high.to_le_bytes();
        self.address = [low[0], low[1], low[2], low[3], high[0], high[1]];
        let control = bus.read32(WINDOW, CONTROL)? & !STOP_MEMORY_ACCESS;
        bus.write32(WINDOW, CONTROL, control | LINK_UP)?;

        let mut slot = 0;
        while slot < SLOTS {
            self.offer(bus, slot)?;
            bus.store64(TX_LIST + slot * 16, 0)?;
            bus.store64(TX_LIST + slot * 16 + 8, 0)?;
            slot += 1;
        }
        bus.barrier();
        let (rx, tx) = (self.rx(), self.tx());
        for (queue, list) in [(rx, RX_LIST), (tx, TX_LIST)] {
            let address = bus.device_address(list)?;
            bus.write32(WINDOW, queue + LIST_LOW, address as u32)?;
            bus.write32(WINDOW, queue + LIST_HIGH, (address >> 32) as u32)?;
            bus.write32(WINDOW, queue + LIST_LENGTH, SLOTS * 16)?;
            bus.write32(WINDOW, queue + HEAD, 0)?;
            bus.write32(WINDOW, queue + TAIL, 0)?;
        }
        let mut sending = ON | PAD;
        if self.model == Model::I82576 {
            // Buffers of 2 KiB, and the newer form of entry.
            bus.write32(WINDOW, rx + FORM, (BUFFER / 1024) | (1 << 25))?;
            for queue in [rx, tx] {
                let control = bus.read32(WINDOW, queue + QUEUE_CONTROL)?;
                bus.write32(WINDOW, queue + QUEUE_CONTROL, control | QUEUE_ON)?;
            }
            sending |= bus.read32(WINDOW, TX_CONTROL)?;
        } else {
            // What to do about collisions, as the datasheet recommends.
            sending |= 0x0f << 4 | 0x3f << 12;
        }
        bus.write32(WINDOW, TX_CONTROL, sending)?;
        // Nothing in bits 16 and 17 means buffers of 2 KiB.
        bus.write32(WINDOW, RX_CONTROL, ON | ALL_GROUPS | BROADCASTS | CUT_CHECKSUM)?;
        Ok(())
    }

    /// Makes one entry ready to be filled.
    fn offer<B: Bus>(&self, bus: &mut B, slot: u32) -> Result<(), Fault> {
        let at = RX_LIST + slot * 16;
        let address = bus.device_address(RX_BUFFERS + slot * BUFFER)?;
        bus.store64(at, address)?;
        // Also takes away the mark that says it is done.
        bus.store64(at + 8, 0)?;
        Ok(())
    }

    pub(crate) fn look<B: Bus>(&mut self, bus: &mut B) -> Result<Cable, Fault> {
        let status = bus.read32(WINDOW, STATUS)?;
        if status == u32::MAX {
            return Err(Fault::Gone);
        }
        if status & HAS_LINK != 0 {
            return Ok(Cable::In);
        }
        // The 82576 may wait to be asked. Once is enough: it goes on trying by itself.
        if self.model == Model::I82576 && !self.asked_for_speed {
            bus.write32(WINDOW, CABLE_CHIP, AGREE_ON_SPEED)?;
            self.asked_for_speed = true;
        }
        Ok(Cable::Out)
    }

    /// Takes back sent entries and returns how many frames have not left yet.
    pub(crate) fn waiting<B: Bus>(&mut self, bus: &mut B) -> Result<u32, Fault> {
        while self.tx_oldest != self.tx_next {
            if bus.load32(TX_LIST + self.tx_oldest * 16 + 12)? & DONE == 0 {
                break;
            }
            self.tx_oldest = (self.tx_oldest + 1) % SLOTS;
        }
        Ok((self.tx_next + SLOTS - self.tx_oldest) % SLOTS)
    }

    /// Changes whenever a frame has left.
    pub(crate) fn oldest(&self) -> u32 {
        self.tx_oldest
    }

    fn is_full(&self) -> bool {
        (self.tx_next + 1) % SLOTS == self.tx_oldest
    }

    pub(crate) fn room<B: Bus>(&mut self, bus: &mut B) -> Result<Room, Fault> {
        if self.is_full() {
            self.waiting(bus)?;
        }
        Ok(if self.is_full() { Room::No } else { Room::Yes })
    }

    pub(crate) fn send<B: Bus>(&mut self, bus: &mut B, frame: &[u8]) -> Result<(), Fault> {
        if self.is_full() {
            return Ok(()); // No room. `room` said so.
        }
        let buffer = TX_BUFFERS + self.tx_next * BUFFER;
        put(bus, buffer, frame)?;
        let at = TX_LIST + self.tx_next * 16;
        let length = frame.len() as u32;
        let address = bus.device_address(buffer)?;
        bus.store64(at, address)?;
        // One whole frame, add the checksum, and mark the entry when it has left.
        const COMMAND: u32 = 1 << 24 | 1 << 25 | 1 << 27;
        if self.model == Model::I82574 {
            bus.store32(at + 8, length | COMMAND)?;
            bus.store32(at + 12, 0)?;
        } else {
            // The newer form: a data entry, and the length of the frame once more.
            bus.store32(at + 8, length | 3 << 20 | 1 << 29 | COMMAND)?;
            bus.store32(at + 12, length << 14)?;
        }
        self.tx_next = (self.tx_next + 1) % SLOTS;
        Ok(())
    }

    pub(crate) fn receive<B: Bus>(
        &mut self,
        bus: &mut B,
        frame: &mut [u8; FRAME],
    ) -> Result<usize, Fault> {
        let old = self.model == Model::I82574;
        // Skips a few useless frames in a row, so that they do not look like the end.
        for _ in 0..8 {
            let slot = self.rx_next;
            let at = RX_LIST + slot * 16;
            // Both forms have a word with the marks and one with the length.
            let (marks_at, length_at) = if old { (at + 12, at + 8) } else { (at + 8, at + 12) };
            let marks = bus.load32(marks_at)?;
            if marks & DONE == 0 {
                return Ok(0);
            }
            // The rest is only valid once the mark has been read.
            bus.barrier();
            let length = bus.load32(length_at)? & 0xffff;
            if length > BUFFER {
                return Err(Fault::Nonsense);
            }
            // Damaged on the way. The checksums of TCP and IP are not the card's job.
            let errors = if old { marks >> 8 & 0x97 } else { marks >> 31 };
            let length = length as usize;
            let fits = (HEADER..=FRAME).contains(&length);
            let usable = fits && marks & WHOLE != 0 && errors == 0;
            if usable {
                get(bus, RX_BUFFERS + slot * BUFFER, &mut frame[..length])?;
            }
            self.offer(bus, slot)?;
            self.rx_next = (slot + 1) % SLOTS;
            if usable {
                return Ok(length);
            }
        }
        Ok(0)
    }

    pub(crate) fn flush<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let free = (self.rx_next + SLOTS - 1) % SLOTS;
        if self.rx_told == free && self.tx_told == self.tx_next {
            return Ok(());
        }
        bus.barrier();
        if self.rx_told != free {
            bus.write32(WINDOW, self.rx() + TAIL, free)?;
            self.rx_told = free;
        }
        if self.tx_told != self.tx_next {
            bus.write32(WINDOW, self.tx() + TAIL, self.tx_next)?;
            self.tx_told = self.tx_next;
        }
        Ok(())
    }
}
