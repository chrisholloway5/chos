use super::*;
use crate::device::FULL_SPEED;
use crate::pretend::{Disk, Gadget, Random, interface, keyboard, new_speaker, old_speaker, stick};

thread_local! {
    /// Descriptors looked at, to see how much work a description makes.
    pub(super) static TAKEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[test]
fn a_stick_is_found_at_every_speed() {
    for (speed, packet, burst) in [(1, 64, 0), (3, 512, 0), (4, 1024, 15)] {
        let text = stick(speed, Disk::new(1, 512)).configuration;
        let found = find(&text, speed, CLASS_STORAGE, BULK, 0).unwrap();
        assert_eq!((found.subclass, found.protocol), (6, 0x50));
        assert_eq!((found.input.address, found.output.address), (0x81, 2));
        assert_eq!((found.input.index(), found.output.index()), (3, 4));
        assert_eq!((found.input.packet, found.input.burst), (packet, burst));
        assert!(find(&text, speed, CLASS_STORAGE, BULK, 1).is_none());
        assert!(find(&text, speed, CLASS_INPUT, INTERRUPT, 0).is_none());
    }
}

/// The number in the description means something else at each speed. Ours is
/// always a power of two of 125 microseconds.
#[test]
fn how_often_an_endpoint_is_served() {
    for (speed, number, want) in [
        (1, 1, 3),
        (1, 8, 6),
        (1, 10, 6),
        (1, 255, 10),
        (1, 0, 3),
        (3, 1, 0),
        (3, 4, 3),
        (3, 99, 15),
    ] {
        let mut text = keyboard(speed).configuration;
        *text.last_mut().unwrap() = number;
        let found = find(&text, speed, CLASS_INPUT, INTERRUPT, 0).unwrap();
        assert_eq!(found.input.interval, want, "speed {speed}, number {number}");
    }
}

#[test]
fn both_kinds_of_speaker_are_understood() {
    let old = find_sound(&old_speaker().configuration, FULL_SPEED).unwrap();
    assert_eq!((old.release, old.control, old.interface, old.setting), (1, 0, 1, 1));
    assert_eq!((old.channels, old.width, old.rate, old.can_set_rate), (2, 2, 48_000, true));
    assert_eq!((old.volume_unit, old.mute, old.volume), (5, 1, 6));
    assert_eq!((old.output.address, old.feedback), (1, Endpoint::NONE));

    let new = find_sound(&new_speaker().configuration, HIGH_SPEED).unwrap();
    assert_eq!((new.release, new.control, new.interface, new.setting), (2, 0, 1, 1));
    assert_eq!((new.channels, new.width, new.clock), (2, 4, 9));
    assert_eq!((new.volume_unit, new.mute, new.volume), (5, 1, 6));
    assert_eq!((new.output.address, new.feedback.address), (1, 0x81));
}

#[test]
fn lengths_that_do_not_fit_end_the_search() {
    assert!(device(&[18, 1, 0, 2]).is_none());
    assert!(configuration(&[9, 2, 8, 0, 1, 1, 0, 0x80, 50]).is_none());
    for broken in [&[][..], &[0], &[1], &[0, 0, 0], &[200, 4, 0], &[2]] {
        assert!(find(broken, HIGH_SPEED, CLASS_INPUT, INTERRUPT, 0).is_none());
        assert!(find_sound(broken, HIGH_SPEED).is_none());
    }
}

/// Changed at random and cut off anywhere, they still give endpoints that the
/// controller can use.
#[test]
fn random_descriptions_give_possible_endpoints() {
    let mut random = Random(77);
    let gadgets: [Gadget; 5] =
        [keyboard(4), stick(4, Disk::new(1, 512)), old_speaker(), new_speaker(), keyboard(1)];
    let good = |end: Endpoint| {
        let index = end.index();
        let possible = (2..32).contains(&index) && (1..=1024).contains(&end.packet);
        assert!(end == Endpoint::NONE || possible && end.burst < 16 && end.rows < 3, "{end:?}");
        assert!(end.interval < 16);
    };
    let (mut inputs, mut sounds) = (0, 0);
    for _ in 0..200_000 {
        let gadget = &gadgets[random.below(5) as usize];
        let mut text = gadget.configuration.clone();
        for _ in 0..random.below(6) {
            let i = random.below(text.len() as u32) as usize;
            match random.below(6) {
                0 => text.truncate(i + 1),
                _ => text[i] = random.nasty(text[i] as u32) as u8,
            }
        }
        let class = text[(9 + 5).min(text.len() - 1)];
        for skip in 0..2 {
            for kind in [BULK, INTERRUPT] {
                if let Some(found) = find(&text, gadget.speed, class, kind, skip) {
                    good(found.input);
                    good(found.output);
                    inputs += 1;
                }
            }
        }
        if let Some(sound) = find_sound(&text, gadget.speed) {
            good(sound.output);
            good(sound.feedback);
            assert!(sound.output != Endpoint::NONE && !sound.output.is_input());
            assert!(sound.rate != 0 && sound.channels != 0 && (1..=4).contains(&sound.width));
            assert!(most_bytes(&sound) > 0);
            sounds += 1;
        }
    }
    assert!(inputs > 50_000 && sounds > 10_000, "{inputs} {sounds}");
}

/// Many outputs, a long chain behind each, and many settings that lead there.
#[test]
fn a_huge_sound_circuit_does_not_keep_us_busy() {
    let mut text = interface(0, 0, 1, 1, 0).to_vec();
    (0..170).for_each(|i| text.extend([7, 0x24, 6, 10 + i, 11 + i, 0, 0]));
    (0..113).for_each(|_| text.extend([9, 0x24, 3, 250, 1, 3, 0, 163, 0]));
    for setting in 1..60 {
        text.extend(interface(1, setting, 1, 2, 0));
        text.extend([7, 0x24, 1, 1, 1, 1, 0]);
        text.extend([11, 0x24, 2, 1, 2, 2, 16, 1, 0x80, 0xbb, 0]);
        text.extend([7, 5, 1, 9, 196, 0, 1]);
    }
    text.truncate(4096);
    TAKEN.set(0);
    assert!(find_sound(&text, FULL_SPEED).is_some(), "it can still play");
    assert!(TAKEN.get() < 1_000_000, "{} descriptors", TAKEN.get());
}
