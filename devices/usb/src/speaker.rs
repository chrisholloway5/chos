//! Playing sound on USB speakers, headphones and the sound chips of many
//! mainboards.
//!
//! Call `speaker_start`, wait for `SpeakerStarted`, then keep offering sound to
//! `speaker_write`, which takes as much as fits. `speaker_stop` plays what is left
//! and then stops.
//!
//! Sound is given as 16-bit stereo at the rate in [`SpeakerInfo`]. Other numbers
//! of channels and bits are handled here.
//!
//! Written from the public specifications "Device Class Definition for Audio
//! Devices", releases 1.0 and 2.0.

use crate::control::Request;
use crate::describe::{Endpoint, Sound, most_bytes};
use crate::device::{HIGH_SPEED, PipeState, User};
use crate::hid::FREE;
use crate::host::{Fault, Transfer, code};
use crate::layout::*;
use crate::news::{Event, Id, Trouble};
use crate::pipe::SOON;
use crate::ring::{NONE, TELL, TIMED};
use crate::stick::Refusal;
use crate::{MAX_DEVICES, Usb};
use chos_bus::Bus;

/// One moment of stereo sound: left, then right.
pub type Frame = [i16; 2];

/// How much sound waits with the controller, in milliseconds.
const AHEAD_MS: u32 = 24;
const MAX_WAITING: u16 = SPEAKER_RING_LEN - 16;
/// A controller that plays nothing for this long is stuck.
const STUCK_US: u64 = 1_000_000;
/// The quiet end of the volume slider, in 1/256 dB below the loudest.
const QUIETEST: i32 = 50 * 256;

const TO_CONTROL: u8 = 0x21;
const FROM_CONTROL: u8 = 0xa1;
const TO_ENDPOINT: u8 = 0x22;
/// Set the current value. Release 2 also uses it to ask.
const CURRENT: u8 = 1;
const MUTE: u16 = 1 << 8;
const VOLUME: u16 = 2 << 8;
const RATE: u16 = 1 << 8;

/// Requests that may be needed before playing starts. See `start_request`.
pub(crate) const START_STEPS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeakerInfo {
    /// Frames each second. Sound at another rate has to be converted first.
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
    /// Times that the sound stopped because none was offered in time.
    pub gaps: u32,
    /// Packets that did not reach the device.
    pub lost: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Off,
    Starting,
    Playing,
    /// Playing the last sound.
    Closing,
    Ending,
}

pub(crate) struct Speaker {
    /// Device number, or `FREE`.
    pub owner: u8,
    sound: Sound,
    stage: Stage,
    stop: bool,
    fast: bool,
    volume: u32,
    /// What we multiply the sound with, times 256, where the device cannot do it.
    gain: i32,
    /// The volumes the device can do, in 1/256 dB.
    quiet: i32,
    loud: i32,
    /// Frames for each packet, times 65,536, at the normal rate and now.
    normal: u32,
    step: u32,
    part: u32,
    /// The size of one place in the buffer, and the number of packets to keep
    /// waiting. There are never more than places.
    place: u32,
    wanted: u16,
    /// The controller tells us after every so many packets. Fast devices take
    /// 8,000 a second, and hearing of each one would flood us.
    tell_every: u16,
    untold: u16,
    most_frames: u32,
    next: u32,
    /// The packet being filled: frames still to come, bytes so far, and the last
    /// few bytes.
    open: bool,
    frames_left: u32,
    bytes: u32,
    word: u32,
    moved_at: u64,
    gaps: u32,
    lost: u32,
}

impl Speaker {
    pub const NONE: Speaker = Speaker {
        owner: FREE,
        sound: Sound {
            release: 1,
            control: 0,
            interface: 0,
            setting: 0,
            output: Endpoint::NONE,
            feedback: Endpoint::NONE,
            channels: 2,
            width: 2,
            rate: 0,
            can_set_rate: false,
            clock: 0,
            volume_unit: 0,
            mute: 0,
            volume: 0,
        },
        stage: Stage::Off,
        stop: false,
        fast: false,
        volume: 100,
        gain: 256,
        quiet: 0,
        loud: 0,
        normal: 0,
        step: 0,
        part: 0,
        place: 4,
        wanted: 0,
        tell_every: 1,
        untold: 0,
        most_frames: 0,
        next: 0,
        open: false,
        frames_left: 0,
        bytes: 0,
        word: 0,
        moved_at: 0,
        gaps: 0,
        lost: 0,
    };

    pub fn wants_start(&self) -> bool {
        self.stage == Stage::Starting
    }

    pub fn wants_end(&self) -> bool {
        self.stage == Stage::Ending
    }

    pub fn is_playing(&self) -> bool {
        matches!(self.stage, Stage::Playing | Stage::Closing)
    }

    fn to_unit(&self, what: u8, value: u16, length: u16) -> Request {
        let index = (self.sound.volume_unit as u16) << 8 | self.sound.control as u16;
        Request { to: TO_CONTROL, what, value, index, length }
    }

    /// Setting 0 of a sound interface means silence.
    pub fn end_request(&self) -> Request {
        Request::plain(1, 11, 0, self.sound.interface as u16)
    }

    /// Release 2 devices have a clock. Sets it to the rate we want, if it can be
    /// set, or else just asks.
    pub fn clock_request(&self) -> Option<(Request, u32)> {
        if self.sound.clock == 0 {
            return None;
        }
        let question = self.clock_question();
        if !self.sound.can_set_rate {
            return Some((question, 0));
        }
        Some((Request { to: TO_CONTROL, ..question }, self.sound.rate))
    }

    pub fn clock_question(&self) -> Request {
        let index = (self.sound.clock as u16) << 8 | self.sound.control as u16;
        Request { to: FROM_CONTROL, what: CURRENT, value: RATE, index, length: 4 }
    }

    /// The device has the last word on its rate.
    pub fn set_rate(&mut self, rate: u32) {
        self.sound.rate = rate;
        let possible = (8_000..=192_000).contains(&rate)
            && most_bytes(&self.sound) <= self.sound.output.room().min(PAGE);
        if !possible {
            self.sound.rate = 0;
        }
    }

    /// The requests that start playing, in order. `None` if one is not needed.
    /// The number is the data to send.
    pub fn start_request(&self, step: usize) -> Option<(Request, u32)> {
        let sound = &self.sound;
        let two = sound.release == 2;
        let channel = |first: usize, has: u8| {
            let channel = (step - first) as u16;
            (has >> channel & 1 != 0).then_some(channel)
        };
        match step {
            0 => {
                let setting = sound.setting as u16;
                Some((Request::plain(1, 11, setting, sound.interface as u16), 0))
            }
            1 if !two && sound.can_set_rate => {
                let index = sound.output.address as u16;
                let request =
                    Request { to: TO_ENDPOINT, what: CURRENT, value: RATE, index, length: 3 };
                Some((request, sound.rate))
            }
            2..=4 => {
                let channel = channel(2, sound.mute)?;
                let off = (self.volume == 0) as u32;
                Some((self.to_unit(CURRENT, MUTE | channel, 1), off))
            }
            5 | 6 if sound.volume != 0 => {
                let channel = sound.volume.trailing_zeros() as u16;
                // Release 2 gives both ends in one answer.
                let (what, length) = match (two, step) {
                    (true, 5) => (2, 8),
                    (true, _) => return None,
                    (false, 5) => (0x82, 2),
                    (false, _) => (0x83, 2),
                };
                let request = self.to_unit(what, VOLUME | channel, length);
                Some((Request { to: FROM_CONTROL, ..request }, 0))
            }
            7..=9 if self.has_volume() => {
                let channel = channel(7, sound.volume)?;
                let quiet = self.quiet.max(self.loud - QUIETEST).min(self.loud);
                let level = quiet + (self.loud - quiet) * self.volume as i32 / 100;
                Some((self.to_unit(CURRENT, VOLUME | channel, 2), level as u32 & 0xffff))
            }
            _ => None,
        }
    }

    /// It has a volume control, and has told us how far that goes.
    fn has_volume(&self) -> bool {
        self.sound.volume != 0 && self.quiet < self.loud
    }

    /// Takes the answer to one of those requests.
    pub fn learn(&mut self, step: usize, bytes: &[u8]) {
        let number = |at: usize| match bytes.get(at..at + 2) {
            Some(pair) => i16::from_le_bytes([pair[0], pair[1]]) as i32,
            None => 0,
        };
        match (step, self.sound.release) {
            (5, 2) => (self.quiet, self.loud) = (number(2), number(4)),
            (5, _) => self.quiet = number(0),
            (6, _) => self.loud = number(0),
            _ => {}
        }
    }

    /// It did not accept one of those requests.
    pub fn refused(&mut self, step: usize) {
        if step >= 7 {
            self.loud = i32::MIN; // we cannot set the volume after all
        }
    }

    /// Works out the sizes of packets.
    fn prepare(&mut self) {
        let sound = &self.sound;
        let packets = 8_000 >> sound.output.interval;
        let frame = sound.channels as u32 * sound.width as u32;
        self.normal = (((sound.rate as u64) << 16) / packets as u64) as u32;
        self.step = self.normal;
        self.part = 0;
        // Some room for a device whose clock runs fast.
        let most = (self.normal >> 16) * 9 / 8 + 2;
        self.most_frames = most.min(sound.output.room().min(PAGE) / frame);
        self.place = (self.most_frames * frame).next_power_of_two().max(4);
        let places = SPEAKER_BUFFER / self.place;
        let wanted = (packets * AHEAD_MS / 1_000).max(4);
        // One place stays free for the packet that ends it all.
        self.wanted = wanted.min(places - 1).min(MAX_WAITING as u32) as u16;
        self.tell_every = (packets / 1_000).max(1) as u16;
        self.untold = 0;
        self.next = 0;
        self.open = false;
    }

    /// Begins a packet. Fractions of a frame are carried over to the next one.
    fn open_packet(&mut self) {
        self.part += self.step;
        self.frames_left = (self.part >> 16).min(self.most_frames);
        self.part &= 0xffff;
        self.bytes = 0;
        self.word = 0;
        self.open = true;
    }

    /// The device says how many frames it really plays.
    pub fn adjust(&mut self, bytes: &[u8]) {
        let mut value = 0;
        let mut i = 0;
        while i < bytes.len() && i < 4 {
            value |= (bytes[i] as u32) << (8 * i);
            i += 1;
        }
        // Frames for each millisecond, or for each 1/8 on fast devices, times
        // 65,536. The short form has two bits less.
        let mut shift = self.sound.output.interval as u32;
        if !self.fast {
            shift = shift.saturating_sub(3);
        }
        if bytes.len() == 3 {
            value <<= 2;
        }
        let step = (value as u64) << shift;
        let normal = self.normal as u64;
        // Believe it only if it is near the normal rate.
        if bytes.len() >= 3 && step.abs_diff(normal) <= normal / 8 {
            self.step = step as u32;
        }
    }
}

impl<B: Bus> Usb<B> {
    pub fn speaker(&self, id: Id) -> Option<SpeakerInfo> {
        let s = &self.speakers[self.find_speaker(id).ok()?];
        let (rate, channels, bits) = (s.sound.rate, s.sound.channels, s.sound.width * 8);
        Some(SpeakerInfo { rate, channels, bits, gaps: s.gaps, lost: s.lost })
    }

    /// Starts playing, at a volume from 0 to 100.
    pub fn speaker_start(&mut self, id: Id, volume: u32) -> Result<(), Refusal> {
        let speaker = self.find_speaker(id)?;
        let s = &mut self.speakers[speaker];
        if s.stage != Stage::Off {
            return Err(Refusal::Busy);
        }
        if s.sound.rate == 0 {
            return Err(Refusal::NotReady);
        }
        s.volume = volume.min(100);
        // Not known until it has told us. See `has_volume`.
        (s.quiet, s.loud) = (i32::MAX, i32::MIN);
        s.stop = false;
        s.gaps = 0;
        s.lost = 0;
        s.prepare();
        s.stage = Stage::Starting;
        Ok(())
    }

    /// Plays what it already has, then stops.
    pub fn speaker_stop(&mut self, id: Id) -> Result<(), Refusal> {
        let speaker = self.find_speaker(id)?;
        self.speakers[speaker].stop = true;
        Ok(())
    }

    /// Takes as many frames as there is room for, and gives their number.
    pub fn speaker_write(&mut self, id: Id, frames: &[Frame]) -> Result<usize, Refusal> {
        let speaker = self.find_speaker(id)?;
        if self.speakers[speaker].stage != Stage::Playing || self.speakers[speaker].stop {
            return Err(Refusal::NotReady);
        }
        self.fill(speaker, frames).map_err(|_| Refusal::NotThere)
    }

    fn find_speaker(&self, id: Id) -> Result<usize, Refusal> {
        let device = self.find_device(id);
        let mut i = 0;
        while i < MAX_SPEAKERS {
            if device < MAX_DEVICES && self.speakers[i].owner as usize == device {
                return Ok(i);
            }
            i += 1;
        }
        Err(Refusal::NotThere)
    }

    pub(crate) fn claim_speaker(&mut self, device: usize, sound: Sound) {
        let mut i = 0;
        while i < MAX_SPEAKERS && self.speakers[i].owner != FREE {
            i += 1;
        }
        if i == MAX_SPEAKERS || self.add_pipe(device, sound.output, User::Speaker(i as u8)) == PIPES
        {
            return;
        }
        // Without feedback it still plays, at the normal rate.
        self.add_pipe(device, sound.feedback, User::Feedback(i as u8));
        let fast = self.devices[device].speed >= HIGH_SPEED;
        self.speakers[i] = Speaker { owner: device as u8, sound, fast, ..Speaker::NONE };
    }

    pub(crate) fn sound_started(&mut self, device: usize, speaker: usize) -> Result<(), Fault> {
        let pipe = self.find_pipe(device, User::Speaker(speaker as u8));
        if pipe == PIPES {
            return Err(Fault::DriverBug);
        }
        self.devices[device].pipes[pipe].state = PipeState::Running;
        let s = &mut self.speakers[speaker];
        s.stage = Stage::Playing;
        // Never louder than asked for, also if the device has no volume control.
        s.gain = match s.volume {
            0 => 0,
            _ if s.has_volume() => 256,
            volume => volume as i32 * 256 / 100,
        };
        self.start_listening(device, User::Feedback(speaker as u8), 3)?;
        self.news.push(Event::SpeakerStarted { id: self.id(device) });
        Ok(())
    }

    pub(crate) fn sound_ended(&mut self, device: usize, speaker: usize) {
        self.speakers[speaker].stage = Stage::Off;
        self.news.push(Event::SpeakerStopped { id: self.id(device) });
    }

    /// Puts frames into packets, and hands full packets to the controller.
    fn fill(&mut self, speaker: usize, frames: &[Frame]) -> Result<usize, Fault> {
        let device = self.speakers[speaker].owner as usize % MAX_DEVICES;
        let pipe = self.find_pipe(device, User::Speaker(speaker as u8));
        if pipe == PIPES {
            return Err(Fault::DriverBug);
        }
        let mut taken = 0;
        let mut sent = false;
        loop {
            let p = &self.devices[device].pipes[pipe];
            let s = &mut self.speakers[speaker];
            if !s.open {
                if p.waiting >= s.wanted || p.state != PipeState::Running {
                    break;
                }
                s.open_packet();
            }
            if s.frames_left == 0 {
                self.send_packet(device, pipe, speaker, false)?;
                sent = true;
                continue;
            }
            let Some(&frame) = frames.get(taken) else { break };
            self.put_frame(speaker, frame)?;
            taken += 1;
        }
        if sent {
            let index = self.devices[device].pipes[pipe].end.index();
            self.host.knock(&mut self.bus, device as u32 + 1, index)?;
        }
        Ok(taken)
    }

    /// Writes one frame in the form the device wants.
    fn put_frame(&mut self, speaker: usize, frame: Frame) -> Result<(), Fault> {
        let s = &mut self.speakers[speaker];
        let at = speaker_buffer(speaker) + s.next * s.place;
        let mut channel = 0;
        while channel < s.sound.channels {
            let sample = match channel {
                0 if s.sound.channels == 1 => (frame[0] as i32 + frame[1] as i32) / 2,
                0 | 1 => frame[channel as usize] as i32,
                _ => 0,
            };
            // The loudest bits go last, and there may be more below ours.
            let bytes = ((sample * s.gain) << 8).to_le_bytes();
            let mut i = 4 - s.sound.width as usize;
            while i < 4 {
                s.word |= (bytes[i] as u32) << (8 * (s.bytes % 4));
                s.bytes += 1;
                if s.bytes.is_multiple_of(4) {
                    self.bus.store32(at + s.bytes - 4, s.word)?;
                    s.word = 0;
                }
                i += 1;
            }
            channel += 1;
        }
        s.frames_left -= 1;
        Ok(())
    }

    fn send_packet(
        &mut self,
        device: usize,
        pipe: usize,
        speaker: usize,
        last_one: bool,
    ) -> Result<(), Fault> {
        let s = &mut self.speakers[speaker];
        let p = &mut self.devices[device].pipes[pipe];
        let buffer = speaker_buffer(speaker) + s.next * s.place;
        if !s.bytes.is_multiple_of(4) {
            self.bus.store32(buffer + (s.bytes & !3), s.word)?;
        }
        // Tell the controller how the packets are spread, for devices that take
        // several at once.
        let packets = s.bytes.div_ceil((p.end.packet as u32).max(1)).max(1);
        let row = p.end.burst as u32 + 1;
        let rows = (packets.div_ceil(row) - 1) & 3;
        let last = ((packets - 1) % row) & 15;
        s.untold += 1;
        let tell = last_one || s.untold >= s.tell_every;
        if tell {
            s.untold = 0;
        }
        let at = self.bus.device_address(buffer)?;
        let words = [
            at as u32,
            (at >> 32) as u32,
            s.bytes,
            TIMED | SOON | rows << 7 | last << 16 | if tell { TELL } else { 0 },
        ];
        let entry = p.ring.push(&mut self.bus, words)?;
        if p.waiting == 0 {
            p.oldest = entry;
        }
        if p.waiting < s.tell_every || last_one {
            // Nothing had to be played until now, perhaps for a long time.
            s.moved_at = self.bus.now_us();
        }
        p.waiting += 1;
        s.open = false;
        s.next = (s.next + 1) % (SPEAKER_BUFFER / s.place);
        Ok(())
    }

    /// Packets have been played, or lost.
    pub(crate) fn speaker_transfer(
        &mut self,
        speaker: usize,
        pipe: usize,
        t: Transfer,
    ) -> Result<(), Fault> {
        let s = &mut self.speakers[speaker];
        let p = &mut self.devices[t.device].pipes[pipe];
        if matches!(t.code, code::UNDERRUN | code::OVERRUN) {
            s.gaps += (s.stage == Stage::Playing && !s.stop) as u32;
            return Ok(());
        }
        let at = p.ring.position(&self.bus, t.pointer)?;
        if at == NONE {
            return Ok(());
        }
        // This may speak for several packets at once.
        let mut entry = p.oldest;
        let mut count = 1;
        while count <= p.waiting && entry != at {
            entry = p.ring.after(entry);
            count += 1;
        }
        if count > p.waiting {
            return Ok(());
        }
        p.waiting -= count;
        p.oldest = p.ring.after(at);
        if t.code == code::MISSED {
            s.lost = s.lost.saturating_add(count as u32);
        } else if t.code != code::SUCCESS && t.code != code::SHORT {
            s.lost = s.lost.saturating_add(1);
        }
        s.moved_at = self.bus.now_us();
        Ok(())
    }

    pub(crate) fn step_speakers(&mut self, now: u64) -> Result<(), Fault> {
        let mut i = 0;
        while i < MAX_SPEAKERS {
            self.step_speaker(i, now)?;
            i += 1;
        }
        Ok(())
    }

    fn step_speaker(&mut self, speaker: usize, now: u64) -> Result<(), Fault> {
        let s = &self.speakers[speaker];
        let device = s.owner as usize;
        if device >= MAX_DEVICES || !s.is_playing() {
            return Ok(());
        }
        let pipe = self.find_pipe(device, User::Speaker(speaker as u8));
        if pipe == PIPES {
            return Ok(());
        }
        let waiting = self.devices[device].pipes[pipe].waiting;
        // A few packets may be done without us having been told.
        if waiting >= s.tell_every && now.saturating_sub(s.moved_at) > STUCK_US {
            self.fail(device, Trouble::NotAnswering);
            return Ok(());
        }
        if s.stage == Stage::Playing && s.stop {
            // End with a packet that is filled up with silence, and hear about it.
            let s = &mut self.speakers[speaker];
            if !s.open {
                s.open_packet();
            }
            s.stage = Stage::Closing;
            while self.speakers[speaker].frames_left != 0 {
                self.put_frame(speaker, [0; 2])?;
            }
            self.send_packet(device, pipe, speaker, true)?;
            let index = self.devices[device].pipes[pipe].end.index();
            self.host.knock(&mut self.bus, device as u32 + 1, index)?;
        } else if s.stage == Stage::Closing && waiting == 0 {
            self.speakers[speaker].stage = Stage::Ending;
        }
        Ok(())
    }
}
