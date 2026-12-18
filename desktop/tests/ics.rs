//! Reads and writes calendar files, also broken and hostile ones.

use chos_desktop::agenda::{
    COLOURS, DAY, EARLIEST, Event, LONGEST, NEVER, REPEATS, WEEKDAY, WEEKLY, YEARLY,
};
use chos_desktop::dates::{date, days};
use chos_desktop::ics::{Found, Here, ROOM, Reader, write_end, write_event, write_head};
use chos_desktop::storm::Storm;
use chos_desktop::zones::CITIES;
use chos_shell::text::Text;

/// 18 December 2026, 09:41 in Amsterdam.
const HERE: Here = Here { now: (20_805 * 24 * 60 + 8 * 60 + 41) * 60, zone: 60, choice: 0 };

struct Read {
    events: Vec<(Event, u32)>,
    known: u32,
    lost: u32,
    partly: u32,
    strange: u32,
}

fn read(bytes: &[u8]) -> Read {
    // SAFETY: zero bytes are a valid reader.
    let mut reader: Box<Reader> = unsafe { Box::new_zeroed().assume_init() };
    reader.start();
    let mut found = Found::NONE;
    let mut events = Vec::new();
    for &byte in bytes {
        if reader.push(byte, HERE, &mut found) {
            events.push((found.event, found.instead));
        }
    }
    if reader.finish(HERE, &mut found) {
        events.push((found.event, found.instead));
    }
    for (event, _) in &events {
        assert!(event.is_sound());
        assert_ne!(event.key, 0);
        assert!(core::str::from_utf8(event.title.bytes()).is_ok());
        assert!(core::str::from_utf8(event.place.bytes()).is_ok());
    }
    let Reader { known, lost, partly, strange, .. } = *reader;
    Read { events, known, lost, partly, strange }
}

/// One event with these lines in it, read without any trouble.
fn one(lines: &str) -> Event {
    let read = read(wrap(lines).as_bytes());
    assert_eq!((read.events.len(), read.lost, read.partly), (1, 0, 0), "{lines}");
    read.events[0].0
}

/// The same, where not everything could be kept.
fn part(lines: &str) -> Event {
    let read = read(wrap(lines).as_bytes());
    assert_eq!((read.events.len(), read.lost, read.partly), (1, 0, 1), "{lines}");
    read.events[0].0
}

fn none(lines: &str) {
    let read = read(wrap(lines).as_bytes());
    assert_eq!((read.events.len(), read.lost), (0, 1), "{lines}");
}

fn wrap(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}

fn at(d: u32, m: u32, y: u32, hour: u32, minute: u32) -> u32 {
    days(d, m, y) * DAY + hour * 60 + minute
}

/// The first starts, as `day.month.year`.
fn starts(event: &Event, count: usize) -> Vec<String> {
    let first = event.start / DAY;
    let found = (first..first + 4000).filter(|&day| event.starts_on(day)).take(count);
    found.map(date).map(|[d, m, y]| format!("{d}.{m}.{y}")).collect()
}

#[test]
fn a_usual_event_is_read() {
    let event = one("UID:abc@example.org\r\nSUMMARY:Lunch\\, with Ann\\nand Bob\\\\Co\r\n\
        LOCATION;LANGUAGE=en:Main\r\n  Street 5\r\nDTSTART:20261221T123000\r\n\
        DTEND:20261221T133000\r\nBEGIN:VALARM\r\nTRIGGER:-PT1H30M\r\nEND:VALARM");
    assert_eq!(event.title.bytes(), b"Lunch, with Ann and Bob\\Co");
    assert_eq!(event.place.bytes(), b"Main Street 5");
    assert_eq!((event.start, event.length), (at(21, 12, 2026, 12, 30), 60));
    assert_eq!((event.repeat, event.reminds, event.before), (NEVER, 1, 90));

    let day = one("SUMMARY:Off\r\nDTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261227");
    assert_eq!((day.whole_day, day.start, day.length), (1, at(24, 12, 2026, 0, 0), 3 * DAY));
    assert_eq!(one("DTSTART;VALUE=DATE:20261224").length, DAY);
    assert_eq!(one("DTSTART:20261224T100000").length, 0);
    assert_eq!(one("DTSTART:20261224T100000\r\nDURATION:P1DT2H").length, DAY + 120);
    // The end comes first, and small letters are fine.
    let odd = one("dtend:20261224T110000\r\ndtstart:20261224T100000");
    assert_eq!(odd.length, 60);
}

#[test]
fn time_zones_count() {
    let start = |line: &str| one(&format!("DTSTART{line}")).start;
    assert_eq!(start(":20261218T080000Z"), at(18, 12, 2026, 9, 0));
    assert_eq!(start(":20261231T233000Z"), at(1, 1, 2027, 0, 30));
    // The same zone as here, in winter and in summer.
    assert_eq!(start(";TZID=Europe/Amsterdam:20261218T090000"), at(18, 12, 2026, 9, 0));
    assert_eq!(start(";TZID=Europe/Amsterdam:20270718T090000"), at(18, 7, 2027, 9, 0));
    assert_eq!(start(";TZID=America/New_York:20261218T090000"), at(18, 12, 2026, 15, 0));
    assert_eq!(start(";TZID=\"Asia/Kolkata\":20261218T090000"), at(18, 12, 2026, 4, 30));
    assert_eq!(start(";X=\"a:b;c\";TZID=Etc/UTC:20261218T090000"), at(18, 12, 2026, 10, 0));
    let read = read(wrap("DTSTART;TZID=Mars/Base:20261218T090000").as_bytes());
    assert_eq!(read.events[0].0.start, at(18, 12, 2026, 9, 0));
    assert_eq!((read.strange, read.partly, read.lost), (1, 0, 0));
}

/// The same file on a PC where Amsterdam was chosen in Settings.
#[test]
fn summer_time_counts_for_the_day_of_the_event() {
    // The choice before the cities is the time zone of the PC.
    let city = CITIES.iter().position(|c| c.name.bytes() == b"Amsterdam").unwrap() as u32 + 1;
    let start = |line: &str, here: Here| {
        let text = wrap(&format!("DTSTART{line}"));
        // SAFETY: zero bytes are a valid reader.
        let mut reader: Box<Reader> = unsafe { Box::new_zeroed().assume_init() };
        reader.start();
        let mut found = Found::NONE;
        let count = text.bytes().filter(|&b| reader.push(b, here, &mut found)).count();
        assert_eq!(count, 1);
        (found.event.start, reader.unsure)
    };
    let here = Here { choice: city, ..HERE };
    // It is winter now, and the file is about a day in summer.
    assert_eq!(start(":20270701T100000Z", here), (at(1, 7, 2027, 12, 0), 0));
    assert_eq!(start(":20261218T100000Z", here), (at(18, 12, 2026, 11, 0), 0));
    let york = ";TZID=America/New_York:20270701T060000";
    assert_eq!(start(york, here), (at(1, 7, 2027, 12, 0), 0));
    // The clocks of New York change two weeks earlier.
    let york = ";TZID=America/New_York:20270320T060000";
    assert_eq!(start(york, here), (at(20, 3, 2027, 11, 0), 0));
    // Lagos has the same time in winter only.
    let lagos = ";TZID=Africa/Lagos:20270701T110000";
    assert_eq!(start(lagos, here), (at(1, 7, 2027, 12, 0), 0));
    // A PC that only says how late it is today cannot know, and that is counted.
    assert_eq!(start(":20270701T100000Z", HERE), (at(1, 7, 2027, 11, 0), 1));
    assert_eq!(start(":20270701T100000", HERE).1, 0);
    assert_eq!(start(";TZID=Europe/Amsterdam:20270701T100000", HERE).1, 0);
}

#[test]
fn rules_are_read() {
    let rule = |start: &str, rule: &str| one(&format!("DTSTART:{start}\r\nRRULE:{rule}"));
    let event = rule("20261218T090000", "FREQ=DAILY;INTERVAL=2;COUNT=3");
    assert_eq!(starts(&event, 9), ["18.12.2026", "20.12.2026", "22.12.2026"]);
    let event = rule("20261218T090000", "FREQ=WEEKLY;BYDAY=MO,FR;UNTIL=20270101T080000Z;WKST=SU");
    assert_eq!(
        starts(&event, 9),
        ["18.12.2026", "21.12.2026", "25.12.2026", "28.12.2026", "1.1.2027"]
    );
    // The last one would start after the end.
    let event = rule("20261218T090000", "FREQ=WEEKLY;UNTIL=20270101T075900Z");
    assert_eq!(starts(&event, 9), ["18.12.2026", "25.12.2026"]);
    let event = rule("20261218T090000", "BYDAY=3FR;FREQ=MONTHLY;COUNT=2");
    assert_eq!((event.repeat, event.last), (WEEKDAY, 0));
    assert_eq!(starts(&event, 9), ["18.12.2026", "15.1.2027"]);
    let event = rule("20261225T090000", "FREQ=MONTHLY;BYDAY=-1FR");
    assert_eq!(starts(&event, 3), ["25.12.2026", "29.1.2027", "26.2.2027"]);
    let event = rule("20261231T090000", "FREQ=MONTHLY;BYMONTHDAY=31;COUNT=3");
    assert_eq!(starts(&event, 9), ["31.12.2026", "31.1.2027", "31.3.2027"]);
    let event = rule("20261218T090000", "FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=18;COUNT=2");
    assert_eq!(starts(&event, 9), ["18.12.2026", "18.12.2027"]);
    let event = rule("20261218T090000", "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR");
    assert_eq!((event.repeat, event.days), (WEEKLY, 0b001_1111));
    // A birthday from before counts begin.
    let event = one("DTSTART;VALUE=DATE:19560229\r\nRRULE:FREQ=YEARLY");
    assert_eq!((event.repeat, event.start, event.length), (YEARLY, at(29, 2, 1972, 0, 0), DAY));
    let event = one("DTSTART;VALUE=DATE:19561231\r\nDTEND;VALUE=DATE:19570101\r\n\
        RRULE:FREQ=YEARLY");
    assert_eq!((event.start, event.length), (at(31, 12, 1970, 0, 0), DAY));

    let event = one("DTSTART:20261218T090000\r\nRRULE:FREQ=DAILY\r\n\
        EXDATE:20261219T090000,20261220T080000Z\r\nEXDATE:20261222T090000");
    assert_eq!(starts(&event, 3), ["18.12.2026", "21.12.2026", "23.12.2026"]);
}

/// Better once than on the wrong days. The reader says how many there are.
#[test]
fn what_does_not_fit_is_counted() {
    for rule in [
        "FREQ=HOURLY",
        "FREQ=MONTHLY;BYDAY=5FR",
        "FREQ=MONTHLY;BYDAY=2FR",
        "FREQ=MONTHLY;BYDAY=MO,TU",
        "FREQ=MONTHLY;BYMONTHDAY=1",
        "FREQ=MONTHLY;BYMONTHDAY=-1",
        "FREQ=WEEKLY;BYDAY=MO",
        "FREQ=WEEKLY;INTERVAL=2;WKST=SU",
        "FREQ=DAILY;INTERVAL=2;BYDAY=FR",
        "FREQ=YEARLY;BYMONTH=3",
        "FREQ=YEARLY;BYDAY=20MO",
        "FREQ=DAILY;BYHOUR=9",
        "FREQ=DAILY;COUNT=0",
        "FREQ=DAILY;INTERVAL=0",
        "FREQ=DAILY;INTERVAL=-1",
        "FREQ=DAILY;INTERVAL=99999999999999999999",
        "FREQ=DAILY;UNTIL=tomorrow",
        "FREQ=",
        "INTERVAL=2",
        "",
        "FREQ=WEEKLY;BYDAY=,",
        "FREQ=WEEKLY;BYDAY=\u{e9}",
    ] {
        let event = part(&format!("DTSTART:20261218T090000\r\nRRULE:{rule}"));
        assert_eq!(starts(&event, 3), ["18.12.2026"], "{rule}");
    }
    let start = "DTSTART:20261218T090000\r\n";
    part(&format!("{start}RRULE:FREQ=DAILY\r\nRRULE:FREQ=WEEKLY"));
    part(&format!("{start}RDATE:20270101T090000"));
    part(&format!("{start}EXDATE:never"));
    part(&format!("{start}EXDATE:{}", ["20261219T090000"; 17].join(",")));
    assert_eq!(part(&format!("{start}DTEND:20281218T090000")).length, LONGEST);
    assert_eq!(part(&format!("{start}DURATION:P99W")).length, LONGEST);

    none("SUMMARY:No time");
    none("SUMMARY:A birthday of nobody\r\nRRULE:FREQ=YEARLY");
    none("DTSTART:20261218T090000\r\nDTEND:20261218T080000");
    none("DTSTART:20261218T090000\r\nDURATION:-PT1H");
    none("DTSTART:20261218T090000\r\nSTATUS:CANCELLED");
    for wrong in [
        "",
        "2026",
        "20261318",
        "20260229",
        "20261200",
        "20261218T",
        "20261218T250000",
        "20261218T096000",
        "20261218T090000X",
        "20261218T09000",
        "20261218T090000+0100",
        "00000101",
        "19600101",
        "22000101",
        "99991231T235959Z",
        "2026\u{e9}218",
        "-2026121",
    ] {
        none(&format!("DTSTART:{wrong}"));
    }
}

#[test]
fn reminders_are_read() {
    let before = |trigger: &str| {
        let event =
            one(&format!("DTSTART:20261218T090000\r\nBEGIN:VALARM\r\n{trigger}\r\nEND:VALARM"));
        (event.reminds != 0).then_some(event.before)
    };
    assert_eq!(before("TRIGGER:-PT15M"), Some(15));
    assert_eq!(before("TRIGGER:PT0S"), Some(0));
    assert_eq!(before("TRIGGER;RELATED=START:PT9H"), Some(-540));
    assert_eq!(before("TRIGGER:-P1W"), Some(7 * DAY as i32));
    assert_eq!(before("TRIGGER:-P28D"), Some(EARLIEST));
    for strange in [
        "TRIGGER;RELATED=END:-PT15M",
        "TRIGGER;VALUE=DATE-TIME:20261218T080000Z",
        "TRIGGER:-P29D",
        "TRIGGER:P2D",
        "TRIGGER:P",
        "TRIGGER:-PT",
        "TRIGGER:-PT5",
        "TRIGGER:-P5M",
        "TRIGGER:-P999999999W",
        "TRIGGER:",
        "ACTION:AUDIO",
    ] {
        assert_eq!(before(strange), None, "{strange}");
    }
}

#[test]
fn other_things_in_the_file_do_no_harm() {
    let text = "\u{feff}BEGIN:VCALENDAR\nX-WR-CALNAME:Work\n\
        BEGIN:VTIMEZONE\nTZID:X\nBEGIN:STANDARD\nDTSTART:19701025T030000\nEND:STANDARD\n\
        END:VTIMEZONE\nBEGIN:VTODO\nSUMMARY:Task\nBEGIN:VEVENT\nDTSTART:20261218\nEND:VEVENT\n\
        END:VTODO\nBEGIN:VEVENT\nSUMMARY:Real\nBEGIN:X-ODD\nDTSTART:19990101\nSUMMARY:Not me\n\
        END:X-ODD\nDTSTART:20261218\nEND:VEVENT\nEND:VCALENDAR";
    let read = read(text.as_bytes());
    assert_eq!((read.events.len(), read.lost, read.partly, read.known), (1, 1, 0, 1));
    assert_eq!(read.events[0].0.title.bytes(), b"Real");
    // An event that takes the place of one day of another.
    let moved = self::read(
        wrap("UID:a\r\nRECURRENCE-ID:20261225T090000\r\nDTSTART:20261226T090000").as_bytes(),
    );
    assert_eq!(moved.events[0].1, days(25, 12, 2026) + 1);
    for nothing in ["", "\n\n\n", "hello", "BEGIN:VEVENT\nDTSTART:20261218\nEND:VEVENT\n"] {
        let read = self::read(nothing.as_bytes());
        assert_eq!((read.events.len(), read.known), (0, 0), "{nothing}");
    }
}

#[test]
fn long_and_cut_off_files_do_no_harm() {
    let long = "x".repeat(100_000);
    let event = one(&format!("SUMMARY:{long}\r\nDTSTART:20261218T090000\r\nX-{long}:{long}"));
    assert_eq!(event.title.len(), 64);
    // A rule whose end nobody has seen must not be trusted.
    part(&format!("DTSTART:20261218T090000\r\nRRULE:FREQ=DAILY;X={long};COUNT=2"));
    part(&format!("DTSTART:20261218T090000\r\nRRULE:FREQ=DAILY;COUNT=2;{}", ";".repeat(600)));
    none(&format!("DTSTART{}:20261218", ";X=y".repeat(1000)));
    // Deeper than any counter of a careless program.
    let deep = format!("BEGIN:VCALENDAR\n{}", "BEGIN:VALARM\n".repeat(200_000));
    assert_eq!(read(deep.as_bytes()).events.len(), 0);
    assert_eq!(read("END:VEVENT\nEND:X\n".repeat(1000).as_bytes()).events.len(), 0);

    let whole = wrap("SUMMARY:Tea\r\nDTSTART:20261218T090000\r\nRRULE:FREQ=DAILY;COUNT=2");
    for end in 0..whole.len() {
        let read = read(&whole.as_bytes()[..end]);
        let complete = end >= whole.find("END:VEVENT").unwrap() + 10;
        assert_eq!(read.events.len(), complete as usize, "{end}");
    }
}

fn random_event(storm: &mut Storm) -> Event {
    let mut event = Event::new();
    event.key = 1 + storm.below(u32::MAX) as u64 * storm.below(u32::MAX) as u64;
    event.whole_day = storm.below(2);
    event.start = days(1, 1, 1970) * DAY + storm.below(80_000) * DAY;
    if event.whole_day != 0 {
        event.length = (1 + storm.below(31)) * DAY;
    } else {
        event.start += storm.below(DAY);
        event.length = storm.below(3 * DAY);
    }
    event.repeat = storm.below(REPEATS);
    event.every = if event.repeat == NEVER { 1 } else { 1 + storm.below(30) };
    if event.repeat == WEEKLY {
        event.days = storm.below(128);
    }
    if event.repeat != NEVER && storm.below(2) == 0 {
        event.until = event.start / DAY + storm.below(500);
    }
    event.reminds = storm.below(2);
    if event.reminds != 0 {
        event.before = storm.below(EARLIEST as u32 + DAY + 1) as i32 - DAY as i32;
    }
    event.colour = storm.below(COLOURS);
    event.settle();
    for _ in 0..storm.below(17) {
        event.skip(event.start / DAY + storm.below(900));
    }
    let letters = ["a", "b", " ", ",", ";", "\\", "\u{e9}", "\u{20ac}", ":", "\"", "n", "-"];
    for _ in 0..storm.below(30) {
        event.title.add(letters[storm.below(12) as usize].as_bytes());
        event.place.add(letters[storm.below(12) as usize].as_bytes());
    }
    event
}

fn written(events: &[Event]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut out = Text::<ROOM>::new();
    write_head(&mut out);
    bytes.extend(out.bytes());
    for event in events {
        out.clear();
        write_event(event, HERE.now, &mut out);
        assert!(out.room() > 100, "there is always room");
        bytes.extend(out.bytes());
    }
    out.clear();
    write_end(&mut out);
    bytes.extend(out.bytes());
    bytes
}

/// What was written comes back the same.
#[test]
fn random_events_survive() {
    let mut storm = Storm::new(5);
    for _ in 0..3000 {
        let events: Vec<Event> = (0..3).map(|_| random_event(&mut storm)).collect();
        let bytes = written(&events);
        let text = String::from_utf8(bytes.clone()).unwrap();
        for line in text.split("\r\n") {
            assert!(line.len() <= 75 && !line.contains('\n'), "{line}");
        }
        let back = read(&bytes);
        assert_eq!((back.events.len(), back.lost, back.partly), (3, 0, 0), "{text}");
        for ((a, _), b) in back.events.iter().zip(&events) {
            let numbers = |e: &Event| {
                let last = if e.repeat == WEEKDAY { e.last } else { 0 };
                let days = if e.repeat == WEEKLY { e.days } else { 0 };
                let skips = e.skips[..e.skip_count as usize].to_vec();
                let reminder = (e.reminds, e.before, e.colour);
                let first = (e.key, e.start, e.length, e.whole_day, e.repeat, e.every);
                (first, (days, last, e.until), skips, reminder)
            };
            assert_eq!(numbers(a), numbers(b), "{text}");
            assert_eq!(a.title.bytes(), b.title.bytes(), "{text}");
            assert_eq!(a.place.bytes(), b.place.bytes(), "{text}");
        }
    }
}

/// Damaged files give sound events or none. `read` checks that.
#[test]
fn random_damage_does_no_harm() {
    let mut storm = Storm::new(6);
    let mut came = 0;
    for _ in 0..4000 {
        let events: Vec<Event> = (0..2).map(|_| random_event(&mut storm)).collect();
        let mut bytes = written(&events);
        for _ in 0..1 + storm.below(8) {
            let at = storm.below(bytes.len() as u32) as usize;
            match storm.below(4) {
                0 => bytes[at] = storm.below(256) as u8,
                1 => bytes[at] = b"0123456789;:,=\\\r\n \"TZ-"[storm.below(22) as usize],
                2 => {
                    let to = at + storm.below((bytes.len() - at) as u32 + 1) as usize;
                    bytes.drain(at..to);
                    if bytes.is_empty() {
                        bytes.push(b'B');
                    }
                }
                _ => {
                    let to = at + storm.below((bytes.len() - at) as u32 + 1) as usize;
                    let twice = bytes[at..to].to_vec();
                    bytes.splice(at..at, twice);
                }
            }
        }
        came += read(&bytes).events.len();
    }
    assert!(came > 1000, "{came}: the damage should leave some events whole");
    // And one that is nothing but noise.
    let noise: Vec<u8> = (0..200_000).map(|_| storm.below(256) as u8).collect();
    assert_eq!(read(&noise).events.len(), 0);
}
