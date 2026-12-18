//! The driver for Intel High Definition Audio.
//!
//! Call [`Hda::poll`] every few milliseconds. Once it says [`State::Ready`]:
//! - while [`Hda::play_room`] is at least [`crate::BLOCK`], give it a block;
//! - while [`Hda::recorded`] is at least [`crate::BLOCK`], collect one.
//!
//! If the device misbehaves, the driver resets it and starts again by itself.
//! After several failures in a row it switches the device off and says why.
//! If only recording fails, it goes on playing and [`Hda::can_record`] says no.

mod codec;
mod stream;

pub use codec::Use;
use codec::{Codec, PLAY_STREAM, RECORD_STREAM};
use stream::{MARGIN, RING, Stream};

use crate::{BLOCK, Block};
use chos_bus::{Bus, BusError};

/// How much memory the bus must share with the device.
pub const MEMORY_SIZE: u32 = RECORD_RING + RING * 4;
/// Waiting sound, in frames. Less reacts faster, more survives a busier PC.
pub const DELAY_MIN: u32 = MARGIN + 2 * BLOCK as u32;
pub const DELAY_MAX: u32 = RING / 4;
const DELAY_NORMAL: u32 = 1024;

/// The device's registers are in its first window.
const WINDOW: u32 = 0;

// Our shared memory.
const ORDERS: u32 = 0x0000;
const ANSWERS: u32 = 0x0800;
const PLAY_LIST: u32 = 0x1000;
const RECORD_LIST: u32 = 0x1100;
const PLAY_RING: u32 = 0x2000;
const RECORD_RING: u32 = PLAY_RING + RING * 4;

/// Registers. The bus works in 32 bits, so some hold several smaller ones.
mod reg {
    pub const ABOUT: u32 = 0x00;
    pub const CONTROL: u32 = 0x08;
    /// The upper half says which codecs there are.
    pub const CODECS: u32 = 0x0c;
    pub const INTERRUPTS: u32 = 0x20;
    pub const ORDERS: u32 = 0x40;
    pub const ORDERS_WRITTEN: u32 = 0x48;
    /// Control, status and size, in one byte each.
    pub const ORDERS_CONTROL: u32 = 0x4c;
    pub const ANSWERS: u32 = 0x50;
    /// The lower half is where the device is, the upper how often it tells us.
    pub const ANSWERS_WRITTEN: u32 = 0x58;
    pub const ANSWERS_CONTROL: u32 = 0x5c;
    pub const STREAMS: u32 = 0x80;
    pub const STREAM_LEN: u32 = 0x20;
    // Within a stream. Its control and status come first.
    pub const POSITION: u32 = 0x04;
    pub const LENGTH: u32 = 0x08;
    pub const LAST_PIECE: u32 = 0x0c;
    pub const FORMAT: u32 = 0x10;
    pub const LIST: u32 = 0x18;
}

/// How long the device may take for a reset, and a codec for an answer.
const RESET_US: u64 = 100_000;
const ANSWER_US: u64 = 100_000;
/// How long the device must stay in reset, and codecs get to report.
const HOLD_US: u64 = 200;
const REPORT_US: u64 = 1_000;
/// How long getting to know one codec may take, however slow it is.
const ASK_US: u64 = 10_000_000;
/// How often we look at the jacks and at the device's health.
const CHECK_US: u64 = 250_000;
/// After this long without trouble, earlier trouble is forgotten.
const CALM_US: u64 = 10_000_000;
const TRIES: u32 = 3;
/// Questions and answers per poll, so that a poll stays short.
const TALK: u32 = 8;

/// What is wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Fault {
    /// Nothing is wrong. Never reported, but zeroed memory must mean something.
    Nothing = 0,
    /// Unplugged or switched off.
    Gone = 1,
    /// This is not a sound device we know, or its registers are missing.
    NotSupported = 2,
    /// The bus shares too little memory, or memory the device cannot reach.
    BadMemory = 3,
    NoReset = 4,
    /// Nothing is connected to the controller.
    NoCodec = 5,
    /// The codec stopped answering.
    NoAnswer = 6,
    /// No way to a speaker or jack. Also for HDMI, which we cannot do yet.
    NoOutput = 7,
    /// The device reported something impossible.
    Nonsense = 8,
    /// The device stopped playing or recording.
    Stopped = 9,
}

impl From<BusError> for Fault {
    fn from(error: BusError) -> Self {
        match error {
            BusError::Gone => Fault::Gone,
            BusError::OutOfRange => Fault::NotSupported,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Starting,
    Ready,
    Failed(Fault),
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Step {
    Off = 0,
    /// Looking at the device and switching off what still runs.
    Check = 1,
    /// Waiting until that has stopped, as it must before a reset.
    Stopping = 2,
    Resetting = 3,
    Holding = 4,
    Waking = 5,
    /// Waiting for the codecs to report.
    Listening = 6,
    /// Finding our way around the codec.
    Asking = 7,
    Running = 8,
    Failed = 9,
}

pub struct Hda {
    step: Step,
    fault: Fault,
    tries: u32,
    /// When the current step started, or the last question was asked.
    since_us: u64,
    /// When we began with the current codec.
    codec_us: u64,
    checked_us: u64,
    ready_us: u64,
    /// One bit each: codecs not yet tried, and codecs that do not answer.
    codecs: u32,
    silent: u32,
    address: u32,
    codec: Codec,
    waiting: bool,
    /// Entries in both rings, and how far we are in them.
    orders_len: u32,
    answers_len: u32,
    /// The length of the second one, as the device writes it.
    answers_size: u32,
    ordered: u32,
    answered: u32,
    play: Stream,
    record: Stream,
    /// The device has a stream that can record.
    has_record: bool,
    recording: bool,
    delay: u32,
}

impl Hda {
    pub const fn new() -> Self {
        Hda {
            step: Step::Off,
            fault: Fault::Nothing,
            tries: 0,
            since_us: 0,
            codec_us: 0,
            checked_us: 0,
            ready_us: 0,
            codecs: 0,
            silent: 0,
            address: 0,
            codec: Codec::new(),
            waiting: false,
            orders_len: 0,
            answers_len: 0,
            answers_size: 0,
            ordered: 0,
            answered: 0,
            play: Stream::new(),
            record: Stream::new(),
            has_record: false,
            recording: false,
            delay: DELAY_NORMAL,
        }
    }

    /// Starts, or starts again after a failure. Settings are kept.
    pub fn start(&mut self) {
        (self.step, self.tries, self.silent) = (Step::Check, 0, 0);
        (self.play.missed, self.record.missed) = (0, 0);
        self.delay = self.delay.clamp(DELAY_MIN, DELAY_MAX);
    }

    /// Switches the device off.
    pub fn stop<B: Bus>(&mut self, bus: &mut B) {
        let _ = self.quiet(bus);
        self.step = Step::Off;
    }

    pub fn state(&self) -> State {
        match self.step {
            Step::Off => State::Off,
            Step::Running => State::Ready,
            Step::Failed => State::Failed(self.fault),
            _ => State::Starting,
        }
    }

    /// 0 is silent and 100 the loudest that is not boosted.
    pub fn set_volume(&mut self, percent: u32, muted: bool) {
        let percent = percent.min(100);
        self.codec.set_volume(QUIETER[percent as usize] as u32, muted || percent == 0);
    }

    /// False if the codec has no volume of its own. Use the mixer's then.
    pub fn has_volume(&self) -> bool {
        self.codec.has_volume()
    }

    /// The microphone is off until this switches it on. If recording then fails,
    /// `can_record` says no from there on, and `start` gives it another chance.
    pub fn set_recording(&mut self, on: bool) {
        self.recording = on;
        self.codec.set_recording(on && self.has_record);
    }

    pub fn can_record(&self) -> bool {
        self.has_record && self.codec.can_record()
    }

    /// Where sound comes out now, or `Nothing` if every jack is empty.
    pub fn output(&self) -> Use {
        self.codec.output()
    }

    pub fn input(&self) -> Use {
        self.codec.input()
    }

    /// How much sound to keep waiting, in frames.
    pub fn set_delay(&mut self, frames: u32) {
        self.delay = frames.clamp(DELAY_MIN, DELAY_MAX);
    }

    /// Frames that it would like now.
    pub fn play_room(&self) -> u32 {
        if self.step == Step::Running { self.delay.saturating_sub(self.play.waiting) } else { 0 }
    }

    /// Takes a block if there is room for one, and says how many frames it took.
    pub fn play<B: Bus>(&mut self, bus: &mut B, block: &Block) -> u32 {
        // If this fails the device is gone, and the next poll will notice.
        if self.play_room() < BLOCK as u32 || self.play.play(bus, block).is_err() {
            return 0;
        }
        BLOCK as u32
    }

    /// Recorded frames that can be collected now.
    pub fn recorded(&self) -> u32 {
        if self.step == Step::Running { self.record.collectable() } else { 0 }
    }

    /// Collects the oldest block, and says how many frames that was: all or none.
    pub fn record<B: Bus>(&mut self, bus: &mut B, block: &mut Block) -> u32 {
        if self.recorded() < BLOCK as u32 || self.record.record(bus, block).is_err() {
            return 0;
        }
        BLOCK as u32
    }

    /// Times the sound ran out, because `play` was not called in time or
    /// because there was nothing more to play.
    pub fn ran_out(&self) -> u32 {
        self.play.missed
    }

    /// Recorded frames that were lost because nobody collected them in time.
    pub fn lost(&self) -> u32 {
        self.record.missed
    }

    pub fn poll<B: Bus>(&mut self, bus: &mut B) -> State {
        if let Err(fault) = self.work(bus) {
            self.tries += 1;
            self.fault = fault;
            let final_one = matches!(fault, Fault::Gone | Fault::NotSupported | Fault::BadMemory);
            self.step = if final_one || self.tries >= TRIES { Step::Failed } else { Step::Check };
            let _ = if self.step == Step::Failed { self.quiet(bus) } else { self.halt(bus) };
        }
        self.state()
    }

    fn work<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let passed = bus.now_us().saturating_sub(self.since_us);
        match self.step {
            Step::Off | Step::Failed => {}
            Step::Check => {
                self.check(bus)?;
                self.halt(bus)?;
                // Nothing old may be heard after a new start.
                for frame in 0..RING {
                    bus.store32(PLAY_RING + frame * 4, 0)?;
                }
                self.begin(bus, Step::Stopping);
            }
            Step::Stopping => {
                // If it will not stop, a reset is all that is left.
                if self.still_running(bus)? == 0 || passed > RESET_US {
                    bus.write32(WINDOW, reg::CONTROL, 0)?;
                    self.begin(bus, Step::Resetting);
                }
            }
            Step::Resetting => {
                if control(bus)? & 1 == 0 {
                    self.begin(bus, Step::Holding);
                } else if passed > RESET_US {
                    return Err(Fault::NoReset);
                }
            }
            Step::Holding => {
                if passed >= HOLD_US {
                    bus.write32(WINDOW, reg::CONTROL, 1)?;
                    self.begin(bus, Step::Waking);
                }
            }
            Step::Waking => {
                if control(bus)? & 1 == 1 {
                    self.begin(bus, Step::Listening);
                } else if passed > RESET_US {
                    return Err(Fault::NoReset);
                }
            }
            Step::Listening => {
                if passed < REPORT_US {
                    return Ok(());
                }
                let found = bus.read32(WINDOW, reg::CODECS)? >> 16 & 0x7fff;
                if found != 0 {
                    self.codecs = found & !self.silent;
                    self.open_rings(bus)?;
                    self.next_codec(bus)?;
                } else if passed > RESET_US {
                    return Err(Fault::NoCodec);
                }
            }
            Step::Asking => {
                self.talk(bus)?;
                if self.codec.is_useless() {
                    self.next_codec(bus)?;
                } else if self.codec.is_ready() && !self.waiting {
                    self.play.run(bus)?;
                    self.begin(bus, Step::Running);
                    (self.ready_us, self.checked_us) = (self.since_us, self.since_us);
                } else if bus.now_us().saturating_sub(self.codec_us) > ASK_US {
                    self.silent |= 1 << self.address;
                    return Err(Fault::NoAnswer);
                }
            }
            Step::Running => self.run(bus)?,
        }
        Ok(())
    }

    fn begin<B: Bus>(&mut self, bus: &mut B, step: Step) {
        (self.step, self.since_us) = (step, bus.now_us());
    }

    /// Whether this is a device we can drive, before we change anything.
    fn check<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let about = bus.read32(WINDOW, reg::ABOUT)?;
        if about == u32::MAX {
            return Err(Fault::Gone);
        }
        let (inputs, outputs) = (about >> 8 & 0xf, about >> 12 & 0xf);
        if about >> 24 != 1 || outputs == 0 {
            return Err(Fault::NotSupported);
        }
        if bus.memory_size() < MEMORY_SIZE {
            return Err(Fault::BadMemory);
        }
        let end = bus.device_address(MEMORY_SIZE - 1)?;
        if about & 1 == 0 && end > u32::MAX as u64 {
            return Err(Fault::BadMemory);
        }
        self.has_record = inputs > 0;
        self.codec.set_recording(self.recording && self.has_record);
        // Streams that record come first.
        self.play.place(inputs, PLAY_STREAM, PLAY_RING, PLAY_LIST);
        self.record.place(0, RECORD_STREAM, RECORD_RING, RECORD_LIST);
        Ok(())
    }

    /// Stops everything and puts the device in reset, where it stays silent and
    /// leaves memory alone.
    fn quiet<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        self.halt(bus)?;
        // There is no later poll to wait in, so only look a few times.
        for _ in 0..32 {
            if self.still_running(bus)? == 0 {
                break;
            }
        }
        Ok(bus.write32(WINDOW, reg::CONTROL, 0)?)
    }

    /// Tells every stream and both rings to stop.
    fn halt<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        self.waiting = false;
        (self.play.on, self.record.on) = (false, false);
        (self.play.waiting, self.record.waiting) = (0, 0);
        bus.write32(WINDOW, reg::INTERRUPTS, 0)?;
        for index in 0..streams(bus)? {
            bus.write32(WINDOW, reg::STREAMS + index * reg::STREAM_LEN, 0)?;
        }
        bus.write32(WINDOW, reg::ORDERS_CONTROL, 0)?;
        Ok(bus.write32(WINDOW, reg::ANSWERS_CONTROL, 0)?)
    }

    /// Not 0 as long as a stream or a ring has not stopped yet.
    fn still_running<B: Bus>(&self, bus: &mut B) -> Result<u32, Fault> {
        let mut busy = bus.read32(WINDOW, reg::ORDERS_CONTROL)?;
        busy |= bus.read32(WINDOW, reg::ANSWERS_CONTROL)?;
        for index in 0..streams(bus)? {
            busy |= bus.read32(WINDOW, reg::STREAMS + index * reg::STREAM_LEN)?;
        }
        Ok(busy & RING_ON) // the same bit in all of them
    }

    /// Sets up the two rings for talking to codecs: orders out, answers back.
    fn open_rings<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let (size, len) = ring_size(bus.read32(WINDOW, reg::ORDERS_CONTROL)?);
        self.orders_len = len;
        let address = bus.device_address(ORDERS)?;
        bus.write64(WINDOW, reg::ORDERS, address)?;
        bus.write32(WINDOW, reg::ORDERS_CONTROL, size | RING_ON)?;

        let (size, len) = ring_size(bus.read32(WINDOW, reg::ANSWERS_CONTROL)?);
        (self.answers_size, self.answers_len) = (size, len);
        let address = bus.device_address(ANSWERS)?;
        bus.write64(WINDOW, reg::ANSWERS, address)?;
        // Back to the start, and report every single answer.
        bus.write32(WINDOW, reg::ANSWERS_WRITTEN, 1 << 16 | 1 << 15)?;
        bus.write32(WINDOW, reg::ANSWERS_CONTROL, size | RING_ON | REPORT)?;
        (self.ordered, self.answered, self.waiting) = (0, 0, false);
        Ok(())
    }

    fn next_codec<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        if self.codecs == 0 {
            let fault = if self.silent != 0 { Fault::NoAnswer } else { Fault::NoOutput };
            self.silent = 0; // it may have been a hiccup, so try them all again
            return Err(fault);
        }
        self.address = self.codecs.trailing_zeros();
        self.codecs &= self.codecs - 1;
        self.codec.start(self.address);
        (self.step, self.codec_us) = (Step::Asking, bus.now_us());
        Ok(())
    }

    /// Asks the codec's next few questions. One at a time, because the next one
    /// usually depends on the answer.
    fn talk<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        for _ in 0..TALK {
            if self.waiting {
                self.listen(bus)?;
            }
            if self.waiting {
                return Ok(());
            }
            let Some(order) = self.codec.next() else { return Ok(()) };
            self.ordered = (self.ordered + 1) % self.orders_len.max(1);
            bus.store32(ORDERS + self.ordered * 4, order)?;
            bus.barrier();
            bus.write32(WINDOW, reg::ORDERS_WRITTEN, self.ordered)?;
            (self.waiting, self.since_us) = (true, bus.now_us());
        }
        Ok(())
    }

    fn listen<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        let written = bus.read32(WINDOW, reg::ANSWERS_WRITTEN)?;
        if written == u32::MAX {
            return Err(Fault::Gone);
        }
        let written = written & 0xff;
        if written >= self.answers_len {
            return Err(Fault::Nonsense);
        }
        bus.barrier();
        let any = self.answered != written;
        while self.answered != written {
            self.answered = (self.answered + 1) % self.answers_len;
            let answer = bus.load64(ANSWERS + self.answered * 8)?;
            let (value, from) = (answer as u32, (answer >> 32) as u32);
            // Skip what a codec says unasked, and what another one says. Also
            // skip a second answer, so that it is not taken for the next one.
            if self.waiting && from & 0x1f == self.address {
                self.waiting = false;
                self.codec.answer(value);
            }
        }
        if any {
            let seen = self.answers_size | RING_ON | REPORT | REPORTED;
            bus.write32(WINDOW, reg::ANSWERS_CONTROL, seen)?;
        }
        if self.waiting && bus.now_us().saturating_sub(self.since_us) > ANSWER_US {
            self.silent |= 1 << self.address;
            return Err(Fault::NoAnswer);
        }
        Ok(())
    }

    fn run<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        self.talk(bus)?;
        self.play.follow_playing(bus)?;
        if let Err(fault) = self.follow_recording(bus) {
            self.give_up_recording(bus, fault)?;
        }
        let now = bus.now_us();
        if now.saturating_sub(self.checked_us) >= CHECK_US {
            self.checked_us = now;
            if control(bus)? & 1 == 0 {
                return Err(Fault::Stopped); // something else has reset it
            }
            self.play.check(bus)?;
            if let Err(fault) = self.record.check(bus) {
                self.give_up_recording(bus, fault)?;
            }
            self.codec.check_jacks();
            if now.saturating_sub(self.ready_us) >= CALM_US {
                self.tries = 0;
            }
        }
        Ok(())
    }

    fn follow_recording<B: Bus>(&mut self, bus: &mut B) -> Result<(), Fault> {
        if self.record.on {
            self.record.follow_recording(bus)?;
        }
        let wanted = self.recording && self.can_record();
        if wanted && !self.record.on && self.codec.is_ready() && !self.waiting {
            self.record.run(bus)?;
        } else if !wanted && self.record.on {
            self.record.stop(bus)?;
        }
        Ok(())
    }

    /// Goes on without recording until the next start, because a broken
    /// microphone is no reason to stop the music.
    fn give_up_recording<B: Bus>(&mut self, bus: &mut B, fault: Fault) -> Result<(), Fault> {
        if !matches!(fault, Fault::Stopped | Fault::Nonsense) {
            return Err(fault);
        }
        self.has_record = false;
        self.codec.set_recording(false);
        self.record.stop(bus)
    }
}

impl Default for Hda {
    fn default() -> Self {
        Self::new()
    }
}

/// The ring is on.
const RING_ON: u32 = 1 << 1;
/// Report answers. Interrupts are off, but the device then notes them down, and
/// waits after each one until we have cleared the note.
const REPORT: u32 = 1 << 0;
const REPORTED: u32 = 0b101 << 8;

/// How many streams the device says it has: to record, to play, and for both.
fn streams<B: Bus>(bus: &mut B) -> Result<u32, Fault> {
    let about = bus.read32(WINDOW, reg::ABOUT)?;
    Ok(((about >> 8 & 0xf) + (about >> 12 & 0xf) + (about >> 3 & 0x1f)).min(30))
}

fn control<B: Bus>(bus: &mut B) -> Result<u32, Fault> {
    match bus.read32(WINDOW, reg::CONTROL)? {
        u32::MAX => Err(Fault::Gone),
        control => Ok(control),
    }
}

/// The biggest ring that the device can do: its setting and its length.
fn ring_size(about: u32) -> (u32, u32) {
    match about >> 20 & 0xf {
        can if can & 4 != 0 => (2 << 16, 256),
        can if can & 2 != 0 => (1 << 16, 16),
        _ => (0, 2),
    }
}

/// How much quieter each slider position is, in quarters of a decibel. The same
/// curve as [`crate::mixer::volume_from_percent`].
static QUIETER: [u16; 101] = quieter();

const fn quieter() -> [u16; 101] {
    let mut out = [480; 101];
    let mut percent = 1;
    while percent <= 100 {
        // 60 decibels for each factor of ten.
        let tens = ln(100.0 / percent as f64) / ln(10.0);
        out[percent] = (tens * 240.0 + 0.5) as u16;
        percent += 1;
    }
    out
}

const fn ln(mut x: f64) -> f64 {
    let mut halvings = 0.0;
    while x > 1.5 {
        x /= 2.0;
        halvings += 1.0;
    }
    let t = (x - 1.0) / (x + 1.0);
    let (mut sum, mut power, mut k) = (0.0, t, 1.0);
    while k < 40.0 {
        sum += 2.0 * power / k;
        power *= t * t;
        k += 2.0;
    }
    sum + halvings * core::f64::consts::LN_2
}

#[cfg(test)]
pub mod tests;
