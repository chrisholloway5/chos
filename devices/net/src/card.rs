//! One wired network card, whichever kind it is.
//!
//! The drivers only know how to start, send and receive. What to do when a card
//! misbehaves is decided here, once: switch it off, start it again, and after a few
//! tries give up and say why.

use chos_bus::{Bus, BusError};

use crate::gate::same;
use crate::intel::{Intel, Model};
use crate::virtio::Virtio;

/// Frames that can wait in each direction. A power of two.
pub(crate) const SLOTS: u32 = 128;
/// Room for one frame. Intel's cards count in these.
pub(crate) const BUFFER: u32 = 2048;
/// Both drivers lay out their shared memory like this: a page for each list, then
/// the buffers for receiving and the buffers for sending.
pub(crate) const RX_LIST: u32 = 0;
pub(crate) const TX_LIST: u32 = 4096;
pub(crate) const RX_BUFFERS: u32 = 8192;
pub(crate) const TX_BUFFERS: u32 = RX_BUFFERS + SLOTS * BUFFER;

/// The shared memory a card needs, in bytes.
pub const MEMORY: u32 = TX_BUFFERS + SLOTS * BUFFER;
/// The longest Ethernet frame without its checksum: 14 bytes of header, 1500 of data.
pub const FRAME: usize = 1514;
/// The shortest one that has a header.
pub(crate) const HEADER: usize = 14;

/// A card gets this long to start.
const START_US: u64 = 3_000_000;
/// And this long between two tries.
const PAUSE_US: u64 = 100_000;
/// After this many faults in a row, stop trying.
const TRIES: u32 = 4;
/// A card that worked this long gets all its tries back.
const GOOD_US: u64 = 60_000_000;
/// How often to look at the cable and the card's own health.
const LOOK_US: u64 = 100_000;
/// If nothing has left for this long, the card is stuck.
const STUCK_US: u64 = 5_000_000;

/// Why a card stopped working.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Fault {
    Gone = 0,
    /// It lacks something we need.
    NotSupported = 1,
    /// It did not start in time.
    NoAnswer = 2,
    /// It reported something impossible, such as a frame it was never given room for.
    Nonsense = 3,
    /// It stopped sending.
    Stuck = 4,
    /// Our own mistake: the driver asked for something outside its device.
    OutOfRange = 5,
}

impl Fault {
    /// For showing to a person.
    pub const fn words(self) -> &'static str {
        match self {
            Fault::Gone => "The network card is no longer there",
            Fault::NotSupported => "The network card lacks something chos needs",
            Fault::NoAnswer => "The network card did not start",
            Fault::Nonsense => "The network card is not working properly",
            Fault::Stuck => "The network card stopped sending",
            Fault::OutOfRange => "The network card's driver made a mistake and was stopped",
        }
    }
}

impl From<BusError> for Fault {
    fn from(error: BusError) -> Fault {
        match error {
            BusError::Gone => Fault::Gone,
            BusError::OutOfRange => Fault::OutOfRange,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    NoCable,
    Ready,
    /// It will not be tried again.
    Failed(Fault),
}

/// What a driver says after one step of starting.
pub(crate) enum Step {
    /// Call again.
    Wait,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cable {
    In,
    Out,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Room {
    Yes,
    No,
}

/// The two drivers.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Kind {
    Virtio = 0,
    Intel = 1,
}

/// Calls the same function of whichever driver it is.
macro_rules! driver {
    ($card:expr, $driver:ident => $call:expr) => {
        match $card.kind {
            Kind::Virtio => {
                let $driver = &mut $card.virtio;
                $call
            }
            Kind::Intel => {
                let $driver = &mut $card.intel;
                $call
            }
        }
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    /// Switched off, until the pause is over.
    Off = 0,
    Starting = 1,
    Running = 2,
    /// For good. `last_fault` says why.
    Failed = 3,
}

/// Only whole numbers inside, and all zero is a valid one. So it can be a part of
/// [`crate::Network`], which begins like that.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Card {
    /// Which of the next two is in use. Not an enum that holds them, because the GPU
    /// compiler cannot change such a thing in place.
    kind: Kind,
    virtio: Virtio,
    intel: Intel,
    stage: Stage,
    /// When this stage began.
    since: u64,
    tries: u32,
    restarts: u32,
    /// Meaningless before the first fault.
    last_fault: Fault,
    had_fault: bool,
    looked: u64,
    has_cable: bool,
    /// The oldest frame the card has not sent yet, and since when it has been that one.
    oldest: u32,
    waiting_since: u64,
}

impl Card {
    /// Finds the right driver. `settings` are the first 256 bytes of the card's PCI
    /// settings, as 64 words.
    ///
    /// Only models that were tested are listed. Their relatives have small differences
    /// that nobody here has checked.
    pub fn recognise(settings: &[u32; 64]) -> Option<Card> {
        // The maker is in the low half, the model in the high half.
        let (kind, model) = match settings[0] {
            // The second number is for cards that also speak the old way. We do not.
            0x1041_1af4 | 0x1000_1af4 => (Kind::Virtio, Model::I82574),
            0x10d3_8086 => (Kind::Intel, Model::I82574),
            0x10c9_8086 => (Kind::Intel, Model::I82576),
            _ => return None,
        };
        let mut virtio = Virtio::new();
        if kind == Kind::Virtio && !virtio.find(settings) {
            return None;
        }
        Some(Card {
            kind,
            virtio,
            intel: Intel::new(model),
            stage: Stage::Off,
            since: 0,
            tries: 0,
            restarts: 0,
            last_fault: Fault::Gone,
            had_fault: false,
            looked: 0,
            has_cable: false,
            oldest: 0,
            waiting_since: 0,
        })
    }

    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Virtio => "Virtual network card (virtio)",
            Kind::Intel => self.intel.name(),
        }
    }

    /// The card's own number. All zero until the card has started once.
    pub fn address(&self) -> [u8; 6] {
        match self.kind {
            Kind::Virtio => self.virtio.address,
            Kind::Intel => self.intel.address,
        }
    }

    pub fn state(&self) -> State {
        match self.stage {
            Stage::Off | Stage::Starting => State::Starting,
            Stage::Running if self.has_cable => State::Ready,
            Stage::Running => State::NoCable,
            Stage::Failed => State::Failed(self.last_fault),
        }
    }

    /// How often it was started again after a fault.
    pub fn restarts(&self) -> u32 {
        self.restarts
    }

    pub fn last_fault(&self) -> Option<Fault> {
        if self.had_fault { Some(self.last_fault) } else { None }
    }

    /// Call this often. Starts the card, watches its health and restarts it.
    pub(crate) fn poll<B: Bus>(&mut self, bus: &mut B) -> State {
        let now = bus.now_us();
        if let Err(fault) = self.step(bus, now) {
            self.fail(bus, fault);
        }
        self.state()
    }

    fn step<B: Bus>(&mut self, bus: &mut B, now: u64) -> Result<(), Fault> {
        let passed = now.saturating_sub(self.since);
        match self.stage {
            Stage::Failed => {}
            Stage::Off if self.tries > 0 && passed < PAUSE_US => {}
            Stage::Off => {
                if bus.memory_size() < MEMORY {
                    return Err(Fault::OutOfRange);
                }
                driver!(self, card => card.restart());
                self.stage = Stage::Starting;
                self.since = now;
            }
            Stage::Starting => match driver!(self, card => card.start(bus, now))? {
                Step::Wait if passed > START_US => return Err(Fault::NoAnswer),
                Step::Wait => {}
                Step::Done => {
                    let address = self.address();
                    if address[0] & 1 != 0 || same(&address, &[0; 6]) {
                        return Err(Fault::Nonsense);
                    }
                    self.stage = Stage::Running;
                    self.since = now;
                    self.waiting_since = now;
                    self.look(bus, now)?;
                }
            },
            Stage::Running => {
                if passed > GOOD_US {
                    self.tries = 0;
                }
                if now.saturating_sub(self.looked) >= LOOK_US {
                    self.look(bus, now)?;
                }
                let waiting = driver!(self, card => card.waiting(bus))?;
                // Not "fewer are waiting than before": a busy card gets new ones as fast
                // as it sends the old ones.
                let oldest = driver!(self, card => card.oldest());
                if waiting == 0 || oldest != self.oldest || !self.has_cable {
                    self.oldest = oldest;
                    self.waiting_since = now;
                } else if now.saturating_sub(self.waiting_since) > STUCK_US {
                    return Err(Fault::Stuck);
                }
            }
        }
        Ok(())
    }

    fn look<B: Bus>(&mut self, bus: &mut B, now: u64) -> Result<(), Fault> {
        self.looked = now;
        self.has_cable = driver!(self, card => card.look(bus))? == Cable::In;
        Ok(())
    }

    fn fail<B: Bus>(&mut self, bus: &mut B, fault: Fault) {
        // If switching it off fails too, there is nothing left to try.
        let _ = driver!(self, card => card.stop(bus));
        (self.last_fault, self.had_fault) = (fault, true);
        self.has_cable = false;
        self.since = bus.now_us();
        self.tries += 1;
        let hopeless = matches!(fault, Fault::NotSupported | Fault::OutOfRange | Fault::Gone);
        if hopeless || self.tries >= TRIES {
            self.stage = Stage::Failed;
        } else {
            self.restarts += 1;
            self.stage = Stage::Off;
        }
    }

    /// True if one more frame fits. Never true before the card is ready.
    pub(crate) fn can_send<B: Bus>(&mut self, bus: &mut B) -> bool {
        if self.state() != State::Ready {
            return false;
        }
        match driver!(self, card => card.room(bus)) {
            Ok(room) => room == Room::Yes,
            Err(fault) => {
                self.fail(bus, fault);
                false
            }
        }
    }

    /// Queues one frame. Call [`Card::can_send`] first: without room, the frame is lost.
    /// Only `link.rs` may call this, after the firewall has agreed.
    pub(crate) fn send<B: Bus>(&mut self, bus: &mut B, frame: &[u8]) {
        if self.state() != State::Ready || frame.len() < HEADER || frame.len() > FRAME {
            return;
        }
        if let Err(fault) = driver!(self, card => card.send(bus, frame)) {
            self.fail(bus, fault);
        }
    }

    /// Copies the next frame into `frame` and returns its length, or 0 if there is
    /// none. Only `link.rs` may call this: the firewall has not seen the frame yet.
    pub(crate) fn receive<B: Bus>(&mut self, bus: &mut B, frame: &mut [u8; FRAME]) -> usize {
        if self.stage != Stage::Running {
            return 0;
        }
        match driver!(self, card => card.receive(bus, frame)) {
            Ok(length) => length,
            Err(fault) => {
                self.fail(bus, fault);
                0
            }
        }
    }

    /// Tells the card about everything queued and freed since the last call. All in one
    /// go, because each register write is slow.
    pub(crate) fn flush<B: Bus>(&mut self, bus: &mut B) {
        if self.stage == Stage::Running
            && let Err(fault) = driver!(self, card => card.flush(bus))
        {
            self.fail(bus, fault);
        }
    }
}

/// Writes a frame to shared memory. `at` is a multiple of 4.
pub(crate) fn put<B: Bus>(bus: &mut B, at: u32, frame: &[u8]) -> Result<(), BusError> {
    let mut i = 0;
    while i < frame.len() {
        let mut word = [0u8; 4];
        let mut j = 0;
        while j < 4 && i + j < frame.len() {
            word[j] = frame[i + j];
            j += 1;
        }
        bus.store32(at + i as u32, u32::from_le_bytes(word))?;
        i += 4;
    }
    Ok(())
}

/// Copies a frame out of shared memory. The device can still change that memory, so
/// everything after this uses the copy.
pub(crate) fn get<B: Bus>(bus: &mut B, at: u32, frame: &mut [u8]) -> Result<(), BusError> {
    let mut i = 0;
    while i < frame.len() {
        let word = bus.load32(at + i as u32)?.to_le_bytes();
        let mut j = 0;
        while j < 4 && i + j < frame.len() {
            frame[i + j] = word[j];
            j += 1;
        }
        i += 4;
    }
    Ok(())
}
