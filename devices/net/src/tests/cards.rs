//! The drivers alone, with pretend cards that work and that do not.

use super::pretend::{ADDRESS, KINDS, Kind, Pretend, Random, Trouble, settings};
use crate::card::{Card, FRAME, Fault, State};

/// More reads and writes than this in one call would be too much work.
const MOST_WORK: u64 = 20_000;

fn frame(random: &mut Random, length: usize) -> Vec<u8> {
    (0..length).map(|_| random.next() as u8).collect()
}

/// One round of what `network.rs` does: look after the card, then read everything.
fn round(card: &mut Card, bus: &mut Pretend) -> Vec<Vec<u8>> {
    let before = bus.operations;
    let mut frames = Vec::new();
    card.poll(bus);
    let mut room = [0; FRAME];
    for _ in 0..64 {
        let length = card.receive(bus, &mut room);
        assert!(length <= FRAME);
        if length == 0 {
            break;
        }
        frames.push(room[..length].to_vec());
    }
    card.flush(bus);
    // Copying 64 of the longest frames takes 24,256 reads by itself.
    assert!(bus.operations - before < MOST_WORK + 64 * 400, "too much work in one call");
    frames
}

fn started(kind: Kind) -> (Card, Pretend) {
    let mut bus = Pretend::new(kind);
    let mut card = bus.card();
    for _ in 0..20_000 {
        round(&mut card, &mut bus);
        if card.state() == State::Ready {
            return (card, bus);
        }
    }
    panic!("{kind:?} did not start: {:?}, {:?}", card.state(), bus.mistakes);
}

/// Keeps going until the card works or is given up, with an answer either way.
fn settle(card: &mut Card, bus: &mut Pretend) -> State {
    let start = bus.now;
    loop {
        if bus.inbox.is_empty() {
            bus.inbox.push_back(vec![3; 100]);
        }
        round(card, bus);
        if card.can_send(bus) {
            card.send(bus, &[7; 60]);
        }
        card.flush(bus);
        if let State::Failed(_) = card.state() {
            return card.state();
        }
        // Four tries, each with at most 3 seconds to start and 5 to send.
        assert!(bus.now - start < 60_000_000, "{:?} never settled", bus.trouble);
        bus.now += 500;
    }
}

#[test]
fn every_frame_arrives_whole_and_in_order() {
    for kind in KINDS {
        let (mut card, mut bus) = started(kind);
        assert_eq!(card.address(), ADDRESS);
        let mut random = Random(3);
        let mut sent = Vec::new();
        let (mut expected, mut received) = (Vec::new(), Vec::new());
        for i in 0..1000 {
            // The shortest, the longest, and everything between.
            let length = [14, FRAME, 14 + random.below(1501) as usize][i % 3];
            let one = frame(&mut random, length);
            assert!(card.can_send(&mut bus));
            card.send(&mut bus, &one);
            sent.push(one);
            for _ in 0..random.below(4) {
                let one = frame(&mut random, length);
                expected.push(one.clone());
                bus.inbox.push_back(one);
            }
            received.extend(round(&mut card, &mut bus));
        }
        received.extend(round(&mut card, &mut bus));
        assert!(bus.sent == sent, "{kind:?} changed a sent frame");
        assert!(received == expected, "{kind:?} changed a received frame");
        assert!(bus.mistakes.is_empty(), "{kind:?}: {:?}", bus.mistakes);
        assert_eq!(card.restarts(), 0);
    }
}

#[test]
fn a_full_card_says_so_and_a_flood_loses_nothing_it_has_room_for() {
    for kind in KINDS {
        let (mut card, mut bus) = started(kind);
        bus.trouble = Trouble::NeverSends;
        let mut count = 0;
        while card.can_send(&mut bus) {
            card.send(&mut bus, &[1; 100]);
            count += 1;
            assert!(count <= 128);
        }
        assert!(count >= 127, "only {count} fit");
        // Sending anyway must not overwrite anything.
        card.send(&mut bus, &[2; 100]);
        bus.trouble = Trouble::None;
        card.flush(&mut bus);
        round(&mut card, &mut bus);
        assert_eq!(bus.sent, vec![vec![1; 100]; count]);
        // Far more at once than the card has buffers.
        bus.inbox.extend((0..5000u32).map(|i| i.to_le_bytes().repeat(5)));
        let mut received = Vec::new();
        for _ in 0..200 {
            received.extend(round(&mut card, &mut bus));
        }
        assert_eq!(received.len(), 5000);
        assert!(received.iter().zip(0u32..).all(|(f, i)| f[..4] == i.to_le_bytes()));
        assert!(bus.mistakes.is_empty(), "{:?}", bus.mistakes);
    }
}

#[test]
fn useless_frames_are_skipped() {
    for kind in KINDS {
        let (mut card, mut bus) = started(kind);
        for length in [0, 1, 13, FRAME + 1, 1900] {
            bus.inbox.push_back(vec![9; length]);
        }
        bus.inbox.push_back(vec![5; 60]);
        assert_eq!(round(&mut card, &mut bus), [vec![5; 60]], "{kind:?}");
        assert_eq!(card.restarts(), 0);
    }
}

#[test]
fn virtio_may_finish_buffers_in_any_order() {
    let (mut card, mut bus) = started(Kind::Virtio);
    bus.trouble = Trouble::OtherOrder;
    let mut received = 0;
    for i in 0..500u32 {
        for j in 0..3 {
            card.send(&mut bus, &(i * 3 + j).to_le_bytes().repeat(5));
            bus.inbox.push_back((i * 3 + j).to_le_bytes().repeat(5));
        }
        received += round(&mut card, &mut bus).len();
    }
    received += round(&mut card, &mut bus).len();
    assert_eq!((bus.sent.len(), received, card.restarts()), (1500, 1500, 0));
    assert!(bus.sent.iter().zip(0u32..).all(|(f, i)| f[..4] == i.to_le_bytes()));
    assert!(bus.mistakes.is_empty(), "{:?}", bus.mistakes);
}

#[test]
fn every_kind_of_trouble_ends_in_a_clear_failure() {
    use Trouble::*;
    let both = [
        (Gone, Fault::Gone),
        (NeverResets, Fault::NoAnswer),
        (NeverSends, Fault::Stuck),
        (HugeFrame, Fault::Nonsense),
        (BadAddress, Fault::Nonsense),
    ];
    let virtio = [
        (WrongSlot, Fault::Nonsense),
        (OtherSlot, Fault::Nonsense),
        (SameSlotTwice, Fault::Nonsense),
        (CountJumps, Fault::Nonsense),
        (AsksForReset, Fault::Nonsense),
    ];
    for kind in KINDS {
        let only = if kind == Kind::Virtio { &virtio[..] } else { &[] };
        for (trouble, fault) in both.iter().chain(only) {
            let mut bus = Pretend::new(kind);
            bus.trouble = *trouble;
            let mut card = bus.card();
            let result = settle(&mut card, &mut bus);
            assert_eq!(result, State::Failed(*fault), "{kind:?} {trouble:?}");
            assert!(bus.mistakes.is_empty(), "{kind:?} {trouble:?}: {:?}", bus.mistakes);
            // A card that is gone is not tried again. The others get three more tries.
            let expected = if *trouble == Gone { 0 } else { 3 };
            assert_eq!(card.restarts(), expected, "{kind:?} {trouble:?}");
            // And then it stays silent.
            let before = bus.operations;
            assert!(!card.can_send(&mut bus));
            assert!(round(&mut card, &mut bus).is_empty());
            assert_eq!(bus.operations, before);
        }
    }
}

#[test]
fn a_card_works_again_once_the_trouble_is_over() {
    for kind in KINDS {
        let (mut card, mut bus) = started(kind);
        bus.trouble = Trouble::HugeFrame;
        bus.inbox.push_back(vec![3; 100]);
        round(&mut card, &mut bus);
        assert_eq!(card.last_fault(), Some(Fault::Nonsense));
        bus.trouble = Trouble::None;
        while card.state() != State::Ready {
            round(&mut card, &mut bus);
            assert!(bus.now < 60_000_000);
        }
        bus.inbox.push_back(vec![4; 100]);
        card.send(&mut bus, &[5; 100]);
        assert_eq!(round(&mut card, &mut bus), [vec![4; 100]]);
        assert_eq!(bus.sent, [vec![5; 100]]);
        assert_eq!(card.restarts(), 1);
    }
}

#[test]
fn a_card_that_is_slow_is_not_stuck() {
    for kind in KINDS {
        for slow in [1, 3] {
            let mut bus = Pretend::new(kind);
            // The computer has been on for an hour.
            bus.now = 3_600_000_000;
            bus.slow = slow;
            let mut card = bus.card();
            let start = bus.now;
            let mut sent = 0;
            // Always as many frames waiting as fit, for far longer than a stuck card gets.
            while bus.now - start < 20_000_000 {
                card.poll(&mut bus);
                let before = sent;
                while card.can_send(&mut bus) {
                    card.send(&mut bus, &[1; 100]);
                    sent += 1;
                    assert!(sent - before <= 128, "it is never full");
                }
                card.flush(&mut bus);
                assert_eq!(card.last_fault(), None, "{kind:?}, {slow}, after {sent} frames");
                bus.now += 1000;
            }
            assert!(bus.sent.len() > 5000 && bus.mistakes.is_empty(), "{:?}", bus.mistakes);
        }
    }
}

#[test]
fn without_a_cable_nothing_is_sent_and_nothing_is_wrong() {
    for kind in KINDS {
        let mut bus = Pretend::new(kind);
        bus.trouble = Trouble::NoCable;
        bus.tick = 1000;
        let mut card = bus.card();
        for _ in 0..20_000 {
            round(&mut card, &mut bus);
            assert!(!card.can_send(&mut bus));
        }
        assert_eq!((card.state(), card.restarts()), (State::NoCable, 0));
        bus.trouble = Trouble::None;
        for _ in 0..200 {
            round(&mut card, &mut bus);
        }
        assert_eq!(card.state(), State::Ready);
    }
}

#[test]
fn a_million_random_answers_do_no_harm() {
    let mut answers = 0;
    let (mut failed, mut restarted, mut passed) = (0, 0, 0);
    let mut seed = 0;
    while answers < 1_000_000 {
        for kind in KINDS {
            seed += 1;
            let mut random = Random(seed);
            let mut bus = Pretend::new(kind);
            bus.random = Random(seed << 32);
            // From all answers being random to only a few, which gets much further.
            bus.garbage = [1, 2, 10, 100, 1000, 5000][(seed / 3 % 6) as usize];
            bus.tick = 1 + random.below(2000);
            let mut card = bus.card();
            for _ in 0..300 {
                if random.below(3) == 0 {
                    let length = random.below(1600) as usize;
                    bus.inbox.push_back(frame(&mut random, length));
                }
                passed += round(&mut card, &mut bus).len();
                if card.can_send(&mut bus) {
                    let length = 14 + random.below(1501) as usize;
                    card.send(&mut bus, &frame(&mut random, length));
                }
            }
            assert!(bus.mistakes.is_empty(), "{kind:?}, seed {seed}: {:?}", bus.mistakes);
            assert!(card.restarts() <= 3 || bus.now > 60_000_000);
            failed += matches!(card.state(), State::Failed(_)) as u32;
            restarted += card.restarts();
            answers += bus.random_answers;
        }
    }
    println!("{answers} random answers, {failed} given up, {restarted} restarts, {passed} frames");
    // Otherwise the test never got past the start.
    assert!(failed > 100 && restarted > 100 && passed > 10_000);
}

#[test]
fn random_pci_settings_are_refused_or_harmless() {
    let mut random = Random(5);
    let mut accepted = 0;
    for i in 0..200_000 {
        let mut words = settings(Kind::Virtio);
        for _ in 0..1 + random.below(4) {
            words[1 + random.below(63) as usize] = match random.below(3) {
                0 => random.next() as u32,
                1 => u32::MAX,
                _ => random.below(0x100) as u32,
            };
        }
        let Some(mut card) = Card::recognise(&words) else { continue };
        accepted += 1;
        if i % 100 == 0 {
            // Wrong places end in registers that do not exist, which stops the driver.
            let mut bus = Pretend::new(Kind::Virtio);
            for _ in 0..100 {
                round(&mut card, &mut bus);
            }
        }
    }
    assert!(accepted > 10_000);
    assert!(Card::recognise(&[0; 64]).is_none());
    assert!(Card::recognise(&[u32::MAX; 64]).is_none());
}
