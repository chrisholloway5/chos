//! Checks the sound that came out of the virtual PC: `listen TEST FILE`.
//!
//! Every level here was worked out beforehand, not copied from a good run.

#[path = "../src/measure.rs"]
mod measure;

use measure::{crackle, decibels, tones};

const RATE: f64 = 48_000.0;

fn main() {
    std::panic::set_hook(Box::new(|problem| {
        eprintln!("{problem}");
        std::process::exit(1);
    }));
    let args: Vec<String> = std::env::args().collect();
    let [_, test, file] = &args[..] else { panic!("use: listen TEST FILE") };
    let mut bytes = std::fs::read(file).expect("the sound file");
    if bytes.starts_with(b"RIFF") {
        assert_eq!(bytes[22..24], [2, 0], "two channels");
        assert_eq!(bytes[24..28], 48_000u32.to_le_bytes(), "the sample rate");
        assert_eq!(bytes[34..36], [16, 0], "16 bits");
        bytes.drain(..44);
    }
    let side = |from: usize| -> Vec<f64> {
        let (frames, _) = bytes.as_chunks::<4>();
        frames.iter().map(|f| i16::from_le_bytes([f[from], f[from + 1]]) as f64).collect()
    };
    let (left, right) = (side(0), side(2));
    let start = left.iter().position(|&value| value.abs() > 1.0).expect("any sound at all");
    let (left, right) = (&left[start..], &right[start..]);
    println!("{test}: {:.2} s of sound", left.len() as f64 / RATE);
    match test.as_str() {
        "tones" => check_tones(left, right),
        // Half way is 18 dB quieter. QEMU says that its steps are 1 dB each, but
        // really divides by 74 steps, so there 56 of them are left.
        "volume" => {
            check_steps(left, &[8000.0, 8000.0 * 56.0 / 74.0, 0.0, 8000.0, 0.0, 8000.0]);
        }
        // Each reset loses what was waiting, 170 ms. The rest is 1.5 s long.
        "recover" => assert!(check_steps(left, &[8000.0])[0].1 > 95, "too short"),
        "record" => check_record(left, right),
        _ => panic!("unknown test"),
    }
}

fn seconds(sound: &[f64], from: f64, to: f64) -> &[f64] {
    &sound[(from * RATE) as usize..(to * RATE) as usize]
}

/// Every tone must be within 0.1 dB of its height, and the rest far below.
fn check(what: &str, sound: &[f64], wanted: &[(f64, f64)], rest_limit: f64) {
    let hertz: Vec<f64> = wanted.iter().map(|tone| tone.0).collect();
    let (found, rest) = tones(sound, RATE, &hertz);
    for (&(hertz, height), found) in wanted.iter().zip(found) {
        if height == 0.0 {
            assert!(decibels(found) < -80.0, "{what}: {hertz} Hz is still there: {found:.2}");
        } else {
            let off = decibels(found) - decibels(height);
            assert!(off.abs() < 0.1, "{what}: {hertz} Hz is {found:.1} high, not {height}");
        }
    }
    let rest = decibels(rest);
    assert!(rest < rest_limit, "{what}: everything else is at {rest:.1} dB");
    println!("  {what}: {} tones right, everything else at {rest:.1} dB", wanted.len());
}

fn check_tones(left: &[f64], right: &[f64]) {
    let tones = |closing: f64, slow: f64, only_left: f64, only_right: f64| {
        vec![
            (1000.0, closing),
            (440.0, only_left),
            (5000.0, only_right),
            (2500.0, 2000.0),
            (9000.0, 4000.0),
            (300.0, 4000.0),
            (7000.0, only_left),
            (700.0, slow),
        ]
    };
    let all = 4000.0;
    check("left", seconds(left, 0.1, 1.9), &tones(all, all, all, 0.0), -85.0);
    check("right", seconds(right, 0.1, 1.9), &tones(all, all, 0.0, all), -85.0);
    // The slow program has run out, and nobody else may notice.
    check("one late", seconds(left, 2.45, 2.5), &tones(all, 0.0, all, 0.0), -70.0);
    check("caught up", seconds(left, 2.55, 2.74), &tones(all, all, all, 0.0), -80.0);
    check("one closed", seconds(left, 2.8, 2.99), &tones(0.0, all, all, 0.0), -80.0);
    for (name, sound) in [("left", left), ("right", right)] {
        let loudest = sound.iter().fold(0.0f64, |most, value| most.max(value.abs()));
        assert!(loudest < 32_000.0, "{name} is clipped");
        let crackle = decibels(crackle(sound, RATE));
        assert!(crackle < -75.0, "{name} crackles: {crackle:.1} dB");
        println!("  {name}: loudest {loudest}, no crackle above {crackle:.1} dB");
    }
    let end = &left[left.len() - 4800..];
    assert!(end.iter().all(|value| value.abs() <= 1.0), "not silent at the end");
}

/// The height of a 1,000 Hz tone, piece by piece, must go through these steps.
/// Ignores what lasts under 100 ms, such as the change from one to the next.
/// Gives back each height and how many times 10 ms it lasted.
fn check_steps(sound: &[f64], wanted: &[f64]) -> Vec<(f64, usize)> {
    const PIECE: usize = 480; // 10 ms, ten whole waves
    let heights =
        sound.as_chunks::<PIECE>().0.iter().map(|piece| tones(piece, RATE, &[1000.0]).0[0]);
    let mut steps: Vec<Vec<f64>> = Vec::new();
    let near = |a: f64, b: f64| (a - b).abs() < 20.0;
    for height in heights {
        match steps.last_mut() {
            Some(step) if near(step[step.len() - 1], height) => step.push(height),
            _ => steps.push(vec![height]),
        }
    }
    let long = steps.into_iter().filter(|step| step.len() >= 10);
    // The middle one, because the first and last may be part of a change.
    let mut steps: Vec<(f64, usize)> =
        long.map(|step| (step[step.len() / 2], step.len())).collect();
    steps.dedup_by(|next, last| {
        let same = near(next.0, last.0);
        last.1 += if same { next.1 } else { 0 };
        same
    });
    while steps.len() > wanted.len() && steps.last().is_some_and(|step| step.0 < 2.0) {
        steps.pop(); // silence at the end
    }
    println!("  steps: {steps:.0?}");
    assert_eq!(steps.len(), wanted.len(), "wanted {wanted:.0?}");
    for (&(height, _), wanted) in steps.iter().zip(wanted) {
        assert!((height - wanted).abs() < 2.0 + wanted * 0.01, "wanted {wanted:.0}");
    }
    steps
}

/// What the pretend microphone hears must come out again without a gap.
fn check_record(left: &[f64], right: &[f64]) {
    check("left", seconds(left, 0.1, 1.9), &[(1234.0, 10_000.0)], -80.0);
    check("right", seconds(right, 0.1, 1.9), &[(777.0, 5000.0)], -80.0);
    let crackle = decibels(crackle(seconds(left, 0.05, 1.95), RATE));
    assert!(crackle < -75.0, "it crackles: {crackle:.1} dB");
}
