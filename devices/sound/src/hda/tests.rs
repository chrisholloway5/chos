//! A pretend sound device that can misbehave in many ways, and what the driver
//! makes of it. It has the registers of a real one, 32 bits at a time.

use super::*;
use crate::{BLOCK, Frame, SILENCE};

/// A fixed row of made-up numbers: the same seed always gives the same row.
pub struct Random(pub u64);

impl Random {
    pub fn number(&mut self) -> u32 {
        // "SplitMix64", in the public domain.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ z >> 31) as u32
    }

    pub fn below(&mut self, limit: u32) -> u32 {
        self.number() % limit
    }
}

/// One widget of a pretend codec.
#[derive(Clone, Default)]
struct Part {
    node: u32,
    about: u32,
    pin: u32,
    pin_use: u32,
    feeds: Vec<u32>,
    /// The list of feeds as the codec writes it down, if not one by one.
    short_list: Vec<u32>,
    amp_in: u32,
    amp_out: u32,
    formats: u32,
    /// What the driver has set.
    feed: u32,
    level_in: [u32; 16],
    level_out: u32,
    order: u32,
    stream: u32,
    format: u32,
    speaker_amp: u32,
    on: bool,
    plugged: bool,
}

const KIND: u32 = 20;
const AMP: u32 = 1 << 31 | 2 << 16 | 0x57 << 8 | 0x57; // 0.75 dB steps, full at the top
const MUTE_ONLY: u32 = 1 << 31;
const GOOD: u32 = 1 << 17 | 1 << 6;

const IN: u32 = 1 << 1 | 1 << 3;
const OUT: u32 = 1 << 2 | 1 << 3;
const HAS_FEEDS: u32 = 1 << 8;
const DIGITAL: u32 = 1 << 9;
const POWER: u32 = 1 << 10;
const MUTED: u32 = 1 << 7;

const SENSES: u32 = 1 << 2;
const HEADPHONE_AMP: u32 = 1 << 3;
const CAN_OUT: u32 = 1 << 4;
const CAN_IN: u32 = 1 << 5;
const SPEAKER_AMP: u32 = 1 << 16;

const FIXED: u32 = 2 << 30;
const LINE_OUT: u32 = 0;
const SPEAKER: u32 = 1 << 20;
const HEADPHONE: u32 = 2 << 20;
const MICROPHONE: u32 = 0xa << 20;

fn part(node: u32, kind: u32, about: u32, feeds: &[u32]) -> Part {
    let has_feeds = if feeds.is_empty() { 0 } else { HAS_FEEDS };
    Part {
        node,
        about: kind << KIND | about | has_feeds | 1,
        feeds: feeds.to_vec(),
        level_out: MUTED,
        level_in: [MUTED; 16],
        ..Part::default()
    }
}

fn pin(node: u32, about: u32, feeds: &[u32], pin: u32, pin_use: u32) -> Part {
    Part { pin, pin_use, ..part(node, 4, about, feeds) }
}

fn player(node: u32, amp_out: u32, formats: u32) -> Part {
    let amp = if amp_out == 0 { 0 } else { OUT };
    Part { amp_out, formats, ..part(node, 0, amp | 1 << 4, &[]) }
}

/// Wired like a common laptop: two converters that each reach both outputs,
/// through mixers that can also carry the microphone back out.
fn laptop() -> Vec<Part> {
    let powered = |mut part: Part| {
        part.about |= POWER;
        part
    };
    let recorder = |node, feeds: &[u32]| Part {
        amp_in: AMP,
        formats: GOOD,
        ..part(node, 1, IN | POWER | 1 << 4, feeds)
    };
    let mixer = |node, feeds: &[u32]| Part { amp_in: MUTE_ONLY, ..part(node, 2, IN, feeds) };
    vec![
        powered(player(0x02, AMP, GOOD)),
        powered(player(0x03, AMP, GOOD)),
        Part { formats: GOOD, ..part(0x06, 0, DIGITAL | 1 << 4, &[]) },
        recorder(0x08, &[0x23]),
        recorder(0x09, &[0x22]),
        mixer(0x0b, &[0x18, 0x19, 0x1a]),
        mixer(0x0c, &[0x0b, 0x02]),
        mixer(0x0d, &[0x0b, 0x03]),
        pin(0x12, 0, &[], CAN_IN, FIXED | MICROPHONE),
        Part {
            amp_out: MUTE_ONLY,
            ..pin(0x14, OUT | POWER, &[0x0d, 0x0c], CAN_OUT | SPEAKER_AMP, FIXED | SPEAKER)
        },
        pin(0x17, 0, &[0x0c], CAN_OUT, 1 << 30 | SPEAKER), // not connected to anything
        Part {
            amp_in: 3 << 8 | 0x27 << 16,
            ..pin(0x18, IN | POWER, &[], CAN_IN | CAN_OUT | SENSES | 1 << 12, MICROPHONE)
        },
        pin(0x19, 0, &[], CAN_IN, 1 << 30),
        pin(0x1a, 0, &[], CAN_IN | SENSES, 1 << 30),
        pin(0x1e, DIGITAL, &[0x06], CAN_OUT, 4 << 20),
        Part {
            amp_out: MUTE_ONLY,
            ..pin(0x21, OUT | POWER, &[0x0c, 0x0d], CAN_OUT | SENSES | HEADPHONE_AMP, HEADPHONE)
        },
        part(0x22, 3, 0, &[0x18, 0x19, 0x1a, 0x12]),
        mixer(0x23, &[0x18, 0x19, 0x1a, 0x12]),
    ]
}

/// Everything that can go wrong. All off is a good device.
#[derive(Clone, Default)]
struct Trouble {
    stuck_in_reset: bool,
    /// One bit for each codec that never answers.
    silent_codecs: u32,
    /// Stops answering after this many.
    answers: Option<u32>,
    answers_twice: bool,
    talks_unasked: bool,
    wrong_place: bool,
    /// What it says its position is.
    position: Option<u32>,
    stops_by_itself: bool,
    /// The stream that records never moves, or says this.
    record_position: Option<u32>,
    /// How long a codec takes to answer.
    slow_us: u64,
    /// 0 for rings of 256 entries, 1 for 2 and 2 for 16.
    small_rings: u32,
    no_address64: bool,
    /// Out of 1,000 answers, how many are random.
    random: u32,
}

struct Pretend {
    codecs: Vec<(u32, Vec<Part>)>,
    trouble: Trouble,
    random: Random,
    memory: Vec<u32>,
    regs: Vec<u32>,
    now: u64,
    /// How far each stream has got, in frames, and when that was.
    moved: [u64; 2],
    moved_us: u64,
    /// What has come out, and the number of the next frame that goes in.
    heard: Vec<Frame>,
    recorded: u32,
    orders_read: u32,
    /// Requests since the last poll, and answers ever.
    requests: u32,
    answers: u64,
    gone: bool,
    /// When the next answer may come, and when a stream was last switched off.
    due: u64,
    stopped: u64,
    /// Resets and restarts while a stream was still running.
    rushed: u32,
}

const BASE: u64 = 0x12_3456_0000;
/// The device has one stream that records and one that plays.
const RECORD: usize = 0x80 / 4;
const PLAY: usize = 0xa0 / 4;

impl Pretend {
    fn new(parts: Vec<Part>) -> Pretend {
        Pretend {
            codecs: vec![(0, parts)],
            trouble: Trouble::default(),
            random: Random(1),
            memory: vec![0; MEMORY_SIZE as usize / 4],
            regs: vec![0; 0x180 / 4],
            now: 1_000_000,
            moved: [0; 2],
            moved_us: 1_000_000,
            heard: Vec::new(),
            recorded: 0,
            orders_read: 0,
            requests: 0,
            answers: 0,
            gone: false,
            due: 0,
            stopped: 0,
            rushed: 0,
        }
    }

    fn part(&mut self, node: u32) -> &mut Part {
        self.codecs[0].1.iter_mut().find(|part| part.node == node).unwrap()
    }

    fn wait(&mut self, us: u64) {
        self.now += us;
        self.run_streams();
    }

    fn count(&mut self) {
        self.requests += 1;
        self.now += 1;
    }

    /// Passes on an answer, or a made-up one.
    fn maybe(&mut self, value: u32) -> u32 {
        self.answers += 1;
        if self.trouble.random == 0 || self.random.below(1000) >= self.trouble.random {
            return value;
        }
        match self.random.below(6) {
            0 => 0,
            1 => u32::MAX,
            2 => value ^ 1 << self.random.below(32),
            3 => value.wrapping_add(self.random.below(16)),
            4 => self.random.below(0x1_0000),
            _ => self.random.number(),
        }
    }

    fn address(&self, register: usize) -> usize {
        let address = self.regs[register] as u64 | (self.regs[register + 1] as u64) << 32;
        (address - BASE) as usize / 4
    }

    /// Plays and records everything that is due by now.
    fn run_streams(&mut self) {
        let frames = (self.now - self.moved_us) * 48 / 1000;
        self.moved_us += frames * 1000 / 48;
        for (index, regs) in [(0, RECORD), (1, PLAY)] {
            if self.regs[regs] & 2 == 0 {
                continue;
            }
            assert_eq!(self.regs[regs + 4] >> 16, 0x0011, "48,000 Hz, 16 bits, two channels");
            assert_eq!(self.regs[regs] >> 20 & 0xf, 2 - index as u32, "the stream's number");
            let (bytes, pieces) = (self.regs[regs + 2], self.regs[regs + 3] as usize + 1);
            assert!(pieces >= 2 && self.regs[regs + 6].is_multiple_of(128));
            let list = self.address(regs + 6);
            let lens: Vec<u32> = (0..pieces).map(|i| self.memory[list + i * 4 + 2]).collect();
            assert_eq!(lens.iter().sum::<u32>(), bytes);
            for _ in 0..frames {
                let byte = (self.moved[index] * 4 % bytes as u64) as u32;
                let piece = list + (byte / lens[0]) as usize * 4;
                let address = self.memory[piece] as u64 | (self.memory[piece + 1] as u64) << 32;
                let at = (address - BASE + (byte % lens[0]) as u64) as usize / 4;
                if index == 1 {
                    let word = self.memory[at];
                    self.heard.push([word as i16, (word >> 16) as i16]);
                } else {
                    self.memory[at] = self.recorded;
                    self.recorded += 1;
                }
                self.moved[index] += 1;
            }
            self.regs[regs + 1] = (self.moved[index] * 4 % bytes as u64) as u32;
        }
    }

    /// Carries out new orders, as the device does on its own.
    fn run_codecs(&mut self) {
        if self.regs[0x4c / 4] & 2 == 0 || self.regs[0x5c / 4] & 2 == 0 {
            return;
        }
        if self.now < self.due {
            return;
        }
        let len = [2, 16, 256][(self.regs[0x4c / 4] >> 16 & 3) as usize];
        while self.orders_read != self.regs[0x48 / 4] & 0xff {
            self.orders_read = (self.orders_read + 1) % len;
            let order = self.memory[self.address(0x40 / 4) + self.orders_read as usize];
            let (address, node) = (order >> 28, order >> 20 & 0x7f);
            let silent = self.trouble.silent_codecs >> address & 1 != 0;
            if silent || self.trouble.answers == Some(0) {
                continue;
            }
            if let Some(left) = &mut self.trouble.answers {
                *left -= 1;
            }
            let Some((_, parts)) = self.codecs.iter_mut().find(|codec| codec.0 == address) else {
                continue;
            };
            let value = obey(parts, node, order & 0xf_ffff);
            let value = self.maybe(value);
            if self.trouble.talks_unasked {
                self.say(0xdead_beef, address | 1 << 4);
                self.say(0xdead_beef, address ^ 1);
            }
            self.say(value, address);
            if self.trouble.answers_twice {
                self.say(value ^ 0xffff, address);
            }
        }
    }

    fn still_stopping(&self) -> bool {
        self.stopped != 0 && self.now < self.stopped + 40
    }

    fn say(&mut self, value: u32, from: u32) {
        let len = [2, 16, 256][(self.regs[0x5c / 4] >> 16 & 3) as usize];
        let at = ((self.regs[0x58 / 4] & 0xff) + 1) % len;
        let place = self.address(0x50 / 4) + at as usize * 2;
        (self.memory[place], self.memory[place + 1]) = (value, from);
        self.regs[0x58 / 4] = if self.trouble.wrong_place { 200 } else { at };
    }

    /// Follows the sound backwards from every output, as a listener would: the
    /// pins where our sound really comes out, and how many dB quieter.
    fn sounding(&self) -> Vec<(u32, f64)> {
        let parts = &self.codecs[0].1;
        let level = |part: &Part, amp: u32, level: u32| -> Option<f64> {
            if amp >> 31 != 0 && level & MUTED != 0 {
                return None;
            }
            assert!(level & 0x7f <= amp >> 8 & 0x7f, "{:#x} is set too high", part.node);
            let steps = (amp & 0x7f) as f64 - (level & 0x7f) as f64;
            Some(steps * ((amp >> 16 & 0x7f) + 1) as f64 / 4.0)
        };
        let mut out = Vec::new();
        for pin in parts.iter().filter(|part| part.about >> KIND & 0xf == 4) {
            if pin.order & 1 << 6 == 0 {
                continue;
            }
            assert!(pin.pin & CAN_OUT != 0);
            let mut line = vec![(pin.node, 0.0, 0)];
            while let Some((node, mut quieter, depth)) = line.pop() {
                let Some(part) = parts.iter().find(|part| part.node == node) else { continue };
                if depth > 8 || (part.about & POWER != 0 && !part.on) {
                    continue;
                }
                if part.about & 1 << 2 != 0 {
                    let Some(more) = level(part, part.amp_out, part.level_out) else { continue };
                    quieter += more;
                }
                let kind = part.about >> KIND & 0xf;
                if kind == 0 && part.stream == 1 << 4 {
                    assert_eq!((part.format, part.about & DIGITAL), (0x11, 0));
                    let amplified = pin.pin & SPEAKER_AMP == 0 || pin.speaker_amp & 2 != 0;
                    assert!(amplified, "the speaker's amplifier is off");
                    out.push((pin.node, quieter));
                }
                for (index, &feed) in part.feeds.iter().enumerate() {
                    let mut quieter = quieter;
                    if kind != 2 && index as u32 != part.feed {
                        continue;
                    }
                    if kind == 2 && part.about & 1 << 1 != 0 {
                        let set = part.level_in[index];
                        let Some(more) = level(part, part.amp_in, set) else { continue };
                        quieter += more;
                    }
                    line.push((feed, quieter, depth + 1));
                }
            }
        }
        out
    }

    /// The pins that a converter for recording listens to.
    fn listening(&self) -> Vec<u32> {
        let parts = &self.codecs[0].1;
        let find = |node: u32| parts.iter().find(|part| part.node == node).unwrap();
        let mut out = Vec::new();
        for converter in parts.iter().filter(|part| part.stream == 2 << 4) {
            assert!(converter.on && converter.format == 0x11);
            assert_eq!(converter.level_in[0], 0x57);
            let next = find(converter.feeds[converter.feed as usize]);
            for (index, &feed) in next.feeds.iter().enumerate() {
                let open = match next.about >> KIND & 0xf {
                    2 => next.level_in[index] & MUTED == 0,
                    _ => index as u32 == next.feed,
                };
                if open && find(feed).order & 1 << 5 != 0 {
                    out.push(feed);
                }
            }
        }
        out
    }
}

/// What a codec does with one order or question.
fn obey(parts: &mut [Part], node: u32, verb: u32) -> u32 {
    let (id, data) = (verb >> 8, verb & 0xff);
    let first = parts.iter().map(|part| part.node).min().unwrap_or(2);
    let last = parts.iter().map(|part| part.node).max().unwrap_or(1);
    match (node, id, data) {
        (0, 0xf00, 0) => return 0x10ec_0299,
        (0, 0xf00, 4) => return 1 << 16 | 1,
        (1, 0xf00, 5) => return 1,
        (1, 0xf00, 4) => return first << 16 | (last + 1 - first),
        _ => {}
    }
    let Some(part) = parts.iter_mut().find(|part| part.node == node) else {
        return if (id, data) == (0xf00, 9) { 0xf << KIND } else { 0 };
    };
    match verb >> 16 {
        2 => part.format = verb & 0xffff,
        3 => {
            assert_eq!(verb >> 12 & 3, 3, "left and right");
            if verb & 1 << 15 != 0 {
                part.level_out = verb & 0xff;
            }
            if verb & 1 << 14 != 0 {
                part.level_in[(verb >> 8 & 0xf) as usize] = verb & 0xff;
            }
        }
        _ => {}
    }
    let list = if part.short_list.is_empty() { &part.feeds } else { &part.short_list };
    let long = list.iter().any(|&feed| feed > 0xff) as u32;
    match (id, data) {
        (0xf00, 0x09) => return part.about,
        (0xf00, 0x0a) => return part.formats,
        (0xf00, 0x0c) => return part.pin,
        (0xf00, 0x0d) => return part.amp_in,
        (0xf00, 0x0e) => return list.len() as u32 | long << 7,
        (0xf00, 0x12) => return part.amp_out,
        (0xf1c, _) => return part.pin_use,
        (0xf09, _) => return (part.plugged as u32) << 31,
        (0xf02, at) => {
            let (count, bits) = if long == 1 { (2, 16) } else { (4, 8) };
            let feed = |i| list.get((at + i) as usize).copied().unwrap_or(0);
            return (0..count).fold(0, |all, i| all | feed(i) << (i * bits));
        }
        (0x701, feed) => part.feed = feed,
        (0x705, state) => part.on = state == 0,
        (0x706, stream) => part.stream = stream,
        (0x707, order) => part.order = order,
        (0x70c, on) => part.speaker_amp = on,
        _ => {}
    }
    0
}

impl Bus for Pretend {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        self.count();
        assert!(window == 0 && offset.is_multiple_of(4) && offset < 0x600, "{offset:#x}");
        if self.gone {
            return Err(BusError::Gone);
        }
        self.run_streams();
        self.run_codecs();
        let held = self.regs.get(offset as usize / 4).copied().unwrap_or(0);
        let value = match offset {
            0x00 => 1 << 24 | 1 << 12 | 1 << 8 | !self.trouble.no_address64 as u32,
            0x08 if self.trouble.stuck_in_reset => 0,
            0x0c if self.regs[2] & 1 != 0 => {
                self.codecs.iter().fold(0, |all, codec| all | 1 << (codec.0 + 16))
            }
            0x4c | 0x5c => held | [4, 1, 2][self.trouble.small_rings as usize] << 20,
            0x84 if self.trouble.record_position.is_some() => self.trouble.record_position.unwrap(),
            0x84 | 0xa4 => self.trouble.position.unwrap_or(held),
            // A stream takes up to 40 us to stop, and says so.
            0x80 | 0xa0 if self.still_stopping() => held | 2,
            0xa0 if self.trouble.stops_by_itself => held & !2,
            _ => held,
        };
        Ok(self.maybe(value))
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        self.count();
        assert!(window == 0 && offset.is_multiple_of(4) && offset < 0x600, "{offset:#x}");
        if self.gone {
            return Err(BusError::Gone);
        }
        self.run_streams();
        let running = (self.regs[RECORD] | self.regs[PLAY]) & 2 != 0;
        let reset = offset == 0x08 && value & 1 == 0 && self.regs[2] & 1 != 0;
        let restart = matches!(offset, 0x80 | 0xa0) && value & 2 != 0;
        if reset && running || (reset || restart) && self.still_stopping() {
            self.rushed += 1;
        }
        if offset == 0x48 {
            self.due = self.now + self.trouble.slow_us;
        }
        let now = self.now;
        let Some(reg) = self.regs.get_mut(offset as usize / 4) else { return Ok(()) };
        if matches!(offset, 0x80 | 0xa0) && *reg & 2 != 0 && value & 2 == 0 {
            self.stopped = now;
        }
        match offset {
            0x08 if value & 1 == 0 => {
                self.regs.fill(0);
                (self.moved, self.orders_read) = ([0; 2], 0);
                for part in self.codecs.iter_mut().flat_map(|codec| &mut codec.1) {
                    (part.level_out, part.level_in) = (MUTED, [MUTED; 16]);
                    (part.order, part.stream, part.format, part.feed) = (0, 0, 0, 0);
                    (part.speaker_amp, part.on) = (0, false);
                }
            }
            0x58 if value & 1 << 15 != 0 => *reg = value & 0xff_0000,
            0x84 | 0xa4 => {} // read-only
            _ => *reg = value,
        }
        self.run_codecs();
        Ok(())
    }

    fn memory_size(&self) -> u32 {
        self.memory.len() as u32 * 4
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        assert!(offset < self.memory_size());
        Ok(BASE + offset as u64)
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        self.count();
        assert!(offset.is_multiple_of(4));
        let value = self.memory[offset as usize / 4];
        Ok(self.maybe(value))
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        self.requests += 1;
        assert!(offset.is_multiple_of(4));
        self.memory[offset as usize / 4] = value;
        Ok(())
    }

    fn barrier(&mut self) {}

    fn now_us(&mut self) -> u64 {
        self.now
    }
}

/// A poll may never do more than this.
const MOST: u32 = RING + 1000;

fn poll(hda: &mut Hda, device: &mut Pretend) -> State {
    device.requests = 0;
    let state = hda.poll(device);
    assert!(device.requests < MOST, "{} requests in one poll", device.requests);
    state
}

/// Starts the driver and waits until it is ready or gives up.
fn start(device: &mut Pretend) -> (Box<Hda>, State) {
    let mut hda = Box::new(Hda::new());
    assert_eq!(poll(&mut hda, device), State::Off);
    hda.start();
    let state = settle(&mut hda, device);
    (hda, state)
}

fn settle(hda: &mut Hda, device: &mut Pretend) -> State {
    let start = device.now;
    loop {
        match poll(hda, device) {
            State::Starting => device.wait(50),
            state => return state,
        }
        assert!(device.now - start < 2_000_000, "neither ready nor given up after 2 s");
    }
}

fn ready(device: &mut Pretend) -> Box<Hda> {
    let (hda, state) = start(device);
    assert_eq!(state, State::Ready);
    hda
}

/// Lets time pass, with a poll every millisecond.
fn pass(hda: &mut Hda, device: &mut Pretend, ms: u32) {
    for _ in 0..ms {
        device.wait(1000);
        assert_eq!(poll(hda, device), State::Ready);
    }
}

fn plug(device: &mut Pretend, hda: &mut Hda, node: u32, plugged: bool) {
    device.part(node).plugged = plugged;
    pass(hda, device, 300);
}

#[test]
fn a_laptop_plays_through_its_speakers_or_headphones() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    assert_eq!(hda.output(), Use::Speakers);
    assert_eq!(device.sounding(), [(0x14, 0.0)]);
    assert!(hda.has_volume() && hda.can_record());

    plug(&mut device, &mut hda, 0x21, true);
    assert_eq!(hda.output(), Use::Headphones);
    assert_eq!(device.sounding(), [(0x21, 0.0)]);
    assert_eq!(device.part(0x21).order, 0xc0, "with the headphone amplifier");
    plug(&mut device, &mut hda, 0x21, false);
    assert_eq!(device.sounding(), [(0x14, 0.0)]);
}

#[test]
fn volume_and_mute_reach_the_codec() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    // 60 dB for each factor of ten, to the nearest step of 0.75 dB.
    for (percent, quieter) in [(50, 18.0), (80, 6.0), (25, 36.0), (200, 0.0)] {
        hda.set_volume(percent, false);
        pass(&mut hda, &mut device, 5);
        assert_eq!(device.sounding(), [(0x14, quieter)], "at {percent}%");
    }
    for (percent, muted) in [(50, true), (0, false)] {
        hda.set_volume(percent, muted);
        pass(&mut hda, &mut device, 5);
        assert_eq!(device.sounding(), []);
    }
    // It must stay silent for someone who plugs in headphones, too.
    plug(&mut device, &mut hda, 0x21, true);
    assert_eq!(device.sounding(), []);
    hda.set_volume(1, false);
    pass(&mut hda, &mut device, 5);
    assert_eq!(device.sounding(), [(0x21, 65.25)], "as quiet as it goes");
}

#[test]
fn a_codec_that_cannot_mute_gets_its_output_switched_off() {
    let parts = vec![player(2, 0, GOOD), pin(3, 0, &[2], CAN_OUT, LINE_OUT)];
    let mut device = Pretend::new(parts);
    let mut hda = ready(&mut device);
    assert_eq!((hda.output(), hda.has_volume()), (Use::LineOut, false));
    assert_eq!(device.sounding(), [(3, 0.0)]);
    hda.set_volume(100, true);
    pass(&mut hda, &mut device, 5);
    assert_eq!(device.sounding(), []);
}

#[test]
fn a_desktop_pc_with_jacks_only() {
    let jack = CAN_OUT | SENSES;
    let parts = vec![
        player(0x10, AMP, 0), // cannot do our format
        player(0x11, AMP, GOOD),
        player(0x12, AMP, GOOD),
        // Written down as "0x10, and up to 0x11".
        Part { short_list: vec![0x10, 0x91], ..part(0x15, 3, 0, &[0x10, 0x11]) },
        pin(0x20, 0, &[0x15], jack, HEADPHONE),
        pin(0x21, 0, &[0x15], jack, LINE_OUT),
        // Has a sensor, but the maker wrote down that it does not work.
        pin(0x22, 0, &[0x12], jack, LINE_OUT | 1 << 8),
    ];
    let mut device = Pretend::new(parts);
    let mut hda = ready(&mut device);
    assert_eq!(device.sounding(), [(0x22, 0.0)]);
    plug(&mut device, &mut hda, 0x21, true);
    assert_eq!(device.sounding(), [(0x21, 0.0), (0x22, 0.0)]);
    plug(&mut device, &mut hda, 0x20, true);
    assert_eq!((hda.output(), device.sounding()), (Use::Headphones, vec![(0x20, 0.0)]));
}

#[test]
fn strange_wiring_is_no_problem() {
    // Circles, feeds that do not exist, and a converter that cannot do it.
    let mut parts = vec![
        player(2, 0, 1 << 17),
        player(3, 0, GOOD),
        part(4, 2, 0, &[5, 4, 2, 0]),
        part(5, 3, 0, &[4, 0x70, 6]),
        part(6, 2, 0, &[5, 4, 3]),
        pin(7, 0, &[4], CAN_OUT, LINE_OUT),
    ];
    let mut device = Pretend::new(parts.clone());
    assert_eq!(ready(&mut device).output(), Use::LineOut);
    assert!(device.sounding().contains(&(7, 0.0)));
    // The same without any way to a good converter.
    parts[4].feeds = vec![5, 4];
    assert_eq!(start(&mut Pretend::new(parts)).1, State::Failed(Fault::NoOutput));
    // The longest list there can be, and entries of 16 bits.
    for feed in [3, 0x7ffe] {
        let parts = vec![player(3, 0, GOOD), pin(7, 0, &[feed; 127], CAN_OUT, LINE_OUT)];
        let wanted = if feed == 3 { State::Ready } else { State::Failed(Fault::NoOutput) };
        assert_eq!(start(&mut Pretend::new(parts)).1, wanted);
    }
    // Only a screen's sound, which we cannot do.
    assert_eq!(start(&mut Pretend::new(screen())).1, State::Failed(Fault::NoOutput));
}

fn screen() -> Vec<Part> {
    let converter = Part { formats: GOOD, ..part(2, 0, DIGITAL | 1 << 4, &[]) };
    vec![converter, pin(3, DIGITAL, &[2], CAN_OUT, SPEAKER)]
}

#[test]
fn every_frame_is_played_once_and_in_order() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    let mut next = 0i16;
    while device.heard.len() < 100_000 {
        while hda.play_room() >= BLOCK as u32 {
            let block = [(); BLOCK].map(|_| {
                next = next % 30_000 + 1;
                [next, -next]
            });
            assert_eq!(hda.play(&mut device, &block), BLOCK as u32);
        }
        pass(&mut hda, &mut device, 7);
    }
    assert_eq!(hda.ran_out(), 0);
    let first = device.heard.iter().position(|frame| *frame != [0, 0]).unwrap();
    // The first block fades in, so its first frame is 1/64 of 1: nothing.
    let start = first - first % BLOCK + BLOCK;
    let offset = device.heard[start][0] as usize - 1;
    assert!(offset <= BLOCK, "it starts at the beginning");
    for (i, frame) in device.heard[start..].iter().enumerate() {
        let value = ((i + offset) % 30_000) as i16 + 1;
        assert_eq!(*frame, [value, -value], "frame {i}");
    }
}

#[test]
fn if_we_are_late_there_is_silence_not_old_sound() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    let loud = [[9999; 2]; BLOCK];
    while hda.play(&mut device, &loud) > 0 {}
    pass(&mut hda, &mut device, 1500);
    assert_eq!(hda.ran_out(), 1);
    let count = device.heard.iter().filter(|frame| **frame == [9999, 9999]).count();
    assert_eq!(count, DELAY_NORMAL as usize - MARGIN as usize - BLOCK + 1, "each only once");
    // Then nobody looks for a second, and it goes on as if nothing happened.
    while hda.play(&mut device, &loud) > 0 {}
    device.wait(1_000_000);
    assert_eq!(poll(&mut hda, &mut device), State::Ready);
    assert_eq!((hda.ran_out(), hda.play_room()), (2, DELAY_NORMAL));
    assert_eq!(hda.play(&mut device, &loud), BLOCK as u32);
}

#[test]
fn the_microphone_is_off_until_asked() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    pass(&mut hda, &mut device, 100);
    assert_eq!((device.recorded, hda.recorded()), (0, 0));
    assert_eq!(device.listening(), []);

    hda.set_recording(true);
    pass(&mut hda, &mut device, 100);
    assert_eq!((hda.input(), device.listening()), (Use::InnerMicrophone, vec![0x12]));
    let (mut next, mut block) = (0, SILENCE);
    for _ in 0..2000 {
        while hda.record(&mut device, &mut block) > 0 {
            for [left, right] in block {
                assert_eq!(left as u16 as u32 | (right as u16 as u32) << 16, next);
                next += 1;
            }
        }
        pass(&mut hda, &mut device, 1);
    }
    assert!(next > 90_000 && hda.lost() == 0);

    plug(&mut device, &mut hda, 0x18, true);
    assert_eq!((hda.input(), device.listening()), (Use::Microphone, vec![0x18]));
    assert_eq!(device.part(0x18).order, 1 << 5 | 4, "with its supply voltage");
    // Nobody collects it for a while.
    pass(&mut hda, &mut device, 1000);
    assert!(hda.lost() > 0 && hda.recorded() < RING);

    hda.set_recording(false);
    pass(&mut hda, &mut device, 5);
    let recorded = device.recorded;
    pass(&mut hda, &mut device, 100);
    assert_eq!((device.recorded, hda.recorded()), (recorded, 0));
    assert_eq!(device.listening(), []);
}

#[test]
fn recording_follows_the_microphone_that_is_plugged_in() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    hda.set_recording(true);
    for plugged in [true, false, true, false] {
        plug(&mut device, &mut hda, 0x18, plugged);
        assert_eq!(device.listening(), [if plugged { 0x18 } else { 0x12 }]);
    }
}

fn fails_with(fault: Fault, change: impl Fn(&mut Pretend)) {
    let mut device = Pretend::new(laptop());
    change(&mut device);
    assert_eq!(start(&mut device).1, State::Failed(fault));
    assert_eq!(device.regs[2] & 1, 0, "it must be left in reset");
}

#[test]
fn a_broken_device_is_given_up_with_a_reason() {
    fails_with(Fault::Gone, |d| d.gone = true);
    fails_with(Fault::NoReset, |d| d.trouble.stuck_in_reset = true);
    fails_with(Fault::NoCodec, |d| d.codecs.clear());
    fails_with(Fault::NoAnswer, |d| d.trouble.silent_codecs = 1);
    fails_with(Fault::NoAnswer, |d| d.trouble.answers = Some(100));
    fails_with(Fault::BadMemory, |d| d.trouble.no_address64 = true);
    fails_with(Fault::BadMemory, |d| d.memory.truncate(1000));
    fails_with(Fault::Nonsense, |d| {
        (d.trouble.wrong_place, d.trouble.small_rings) = (true, 2);
    });
    fails_with(Fault::Nonsense, |d| d.trouble.position = Some(RING * 4 + 1));
}

#[test]
fn a_device_that_stops_while_playing_is_given_up() {
    let good = Trouble::default;
    for (trouble, fault) in [
        (Trouble { position: Some(8), ..good() }, Fault::Stopped),
        (Trouble { stops_by_itself: true, ..good() }, Fault::Stopped),
        (Trouble { position: Some(u32::MAX), ..good() }, Fault::Gone),
    ] {
        let mut device = Pretend::new(laptop());
        let mut hda = ready(&mut device);
        device.trouble = trouble;
        let start = device.now;
        while !matches!(poll(&mut hda, &mut device), State::Failed(_)) {
            device.wait(1000);
            assert!(device.now - start < 5_000_000, "it must give up in time");
        }
        assert_eq!(hda.state(), State::Failed(fault));
        // Once the trouble is over, it can be started again, with its settings.
        device.trouble = good();
        hda.set_volume(50, false);
        hda.start();
        assert_eq!(settle(&mut hda, &mut device), State::Ready);
        assert_eq!(device.sounding(), [(0x14, 18.0)]);
    }
}

/// Every answer comes just in time, so that no single one is too late.
#[test]
fn a_codec_that_is_far_too_slow_is_given_up() {
    let mut parts = laptop();
    parts.extend((0x24..0x60).map(|node| pin(node, 0, &[0x0c; 12], CAN_OUT, 1 << 30)));
    let mut device = Pretend::new(parts);
    device.trouble.slow_us = 90_000;
    let mut hda = Box::new(Hda::new());
    hda.start();
    let start = device.now;
    while poll(&mut hda, &mut device) == State::Starting {
        device.wait(1000);
        assert!(device.now - start < 25_000_000, "it must give up in time");
    }
    assert_eq!(hda.state(), State::Failed(Fault::NoAnswer));
}

#[test]
fn a_broken_microphone_does_not_stop_the_music() {
    for position in [0, RING * 4 + 1] {
        let mut device = Pretend::new(laptop());
        let mut hda = ready(&mut device);
        device.trouble.record_position = Some(position);
        hda.set_recording(true);
        pass(&mut hda, &mut device, 3000);
        assert_eq!((hda.can_record(), hda.recorded()), (false, 0));
        // Asking again must not switch the microphone on for nothing.
        hda.set_recording(false);
        hda.set_recording(true);
        pass(&mut hda, &mut device, 100);
        assert_eq!((device.listening(), device.sounding()), (vec![], vec![(0x14, 0.0)]));
        assert_eq!(device.regs[RECORD] & 2, 0, "its stream is off");
        // A new start gives it another chance.
        device.trouble.record_position = None;
        hda.start();
        assert_eq!(settle(&mut hda, &mut device), State::Ready);
        pass(&mut hda, &mut device, 100);
        assert!(hda.can_record() && hda.recorded() > 0);
    }
}

/// Intel's specification, 3.3.7 and 4.5.5: only once a stream says that it has
/// stopped may it start again, or the device be reset.
#[test]
fn streams_have_stopped_before_a_reset_or_a_restart() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    hda.start();
    // Asks again at once every time, or the stream would have stopped anyway.
    while poll(&mut hda, &mut device) == State::Starting {
        device.wait(1);
    }
    assert_eq!((hda.state(), device.rushed), (State::Ready, 0));
    for _ in 0..20 {
        for on in [true, false] {
            hda.set_recording(on);
            for _ in 0..200 {
                poll(&mut hda, &mut device);
            }
        }
    }
    hda.set_recording(true);
    pass(&mut hda, &mut device, 20);
    assert!(hda.recorded() > 0);
    device.trouble.stops_by_itself = true;
    while poll(&mut hda, &mut device) == State::Ready {
        device.wait(1000);
    }
    device.trouble.stops_by_itself = false;
    assert_eq!(settle(&mut hda, &mut device), State::Ready);
    hda.stop(&mut device);
    assert_eq!(device.regs[2] & 1, 0, "in reset");
    assert_eq!(device.rushed, 0);
}

#[test]
fn an_amplifier_that_only_boosts_is_not_a_volume_control() {
    let boost = 0x27 << 16 | 3 << 8; // from 0 dB up, as on many real pins
    let parts = vec![
        player(2, 0, GOOD),
        Part { amp_out: boost, ..pin(3, OUT, &[2], CAN_OUT, LINE_OUT) },
        player(4, AMP, GOOD),
        Part { amp_out: boost, ..pin(5, OUT, &[4], CAN_OUT, SPEAKER) },
    ];
    let mut device = Pretend::new(parts.clone());
    assert!(!ready(&mut device).has_volume(), "the mixer has to do it");
    let mut device = Pretend::new(parts[2..].to_vec());
    let mut hda = ready(&mut device);
    assert!(hda.has_volume());
    hda.set_volume(50, false);
    pass(&mut hda, &mut device, 5);
    assert_eq!(device.sounding(), [(5, 18.0)]);
}

#[test]
fn memory_that_is_all_zero_will_do() {
    // SAFETY: this is what the test is about. If zero is not valid for some
    // part, `zeroed` or the first look at that part stops the test.
    let mut hda: Box<Hda> = Box::new(unsafe { std::mem::zeroed() });
    assert_eq!(hda.fault as u32, 0);
    assert!(format!("{:?}", hda.fault).len() > 1);
    let mut device = Pretend::new(laptop());
    assert_eq!(poll(&mut hda, &mut device), State::Off);
    hda.start();
    assert_eq!(settle(&mut hda, &mut device), State::Ready);
    assert_eq!(device.sounding(), [(0x14, 0.0)]);
    assert!(hda.play(&mut device, &SILENCE) > 0);
}

#[test]
fn a_short_hiccup_is_repaired() {
    let mut device = Pretend::new(laptop());
    let mut hda = ready(&mut device);
    for _ in 0..5 {
        // Something else resets the device.
        device.write32(0, 0x08, 0).unwrap();
        while poll(&mut hda, &mut device) == State::Ready {
            device.wait(1000);
        }
        assert_eq!(settle(&mut hda, &mut device), State::Ready);
        assert_eq!(device.sounding(), [(0x14, 0.0)]);
        // After enough calm, the next one counts as the first again.
        pass(&mut hda, &mut device, 11_000);
    }
    // A codec that once takes too long to answer.
    device.trouble.silent_codecs = 1;
    hda.set_volume(80, false);
    while poll(&mut hda, &mut device) == State::Ready {
        device.wait(1000);
    }
    device.trouble.silent_codecs = 0;
    assert_eq!(settle(&mut hda, &mut device), State::Ready);
    assert_eq!(device.sounding(), [(0x14, 6.0)]);
}

#[test]
fn confusing_answers_do_not_confuse_us() {
    for small_rings in 0..3 {
        let mut device = Pretend::new(laptop());
        // With only two places, the extra answers would overwrite the real one.
        let extra = small_rings != 1;
        device.trouble = Trouble {
            small_rings,
            answers_twice: extra,
            talks_unasked: extra,
            ..Trouble::default()
        };
        let mut hda = ready(&mut device);
        assert_eq!(device.sounding(), [(0x14, 0.0)]);
        plug(&mut device, &mut hda, 0x21, true);
        assert_eq!(device.sounding(), [(0x21, 0.0)]);
    }
}

#[test]
fn a_second_codec_is_used_if_the_first_is_no_good() {
    for silent in [0, 1] {
        let mut device = Pretend::new(laptop());
        device.codecs[0].0 = 2;
        device.codecs.push((0, screen()));
        device.trouble.silent_codecs = silent;
        ready(&mut device);
        assert_eq!(device.sounding(), [(0x14, 0.0)]);
    }
}

/// The bus above stops the test if a request is out of range, a panic stops it
/// too, and `poll` checks that no single poll goes on and on.
#[test]
fn a_million_random_answers_do_no_harm() {
    let (mut answers, mut seed, mut ready_runs) = (0, 0, 0);
    while answers < 1_000_000 {
        seed += 1;
        let mut device = Pretend::new(laptop());
        device.random = Random(seed);
        // From a little odd to complete nonsense.
        device.trouble.random = [1, 3, 10, 50, 300, 1000][seed as usize % 6];
        device.trouble.small_rings = device.random.below(3);
        let mut hda = Box::new(Hda::new());
        hda.start();
        let mut was_ready = false;
        for _ in 0..3000 {
            let state = poll(&mut hda, &mut device);
            was_ready |= state == State::Ready;
            let mut block = SILENCE;
            match device.random.below(40) {
                0 => device.wait(700_000),
                1 => hda.set_recording(device.random.below(4) != 0),
                2 => hda.set_volume(device.random.number(), device.random.below(2) == 0),
                3 => hda.set_delay(device.random.number()),
                4 => device.part(0x21).plugged ^= true,
                5 => device.part(0x18).plugged ^= true,
                6 if device.random.below(20) == 0 => hda.stop(&mut device),
                7..20 => while hda.play(&mut device, &[[1; 2]; BLOCK]) > 0 {},
                20..30 => while hda.record(&mut device, &mut block) > 0 {},
                _ => {}
            }
            assert!(hda.recorded() <= RING && hda.play_room() <= DELAY_MAX);
            _ = (hda.output(), hda.input(), hda.has_volume(), hda.can_record());
            if matches!(state, State::Off | State::Failed(_)) {
                hda.start();
            }
            let wait = device.random.below(2000) as u64;
            device.wait(wait);
        }
        answers += device.answers;
        ready_runs += was_ready as u64;
        // However bad it was: once it behaves, the driver gets it working.
        device.trouble = Trouble::default();
        hda.set_volume(100, false);
        hda.start();
        assert_eq!(settle(&mut hda, &mut device), State::Ready);
        pass(&mut hda, &mut device, 600);
        let pin = if device.part(0x21).plugged { 0x21 } else { 0x14 };
        assert_eq!(device.sounding(), [(pin, 0.0)]);
    }
    println!("{answers} answers in {seed} runs, of which {ready_runs} got as far as playing");
    assert!(ready_runs * 3 > seed, "most of it never got far: {ready_runs} of {seed}");
}

/// Only the part that finds its way around, so that far more of the random
/// answers land there. Half of them look like real widgets.
#[test]
fn a_codec_may_answer_anything() {
    let mut random = Random(5);
    let (mut answers, mut playing, mut codec) = (0, 0, Box::new(Codec::new()));
    while answers < 1_000_000 {
        codec.start(3);
        let mut asked = 0;
        while let Some(order) = codec.next() {
            assert_eq!(order >> 28, 3);
            let number = random.number();
            let value = match order & 0xf_ffff {
                _ if random.below(50) == 0 => number,
                0xf_0000 => 1,
                0xf_0005 => 1,
                0xf_0004 => random.below(4) << 16 | random.below(128),
                0xf_0009 => random.below(5) << KIND | number & 0xf | random.below(2) << 8,
                0xf_000a => GOOD,
                0xf_000e => random.below(20),
                0xf_0200..=0xf_02ff => number & 0x3f3f_3f3f,
                0xf_0500 => 0,
                0xf_1c00 => number & 0xc3bf_ffff,
                _ => number,
            };
            codec.answer(value);
            asked += 1;
            assert!(asked < 50_000, "it goes on asking for ever");
            if random.below(100) == 0 {
                codec.set_volume(random.below(500), random.below(2) == 0);
                codec.set_recording(random.below(2) == 0);
            }
        }
        assert!(codec.is_ready() || codec.is_useless());
        playing += codec.is_ready() as u32;
        codec.check_jacks();
        while codec.next().is_some() {
            codec.answer(random.number());
        }
        answers += asked;
    }
    assert!(playing > 100, "only {playing} had a way to play");
}
