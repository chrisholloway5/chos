use super::*;
use crate::news::{Event, MOST};
use crate::pretend::Random;

const ID: Id = Id(1);

/// A gaming keyboard: 120 keys with one bit each, media buttons, and a mouse with
/// 12-bit movement, each in its own numbered report.
const COMBINED: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x85, 0x01, // keyboard, report 1
    0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02,
    0x19, 0x00, 0x29, 0x77, 0x95, 0x78, 0x81, 0x02, // the 120 keys
    0x05, 0x08, 0x19, 0x01, 0x29, 0x03, 0x95, 0x03, 0x91, 0x02, 0x95, 0x05, 0x91,
    0x01, // lights
    0xc0, 0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0x85, 0x02, // media, report 2
    0x19, 0x00, 0x2a, 0x3c, 0x02, 0x15, 0x00, 0x26, 0x3c, 0x02, 0x75, 0x10, 0x95, 0x01, 0x81, 0x00,
    0xc0, 0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x03, // mouse, report 3
    0x05, 0x09, 0x19, 0x01, 0x29, 0x05, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x05, 0x81, 0x02,
    0x95, 0x03, 0x81, 0x01, // 3 bits of filling
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x16, 0x01, 0xf8, 0x26, 0xff, 0x07, 0x75, 0x0c, 0x95, 0x02,
    0x81, 0x06, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81,
    0x06, // wheel
    0x05, 0x0c, 0x0a, 0x38, 0x02, 0x81, 0x06, 0xc0, // wheel to the side
];

/// A tablet that gives a position from 0 to 32,767.
const TABLET: &[u8] = &[
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03,
    0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01,
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x02, 0x81,
    0x02, 0xc0, 0xc0,
];

const ALL: [&[u8]; 4] = [&SIMPLE_KEYBOARD, &SIMPLE_MOUSE, COMBINED, TABLET];

fn learned(text: &[u8]) -> Box<Hid> {
    let mut hid = Box::new(Hid::EMPTY);
    assert_eq!(hid.learn(text), Layout::Good);
    hid
}

fn events(hid: &mut Hid, bytes: &[u8]) -> Vec<Event> {
    let mut news = Box::new(News::EMPTY);
    hid.report(bytes, ID, &mut news);
    std::iter::from_fn(|| news.take()).collect()
}

fn key(key: u8, down: bool) -> Event {
    Event::Key { id: ID, key, press: Press::of(down) }
}

#[test]
fn shift_goes_down_first_and_comes_up_last() {
    let mut hid = learned(&SIMPLE_KEYBOARD);
    assert_eq!(hid.longest(), 8);
    let pressed = events(&mut hid, &[2, 0, 5, 4, 0, 0, 0, 0]);
    assert_eq!(pressed, [key(0xe1, true), key(4, true), key(5, true)]);
    assert_eq!(events(&mut hid, &[2, 0, 4, 5, 0, 0, 0, 0]), []);
    // Too many keys at once: the keyboard cannot tell, so nothing changes.
    assert_eq!(events(&mut hid, &[2, 0, 1, 1, 1, 1, 1, 1]), []);
    let changed = events(&mut hid, &[0, 0, 6, 0, 0, 0, 0, 0]);
    assert_eq!(changed, [key(4, false), key(5, false), key(6, true), key(0xe1, false)]);
}

#[test]
fn a_combined_device_is_understood() {
    let mut hid = learned(COMBINED);
    assert_eq!(hid.longest(), 17);
    let mut keys = [0; 17];
    keys[0] = 1;
    keys[2..].fill(0xff);
    // 120 keys, of which the first four are not keys.
    assert_eq!(events(&mut hid, &keys).len(), 116);
    keys[2..].fill(0);
    assert_eq!(events(&mut hid, &keys).len(), 116);

    let louder = 0x0c_00e9;
    let media = |button, down| Event::Media { id: ID, button, press: Press::of(down) };
    assert_eq!(events(&mut hid, &[2, 0xe9, 0]), [media(louder, true)]);
    assert_eq!(events(&mut hid, &[2, 0xea, 0]), [media(louder, false), media(louder + 1, true)]);
    assert_eq!(events(&mut hid, &[2, 0, 0]), [media(louder + 1, false)]);

    // x is -2 and y is 1,000, in 12 bits each.
    let moved = events(&mut hid, &[3, 0x11, 0xfe, 0x8f, 0x3e, 0xff, 2]);
    let button = |button, down| Event::Button { id: ID, button, press: Press::of(down) };
    let scroll = Event::Scroll { id: ID, up: -1, right: 2 };
    assert_eq!(
        moved,
        [Event::Move { id: ID, x: -2, y: 1_000 }, button(1, true), button(5, true), scroll]
    );

    let mut out = [0xff; MAX_LIGHT_REPORT];
    assert!(hid.has_lights());
    assert_eq!(hid.light_report(5, &mut out), (1, 2));
    assert_eq!(out[..2], [1, 5]);
}

#[test]
fn positions_fill_the_whole_screen() {
    let mut hid = learned(TABLET);
    let place = |x, y| Event::Place { id: ID, x, y };
    let touch = Event::Button { id: ID, button: 1, press: Press::Down };
    assert_eq!(events(&mut hid, &[1, 0xff, 0x7f, 0, 0]), [place(u16::MAX, 0), touch]);
    let [Event::Place { x, y, .. }] = events(&mut hid, &[1, 0, 0x40, 0, 0x20])[..] else {
        panic!()
    };
    assert!(x.abs_diff(0x8000) < 4 && y.abs_diff(0x4000) < 4, "{x} {y}");
    // Outside its own limits means that it does not know.
    assert_eq!(events(&mut hid, &[1, 0xff, 0xff, 0xff, 0xff]), []);
}

#[test]
fn reports_that_do_not_fit_are_ignored() {
    let mut hid = learned(COMBINED);
    for bytes in [&[][..], &[0], &[1], &[1, 0xff, 0xff], &[2, 0xe9], &[4; 20], &[0xff; 20]] {
        assert_eq!(events(&mut hid, bytes), []);
    }
    let mut hid = learned(&SIMPLE_KEYBOARD);
    assert_eq!(events(&mut hid, &[0, 0, 4, 0, 0, 0, 0]), []);
}

#[test]
fn letting_go_leaves_nothing_pressed() {
    let mut hid = learned(COMBINED);
    let mut keys = [0xff; 17];
    keys[0] = 1;
    let mut pressed = events(&mut hid, &keys).len();
    pressed += events(&mut hid, &[2, 0xe9, 0]).len();
    pressed += events(&mut hid, &[3, 0x1f, 0, 0, 0, 0, 0]).len();
    let mut news = Box::new(News::EMPTY);
    hid.let_go(ID, &mut news);
    let released: Vec<_> = std::iter::from_fn(|| news.take()).collect();
    assert_eq!((pressed, released.len()), (124 + 1 + 5, 124 + 1 + 5));
}

/// The page is saved, changed, and brought back.
#[test]
fn saved_settings_come_back() {
    let mut hid = learned(&[
        0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95,
        0x01, // x
        0x09, 0x30, 0x81, 0x06, 0xa4, 0x05, 0x09, 0x75, 0x01, 0x95, 0x08, 0x19, 0x01, 0x29, 0x08,
        0x15, 0x00, 0x25, 0x01, 0x81, 0x02, 0xb4, 0x09, 0x31, 0x81, 0x06, 0xc0,
    ]);
    let button = Event::Button { id: ID, button: 8, press: Press::Down };
    assert_eq!(events(&mut hid, &[3, 0x80, 0xfd]), [Event::Move { id: ID, x: 3, y: -3 }, button]);
}

#[test]
fn nonsense_is_called_broken() {
    let mut hid = Box::new(Hid::EMPTY);
    for text in [
        &[0xc0][..],                                       // an end without a start
        &[0x05],                                           // cut off
        &[0xb4],                                           // brought back, but never saved
        &[0x85, 0x00],                                     // report number 0
        &[0xa1; 80],                                       // 40 deep
        &[0xa4; 40],                                       // saved without end
        &[0xfe],                                           // half a long item
        &[0x77, 0xff, 0xff, 0xff, 0xff, 0x95, 9, 0x81, 2], // values of 4 billion bits
        &[0x75, 8, 0x97, 0xff, 0xff, 0xff, 0xff, 0x81, 2], // 4 billion values
    ] {
        assert_eq!(hid.learn(text), Layout::Broken, "{text:x?}");
    }
    assert_eq!(hid.learn(&[]), Layout::Nothing);
    assert_eq!(hid.learn(&[0x05, 0x01, 0x09, 0x05, 0xa1, 0x01, 0xc0]), Layout::Nothing);
}

/// Every press must be followed by a release, whatever the device says.
#[test]
fn random_descriptions_and_reports_do_no_harm() {
    let mut random = Random(1234);
    let mut hid = Box::new(Hid::EMPTY);
    let mut news = Box::new(News::EMPTY);
    let mut understood = 0;
    for _ in 0..60_000 {
        let mut text = ALL[random.below(4) as usize].to_vec();
        for _ in 0..random.below(6) {
            let i = random.below(text.len() as u32) as usize;
            match random.below(4) {
                0 => text.truncate(i + 1),
                1 => text.insert(i, random.next() as u8),
                _ => text[i] = random.nasty(text[i] as u32) as u8,
            }
        }
        understood += (hid.learn(&text) == Layout::Good) as u32;
        let mut down = 0i32;
        let mut reports = 0;
        while reports < 4 {
            let bytes = [0; 70].map(|_| random.next() as u8);
            let mut bytes = bytes[..random.below(71) as usize].to_vec();
            if let Some(first) = bytes.first_mut()
                && random.below(2) == 0
            {
                *first = random.below(4) as u8;
            }
            hid.report(&bytes, ID, &mut news);
            reports += 1;
            if reports == 4 {
                hid.let_go(ID, &mut news);
            }
            let mut count = 0;
            while let Some(event) = news.take() {
                count += 1;
                if let Event::Key { press, .. }
                | Event::Button { press, .. }
                | Event::Media { press, .. } = event
                {
                    down += if press == Press::Down { 1 } else { -1 };
                }
            }
            assert!(count <= MOST, "{count} events from one report");
        }
        assert_eq!(down, 0, "something stays pressed: {text:x?}");
    }
    assert!(understood > 10_000, "{understood}");
}

/// Sixteen names for every value of a long list, three times over: each report
/// would have to be searched 48 times.
#[test]
fn reports_cannot_be_made_to_take_very_long() {
    let mut text = vec![0x05, 0x0c, 0xa1, 1, 0x15, 0, 0x25, 1, 0x75, 1, 0x96, 0x8c, 0x0a];
    for _ in 0..3 {
        (0..16).for_each(|name| text.extend([0x09, 1 + name]));
        text.extend([0x81, 0]);
    }
    let mut hid = Hid::EMPTY;
    hid.learn(&text);
    let values: u32 = hid.fields[..hid.field_count].iter().map(|f| f.count as u32).sum();
    assert!(values <= VALUES, "{values} values in each report");
    // An ordinary device after it is not affected.
    assert_eq!(hid.learn(COMBINED), Layout::Good);
    assert!(hid.value_count > 120);
}
