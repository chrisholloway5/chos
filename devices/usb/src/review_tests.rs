//! Attacks on the driver that an independent review thought of.

use super::*;

/// A write that the stick only half took must never be reported as done.
#[test]
fn a_write_that_was_not_taken_whole_is_reported() {
    for flaw in [Flaw::TakesHalf, Flaw::RefusesDataQuietly] {
        let (mut test, id) = with_stick(|_| {});
        test.usb.stick_unlock(id, b"SERIAL-1", 0, 300).unwrap();
        for count in [1, 7, 100] {
            set_flaw(&test, flaw, 1);
            test.usb.stick_write(id, 3, count).unwrap();
            let failed = Event::StickFailed { id, why: Trouble::BadBlock };
            assert_eq!(test.settle(), [failed], "{flaw:?} {count}");
        }
    }
}

/// After a failed write the caller may simply try again. What it put in the buffer
/// must still be there, and not the stick's explanation of what went wrong.
#[test]
fn a_write_can_be_tried_again_with_the_same_data() {
    let (mut test, id) = with_stick(|_| {});
    test.usb.stick_unlock(id, b"SERIAL-1", 0, 300).unwrap();
    for i in 0..128 {
        test.usb.stick_put(id, i, !i).unwrap();
    }
    test.world().gadgets[0].disk().error = 3;
    test.usb.stick_write(id, 8, 1).unwrap();
    assert_eq!(test.settle(), [Event::StickFailed { id, why: Trouble::BadBlock }]);
    test.world().gadgets[0].disk().error = 0;
    test.usb.stick_write(id, 8, 1).unwrap();
    assert_eq!(test.settle(), [Event::StickDone { id }]);
    let want: Vec<u8> = (0..128u32).flat_map(|i| (!i).to_le_bytes()).collect();
    assert_eq!(disk_bytes(&test)[8 * 512..9 * 512], want);
}

/// The card is changed, but the stick cannot say so clearly: its explanation gets
/// lost, or makes no sense. Then the new card must not be written either.
#[test]
fn a_failure_without_a_clear_reason_locks_the_stick() {
    for unclear in [0, 1, 2] {
        let (mut test, id) = with_stick(|_| {});
        test.world().pace = 20_000;
        test.usb.stick_unlock(id, b"SERIAL-1", 0, 300).unwrap();
        let new_card = vec![7; 100 * 512];
        {
            let mut world = test.world();
            let disk = world.gadgets[0].disk();
            disk.change_card(new_card.clone());
            disk.unclear = unclear;
        }
        test.usb.stick_write(id, 5, 1).unwrap();
        test.settle();
        assert_eq!(test.usb.stick_write(id, 5, 1), Err(Refusal::ReadOnly), "{unclear}");
        assert!(disk_bytes(&test) == new_card);
    }
}

/// Nobody offers sound for a while, for instance because a film is paused. After
/// that it must go on, and not count as a speaker that is stuck.
#[test]
fn a_pause_in_the_sound_does_not_lose_the_speaker() {
    for gadget in [old_speaker as fn() -> Gadget, new_speaker] {
        for frames in 1..60 {
            let mut test = Test::with(vec![(1, gadget())]);
            let id = only(&test.settle(), IS_SPEAKER);
            test.usb.speaker_start(id, 100).unwrap();
            for _ in 0..100 {
                test.poll();
            }
            let sound = vec![[1; 2]; frames];
            test.usb.speaker_write(id, &sound).unwrap();
            for _ in 0..10_000 {
                test.poll(); // at least 2.5 seconds
            }
            for _ in 0..100 {
                let _ = test.usb.speaker_write(id, &[[1; 2]; 500]);
                test.poll();
            }
            assert_eq!(test.events[..], [Event::SpeakerStarted { id }], "after {frames} frames");
        }
    }
}

/// The desktop may call us only once for each picture. All the events of a whole
/// 1/60 second then wait for us. That is no reason to reset the controller.
#[test]
fn slow_polling_is_not_mistaken_for_a_broken_controller() {
    let mut test = Test::with(vec![(1, new_speaker()), (2, new_speaker()), (3, keyboard(3))]);
    let events = test.settle();
    let speakers = ids(&events, IS_SPEAKER);
    let keys = only(&events, IS_INPUT);
    for &id in &speakers {
        test.usb.speaker_start(id, 100).unwrap();
    }
    for round in 0..4_000 {
        test.poll();
        for &id in &speakers {
            let _ = test.usb.speaker_write(id, &[[1; 2]; 2_000]);
        }
        for _ in 0..64 {
            Sim(test.world.clone()).now_us();
        }
        if round == 3_000 {
            test.events.clear();
            test.report(2, &KEY_A);
        }
    }
    let key = Event::Key { id: keys, key: 4, press: Press::Down };
    assert_eq!(test.events, [key]);
    assert_eq!(test.world().resets, 1);
}

/// The fastest USB 3 links have numbers of their own.
#[test]
fn every_speed_of_usb_3_is_accepted() {
    for speed in [5, 6, 7] {
        let mut test = Test::with(vec![(5, stick(speed, Disk::new(40, 512)))]);
        let id = only(&test.settle(), IS_STICK);
        assert!(read_all(&mut test, id, 40) == disk_bytes(&test));
    }
}

/// A bad cable that comes and goes all the time must not keep others waiting.
#[test]
fn a_flapping_device_does_not_keep_others_out() {
    for delay in (50..1_000).step_by(50) {
        let mut test = Test::with(vec![(1, keyboard(1))]);
        test.world().gadgets.push(keyboard(1));
        test.settle();
        let mut found = false;
        for round in 0..40_000 {
            if round % delay == 0 {
                test.world().unplug(1);
            } else if round % delay == 5 {
                test.world().plug(1, 0);
            }
            if round == 1_000 {
                test.world().plug(2, 1);
            }
            test.poll();
            let events = std::mem::take(&mut test.events);
            let devices = &test.usb.devices;
            found |= events.iter().any(|e| matches!(e, Event::Connected { .. }))
                && devices.iter().any(|d| d.port.number == 2 && d.announced);
        }
        assert!(found, "delay {delay}");
    }
}

/// Most hubs on sale are USB 3. Their sockets report themselves in another way.
#[test]
fn usb_3_hubs_work_in_a_row() {
    let mut gadgets: Vec<_> = (0..3).map(|_| hub(4, 4)).collect();
    gadgets.push(stick(4, Disk::new(100, 512)));
    gadgets.push(keyboard(4));
    let mut test = Test::new(gadgets);
    test.world().plug(5, 0);
    test.settle();
    for i in 1..3 {
        test.world().hub_plug(i - 1, i + 1, Some(i));
        only(&test.settle(), IS_HUB);
        // Each hub must know how many hubs are in front of it.
        let depth = [0x20, 12, i as u8, 0, 0, 0, 0, 0];
        assert!(test.world().gadgets[i].asked.contains(&depth));
    }
    for _ in 0..3 {
        test.world().hub_plug(2, 4, Some(3));
        let stick = only(&test.settle(), IS_STICK);
        let bytes = test.world().gadgets[3].disk().bytes.clone();
        assert!(read_all(&mut test, stick, 100) == bytes);
        test.world().hub_plug(2, 1, Some(4));
        let keys = only(&test.settle(), IS_INPUT);
        check_keyboard(&mut test, 4, keys);
        test.world().hub_plug(2, 4, None);
        assert_eq!(test.settle(), [Event::Disconnected { id: stick }]);
        test.world().hub_plug(2, 1, None);
        assert_eq!(test.settle(), [Event::Disconnected { id: keys }]);
    }
    // Everything a hub said has been marked as seen, or it would go on for ever.
    for i in 0..3 {
        let Kind::Hub { changed, .. } = &test.world().gadgets[i].kind else { panic!() };
        assert!(changed.iter().all(|&bits| bits == 0), "hub {i}: {changed:?}");
    }
    // All at once, and back again.
    test.world().unplug(5);
    assert_eq!(test.settle().len(), 3);
    test.world().plug(5, 0);
    assert_eq!(ids(&test.settle(), IS_HUB).len(), 3);
}

/// Big packets fill the whole buffer. Stopping then must not overwrite sound that
/// has not been played yet.
#[test]
fn stopping_a_fast_speaker_does_not_spoil_the_last_sound() {
    let mut gadget = new_speaker();
    let text = &mut gadget.configuration;
    let find = |text: &[u8], what: &[u8]| text.windows(what.len()).position(|w| w == what).unwrap();
    let at = find(text, &[8, 0x24, 0x0a, 9]);
    text[at + 5] = 1; // the clock cannot be set
    let at = find(text, &[16, 0x24, 1, 1]);
    text[at + 10] = 8; // channels
    let at = find(text, &[7, 5, 1, 5, 64, 0]);
    (text[at + 4], text[at + 5]) = (0, 4); // packets of 1,024 bytes
    let Kind::Speaker { feedback, rate, .. } = &mut gadget.kind else { panic!() };
    feedback.clear();
    *rate = 192_000;
    let mut test = Test::with(vec![(1, gadget)]);
    let id = only(&test.settle(), IS_SPEAKER);
    let info = test.usb.speaker(id).unwrap();
    assert_eq!((info.rate, info.channels, info.bits), (192_000, 8, 32));
    let frames: Vec<Frame> = (1..=30_000).map(|i| [i, -i]).collect();
    test.usb.speaker_start(id, 100).unwrap();
    while !test.events.contains(&Event::SpeakerStarted { id }) {
        test.poll();
    }
    // Stop right after the places that became free have been filled again. Every
    // place is then taken, by sound that has yet to be played.
    test.world().pace = 5;
    let (mut taken, mut round, mut more) = (0, 0, 0);
    while round < 1_000 || more == 0 {
        test.poll();
        more = test.usb.speaker_write(id, &frames[taken..]).unwrap();
        taken += more;
        round += 1;
    }
    assert!(taken < frames.len(), "the sound is too short for this test");
    test.usb.speaker_stop(id).unwrap();
    test.poll();
    test.world().pace = 250;
    assert!(test.settle().contains(&Event::SpeakerStopped { id }));
    let world = test.world();
    let Kind::Speaker { heard, .. } = &world.gadgets[0].kind else { panic!() };
    assert!(heard.len() >= taken * 32);
    for (i, frame) in heard.chunks(32).enumerate() {
        let want = if i < taken { (i as i32 + 1) << 16 } else { 0 };
        assert_eq!(frame[..8], [want.to_le_bytes(), (-want).to_le_bytes()].concat(), "{i}");
    }
}

/// Headphones must never get the full volume because their own control is missing
/// or does not say how far it goes.
#[test]
fn the_volume_also_works_without_a_control_for_it() {
    // It does not say how quiet it can be, how loud, or both, or cannot be set.
    const OLD: fn() -> Gadget = old_speaker;
    for (gadget, question) in [(OLD, 0x82), (OLD, 0x83), (new_speaker, 2), (OLD, 0)] {
        for (volume, want) in [(100, 1_000), (50, 500), (1, 7), (0, 0)] {
            let mut gadget = gadget();
            let wide = gadget.speed >= 3;
            match &mut gadget.kind {
                Kind::Speaker { fixed, .. } if question == 0 => *fixed = true,
                _ => gadget.stall_on.push(question),
            }
            let mut test = Test::with(vec![(1, gadget)]);
            let id = only(&test.settle(), IS_SPEAKER);
            test.usb.speaker_start(id, volume).unwrap();
            for _ in 0..200 {
                test.poll();
                let _ = test.usb.speaker_write(id, &[[1_000, -1_000]; 100]);
            }
            let mut world = test.world();
            let Kind::Speaker { heard, .. } = &mut world.gadgets[0].kind else { panic!() };
            let left = if wide { [heard[2], heard[3]] } else { [heard[0], heard[1]] };
            assert_eq!(i16::from_le_bytes(left), want, "volume {volume}");
        }
    }
}

/// After switching off, the controller must not touch the memory any more, at
/// whatever moment that was asked.
#[test]
fn switching_off_frees_the_memory_at_any_moment() {
    for moment in (0..3_000).step_by(7) {
        let mut test = Test::with(vec![(1, keyboard(1)), (3, stick(3, Disk::new(99, 512)))]);
        assert!(test.usb.memory_is_free(), "nothing has been given to it yet");
        for _ in 0..moment {
            test.poll();
        }
        assert!(moment == 0 || !test.usb.memory_is_free());
        test.report(0, &KEY_A);
        test.usb.shut_down();
        for _ in 0..40 {
            test.poll();
        }
        assert_eq!(test.status, Status::Stopped, "moment {moment}");
        assert!(test.usb.memory_is_free(), "moment {moment}");
        let (came, went) = test.events.iter().fold((0, 0), |(came, went), event| match event {
            Event::Connected { .. } => (came + 1, went),
            Event::Disconnected { .. } => (came, went + 1),
            _ => (came, went),
        });
        assert_eq!(came, went, "moment {moment}: {:?}", test.events);
        // Others may use the memory now, and a late key changes nothing.
        test.world().memory.fill(0xee);
        test.report(0, &NO_KEYS);
        let calls = test.world().calls;
        for _ in 0..20 {
            test.poll();
        }
        assert_eq!(test.world().calls, calls, "it still reaches for the hardware");
        assert!(test.world().memory.iter().all(|&byte| byte == 0xee), "moment {moment}");
        assert!(test.world().complaints.is_empty(), "{:?}", test.world().complaints);
    }
}

#[test]
fn a_controller_that_will_not_stop_does_not_free_the_memory() {
    let mut test = Test::with(vec![(1, keyboard(1))]);
    test.settle();
    test.world().never_stops = true;
    test.usb.shut_down();
    for _ in 0..5_000 {
        test.poll();
        assert!(!test.usb.memory_is_free());
    }
    assert_eq!(test.status, Status::Failed(Fault::NotStarting));
    // But one that is gone cannot touch anything.
    let mut test = Test::with(vec![(1, keyboard(1))]);
    test.settle();
    test.world().plugged_in = false;
    test.usb.shut_down();
    test.poll();
    assert_eq!(test.status, Status::Failed(Fault::Gone));
    assert!(test.usb.memory_is_free());
}

/// It happens with QEMU's own stick. The data is read once more, without a long wait.
#[test]
fn a_forgotten_status_costs_only_a_few_seconds() {
    let (mut test, id) = with_stick(|_| {});
    set_flaw(&test, Flaw::ForgetsStatus, 1);
    let start = test.world().time;
    test.usb.stick_read(id, 0, 100).unwrap();
    while test.events.is_empty() {
        test.poll();
    }
    assert!(test.world().time - start < 7_000_000);
    assert_eq!(test.settle(), [Event::StickDone { id }]);
    assert_eq!(test.world().gadgets[0].disk().resets, 1);
    assert!(read_all(&mut test, id, 300) == disk_bytes(&test));
}
