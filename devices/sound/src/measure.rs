//! Measures recorded sound. Only for tests: it also checks the files that the
//! virtual PC makes, through `examples/listen.rs`.

use std::f64::consts::PI;

/// Full volume of a 16-bit sound, as a level of 0 dB.
pub const FULL: f64 = 32768.0;

pub fn decibels(level: f64) -> f64 {
    20.0 * (level / FULL).max(1e-9).log10()
}

/// Finds how high each of these tones is, and the level of everything else.
pub fn tones(sound: &[f64], rate: f64, hertz: &[f64]) -> (Vec<f64>, f64) {
    let len = sound.len() as f64;
    // Fading the piece in and out keeps one tone from leaking into another.
    let weight: Vec<f64> =
        (0..sound.len()).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / len).cos()).collect();
    let total: f64 = weight.iter().sum();
    let mut rest = sound.to_vec();
    let mut found = vec![[0.0; 2]; hertz.len()];
    for _ in 0..4 {
        for (hertz, found) in hertz.iter().zip(&mut found) {
            let wave = |i: usize| (2.0 * PI * hertz * i as f64 / rate).sin_cos();
            let mut sum = [0.0; 2];
            for (i, value) in rest.iter().enumerate() {
                let (sin, cos) = wave(i);
                sum[0] += value * weight[i] * sin;
                sum[1] += value * weight[i] * cos;
            }
            let part = sum.map(|side| 2.0 * side / total);
            for (i, value) in rest.iter_mut().enumerate() {
                let (sin, cos) = wave(i);
                *value -= part[0] * sin + part[1] * cos;
            }
            found[0] += part[0];
            found[1] += part[1];
        }
    }
    let power: f64 = rest.iter().zip(&weight).map(|(value, weight)| value * value * weight).sum();
    (found.iter().map(|[a, b]| a.hypot(*b)).collect(), (power / total).sqrt())
}

/// The loudest moment above 14,000 Hz. Our test tones are all far below that,
/// but a click or a gap reaches all the way up.
pub fn crackle(sound: &[f64], rate: f64) -> f64 {
    const HALF: i64 = 48;
    let edge = 2.0 * 14_000.0 / rate;
    let filter: Vec<f64> = (-HALF..=HALF)
        .map(|i| {
            let x = i as f64;
            let low = if i == 0 { edge } else { (PI * edge * x).sin() / (PI * x) };
            let window = 0.42
                + 0.5 * (PI * x / HALF as f64).cos()
                + 0.08 * (2.0 * PI * x / HALF as f64).cos();
            (if i == 0 { 1.0 } else { 0.0 }) - low * window
        })
        .collect();
    sound
        .windows(filter.len())
        .map(|piece| piece.iter().zip(&filter).map(|(a, b)| a * b).sum::<f64>().abs())
        .fold(0.0, f64::max)
}
