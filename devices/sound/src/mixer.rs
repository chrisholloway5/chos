//! Joins the sound of several programs into one stream.
//!
//! - **No clicks.** A program's sound always fades in and out, over 5 ms. The
//!   mixer sees the end of what a program has sent coming, so it can fade out
//!   in time even if the program is late or has crashed.
//! - **No distortion.** If everything together is too loud, the mixer turns the
//!   whole mix down just before the loud part and back up slowly afterwards.
//!
//! A program should keep at least 10 ms of sound waiting here.

use crate::resample::{EXTRA_BITS, Resampler};
use crate::{BLOCK, Block, Frame};

/// Full volume. Volumes go from 0 to this.
pub const FULL: u32 = 1 << 16;

/// Length of a fade, in frames.
const FADE: u32 = 256;
/// A program's sound starts once it has sent this many frames.
const START: u32 = 2 * FADE;
/// The most a volume may change from one frame to the next. Silence to full
/// volume takes 512 frames, about 11 ms.
const VOLUME_STEP: u32 = FULL / 512;
/// How slowly the mix gets louder again after a loud part. Higher is slower.
const RECOVER: u32 = 128;
/// The loudest a frame may be, with the extra bits.
const CEILING: u32 = (i16::MAX as u32) << EXTRA_BITS;

/// Turns a slider position, 0 to 100, into a volume. Loudness is not felt in
/// equal steps, so this is the usual curve: half way sounds about half as loud.
pub const fn volume_from_percent(percent: u32) -> u32 {
    let p = if percent > 100 { 100 } else { percent } as u64;
    (p * p * p * FULL as u64 / 1_000_000) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MixError {
    /// All places are taken.
    Full = 1,
    /// This place was given up, or was never yours.
    NotOpen = 2,
    /// Rates from 8,000 to 192,000 Hz work, if there is memory for them.
    BadRate = 3,
    /// Nothing can be added after `finish` or `close`.
    Finished = 4,
}

/// A program's place in the mixer. An old one is refused after its place has
/// been given up, even if another program has it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceId {
    place: u32,
    turn: u32,
}

/// A volume that moves smoothly to where it should be.
#[derive(Clone, Copy)]
struct Volume {
    now: u32,
    set: u32,
    muted: bool,
}

impl Volume {
    const fn new() -> Self {
        Volume { now: 0, set: 0, muted: false }
    }

    fn goal(&self) -> u32 {
        if self.muted { 0 } else { self.set }
    }

    /// Changes it at once, for a program that cannot be heard at the moment.
    fn jump(&mut self) {
        self.now = self.goal();
    }

    fn step(&mut self) -> u32 {
        let goal = self.goal();
        self.now = if self.now < goal {
            (self.now + VOLUME_STEP).min(goal)
        } else {
            self.now.saturating_sub(VOLUME_STEP).max(goal)
        };
        self.now
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    Free = 0,
    /// Waiting for enough sound to start, or to start again.
    Filling = 1,
    Playing = 2,
    /// Fades out and then keeps what is left.
    Paused = 3,
    /// Fades out and then gives up its place.
    Closing = 4,
}

struct Voice<const ROOM: usize> {
    sound: Resampler<ROOM>,
    stage: Stage,
    volume: Volume,
    /// How far the fade is, from 0 (silent) to `FADE`.
    fade: u32,
    /// The program will send no more.
    ended: bool,
    turn: u32,
    late: u32,
}

impl<const ROOM: usize> Voice<ROOM> {
    const fn new() -> Self {
        Voice {
            sound: Resampler::new(),
            stage: Stage::Free,
            volume: Volume::new(),
            fade: 0,
            ended: false,
            turn: 0,
            late: 0,
        }
    }

    fn give_up(&mut self) {
        self.stage = Stage::Free;
        self.turn = self.turn.wrapping_add(1);
    }

    /// Adds this program's next block to the mix.
    fn add_to(&mut self, mix: &mut [[i32; 2]; BLOCK]) {
        let mut ready = self.sound.ready(self.ended);
        if self.stage == Stage::Filling && (ready >= START || self.ended) {
            self.stage = Stage::Playing;
        }
        if self.stage == Stage::Free || self.stage == Stage::Filling {
            return;
        }
        for out in mix {
            if ready == 0 || (self.stage != Stage::Playing && self.fade == 0) {
                break;
            }
            ready -= 1;
            let wanted = match self.stage {
                Stage::Playing => (self.fade + 1).min(FADE),
                _ => self.fade - 1,
            };
            // Reaches silence exactly on the last frame that is there.
            self.fade = wanted.min(ready);
            // Multiplies two parts of 65,536, so there is room to spare.
            let gain = smooth(self.fade) as u64 * self.volume.step() as u64 / FULL as u64;
            let sound = self.sound.read();
            for side in 0..2 {
                out[side] += (sound[side] as i64 * gain as i64 / FULL as i64) as i32;
            }
        }
        let silent = ready == 0 || self.fade == 0;
        match self.stage {
            Stage::Closing if silent => self.give_up(),
            Stage::Playing if ready == 0 && self.ended => self.give_up(),
            Stage::Playing if ready == 0 => {
                self.late = self.late.saturating_add(1);
                self.stage = Stage::Filling;
            }
            _ => {}
        }
    }
}

/// Rounds off the corners of a fade, so that it makes no sound of its own.
fn smooth(fade: u32) -> u32 {
    fade * fade * (3 * FADE - 2 * fade) / (FADE * FADE * FADE / FULL)
}

/// `VOICES` programs at once, each with room for `ROOM` frames. 4,096 is enough
/// for every rate.
pub struct Mixer<const VOICES: usize, const ROOM: usize> {
    voices: [Voice<ROOM>; VOICES],
    rate: u32,
    master: Volume,
    /// The next block, held back so that we can see how loud it will be.
    next: [[i32; 2]; BLOCK],
    /// The most gain that block can take.
    safe: u32,
    /// The gain at the end of the last block. Below `FULL` after a loud part.
    turned: u32,
}

impl<const VOICES: usize, const ROOM: usize> Mixer<VOICES, ROOM> {
    /// More could add up to a number that does not fit.
    const VOICES_ARE_FINE: () = assert!(VOICES >= 1 && VOICES <= 32);

    pub const fn new() -> Self {
        let () = Self::VOICES_ARE_FINE;
        Mixer {
            voices: [const { Voice::new() }; VOICES],
            rate: 0,
            master: Volume::new(),
            next: [[0; 2]; BLOCK],
            safe: 0,
            turned: 0,
        }
    }

    /// Closes everything and starts again, for a device with this sample rate.
    pub fn start(&mut self, rate: u32) -> Result<(), MixError> {
        if !(crate::resample::RATE_MIN..=crate::resample::RATE_MAX).contains(&rate) {
            return Err(MixError::BadRate);
        }
        for voice in &mut self.voices {
            if voice.stage != Stage::Free {
                voice.give_up();
            }
        }
        self.rate = rate;
        self.master = Volume { now: FULL, set: FULL, muted: false };
        self.next = [[0; 2]; BLOCK];
        (self.safe, self.turned) = (FULL, FULL);
        Ok(())
    }

    /// A place for a program that makes sound at this rate, at full volume.
    pub fn open(&mut self, rate: u32) -> Result<VoiceId, MixError> {
        if self.rate == 0 {
            return Err(MixError::BadRate);
        }
        for place in 0..VOICES {
            let voice = &mut self.voices[place];
            if voice.stage != Stage::Free {
                continue;
            }
            if !voice.sound.start(rate, self.rate) {
                return Err(MixError::BadRate);
            }
            // With less room than this it might never have enough to start.
            let most = voice.sound.room().saturating_sub(ROOM as u32 / 4);
            if (most as u64 * self.rate as u64) < START as u64 * rate as u64 {
                return Err(MixError::BadRate);
            }
            voice.stage = Stage::Filling;
            voice.volume = Volume { now: FULL, set: FULL, muted: false };
            (voice.fade, voice.ended, voice.late) = (0, false, 0);
            return Ok(VoiceId { place: place as u32, turn: voice.turn });
        }
        Err(MixError::Full)
    }

    fn voice(&mut self, id: VoiceId) -> Result<&mut Voice<ROOM>, MixError> {
        match self.voices.get_mut(id.place as usize) {
            Some(voice) if voice.turn == id.turn && voice.stage != Stage::Free => Ok(voice),
            _ => Err(MixError::NotOpen),
        }
    }

    /// Takes as many frames as fit and says how many that was.
    pub fn write(&mut self, id: VoiceId, frames: &[Frame]) -> Result<u32, MixError> {
        let voice = self.voice(id)?;
        if voice.ended || voice.stage == Stage::Closing {
            return Err(MixError::Finished);
        }
        Ok(voice.sound.write(frames))
    }

    /// Frames that `write` can take now.
    pub fn room(&mut self, id: VoiceId) -> Result<u32, MixError> {
        Ok(self.voice(id)?.sound.room())
    }

    pub fn set_volume(&mut self, id: VoiceId, volume: u32) -> Result<(), MixError> {
        let voice = self.voice(id)?;
        voice.volume.set = volume.min(FULL);
        if voice.fade == 0 {
            voice.volume.jump(); // or a quiet program would start with a loud burst
        }
        Ok(())
    }

    pub fn set_mute(&mut self, id: VoiceId, muted: bool) -> Result<(), MixError> {
        let voice = self.voice(id)?;
        voice.volume.muted = muted;
        if voice.fade == 0 {
            voice.volume.jump();
        }
        Ok(())
    }

    /// Pausing keeps what is waiting, and it plays on from there afterwards.
    pub fn set_paused(&mut self, id: VoiceId, paused: bool) -> Result<(), MixError> {
        let voice = self.voice(id)?;
        voice.stage = match voice.stage {
            Stage::Closing => return Err(MixError::Finished),
            Stage::Playing | Stage::Filling if paused => Stage::Paused,
            Stage::Paused if !paused && voice.fade > 0 => Stage::Playing,
            Stage::Paused if !paused => Stage::Filling,
            same => same,
        };
        Ok(())
    }

    /// Plays everything that was sent, then gives up the place.
    pub fn finish(&mut self, id: VoiceId) -> Result<(), MixError> {
        self.voice(id)?.ended = true;
        Ok(())
    }

    /// Fades out now, then gives up the place. Also right after a crash.
    pub fn close(&mut self, id: VoiceId) -> Result<(), MixError> {
        let voice = self.voice(id)?;
        if voice.fade == 0 {
            voice.give_up()
        } else {
            voice.stage = Stage::Closing
        }
        Ok(())
    }

    /// How often this program ran out of sound while playing.
    pub fn late(&mut self, id: VoiceId) -> Result<u32, MixError> {
        Ok(self.voice(id)?.late)
    }

    /// The volume of everything together. Prefer the device's own volume if it
    /// has one.
    pub fn set_master(&mut self, volume: u32, muted: bool) {
        self.master.set = volume.min(FULL);
        self.master.muted = muted;
    }

    /// Makes the next block for the device. What it gives is one block behind.
    pub fn mix(&mut self, out: &mut Block) {
        let mut mix = [[0; 2]; BLOCK];
        for voice in &mut self.voices {
            voice.add_to(&mut mix);
        }
        let mut peak = 0;
        for frame in &mut mix {
            let gain = self.master.step() as i64;
            for side in frame {
                *side = (*side as i64 * gain / FULL as i64) as i32;
                peak = peak.max(side.unsigned_abs());
            }
        }
        // The gain moves in a straight line through the block going out. It ends
        // where both that block and the one after it are safe, so both stay so.
        let recovered = self.turned + (FULL - self.turned).div_ceil(RECOVER);
        let goal = recovered.min(self.safe).min(safe_gain(peak));
        let from = self.turned as i64;
        for (i, (frame, out)) in self.next.iter().zip(out).enumerate() {
            let gain = from + (goal as i64 - from) * (i as i64 + 1) / BLOCK as i64;
            *out = frame.map(|side| {
                let sound = (side as i64 * gain / FULL as i64) as i32;
                let rounded = (sound + (1 << (EXTRA_BITS - 1))) >> EXTRA_BITS;
                rounded.clamp(i16::MIN as i32, i16::MAX as i32) as i16
            });
        }
        (self.turned, self.safe, self.next) = (goal, safe_gain(peak), mix);
    }
}

/// The most gain that keeps a sound of this height within bounds.
fn safe_gain(peak: u32) -> u32 {
    if peak <= CEILING { FULL } else { (CEILING as u64 * FULL as u64 / peak as u64) as u32 }
}

impl<const VOICES: usize, const ROOM: usize> Default for Mixer<VOICES, ROOM> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
