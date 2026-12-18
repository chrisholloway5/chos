//! Changes the sample rate with a windowed-sinc filter, the standard method for
//! good quality. All whole numbers, so every machine gives the same result.

use crate::Frame;

pub const RATE_MIN: u32 = 8_000;
pub const RATE_MAX: u32 = 192_000;

/// How far the filter reaches on each side, in frames of the slower rate.
const HALF: usize = 32;
/// Filter values stored for each of those frames.
const FINE: usize = 256;
const LEN: usize = HALF * FINE;
const FILTER_BITS: u32 = 22;
/// The most that the rate may drop in one go.
const DROP_MAX: u32 = 8;

/// Extra bits in the result, so that later steps do not round twice.
pub const EXTRA_BITS: u32 = 8;

/// One side of the filter. The other side is its mirror image.
static FILTER: [i32; LEN + 1] = filter();

const fn filter() -> [i32; LEN + 1] {
    // Keeps frequencies up to about 0.94 of what the slower rate can hold. The
    // rest would come back as false tones.
    const KEEP: f64 = 0.94;
    const PI: f64 = core::f64::consts::PI;
    // The Kaiser window: 9 lowers unwanted tones by about 90 dB.
    const SHAPE: f64 = 9.0;
    let mut out = [0; LEN + 1];
    let widest = bessel(SHAPE * SHAPE);
    let mut i = 0;
    while i < LEN {
        let x = i as f64 / FINE as f64;
        let turn = PI * KEEP * x;
        let wave = if i == 0 { 1.0 } else { sin(turn) / turn };
        let edge = x / HALF as f64;
        let window = bessel(SHAPE * SHAPE * (1.0 - edge * edge)) / widest;
        let value = KEEP * wave * window * (1 << FILTER_BITS) as f64;
        out[i] = if value < 0.0 { value - 0.5 } else { value + 0.5 } as i32;
        i += 1;
    }
    out
}

/// The Bessel function I0, of the square root of `square`.
const fn bessel(square: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while k < 32.0 {
        term *= square / (4.0 * k * k);
        sum += term;
        k += 1.0;
    }
    sum
}

/// For numbers of zero and up.
const fn sin(x: f64) -> f64 {
    const TURN: f64 = 2.0 * core::f64::consts::PI;
    let x = x - (x / TURN) as u32 as f64 * TURN - TURN / 2.0;
    let (mut sum, mut term, mut k) = (-x, -x, 1.0);
    while k < 16.0 {
        term *= -x * x / (2.0 * k * (2.0 * k + 1.0));
        sum += term;
        k += 1.0;
    }
    sum
}

/// Takes frames in at one rate and gives them back at another.
pub struct Resampler<const ROOM: usize> {
    ring: [Frame; ROOM],
    /// Frames ever written. This and `at` count on past their limit to zero.
    written: u32,
    /// The last frame in at or before the next frame out...
    at: u32,
    /// ...and how far past it, in steps of 1/`to` of a frame.
    part: u32,
    from: u32,
    to: u32,
    /// Frames needed on each side of the next frame out.
    reach: u32,
    /// Distance in the filter between two frames in, times 65,536.
    step: u32,
}

impl<const ROOM: usize> Resampler<ROOM> {
    const ROOM_IS_FINE: () = assert!(ROOM.is_power_of_two() && ROOM >= 1024 && ROOM <= 1 << 20);

    pub const fn new() -> Self {
        let () = Self::ROOM_IS_FINE;
        Resampler {
            ring: [[0; 2]; ROOM],
            written: 0,
            at: 0,
            part: 0,
            from: 0,
            to: 0,
            reach: 0,
            step: 0,
        }
    }

    /// Forgets everything and starts again. False if it cannot do these rates.
    #[must_use]
    pub fn start(&mut self, from: u32, to: u32) -> bool {
        let fine = RATE_MIN..=RATE_MAX;
        if !fine.contains(&from) || !fine.contains(&to) || from > to * DROP_MAX {
            return false;
        }
        self.ring.fill([0; 2]);
        (self.written, self.at, self.part) = (0, 0, 0);
        (self.from, self.to) = (from, to);
        let one = (FINE as u64) << 16;
        // When the rate drops, the filter is stretched to fit the slower rate.
        self.step = if from > to { one * to as u64 / from as u64 } else { one } as u32;
        self.reach = match from == to {
            true => 0, // nothing to change, so frames pass straight through
            false => (HALF as u32 * from.max(to)).div_ceil(to),
        };
        true
    }

    fn ahead(&self) -> u32 {
        (self.written.wrapping_sub(self.at) as i32).max(0) as u32
    }

    /// Frames that [`Self::write`] can take now.
    pub fn room(&self) -> u32 {
        if self.to == 0 { 0 } else { (ROOM as u32).saturating_sub(self.ahead() + self.reach) }
    }

    /// Takes as many frames as fit and says how many that was.
    pub fn write(&mut self, frames: &[Frame]) -> u32 {
        let count = frames.len().min(self.room() as usize);
        for &frame in &frames[..count] {
            self.ring[self.written as usize % ROOM] = frame;
            self.written = self.written.wrapping_add(1);
        }
        count as u32
    }

    /// Frames that [`Self::read`] can give now. The last few need what comes
    /// after them, unless the sound `ended` there.
    pub fn ready(&self, ended: bool) -> u32 {
        let usable = if ended { self.ahead() } else { self.ahead().saturating_sub(self.reach) };
        if usable == 0 || self.from == 0 {
            return 0;
        }
        // `part` is below `to`, so this cannot go below zero.
        (usable as u64 * self.to as u64 - self.part as u64).div_ceil(self.from as u64) as u32
    }

    /// The next frame, with [`EXTRA_BITS`] more bits. Silence if none is ready.
    pub fn read(&mut self) -> [i32; 2] {
        let ahead = self.ahead();
        if ahead == 0 || self.to == 0 {
            return [0; 2];
        }
        let sound = if self.from == self.to {
            let [left, right] = self.ring[self.at as usize % ROOM];
            [(left as i32) << EXTRA_BITS, (right as i32) << EXTRA_BITS]
        } else {
            self.filtered(ahead)
        };
        self.part += self.from;
        self.at = self.at.wrapping_add(self.part / self.to);
        self.part %= self.to;
        sound
    }

    fn filtered(&self, ahead: u32) -> [i32; 2] {
        let start = (self.part as u64 * self.step as u64 / self.to as u64) as u32;
        let mut sum = [0i64; 2];
        let mut place = start;
        for back in 0..self.reach {
            self.add(&mut sum, self.at.wrapping_sub(back), place);
            place += self.step;
        }
        place = self.step - start;
        for forward in 1..(self.reach + 1).min(ahead) {
            self.add(&mut sum, self.at.wrapping_add(forward), place);
            place += self.step;
        }
        if self.from > self.to {
            // The stretched filter adds up to more.
            sum = sum.map(|side| side * self.to as i64 / self.from as i64);
        }
        const DOWN: u32 = FILTER_BITS - EXTRA_BITS;
        sum.map(|side| ((side + (1 << (DOWN - 1))) >> DOWN) as i32)
    }

    fn add(&self, sum: &mut [i64; 2], frame: u32, place: u32) {
        let index = (place >> 16) as usize;
        if index >= LEN {
            return;
        }
        let (low, high) = (FILTER[index] as i64, FILTER[index + 1] as i64);
        let weight = low + (((high - low) * (place & 0xffff) as i64) >> 16);
        let [left, right] = self.ring[frame as usize % ROOM];
        sum[0] += weight * left as i64;
        sum[1] += weight * right as i64;
    }
}

impl<const ROOM: usize> Default for Resampler<ROOM> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
