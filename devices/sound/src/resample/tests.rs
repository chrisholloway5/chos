use super::*;
use crate::measure::{decibels, tones};

fn wave(hertz: f64, rate: u32, height: f64, count: usize) -> Vec<Frame> {
    let turn = 2.0 * std::f64::consts::PI * hertz / rate as f64;
    (0..count)
        .map(|i| {
            let value = (height * (turn * i as f64).sin()).round() as i16;
            [value, -value]
        })
        .collect()
}

/// Sends a tone through and gives back the left side, in 16-bit units.
fn convert(hertz: f64, from: u32, to: u32) -> Vec<f64> {
    let mut tool = Box::new(Resampler::<4096>::new());
    assert!(tool.start(from, to));
    let sound = wave(hertz, from, 20_000.0, from as usize / 2);
    let (mut rest, mut out) = (&sound[..], Vec::new());
    while !rest.is_empty() {
        // An odd size, so that pieces begin everywhere in the ring.
        let sent = tool.write(&rest[..rest.len().min(777)]);
        rest = &rest[sent as usize..];
        for _ in 0..tool.ready(false) {
            let [left, right] = tool.read();
            assert!((left + right).abs() <= 1, "both sides get the same treatment");
            out.push(left as f64 / 256.0);
        }
    }
    while tool.ready(true) > 0 {
        out.push(tool.read()[0] as f64 / 256.0);
    }
    // Exactly as long as it was before, not a frame more or less.
    assert_eq!(out.len(), (sound.len() * to as usize).div_ceil(from as usize));
    out
}

#[test]
fn tones_keep_their_height_at_every_rate() {
    let rates = [8_000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 96_000, 192_000];
    for (from, to) in rates.iter().flat_map(|&from| [(from, 48_000), (from, 44_100)]) {
        // Up to 85% of what the slower of the two can hold.
        let top = from.min(to) as f64 / 2.0 * 0.85;
        for hertz in [100.0, top / 3.0, top] {
            let out = convert(hertz, from, to);
            let (found, rest) = tones(&out[1000..out.len() - 1000], to as f64, &[hertz]);
            let off = decibels(found[0]) - decibels(20_000.0);
            assert!(off.abs() < 0.02, "{from} to {to}, {hertz} Hz: {off:.3} dB off");
            let rest = decibels(rest);
            assert!(rest < -85.0, "{from} to {to}, {hertz} Hz: {rest:.1} dB of noise");
        }
    }
}

#[test]
fn what_the_new_rate_cannot_hold_disappears() {
    for (from, to, hertz) in [(96_000, 48_000, 30_000.0), (48_000, 8_000, 5_000.0)] {
        let out = convert(hertz, from, to);
        let (_, rest) = tones(&out[200..out.len() - 200], to as f64, &[]);
        assert!(decibels(rest) < -80.0, "{:.1} dB is left", decibels(rest));
    }
}

#[test]
fn the_same_rate_changes_nothing() {
    let mut tool = Resampler::<1024>::new();
    assert!(tool.start(48_000, 48_000));
    assert_eq!(tool.write(&[[1, -32768], [32767, 5]]), 2);
    assert_eq!(tool.ready(false), 2);
    assert_eq!(tool.read(), [1 << 8, -32768 << 8]);
    assert_eq!(tool.read(), [32767 << 8, 5 << 8]);
    assert_eq!((tool.ready(false), tool.read()), (0, [0, 0]));
}

#[test]
fn impossible_rates_are_refused() {
    let mut tool = Resampler::<1024>::new();
    assert_eq!((tool.room(), tool.ready(true), tool.read()), (0, 0, [0, 0]));
    for (from, to) in [(0, 48_000), (48_000, 0), (7_999, 48_000), (192_001, 48_000)] {
        assert!(!tool.start(from, to));
    }
    assert!(!tool.start(u32::MAX, u32::MAX));
    assert!(!tool.start(192_000, 8_000));
    assert!(tool.start(64_000, 8_000));
    assert_eq!(tool.write(&[[0; 2]; 5000]), 1024 - 256);
    assert_eq!(tool.write(&[[0; 2]; 5000]), 0);
}

#[test]
fn counting_past_the_limit_is_harmless() {
    for (from, to) in [(48_000, 48_000), (44_100, 48_000), (96_000, 48_000)] {
        let mut tool = Resampler::<1024>::new();
        assert!(tool.start(from, to));
        (tool.written, tool.at) = (u32::MAX - 100, u32::MAX - 100);
        let sound = wave(1000.0, from, 10_000.0, 4000);
        let (mut sent, mut heard) = (0, Vec::new());
        while sent < sound.len() {
            sent += tool.write(&sound[sent..]) as usize;
            for _ in 0..tool.ready(false) {
                heard.push(tool.read()[0] as f64 / 256.0);
            }
        }
        let (found, rest) = tones(&heard[100..], to as f64, &[1000.0]);
        assert!((found[0] - 10_000.0).abs() < 5.0 && rest < 2.0, "{found:?} {rest}");
    }
}
