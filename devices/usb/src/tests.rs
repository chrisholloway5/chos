//! The whole driver against the pretend controller: first with devices that
//! behave, then with every kind of trouble.

use crate::pretend::*;
use crate::*;
use std::cell::{RefCell, RefMut};
use std::rc::Rc;

struct Test {
    world: Rc<RefCell<World>>,
    usb: Box<Usb<Sim>>,
    events: Vec<Event>,
    status: Status,
    most_calls: u64,
}

impl Test {
    fn new(gadgets: Vec<Gadget>) -> Test {
        let world = world(gadgets);
        let usb = Box::new(Usb::new(Sim(world.clone()), WINDOW_LEN));
        Test { world, usb, events: Vec::new(), status: Status::Starting, most_calls: 0 }
    }

    /// Plugs each device into a socket from the start: USB 3 ones from 5 on.
    fn with(gadgets: Vec<(usize, Gadget)>) -> Test {
        let (ports, gadgets): (Vec<_>, Vec<_>) = gadgets.into_iter().unzip();
        let test = Test::new(gadgets);
        for (i, port) in ports.into_iter().enumerate() {
            test.world().plug(port, i);
        }
        test
    }

    fn world(&self) -> RefMut<'_, World> {
        self.world.borrow_mut()
    }

    fn poll(&mut self) {
        let before = self.world().calls;
        self.status = self.usb.poll();
        let calls = self.world().calls - before;
        self.most_calls = self.most_calls.max(calls);
        assert!(calls < 100_000, "one poll reached for the hardware {calls} times");
        while let Some(event) = self.usb.next_event() {
            self.events.push(event);
        }
        assert_eq!(self.world().outside, 0, "a request outside the window or the memory");
    }

    /// Polls until nothing has happened for a while, and checks that the driver
    /// kept to the rules.
    fn settle(&mut self) -> Vec<Event> {
        let mut quiet = 0;
        let mut polls = 0;
        while quiet < 3_000 {
            let before = self.events.len();
            self.poll();
            quiet = if self.events.len() == before { quiet + 1 } else { 0 };
            polls += 1;
            assert!(polls < 300_000, "it never settles: {:?}", self.events);
        }
        let complaints = self.world().complaints.clone();
        assert!(complaints.is_empty(), "{complaints:#?}");
        std::mem::take(&mut self.events)
    }

    fn report(&mut self, gadget: usize, bytes: &[u8]) {
        self.world().gadgets[gadget].report(1, bytes);
        self.world().knock_all();
    }
}

fn ids(events: &[Event], wanted: u32) -> Vec<Id> {
    let pick = |event: &Event| match event {
        Event::Connected { id, kinds, .. } if *kinds == wanted => Some(*id),
        _ => None,
    };
    events.iter().filter_map(pick).collect()
}

fn only(events: &[Event], wanted: u32) -> Id {
    let ids = ids(events, wanted);
    assert_eq!(ids.len(), 1, "{events:?}");
    ids[0]
}

const KEY_A: [u8; 8] = [0, 0, 4, 0, 0, 0, 0, 0];
const NO_KEYS: [u8; 8] = [0; 8];

/// This keyboard still works.
fn check_keyboard(test: &mut Test, gadget: usize, id: Id) {
    test.report(gadget, &KEY_A);
    test.report(gadget, &NO_KEYS);
    let key = |down| Event::Key { id, key: 4, press: Press::of(down) };
    assert_eq!(test.settle(), [key(true), key(false)]);
}

// --- Set-up, hubs, keyboards and mice.

#[test]
fn devices_of_every_speed_start_and_work() {
    for (port, speed) in [(1, 1), (2, 2), (3, 3), (5, 4)] {
        let mut test = Test::with(vec![(port, keyboard(speed))]);
        let events = test.settle();
        assert_eq!(test.status, Status::Running);
        let id = only(&events, IS_INPUT);
        check_keyboard(&mut test, 0, id);
        assert_eq!(test.world().resets, 1);
    }
}

#[test]
fn the_size_of_control_packets_is_learned() {
    for packet in [8, 16, 32, 64] {
        let mut gadget = keyboard(1);
        gadget.device[7] = packet;
        let mut test = Test::with(vec![(1, gadget)]);
        only(&test.settle(), IS_INPUT);
    }
    for (speed, port, packet) in [(1, 1, 9), (1, 1, 0), (2, 1, 64), (3, 1, 8), (4, 5, 64)] {
        let mut gadget = keyboard(speed);
        gadget.device[7] = packet;
        let mut test = Test::with(vec![(port, gadget)]);
        for _ in 0..6_000 {
            test.poll();
        }
        let gave_up = Event::GaveUp { port: port as u8, route: 0, why: Trouble::BadDescription };
        assert_eq!(test.events, [gave_up]);
    }
}

#[test]
fn mouse_moves_and_buttons_arrive() {
    let mut test = Test::with(vec![(4, mouse(2))]);
    let id = only(&test.settle(), IS_INPUT);
    test.report(0, &[1, 5, 0xfe]);
    test.report(0, &[3, 0, 0]);
    test.report(0, &[0, 0x81, 0x7f]);
    let mut events = test.settle();
    let button = |button, down| Event::Button { id, button, press: Press::of(down) };
    let moves = [Event::Move { id, x: 5, y: -2 }, Event::Move { id, x: -127, y: 127 }];
    events.retain(|event| !moves.contains(event));
    assert_eq!(events, [button(1, true), button(2, true), button(1, false), button(2, false)]);
}

#[test]
fn keys_come_up_when_the_keyboard_is_pulled_out() {
    let mut test = Test::with(vec![(1, keyboard(1)), (2, keyboard(1))]);
    let events = test.settle();
    let [first, second] = ids(&events, IS_INPUT)[..] else { panic!("{events:?}") };
    test.report(0, &[2, 0, 4, 5, 0, 0, 0, 0]);
    assert_eq!(test.settle().len(), 3);
    test.world().unplug(1);
    let mut events = test.settle();
    assert_eq!(events.pop(), Some(Event::Disconnected { id: first }));
    assert_eq!(events.len(), 3);
    for key in [4, 5, 0xe1] {
        assert!(events.contains(&Event::Key { id: first, key, press: Press::Up }), "{events:?}");
    }
    check_keyboard(&mut test, 1, second);
    // The same one again is a new device.
    test.world().plug(1, 0);
    let third = only(&test.settle(), IS_INPUT);
    assert!(third != first && third != second);
    check_keyboard(&mut test, 0, third);
}

#[test]
fn lights_are_set_on_every_keyboard_also_later() {
    let mut test = Test::with(vec![(1, keyboard(1)), (2, mouse(1))]);
    test.settle();
    test.world().gadgets[0].kind.lights().clear();
    test.usb.set_lights(CAPS_LOCK);
    test.settle();
    test.usb.set_lights(NUM_LOCK | SCROLL_LOCK);
    test.settle();
    assert_eq!(*test.world().gadgets[0].kind.lights(), [[2], [5]]);
    test.world().unplug(1);
    test.settle();
    test.world().plug(1, 0);
    test.settle();
    assert_eq!(test.world().gadgets[0].kind.lights().last(), Some(&vec![5]));
    assert!(test.world().gadgets[1].kind.lights().is_empty());
}

/// Five hubs in a row is the most that USB allows.
#[test]
fn five_hubs_in_a_row_work_and_six_are_refused() {
    let mut gadgets: Vec<_> = (0..6).map(|_| hub(1, 4)).collect();
    gadgets[0] = hub(3, 4); // fast, so it has to translate for the others
    gadgets.push(keyboard(2));
    gadgets.push(mouse(1));
    let mut test = Test::new(gadgets);
    test.world().plug(1, 0);
    test.settle();
    for i in 1..5 {
        test.world().hub_plug(i - 1, i % 4 + 1, Some(i));
        only(&test.settle(), IS_HUB);
    }
    test.world().hub_plug(4, 1, Some(6));
    let keys = only(&test.settle(), IS_INPUT);
    test.world().hub_plug(4, 3, Some(7));
    let mouse = only(&test.settle(), IS_INPUT);
    check_keyboard(&mut test, 6, keys);

    // Nothing behind a sixth hub can be reached: the route has room for five.
    test.world().hub_plug(4, 2, Some(5));
    only(&test.settle(), IS_HUB);
    test.world().gadgets.push(keyboard(1));
    test.world().hub_plug(5, 1, Some(8));
    let events = test.settle();
    let route = 0x2_1432; // sockets 2, 3, 4, 1 and 2
    assert_eq!(events, [Event::GaveUp { port: 1, route, why: Trouble::TooManyHubs }]);
    check_keyboard(&mut test, 6, keys);

    // Pull out the second hub: everything behind it goes, and nothing else.
    test.world().hub_plug(0, 2, None);
    let events = test.settle();
    assert_eq!(events.len(), 7, "{events:?}");
    assert!(events.contains(&Event::Disconnected { id: mouse }));
    test.world().hub_plug(4, 2, None);
    test.world().hub_plug(0, 2, Some(1));
    let events = test.settle();
    assert_eq!((ids(&events, IS_HUB).len(), ids(&events, IS_INPUT).len()), (4, 2));
}

#[test]
fn a_device_we_have_no_driver_for_is_still_reported() {
    let configuration = configuration(&[&interface(0, 0, 0xff, 0, 0)]);
    let gadget = Gadget::new(3, 0, configuration, Kind::Plain);
    let mut test = Test::with(vec![(1, gadget)]);
    let events = test.settle();
    assert!(
        matches!(events[..], [Event::Connected { kinds: 0, vendor: 0x1234, product: 0x5678, .. }]),
        "{events:?}"
    );
}

/// There is room for 32 devices. One more is refused, and the others still work.
#[test]
fn the_last_device_that_does_not_fit_is_refused() {
    let mut gadgets: Vec<_> = (0..4).map(|_| hub(3, 9)).collect();
    gadgets.extend(
        (0..29).map(|_| {
            Gadget::new(1, 0, configuration(&[&interface(0, 0, 0xff, 0, 0)]), Kind::Plain)
        }),
    );
    let mut test = Test::new(gadgets);
    for i in 0..4 {
        test.world().plug(i + 1, i);
        test.settle();
    }
    for i in 0..28 {
        test.world().hub_plug(i / 8, i % 8 + 1, Some(4 + i));
        assert_eq!(ids(&test.settle(), 0).len(), 1, "device {i}");
    }
    test.world().hub_plug(0, 9, Some(32));
    let events = test.settle();
    assert_eq!(events, [Event::GaveUp { port: 1, route: 9, why: Trouble::NoRoom }]);
    // With room again, and plugged in again, it works.
    test.world().unplug(4);
    test.world().hub_plug(0, 9, None);
    test.settle();
    test.world().hub_plug(0, 9, Some(32));
    assert_eq!(ids(&test.settle(), 0).len(), 1);
}

// --- Sticks.

fn read_all(test: &mut Test, id: Id, blocks: u32) -> Vec<u8> {
    let len = test.usb.stick(id).unwrap().block_len;
    let mut bytes = Vec::new();
    let mut at = 0;
    while at < blocks {
        let count = (blocks - at).min(STICK_BUFFER / len);
        test.usb.stick_read(id, at as u64, count).unwrap();
        assert_eq!(test.usb.stick_get(id, 0), Err(Refusal::Busy));
        assert_eq!(test.settle(), [Event::StickDone { id }]);
        for word in 0..count * len / 4 {
            bytes.extend(test.usb.stick_get(id, word).unwrap().to_le_bytes());
        }
        assert_eq!(test.usb.stick_get(id, count * len / 4), Err(Refusal::BadRange));
        at += count;
    }
    bytes
}

/// Starts a stick with 300 blocks of 512 bytes.
fn with_stick(change: impl Fn(&mut Gadget)) -> (Test, Id) {
    let mut gadget = stick(3, Disk::new(300, 512));
    change(&mut gadget);
    let mut test = Test::with(vec![(1, gadget)]);
    let events = test.settle();
    let id = only(&events, IS_STICK);
    assert_eq!(events.last(), Some(&Event::StickReady { id }));
    (test, id)
}

fn disk_bytes(test: &Test) -> Vec<u8> {
    test.world().gadgets[0].disk().bytes.clone()
}

fn set_flaw(test: &Test, flaw: Flaw, left: u32) {
    let mut world = test.world();
    let disk = world.gadgets[0].disk();
    (disk.flaw, disk.flaw_left) = (flaw, left);
}

#[test]
fn sticks_are_read_correctly() {
    for (speed, port, block_len, repeat) in
        [(1, 1, 512, false), (3, 1, 4096, true), (4, 5, 512, true), (4, 6, 2048, false)]
    {
        let mut test = Test::with(vec![(port, stick(speed, Disk::new(200, block_len)))]);
        test.world().repeat_short = repeat;
        let id = only(&test.settle(), IS_STICK);
        let info = test.usb.stick(id).unwrap();
        assert_eq!((info.blocks, info.block_len), (200, block_len as u32));
        assert_eq!(&info.serial[..info.serial_len], b"SERIAL-1");
        assert!(read_all(&mut test, id, 200) == disk_bytes(&test));
    }
}

#[test]
fn a_stick_is_only_written_where_it_was_unlocked() {
    let (mut test, id) = with_stick(|_| {});
    let before = disk_bytes(&test);
    let fill = |test: &mut Test| (0..1024).for_each(|i| test.usb.stick_put(id, i, i).unwrap());
    fill(&mut test);
    assert_eq!(test.usb.stick_write(id, 10, 1), Err(Refusal::ReadOnly));
    for wrong in [&b""[..], b"SERIAL", b"SERIAL-2", b"SERIAL-11", b"serial-1"] {
        assert_eq!(test.usb.stick_unlock(id, wrong, 0, 300), Err(Refusal::WrongSerial));
    }
    for (first, blocks) in [(0, 0), (0, 301), (300, 1), (u64::MAX, 2), (2, u64::MAX)] {
        assert_eq!(test.usb.stick_unlock(id, b"SERIAL-1", first, blocks), Err(Refusal::BadRange));
        assert!(test.usb.stick_write(id, 0, 1).is_err());
    }
    test.usb.stick_unlock(id, b"SERIAL-1", 10, 8).unwrap();
    for (first, count) in [(9, 1), (9, 2), (17, 2), (18, 1), (0, 100)] {
        assert_eq!(test.usb.stick_write(id, first, count), Err(Refusal::ReadOnly));
    }
    test.usb.stick_write(id, 10, 8).unwrap();
    assert_eq!(test.settle(), [Event::StickDone { id }]);
    test.usb.stick_flush(id).unwrap();
    assert_eq!(test.settle(), [Event::StickDone { id }]);
    assert!(test.world().gadgets[0].disk().commands.contains(&0x35));
    let mut want = before;
    for word in 0..1024u32 {
        want[5120 + word as usize * 4..][..4].copy_from_slice(&word.to_le_bytes());
    }
    assert!(disk_bytes(&test) == want);

    // Locked while a write is already waiting: nothing is written.
    test.usb.stick_put(id, 0, 77).unwrap();
    test.usb.stick_write(id, 10, 8).unwrap();
    test.usb.stick_lock(id);
    let failed = Event::StickFailed { id, why: Trouble::WriteProtected };
    assert_eq!(test.settle(), [failed]);

    // A wrong request locks an open stick, and so does pulling it out.
    test.usb.stick_unlock(id, b"SERIAL-1", 0, 300).unwrap();
    assert!(test.usb.stick_unlock(id, b"OTHER", 0, 300).is_err());
    assert_eq!(test.usb.stick_write(id, 10, 1), Err(Refusal::ReadOnly));
    test.usb.stick_unlock(id, b"SERIAL-1", 0, 300).unwrap();
    test.world().unplug(1);
    test.settle();
    test.world().plug(1, 0);
    let new = only(&test.settle(), IS_STICK);
    assert_eq!(test.usb.stick_write(id, 10, 1), Err(Refusal::NotThere));
    assert_eq!(test.usb.stick_write(new, 10, 1), Err(Refusal::ReadOnly));
    assert!(disk_bytes(&test) == want);
}

#[test]
fn a_stick_without_a_certain_serial_number_stays_locked() {
    let long = "7".repeat(65);
    for serial in ["", "\u{7f}99", "line\nbreak", &long] {
        let serial: &'static str = Box::leak(serial.to_string().into_boxed_str());
        let (mut test, id) = with_stick(|gadget| gadget.serial = serial);
        assert_eq!(test.usb.stick(id).unwrap().serial_len, 0);
        for name in [serial.as_bytes(), b"", &[0; 8]] {
            assert_eq!(test.usb.stick_unlock(id, name, 0, 1), Err(Refusal::WrongSerial));
        }
    }
}

#[test]
fn another_card_in_the_reader_locks_it_again() {
    let (mut test, id) = with_stick(|_| {});
    test.usb.stick_unlock(id, b"SERIAL-1", 0, 300).unwrap();
    let new_card = vec![7; 100 * 512];
    test.world().gadgets[0].disk().change_card(new_card.clone());
    test.usb.stick_write(id, 5, 1).unwrap();
    let failed = Event::StickFailed { id, why: Trouble::NotReady };
    assert_eq!(test.settle(), [failed, Event::StickReady { id }]);
    assert_eq!(test.usb.stick(id).unwrap().blocks, 100);
    assert_eq!(test.usb.stick_write(id, 5, 1), Err(Refusal::ReadOnly));
    assert!(disk_bytes(&test) == new_card);

    // Taken out, and put back much later.
    test.world().gadgets[0].disk().card = false;
    test.usb.stick_read(id, 0, 1).unwrap();
    assert_eq!(test.settle(), [failed]);
    assert_eq!(test.usb.stick_read(id, 0, 1), Err(Refusal::NotReady));
    test.world().gadgets[0].disk().card = true;
    assert_eq!(test.settle(), [Event::StickReady { id }]);
}

#[test]
fn errors_from_a_stick_are_passed_on() {
    for (key, why) in [(3, Trouble::BadBlock), (7, Trouble::WriteProtected), (5, Trouble::Refused)]
    {
        let (mut test, id) = with_stick(|_| {});
        test.usb.stick_unlock(id, b"SERIAL-1", 0, 300).unwrap();
        for write in [false, true] {
            test.world().gadgets[0].disk().error = key;
            if write {
                test.usb.stick_write(id, 0, 9).unwrap();
            } else {
                test.usb.stick_read(id, 0, 9).unwrap();
            }
            assert_eq!(test.settle(), [Event::StickFailed { id, why }], "write: {write}");
            assert_eq!(test.usb.stick_get(id, 0), Err(Refusal::BadRange));
            test.world().gadgets[0].disk().error = 0;
            assert!(read_all(&mut test, id, 300) == disk_bytes(&test));
        }
        assert_eq!(test.world().gadgets[0].disk().resets, 0);
    }
}

/// Each flaw once: the driver resets the stick and the data is still right. Then
/// for ever: it gives up and says so, and never passes off wrong data as right.
#[test]
fn a_stick_that_breaks_the_rules_is_reset_then_given_up() {
    let flaws = [
        Flaw::StallsStatusOnce,
        Flaw::WrongTag,
        Flaw::WrongMark,
        Flaw::ImpossibleResidue,
        Flaw::PhaseError,
        Flaw::Silent,
        Flaw::Vanishes,
    ];
    for flaw in flaws {
        let (mut test, id) = with_stick(|_| {});
        test.world().pace = 20_000; // the time limit is 30 seconds
        set_flaw(&test, flaw, 1);
        assert!(read_all(&mut test, id, 300) == disk_bytes(&test), "{flaw:?}");
        let resets = test.world().gadgets[0].disk().resets;
        assert_eq!(resets, (flaw != Flaw::StallsStatusOnce) as u32, "{flaw:?}");
        if flaw == Flaw::StallsStatusOnce {
            continue;
        }

        set_flaw(&test, flaw, u32::MAX);
        test.usb.stick_read(id, 0, 20).unwrap();
        for _ in 0..40_000 {
            test.poll();
        }
        let events = std::mem::take(&mut test.events);
        let failed = Event::StickFailed { id, why: Trouble::NotAnswering };
        assert_eq!(events[..2], [failed, Event::Disconnected { id }], "{flaw:?}");
        let gave_up = Event::GaveUp { port: 1, route: 0, why: Trouble::NotAnswering };
        assert!(events[events.len() - 2..].contains(&gave_up), "{flaw:?}");
        assert_eq!(test.status, Status::Running);
        // Put right and plugged in again, it works.
        set_flaw(&test, Flaw::None, 0);
        test.world().unplug(1);
        test.settle();
        test.world().plug(1, 0);
        let id = only(&test.settle(), IS_STICK);
        assert!(read_all(&mut test, id, 300) == disk_bytes(&test));
    }
}

#[test]
fn missing_data_is_noticed_even_if_the_stick_hides_it() {
    let (mut test, id) = with_stick(|_| {});
    set_flaw(&test, Flaw::HidesShortData, 9);
    for count in [1, 7, 100] {
        test.usb.stick_read(id, 3, count).unwrap();
        assert_eq!(test.settle(), [Event::StickFailed { id, why: Trouble::BadBlock }]);
        assert_eq!(test.usb.stick_get(id, 0), Err(Refusal::BadRange));
    }
}

#[test]
fn strange_sizes_of_sticks_are_refused() {
    for (blocks, block_len) in [(10, 1), (10, 100), (10, 8192), (1, 520)] {
        let mut test = Test::with(vec![(1, stick(3, Disk::new(blocks, block_len)))]);
        let events = test.settle();
        let id = only(&events, IS_STICK);
        let failed = Event::StickFailed { id, why: Trouble::BadDescription };
        assert_eq!(*events.last().unwrap(), failed);
        assert_eq!(test.usb.stick_read(id, 0, 1), Err(Refusal::NotReady));
    }
}

// --- Speakers.

/// Plays this many frames, each with its own number, and gives what arrived.
fn play(test: &mut Test, id: Id, frames: i16) -> Vec<u8> {
    let frames: Vec<Frame> = (1..=frames).map(|i| [i, -i]).collect();
    test.usb.speaker_start(id, 80).unwrap();
    assert_eq!(test.usb.speaker_write(id, &frames), Err(Refusal::NotReady));
    let mut at = 0;
    let mut polls = 0;
    while at < frames.len() {
        test.poll();
        if let Ok(count) = test.usb.speaker_write(id, &frames[at..]) {
            at += count;
        }
        polls += 1;
        assert!(polls < 100_000, "it does not play");
    }
    test.usb.speaker_stop(id).unwrap();
    let events = test.settle();
    assert_eq!(events, [Event::SpeakerStarted { id }, Event::SpeakerStopped { id }]);
    let Kind::Speaker { heard, setting, muted, .. } = &mut test.world().gadgets[0].kind else {
        panic!()
    };
    assert_eq!(*setting, 0);
    assert!(muted.contains(&false), "still muted");
    std::mem::take(heard)
}

#[test]
fn an_old_speaker_gets_every_sample_in_order() {
    let mut test = Test::with(vec![(1, old_speaker())]);
    let id = only(&test.settle(), IS_SPEAKER);
    let info = test.usb.speaker(id).unwrap();
    assert_eq!((info.rate, info.channels, info.bits), (48_000, 2, 16));
    for _ in 0..2 {
        let heard = play(&mut test, id, 10_000);
        assert!(heard.len() >= 40_000 && heard.len() < 40_000 + 2 * 192, "{}", heard.len());
        for (i, frame) in heard.chunks(4).enumerate() {
            let want = if i < 10_000 { i as i16 + 1 } else { 0 };
            assert_eq!(frame, [want.to_le_bytes(), (-want).to_le_bytes()].concat(), "{i}");
        }
        assert_eq!(test.usb.speaker(id).unwrap().lost, 0);
    }
    let Kind::Speaker { rate, .. } = &test.world().gadgets[0].kind else { panic!() };
    assert_eq!(*rate, 48_000);
}

/// It has 24 bits, its own clock, and says how fast that clock runs.
#[test]
fn a_new_speaker_is_played_at_its_own_speed() {
    for (feedback, low, high) in [
        (vec![0, 0, 6, 0], 6.0, 6.0),      // exactly the normal rate
        (vec![0, 0x10, 6, 0], 6.04, 6.07), // one percent faster
        (vec![0, 0, 60, 0], 6.0, 6.0),     // nonsense, so ignored
        (vec![], 6.0, 6.0),
    ] {
        let mut gadget = new_speaker();
        let Kind::Speaker { feedback: ours, .. } = &mut gadget.kind else { panic!() };
        *ours = feedback.clone();
        let mut test = Test::with(vec![(2, gadget)]);
        test.world().pace = 125;
        let id = only(&test.settle(), IS_SPEAKER);
        let info = test.usb.speaker(id).unwrap();
        assert_eq!((info.rate, info.channels), (48_000, 2));
        let heard = play(&mut test, id, 20_000);
        for (i, frame) in heard.chunks(8).enumerate() {
            let want = if i < 20_000 { (i as i32 + 1) << 16 } else { 0 };
            assert_eq!(frame, [want.to_le_bytes(), (-want).to_le_bytes()].concat(), "{i}");
        }
        let each = 20_000.0 / test.world().sound_packets as f64;
        assert!(each >= low * 0.995 && each <= high * 1.005, "{feedback:?}: {each}");
    }
}

#[test]
fn pulling_out_a_speaker_while_it_plays_does_no_harm() {
    let mut test = Test::with(vec![(1, old_speaker()), (2, keyboard(1))]);
    let events = test.settle();
    let (id, keys) = (only(&events, IS_SPEAKER), only(&events, IS_INPUT));
    test.usb.speaker_start(id, 100).unwrap();
    for _ in 0..200 {
        test.poll();
        let _ = test.usb.speaker_write(id, &[[9; 2]; 500]);
    }
    test.world().unplug(1);
    let events = test.settle();
    assert_eq!(events, [Event::SpeakerStarted { id }, Event::Disconnected { id }]);
    assert_eq!(test.usb.speaker_write(id, &[[0; 2]]), Err(Refusal::NotThere));
    check_keyboard(&mut test, 1, keys);
}

// --- Devices that misbehave.

#[test]
fn a_device_that_never_answers_is_given_up_and_others_work() {
    // 5 is giving it an address, 6 its description, 9 switching it on.
    for what in [5, 6, 9] {
        let mut bad = keyboard(1);
        bad.deaf_to.push(what);
        let mut test = Test::with(vec![(1, bad), (2, keyboard(1))]);
        test.world().pace = 5_000;
        for _ in 0..20_000 {
            test.poll();
        }
        let events = std::mem::take(&mut test.events);
        let gave_up = Event::GaveUp { port: 1, route: 0, why: Trouble::NotAnswering };
        assert!(events.contains(&gave_up), "{what}: {events:?}");
        let id = only(&events, IS_INPUT);
        check_keyboard(&mut test, 1, id);
        assert_eq!(test.world().resets, 1, "the controller itself is fine");
    }
}

/// A request to a device that was just pulled out may never get an answer. We
/// must not wait for it as long as for a slow device.
#[test]
fn pulling_out_a_silent_device_is_noticed_at_once() {
    let mut test = Test::new(vec![hub(1, 4), hub(1, 4), keyboard(1)]);
    test.world().plug(1, 0);
    test.world().hub_plug(0, 1, Some(1));
    test.world().hub_plug(1, 1, Some(2));
    let id = only(&test.settle(), IS_INPUT);
    test.world().gadgets[2].deaf_to.push(9);
    test.usb.set_lights(CAPS_LOCK);
    for _ in 0..10 {
        test.poll();
    }
    test.world().hub_plug(0, 1, None);
    let start = test.world().time;
    while !test.events.contains(&Event::Disconnected { id }) {
        test.poll();
        assert!(test.world().time < start + 500_000, "{:?}", test.events);
    }
}

#[test]
fn refused_requests_that_do_not_matter_are_passed_over() {
    let mut gadget = keyboard(1);
    gadget.stall_on = vec![0x0a, 0x0b]; // no repeat rate, no protocol
    let mut test = Test::with(vec![(1, gadget)]);
    let id = only(&test.settle(), IS_INPUT);
    check_keyboard(&mut test, 0, id);
}

#[test]
fn a_broken_description_of_reports_falls_back_to_the_simple_one() {
    for layout in [&[0xc0][..], &[0x05], &[0x81, 0x02], &[0xff; 50], &[0xa1, 0x01]] {
        let mut gadget = keyboard(1);
        gadget.layouts[0].1 = layout.to_vec();
        let mut test = Test::with(vec![(1, gadget)]);
        let id = only(&test.settle(), IS_INPUT);
        check_keyboard(&mut test, 0, id);
        let asked = test.world().gadgets[0].asked.clone();
        assert!(asked.contains(&[0x21, 0x0b, 0, 0, 0, 0, 0, 0]), "not put in simple mode");
    }
}

// --- Controllers that misbehave.

#[test]
fn a_controller_that_breaks_down_is_reset_and_everything_returns() {
    let mut test = Test::with(vec![(1, keyboard(1)), (5, stick(4, Disk::new(50, 512)))]);
    test.settle();
    test.report(0, &KEY_A);
    test.settle();
    test.world().break_down();
    let events = test.settle();
    assert_eq!(events[0], Event::Restarting { why: Fault::Broken });
    assert!(matches!(events[1], Event::Key { key: 4, press: Press::Up, .. }), "{events:?}");
    let id = only(&events, IS_INPUT);
    check_keyboard(&mut test, 0, id);
    let stick = only(&events, IS_STICK);
    assert!(read_all(&mut test, stick, 50) == test.world().gadgets[1].disk().bytes);
    assert_eq!(test.world().resets, 2);
}

#[test]
fn a_controller_that_keeps_failing_is_switched_off() {
    let mut test = Test::with(vec![(1, keyboard(1))]);
    test.settle();
    for _ in 0..40 {
        test.world().break_down();
        for _ in 0..200 {
            test.poll();
        }
    }
    assert_eq!(test.status, Status::Failed(Fault::Broken));
    assert_eq!(test.world().resets, 1 + MAX_RESTARTS);
    test.settle();
    let calls = test.world().calls;
    test.settle();
    assert_eq!(test.world().calls, calls, "it still reaches for the hardware");
}

/// A fault now and then is no reason to give up.
#[test]
fn old_faults_are_forgotten() {
    let mut test = Test::with(vec![(1, keyboard(1))]);
    test.world().pace = 25_000; // so each round takes 75 seconds
    for _ in 0..20 {
        test.settle();
        test.world().break_down();
    }
    let id = only(&test.settle(), IS_INPUT);
    assert_eq!(test.status, Status::Running);
    check_keyboard(&mut test, 0, id);
}

#[test]
fn controllers_that_cannot_start_fail_clearly() {
    let fail = |change: &dyn Fn(&mut World), window| {
        let world = world(Vec::new());
        change(&mut world.borrow_mut());
        world.borrow_mut().pace = 5_000;
        let mut usb = Box::new(Usb::new(Sim(world.clone()), window));
        for _ in 0..20_000 {
            if let Status::Failed(why) = usb.poll() {
                assert_eq!(world.borrow().outside, 0);
                return why;
            }
            while usb.next_event().is_some() {}
        }
        panic!("it neither starts nor fails")
    };
    assert_eq!(fail(&|w| w.never_resets = true, WINDOW_LEN), Fault::NotStarting);
    assert_eq!(fail(&|w| w.plugged_in = false, WINDOW_LEN), Fault::Gone);
    let short = |w: &mut World| w.memory.truncate(MEMORY_MIN as usize);
    assert_eq!(fail(&short, WINDOW_LEN), Fault::NotEnoughMemory);
    for window in [0, 4, 0x20, 0x100, 0x480, 0x1000, 0x1800] {
        assert_eq!(fail(&|_| {}, window), Fault::BadRegisters, "{window:#x}");
    }
}

#[test]
fn a_controller_that_disappears_does_no_harm() {
    let mut test = Test::with(vec![(1, keyboard(1))]);
    test.settle();
    test.report(0, &KEY_A);
    test.settle();
    test.world().plugged_in = false;
    let events = test.settle();
    assert_eq!(test.status, Status::Failed(Fault::Gone));
    assert!(
        matches!(events[..], [Event::Key { press: Press::Up, .. }, Event::Disconnected { .. }]),
        "{events:?}"
    );
}

/// A device that makes the controller hang. The controller is reset, the device
/// is found out, and the others work in the end.
#[test]
fn a_device_that_hangs_the_controller_is_left_out() {
    let mut test = Test::with(vec![(2, keyboard(1)), (1, keyboard(1))]);
    test.world().pace = 5_000;
    let mut events = Vec::new();
    for _ in 0..60_000 {
        // The controller ignores the command for an address, but only for this one.
        let busy = test.usb.job_root() == Some(1);
        test.world().deaf_to = busy.then_some(11);
        test.poll();
        events.append(&mut test.events);
    }
    let gave_up = Event::GaveUp { port: 1, route: 0, why: Trouble::NotAnswering };
    assert_eq!(events.iter().filter(|&e| *e == gave_up).count(), 1, "{events:?}");
    assert_eq!(test.status, Status::Running);
    let id = *ids(&events, IS_INPUT).last().unwrap();
    check_keyboard(&mut test, 0, id);
}

/// If nobody takes the events, the driver waits, and nothing is lost.
#[test]
fn events_nobody_takes_are_not_lost() {
    let mut test = Test::with(vec![(1, keyboard(1))]);
    let id = only(&test.settle(), IS_INPUT);
    for _ in 0..1_000 {
        test.world().gadgets[0].report(1, &KEY_A);
        test.world().gadgets[0].report(1, &NO_KEYS);
    }
    test.world().knock_all();
    for _ in 0..10_000 {
        test.usb.poll();
    }
    let events = test.settle();
    assert_eq!(events.len(), 2_000);
    for (i, event) in events.iter().enumerate() {
        assert_eq!(*event, Event::Key { id, key: 4, press: Press::of(i % 2 == 0) });
    }
}

// --- Random trouble.

/// One of everything, with every kind of random trouble, then peace. Whatever
/// happened, the driver must either work again or have switched off and said so.
/// Gives the number of wrong answers, and how often it switched off.
fn storm(seed: u64, [registers, values, events]: [u32; 3]) -> (u64, u64) {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut gadgets = vec![
        hub(1 + 2 * (seed % 2) as u8, 4),
        keyboard(1),
        stick(3, Disk::new(100, 512)),
        old_speaker(),
        stick(4, Disk::new(100, 4096)),
        mouse(2),
        new_speaker(),
        hub(1, 7),
        keyboard(4),
    ];
    // What devices say about themselves is wrong too.
    for gadget in &mut gadgets[1..8] {
        for _ in 0..random.below(3) {
            let part = match random.below(3) {
                0 => &mut gadget.device,
                1 => &mut gadget.configuration,
                _ => match gadget.layouts.first_mut() {
                    Some((_, layout)) => layout,
                    None => &mut gadget.configuration,
                },
            };
            let i = random.below(part.len() as u32) as usize;
            part[i] = random.nasty(part[i] as u32) as u8;
        }
    }
    let mut test = Test::new(gadgets);
    const PLACES: [(usize, usize); 5] = [(1, 0), (2, 2), (3, 3), (5, 4), (4, 6)];
    for (port, gadget) in PLACES {
        test.world().plug(port, gadget);
    }
    for (socket, gadget) in [(1, 1), (2, 5), (4, 7)] {
        test.world().hub_plug(0, socket, Some(gadget));
    }
    let chaos = Random(seed << 8 | 1);
    test.world().chaos = Some(Chaos { random: chaos, values, registers, events, changed: 0 });

    // In every second storm nobody unlocks a stick, so nothing may be written.
    let locked = seed.is_multiple_of(2);
    let before = [2, 4].map(|i| test.world().gadgets[i].disk().bytes.clone());

    let mut switched_off = 0;
    let mut known = Vec::new();
    for round in 0..2_500 {
        test.world().pace = if random.below(50) == 0 { 2_000_000 } else { 500 };
        test.poll();
        if let Status::Failed(_) = test.status
            && random.below(20) == 0
        {
            *test.usb = Usb::new(Sim(test.world.clone()), WINDOW_LEN);
            switched_off += 1;
        }
        for event in std::mem::take(&mut test.events) {
            if let Event::Connected { id, .. } = event {
                known.push(id);
            }
        }
        let device = random.below(8) as usize;
        let keys = [0; 8].map(|_| random.next() as u8);
        test.report(device, &keys[..random.below(9) as usize]);
        if round % 20 == 0 {
            let (port, gadget) = PLACES[random.below(5) as usize];
            match random.below(100) {
                0 => test.world().break_down(),
                1..10 => test.usb.set_lights(random.next() as u8),
                10..20 => test.world().hub_plug(0, 1, None),
                20..30 => test.world().hub_plug(0, 1, Some(1)),
                30..60 => test.world().unplug(port),
                _ => test.world().plug(port, gadget),
            }
        }
        // Mostly devices that are there, and sometimes one that is long gone.
        if let Some(&id) = known.iter().rev().nth(random.below(8) as usize) {
            let (first, count) = (random.below(120) as u64, random.below(140));
            let _ = test.usb.stick_read(id, first, count);
            if !locked {
                let _ = test.usb.stick_unlock(id, b"SERIAL-1", first, count as u64);
            }
            let _ = test.usb.stick_write(id, first, count);
            let _ = test.usb.stick_get(id, random.next());
            let _ = test.usb.speaker_start(id, random.next());
            let _ = test.usb.speaker_write(id, &[[1; 2]; 100]);
            if random.below(20) == 0 {
                let _ = test.usb.speaker_stop(id);
            }
        }
    }

    if locked {
        let after = [2, 4].map(|i| test.world().gadgets[i].disk().bytes.clone());
        assert!(before == after, "seed {seed}: a locked stick was written");
    }

    // Peace. After a few minutes a new keyboard is plugged in.
    let changed = test.world().chaos.take().unwrap().changed;
    test.world().pace = 50_000;
    for _ in 0..4_000 {
        test.poll();
    }
    if let Status::Failed(_) = test.status {
        return (changed, switched_off + 1);
    }
    assert_eq!(test.status, Status::Running, "seed {seed}");
    // What the controller is able to do is only read when it starts. If that went
    // wrong, we cannot know, and only starting again helps.
    test.world().break_down();
    for _ in 0..200 {
        test.poll();
    }
    test.world().unplug(2);
    test.world().unplug(4);
    test.events.clear();
    test.world().plug(8, 8);
    for _ in 0..4_000 {
        test.poll();
    }
    let new = |e: &Event| matches!(e, Event::Connected { kinds: IS_INPUT, .. });
    assert!(test.events.iter().any(new), "seed {seed}: no keyboard: {:?}", test.events);
    let before = std::mem::take(&mut test.events);
    test.report(8, &KEY_A);
    for _ in 0..10 {
        test.poll();
    }
    let pressed = |e: &Event| matches!(e, Event::Key { key: 4, press: Press::Down, .. });
    assert!(test.events.iter().any(pressed), "seed {seed}: the keyboard is silent: {before:?}");
    (changed, switched_off)
}

/// More than a million wrong answers, in storms from light to heavy.
#[test]
fn a_million_random_answers_do_no_harm() {
    const KINDS: [[u32; 3]; 5] =
        [[0, 20, 20], [5, 500, 0], [0, 1_000, 50], [2, 3_000, 200], [0, 0, 2_000]];
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    let (total, next, off) = (AtomicU64::new(0), AtomicU64::new(1), AtomicU64::new(0));
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while total.load(Relaxed) < 2_000_000 {
                    let seed = next.fetch_add(1, Relaxed);
                    let (changed, switched_off) = storm(seed, KINDS[seed as usize % 5]);
                    total.fetch_add(changed, Relaxed);
                    off.fetch_add(switched_off, Relaxed);
                }
            });
        }
    });
    let (total, storms, off) = (total.load(Relaxed), next.load(Relaxed) - 1, off.load(Relaxed));
    println!("{total} wrong answers in {storms} storms; the driver switched off {off} times");
}

/// Nothing but noise from the very first register on.
#[test]
fn pure_noise_does_no_harm() {
    for seed in 1..300 {
        let mut test = Test::with(vec![(1, keyboard(1))]);
        let random = Random(seed * 7_919);
        let often = 10_000;
        let chaos = Chaos { random, values: often, registers: often, events: often, changed: 0 };
        test.world().chaos = Some(chaos);
        for _ in 0..300 {
            test.poll();
        }
    }
}

#[path = "review_tests.rs"]
mod review;
