//! Reads the descriptors with which a device says what it is.
//!
//! Written from the public specifications "Universal Serial Bus", revisions 2.0
//! and 3.2, and "Device Class Definition for Audio Devices", releases 1.0 and 2.0.

use crate::device::{FULL_SPEED, HIGH_SPEED, SUPER_SPEED};

pub(crate) const CLASS_AUDIO: u8 = 1;
pub(crate) const CLASS_INPUT: u8 = 3;
pub(crate) const CLASS_STORAGE: u8 = 8;
pub(crate) const CLASS_HUB: u8 = 9;

const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;
const INPUT_INFO: u8 = 0x21;
const AUDIO_INTERFACE: u8 = 0x24;
const AUDIO_ENDPOINT: u8 = 0x25;
const COMPANION: u8 = 0x30;

// Endpoint types.
pub(crate) const TIMED: u8 = 1;
pub(crate) const BULK: u8 = 2;
pub(crate) const INTERRUPT: u8 = 3;

/// Goes through descriptors one by one. Stops at the first one that is not sound.
#[derive(Clone, Copy)]
struct Walk<'a> {
    rest: &'a [u8],
}

impl<'a> Walk<'a> {
    fn take(&mut self) -> Option<&'a [u8]> {
        #[cfg(test)]
        tests::TAKEN.set(tests::TAKEN.get() + 1);
        let len = *self.rest.first()? as usize;
        if len < 2 || len > self.rest.len() {
            return None;
        }
        let (item, rest) = self.rest.split_at(len);
        self.rest = rest;
        Some(item)
    }

    /// The next one, but only if it still belongs to the same interface.
    fn take_inside(&mut self) -> Option<&'a [u8]> {
        let before = self.rest;
        let item = self.take()?;
        if item[1] == INTERFACE {
            self.rest = before;
            return None;
        }
        Some(item)
    }
}

/// A byte, or 0 past the end.
fn byte(item: &[u8], at: usize) -> u8 {
    match item.get(at) {
        Some(&value) => value,
        None => 0,
    }
}

fn pair(item: &[u8], at: usize) -> u16 {
    byte(item, at) as u16 | (byte(item, at + 1) as u16) << 8
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    /// The top bit means "towards the PC".
    pub address: u8,
    pub attributes: u8,
    pub packet: u16,
    /// Extra packets in a row, and extra rows.
    pub burst: u8,
    pub rows: u8,
    /// It is served every 125 microseconds times 2 to this power.
    pub interval: u8,
}

impl Endpoint {
    pub const NONE: Endpoint =
        Endpoint { address: 0, attributes: 0, packet: 0, burst: 0, rows: 0, interval: 0 };

    pub fn kind(&self) -> u8 {
        self.attributes & 3
    }

    pub fn is_input(&self) -> bool {
        self.address & 0x80 != 0
    }

    /// The controller's number for it: 2 to 31.
    pub fn index(&self) -> u32 {
        (self.address as u32 & 15) * 2 + self.is_input() as u32
    }

    /// The most it can move each time it is served.
    pub fn room(&self) -> u32 {
        self.packet as u32 * (self.burst as u32 + 1) * (self.rows as u32 + 1)
    }

    /// `after` is what follows this descriptor. USB 3 keeps part of it there.
    fn read(item: &[u8], after: Walk, speed: u8) -> Option<Endpoint> {
        let (address, attributes, size) = (byte(item, 2), byte(item, 3), pair(item, 4));
        let number = byte(item, 6);
        let packet = size & 0x7ff;
        if item.len() < 7 || address & 15 == 0 || packet == 0 || packet > 1024 {
            return None;
        }
        let timed = attributes & 3 == TIMED;
        let regular = timed || attributes & 3 == INTERRUPT;
        let (mut burst, mut rows) = (0, 0);
        if speed == HIGH_SPEED && regular {
            burst = (size >> 11 & 3) as u8;
            if burst == 3 {
                return None;
            }
        }
        if speed >= SUPER_SPEED {
            let mut after = after;
            let extra = after.take()?;
            if extra[1] != COMPANION || extra.len() < 6 {
                return None;
            }
            burst = extra[2].min(15);
            rows = if timed { (extra[3] & 3).min(2) } else { 0 };
        }
        let interval = if !regular {
            0
        } else if speed >= HIGH_SPEED {
            number.clamp(1, 16) - 1
        } else if timed {
            number.clamp(1, 13) + 2
        } else {
            // In milliseconds, rounded down to a power of two.
            3 + number.max(1).ilog2() as u8
        };
        Some(Endpoint { address, attributes, packet, burst, rows, interval })
    }
}

/// An interface that one of our drivers could use.
#[derive(Clone, Copy)]
pub(crate) struct Found {
    pub number: u8,
    pub subclass: u8,
    pub protocol: u8,
    /// For keyboards and mice: the length of the description of their reports.
    pub text_len: u16,
    pub input: Endpoint,
    pub output: Endpoint,
}

/// Finds an interface of this class, after skipping the first few. Endpoints of
/// other kinds than `kind` are left out.
pub(crate) fn find(text: &[u8], speed: u8, class: u8, kind: u8, skip: u32) -> Option<Found> {
    let mut walk = Walk { rest: text };
    let mut skip = skip;
    while let Some(item) = walk.take() {
        let wanted = item[1] == INTERFACE && byte(item, 5) == class && item.len() >= 9;
        // Other settings of the same interface have a number here.
        if !wanted || item[3] != 0 {
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let mut found = Found {
            number: item[2],
            subclass: item[6],
            protocol: item[7],
            text_len: 0,
            input: Endpoint::NONE,
            output: Endpoint::NONE,
        };
        while let Some(item) = walk.take_inside() {
            if item[1] == INPUT_INFO && class == CLASS_INPUT && byte(item, 6) == 0x22 {
                found.text_len = pair(item, 7);
            }
            if item[1] != ENDPOINT {
                continue;
            }
            let Some(end) = Endpoint::read(item, walk, speed) else { continue };
            let place = if end.is_input() { &mut found.input } else { &mut found.output };
            if end.kind() == kind && *place == Endpoint::NONE {
                *place = end;
            }
        }
        return Some(found);
    }
    None
}

/// How to play sound on a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sound {
    /// Release 1 or 2 of the audio class.
    pub release: u8,
    /// The interface with the controls, and the one that takes the sound.
    pub control: u8,
    pub interface: u8,
    pub setting: u8,
    pub output: Endpoint,
    /// `Endpoint::NONE` if it follows our clock or we have to guess.
    pub feedback: Endpoint,
    pub channels: u8,
    /// Bytes for each sample.
    pub width: u8,
    pub rate: u32,
    /// The rate can be set: through the endpoint (1) or a clock (2).
    pub can_set_rate: bool,
    pub clock: u8,
    /// The volume control, or 0. One bit for each channel that has the control.
    /// Bit 0 is for all channels together.
    pub volume_unit: u8,
    pub mute: u8,
    pub volume: u8,
}

/// Parts of a sound circuit that we look up for one device. Real ones need far
/// fewer. A made-up circuit could otherwise keep us busy for very long.
const LOOKUPS: u32 = 1_024;

/// Picks the best way to play sound on this device, if it has one.
pub(crate) fn find_sound(text: &[u8], speed: u8) -> Option<Sound> {
    let mut walk = Walk { rest: text };
    let mut control = None;
    let mut best: Option<Sound> = None;
    let mut best_score = 0;
    let mut lookups = LOOKUPS;
    while let Some(item) = walk.take() {
        if item[1] != INTERFACE || item.len() < 9 || item[5] != CLASS_AUDIO {
            continue;
        }
        if item[6] == 1 {
            control = Some((item[2], walk));
            continue;
        }
        let release = match item[7] {
            0 => 1,
            0x20 => 2,
            _ => continue,
        };
        let Some((number, units)) = control else { continue };
        if item[6] != 2 || item[3] == 0 {
            continue;
        }
        let Some((mut sound, terminal)) = read_stream(walk, release, speed) else { continue };
        sound.control = number;
        sound.interface = item[2];
        sound.setting = item[3];
        let score = follow(units, &mut sound, terminal, &mut lookups)
            + if sound.channels == 2 { 40 } else { 0 }
            + if sound.rate == 48_000 { 20 } else { 0 }
            + (8 - sound.width as u32);
        if score > best_score {
            best_score = score;
            best = Some(sound);
        }
    }
    best
}

/// Reads one setting of a sound interface. Also gives the terminal it feeds.
fn read_stream(mut walk: Walk, release: u8, speed: u8) -> Option<(Sound, u8)> {
    let mut terminal = 0;
    let mut sound = Sound {
        release,
        control: 0,
        interface: 0,
        setting: 0,
        output: Endpoint::NONE,
        feedback: Endpoint::NONE,
        channels: 0,
        width: 0,
        rate: 48_000,
        can_set_rate: false,
        clock: 0,
        volume_unit: 0,
        mute: 0,
        volume: 0,
    };
    let mut plain = false;
    while let Some(item) = walk.take_inside() {
        match (item[1], byte(item, 2)) {
            (AUDIO_INTERFACE, 1) => {
                terminal = byte(item, 3);
                if release == 1 {
                    plain = pair(item, 5) == 1;
                } else {
                    plain = byte(item, 5) == 1 && byte(item, 6) & 1 != 0;
                    sound.channels = byte(item, 10);
                }
            }
            (AUDIO_INTERFACE, 2) if byte(item, 3) == 1 => {
                if release == 1 {
                    sound.channels = byte(item, 4);
                    sound.width = byte(item, 5);
                    sound.rate = choose_rate(item);
                } else {
                    sound.width = byte(item, 4);
                }
            }
            (ENDPOINT, _) => {
                let Some(end) = Endpoint::read(item, walk, speed) else { continue };
                if end.kind() != TIMED {
                    continue;
                }
                if !end.is_input() {
                    sound.output = end;
                } else if end.attributes >> 4 & 3 != 2 {
                    // Type 2 is a microphone that doubles as feedback.
                    sound.feedback = end;
                }
            }
            (AUDIO_ENDPOINT, 1) if release == 1 => {
                sound.can_set_rate = byte(item, 3) & 1 != 0;
            }
            _ => {}
        }
    }
    let end = sound.output;
    // Only a speaker with a clock of its own (type 1) needs to give feedback.
    if end.attributes >> 2 & 3 != 1 {
        sound.feedback = Endpoint::NONE;
    }
    let sound_ok = plain
        && end != Endpoint::NONE
        && end.interval <= 6
        && (1..=8).contains(&sound.channels)
        && (2..=4).contains(&sound.width)
        && (8_000..=192_000).contains(&sound.rate)
        && most_bytes(&sound) <= end.room().min(4096);
    if sound_ok { Some((sound, terminal)) } else { None }
}

/// The most bytes one packet needs at the normal rate.
pub(crate) fn most_bytes(sound: &Sound) -> u32 {
    let packets = 8_000 >> sound.output.interval;
    sound.rate.div_ceil(packets) * sound.channels as u32 * sound.width as u32
}

/// Release 1 devices list their rates. Take 48,000 if we can.
fn choose_rate(item: &[u8]) -> u32 {
    let three = |at: usize| pair(item, at) as u32 | (byte(item, at + 2) as u32) << 16;
    let count = byte(item, 7) as usize;
    if count == 0 {
        return 48_000.clamp(three(8), three(11).max(three(8)));
    }
    let mut best = three(8);
    let mut i = 1;
    while i < count && 10 + i * 3 < item.len() {
        let rate = three(8 + i * 3);
        if rate.abs_diff(48_000) < best.abs_diff(48_000) {
            best = rate;
        }
        i += 1;
    }
    best
}

/// One part of the device's sound circuit, by its number. `None` also if we have
/// looked too often.
fn unit<'a>(mut walk: Walk<'a>, number: u8, lookups: &mut u32) -> Option<&'a [u8]> {
    *lookups = lookups.checked_sub(1)?;
    while let Some(item) = walk.take_inside() {
        // The first one is a heading, and has no number.
        if item[1] == AUDIO_INTERFACE && item.len() >= 5 && item[2] != 1 && item[3] == number {
            return Some(item);
        }
    }
    None
}

/// Follows the sound from the terminal to where it comes out. Finds the volume
/// control and the clock, and gives a score for how useful that place is.
fn follow(units: Walk, sound: &mut Sound, terminal: u8, lookups: &mut u32) -> u32 {
    let two = sound.release == 2;
    if two && let Some(item) = unit(units, terminal, lookups) {
        let mut clock = byte(item, 7);
        // Past selectors and multipliers, to the clock itself.
        let mut steps = 0;
        while steps < 8 {
            match unit(units, clock, lookups) {
                Some(item) if item[2] == 0x0a => {
                    sound.clock = clock;
                    // Both bits: we may set it, not only read it.
                    sound.can_set_rate = byte(item, 5) & 3 == 3;
                    break;
                }
                Some(item) if item[2] == 0x0b => clock = byte(item, 5),
                Some(item) if item[2] == 0x0c => clock = item[4],
                _ => break,
            }
            steps += 1;
        }
    }

    // Links point backwards, so start at each place where sound comes out.
    let mut best = 0;
    let mut outs = units;
    while let Some(out) = outs.take_inside() {
        let is_out = out[1] == AUDIO_INTERFACE && byte(out, 2) == 3 && out.len() >= 9;
        if !is_out {
            continue;
        }
        let score = match pair(out, 4) {
            0x0101 => continue, // back to the PC: a microphone
            0x0301 | 0x0304..=0x0306 => 500,
            0x0302 | 0x0402 => 400,
            0x0603 => 300,
            0x0602 | 0x0605 => 100,
            _ => 200,
        };
        let (mut at, mut volume) = (out[7], None);
        let mut steps = 0;
        while steps < 16 && at != terminal {
            let Some(item) = unit(units, at, lookups) else { break };
            match item[2] {
                6 => {
                    volume = Some(item);
                    at = item[4];
                }
                // Mixers, selectors and effects: follow the first input.
                4 | 5 => at = byte(item, 5),
                7 | 8 => at = byte(item, 7),
                _ => break,
            }
            steps += 1;
        }
        if at == terminal && score > best {
            best = score;
            (sound.volume_unit, sound.mute, sound.volume) = (0, 0, 0);
            if let Some(item) = volume {
                read_controls(item, two, sound);
            }
        }
    }
    best
}

fn read_controls(item: &[u8], two: bool, sound: &mut Sound) {
    let size = byte(item, 5) as usize;
    let mut channel = 0;
    while channel < 3 {
        let (mute, volume) = if two {
            let bits = byte(item, 5 + channel * 4);
            (bits & 3 == 3, bits >> 2 & 3 == 3)
        } else if 6 + channel * size < item.len() - 1 {
            let bits = byte(item, 6 + channel * size);
            (bits & 1 != 0, bits & 2 != 0)
        } else {
            (false, false)
        };
        sound.mute |= (mute as u8) << channel;
        sound.volume |= (volume as u8) << channel;
        channel += 1;
    }
    sound.volume_unit = item[3];
}

/// What the first 18 bytes say. `None` if they are not a device descriptor.
pub(crate) fn device(item: &[u8]) -> Option<(u8, u16, u16, u8)> {
    let good = item.len() >= 18 && item[0] >= 18 && item[1] == 1;
    if good { Some((item[4], pair(item, 8), pair(item, 10), item[16])) } else { None }
}

/// The largest packet on the control endpoint, from the first 8 bytes, or 0.
pub(crate) fn control_packet(item: &[u8], speed: u8) -> u16 {
    if item.len() < 8 || item[1] != 1 {
        return 0;
    }
    match (speed, item[7]) {
        (FULL_SPEED, 8 | 16 | 32 | 64) | (HIGH_SPEED, 64) => item[7] as u16,
        (SUPER_SPEED.., 9) => 512,
        (_, 8) if speed < HIGH_SPEED => 8,
        _ => 0,
    }
}

/// The length of the whole configuration and its number, from its first 9 bytes.
pub(crate) fn configuration(item: &[u8]) -> Option<(u16, u8)> {
    let good = item.len() >= 9 && item[0] >= 9 && item[1] == 2 && pair(item, 2) >= 9;
    if good { Some((pair(item, 2), item[5])) } else { None }
}

#[cfg(test)]
#[path = "describe_tests.rs"]
mod tests;
