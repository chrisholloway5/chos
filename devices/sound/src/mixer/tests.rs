use super::*;
use crate::hda::tests::Random;
use crate::measure::{crackle, decibels, tones};
use crate::resample::{RATE_MAX, RATE_MIN};

const RATE: f64 = 48_000.0;
type TestMixer = Mixer<4, 4096>;

fn mixer() -> Box<TestMixer> {
    let mut mixer = Box::new(Mixer::new());
    mixer.start(48_000).unwrap();
    mixer
}

/// A program that plays one tone, and how much it has sent so far.
struct Program {
    id: VoiceId,
    rate: u32,
    hertz: f64,
    height: f64,
    sent: usize,
}

impl Program {
    fn open(mixer: &mut TestMixer, rate: u32, hertz: f64, height: f64) -> Program {
        Program { id: mixer.open(rate).unwrap(), rate, hertz, height, sent: 0 }
    }

    /// Sends as much as there is room for, but at most this many frames.
    fn send(&mut self, mixer: &mut TestMixer, most: usize) {
        let most = most.min(mixer.room(self.id).unwrap() as usize);
        let turn = 2.0 * std::f64::consts::PI * self.hertz / self.rate as f64;
        let frames: Vec<Frame> = (self.sent..self.sent + most)
            .map(|i| [(self.height * (turn * i as f64).cos()).round() as i16; 2])
            .collect();
        assert_eq!(mixer.write(self.id, &frames), Ok(most as u32));
        self.sent += most;
    }
}

/// Plays this many blocks while every program keeps up.
fn play(mixer: &mut TestMixer, programs: &mut [Program], blocks: usize) -> Vec<f64> {
    let mut heard = Vec::new();
    for _ in 0..blocks {
        for program in &mut *programs {
            program.send(mixer, usize::MAX);
        }
        heard.extend(next(mixer));
    }
    heard
}

fn next(mixer: &mut TestMixer) -> [f64; BLOCK] {
    let mut block = [[0; 2]; BLOCK];
    mixer.mix(&mut block);
    block.map(|[left, right]| {
        assert_eq!(left, right);
        left as f64
    })
}

fn assert_smooth(what: &str, heard: &[f64]) {
    let level = decibels(crackle(heard, RATE));
    assert!(level < -70.0, "{what}: a click or crackle of {level:.1} dB");
}

#[test]
fn one_program_alone_comes_out_exactly() {
    let mut mixer = mixer();
    let id = mixer.open(48_000).unwrap();
    let sound: Vec<Frame> = (0..3900).map(|i| [i * 8, -32_000 + i]).collect();
    assert_eq!(mixer.write(id, &sound), Ok(3900));
    let mut heard = Vec::new();
    for _ in 0..63 {
        let mut block = [[0; 2]; BLOCK];
        mixer.mix(&mut block);
        heard.extend(block);
    }
    // One block late, and apart from the fades the very same numbers.
    assert_eq!(heard[BLOCK + 256..BLOCK + 3600], sound[256..3600]);
}

#[test]
fn programs_at_different_rates_do_not_disturb_each_other() {
    let mut mixer = mixer();
    let mut programs = [
        Program::open(&mut mixer, 44_100, 440.0, 8000.0),
        Program::open(&mut mixer, 96_000, 5000.0, 8000.0),
        Program::open(&mut mixer, 8_000, 1000.0, 8000.0),
    ];
    mixer.set_volume(programs[1].id, FULL / 4).unwrap();
    let heard = play(&mut mixer, &mut programs, 1500);
    assert_smooth("all three", &heard);
    let (found, rest) = tones(&heard[4800..], RATE, &[440.0, 5000.0, 1000.0]);
    for (found, wanted) in found.iter().zip([8000.0, 2000.0, 8000.0]) {
        assert!((found - wanted).abs() < 8.0, "{found} is not {wanted}");
    }
    assert!(decibels(rest) < -90.0, "{:.1} dB of noise", decibels(rest));
}

#[test]
fn nothing_ever_clicks() {
    // The worst case: a wave that starts and stops at its very top.
    type Act = fn(&mut TestMixer, &Program);
    let acts: [(&str, Act); 6] = [
        ("close", |m, p| m.close(p.id).unwrap()),
        ("pause", |m, p| m.set_paused(p.id, true).unwrap()),
        ("finish", |m, p| m.finish(p.id).unwrap()),
        ("mute", |m, p| m.set_mute(p.id, true).unwrap()),
        ("master", |m, _| m.set_master(FULL, true)),
        ("crash", |_, _| ()),
    ];
    for (rate, (name, act)) in [44_100, 48_000].iter().flat_map(|r| acts.map(|a| (*r, a))) {
        let mut mixer = mixer();
        let mut program = [Program::open(&mut mixer, rate, 480.0, 20_000.0)];
        let mut heard = play(&mut mixer, &mut program, 101);
        act(&mut mixer, &program[0]);
        for _ in 0..200 {
            heard.extend(next(&mut mixer));
        }
        assert_smooth(name, &heard);
        assert!(heard.iter().any(|&v| v > 19_900.0), "{name}: it did play");
        assert!(heard[heard.len() - 100..].iter().all(|&v| v == 0.0), "{name}: and stopped");
    }
}

/// A program that was quiet last time must not start with a loud burst.
#[test]
fn a_quiet_program_is_quiet_from_its_first_moment() {
    type Act = fn(&mut TestMixer, VoiceId);
    let acts: [(f64, Act); 2] = [
        (200.0, |m, id| m.set_volume(id, FULL / 100).unwrap()),
        (0.0, |m, id| m.set_mute(id, true).unwrap()),
    ];
    for (most, act) in acts {
        let mut mixer = mixer();
        let mut program = [Program::open(&mut mixer, 48_000, 480.0, 20_000.0)];
        act(&mut mixer, program[0].id);
        let heard = play(&mut mixer, &mut program, 50);
        let loudest = heard.iter().fold(0.0f64, |most, v| most.max(v.abs()));
        assert!(loudest <= most + 1.0, "{loudest} instead of {most}");
    }
}

#[test]
fn memory_that_is_all_zero_will_do() {
    // SAFETY: this is what the test is about, as for the driver.
    let mut mixer: Box<TestMixer> = Box::new(unsafe { std::mem::zeroed() });
    next(&mut mixer);
    mixer.start(48_000).unwrap();
    let mut program = [Program::open(&mut mixer, 44_100, 480.0, 20_000.0)];
    assert!(play(&mut mixer, &mut program, 50).iter().any(|&v| v > 19_900.0));
}

#[test]
fn a_late_program_fades_and_goes_on_where_it_was() {
    let mut mixer = mixer();
    let mut slow = Program::open(&mut mixer, 44_100, 700.0, 8000.0);
    let mut steady = [Program::open(&mut mixer, 48_000, 1500.0, 8000.0)];
    let mut heard = Vec::new();
    for block in 0..3000 {
        // It sends 20 ms at a time, with a pause of 80 ms every second.
        if block % 15 == 0 && block % 750 > 60 {
            slow.send(&mut mixer, 882);
        }
        heard.extend(play(&mut mixer, &mut steady, 1));
    }
    assert!(mixer.late(slow.id).unwrap() >= 3);
    assert_eq!(mixer.late(steady[0].id), Ok(0));
    assert_smooth("a late program", &heard);
    // The one that was in time is there the whole time, at full height.
    for piece in heard[9600..].as_chunks::<4800>().0 {
        let (found, _) = tones(piece, RATE, &[1500.0, 700.0]);
        assert!((found[0] - 8000.0).abs() < 20.0, "{found:?}");
    }
}

#[test]
fn too_much_at_once_is_turned_down_not_clipped() {
    let mut mixer = mixer();
    let mut programs = [500.0, 800.0, 1100.0, 1300.0]
        .map(|hertz| Program::open(&mut mixer, 48_000, hertz, 30_000.0));
    let heard = play(&mut mixer, &mut programs, 1500);
    let loudest = heard.iter().fold(0.0f64, |most, v| most.max(v.abs()));
    assert!((30_000.0..=32_767.0).contains(&loudest), "{loudest}");
    // Cutting off the tops would reach far up. Turning down does not.
    assert_smooth("too loud", &heard);
    // Then three stop, and the last one is soon as loud as it should be.
    for program in &programs[1..] {
        mixer.close(program.id).unwrap();
    }
    let [first, ..] = programs;
    let heard = play(&mut mixer, &mut [first], 1500);
    assert_smooth("after that", &heard);
    let (found, rest) = tones(&heard[heard.len() - 9600..], RATE, &[500.0]);
    assert!((found[0] - 30_000.0).abs() < 100.0, "{found:?}");
    assert!(rest < 10.0, "{rest}");
}

#[test]
fn a_pause_loses_nothing() {
    let mut mixer = mixer();
    let id = mixer.open(48_000).unwrap();
    let sound: Vec<Frame> = (0..3000).map(|i| [i, i]).collect();
    mixer.write(id, &sound).unwrap();
    for _ in 0..10 {
        next(&mut mixer);
    }
    mixer.set_paused(id, true).unwrap();
    for _ in 0..50 {
        next(&mut mixer);
    }
    let room = mixer.room(id).unwrap();
    assert_eq!(room, 4096 - 3000 + 640 + 256, "only the fade was used up");
    mixer.set_paused(id, false).unwrap();
    next(&mut mixer);
    assert_eq!(mixer.room(id), Ok(room + BLOCK as u32));
    assert_eq!(mixer.late(id), Ok(0));
}

#[test]
fn old_and_made_up_places_are_refused() {
    let mut mixer = Box::new(TestMixer::new());
    assert_eq!(mixer.open(48_000), Err(MixError::BadRate)); // not started
    assert_eq!(mixer.start(1), Err(MixError::BadRate));
    mixer.start(48_000).unwrap();
    for rate in [0, 7_999, 192_001, u32::MAX] {
        assert_eq!(mixer.open(rate), Err(MixError::BadRate));
    }
    let ids = [(); 4].map(|_| mixer.open(48_000).unwrap());
    assert_eq!(mixer.open(48_000), Err(MixError::Full));
    mixer.close(ids[2]).unwrap();
    let new = mixer.open(48_000).unwrap();
    assert_eq!(new.place, ids[2].place);
    assert_eq!(mixer.write(ids[2], &[[1; 2]]), Err(MixError::NotOpen));
    assert_eq!(mixer.set_volume(ids[2], 0), Err(MixError::NotOpen));
    assert_eq!(mixer.close(VoiceId { place: 4, turn: 0 }), Err(MixError::NotOpen));
    assert_eq!(mixer.close(VoiceId { place: u32::MAX, turn: 0 }), Err(MixError::NotOpen));
    mixer.finish(new).unwrap();
    assert_eq!(mixer.write(new, &[[1; 2]]), Err(MixError::Finished));
    next(&mut mixer);
    assert_eq!(mixer.late(new), Err(MixError::NotOpen));
}

#[test]
fn any_order_of_calls_is_safe() {
    let mut mixer = mixer();
    let mut random = Random(7);
    let mut ids = [(); 4].map(|_| mixer.open(48_000).unwrap());
    for _ in 0..200_000 {
        let id = ids[random.below(4) as usize];
        match random.below(12) {
            0 => {
                let rate = RATE_MIN + random.below(RATE_MAX - RATE_MIN + 1);
                if let Ok(new) = mixer.open(rate) {
                    ids[random.below(4) as usize] = new;
                }
            }
            1 => _ = mixer.close(id),
            2 => _ = mixer.finish(id),
            3 => _ = mixer.set_paused(id, random.below(2) == 0),
            4 => _ = mixer.set_volume(id, random.number()),
            5 => _ = mixer.set_mute(id, random.below(2) == 0),
            6 => mixer.set_master(random.number(), random.below(8) == 0),
            7..=9 => {
                // As loud and as rough as it gets.
                let right = if random.below(2) == 0 { i16::MIN } else { i16::MAX };
                let frame = [random.number() as i16, right];
                _ = mixer.write(id, &vec![frame; random.below(3000) as usize]);
            }
            _ => mixer.mix(&mut [[0; 2]; BLOCK]),
        }
    }
}

#[test]
fn the_slider_goes_from_silent_to_full() {
    assert_eq!([0, 50, 100, 999].map(volume_from_percent), [0, FULL / 8, FULL, FULL]);
}
