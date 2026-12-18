//! Calendar files (`.ics`, RFC 5545): reads them one byte at a time and writes them one event
//! at a time, so that a large file never holds up the GPU.
//!
//! Nothing in a file is trusted. Lines can be of any length, parts can be missing, doubled or
//! nested, and numbers can be impossible. What [`Reader`] hands out is always sound.
//!
//! Only events are read. What Calendar has no place for, such as guests, is left out.

use chos_shell::text::{Text, find_byte, is_digit, same_word};

use crate::agenda::{
    DAILY, DAY, EARLIEST, Event, LAST_YEAR, LONGEST, MONTHLY, NEVER, SKIPS, WEEKDAY, WEEKLY,
    YEARLY, set_name, weekday,
};
use crate::dates::{date, days, length};
use crate::prefs;
use crate::words;
use crate::words::Words;
use crate::zones::{self, CITIES};

/// What the rest of a longer line says is not looked at.
const LINE: usize = 512;

/// What the clock says while a file is read: seconds since 1970, the minutes that the local
/// time is ahead of UTC today, and the chosen time zone. See [`prefs::ahead`].
#[derive(Clone, Copy)]
pub struct Here {
    pub now: u64,
    pub zone: i32,
    pub choice: u32,
}

impl Here {
    /// How far the clock here is ahead of UTC at this minute. The PC tells that only for
    /// today, so this is right for other days only if a city was chosen in Settings.
    fn ahead(self, minute: i64) -> i64 {
        let then = if minute < 0 { 0 } else { minute as u64 * 60 };
        prefs::ahead(self.choice, then).unwrap_or(self.zone) as i64
    }

    fn is_sure(self) -> bool {
        prefs::ahead(self.choice, self.now).is_some()
    }
}

/// A date and perhaps a time, as a file says it.
#[derive(Clone, Copy)]
#[repr(C)]
struct Stamp {
    day: u32,
    month: u32,
    /// Zero if there is none.
    year: u32,
    /// Minutes after midnight, and 1 if the file gives only a date.
    minute: u32,
    whole_day: u32,
    zone: u32,
}

const NO_STAMP: Stamp = Stamp { day: 0, month: 0, year: 0, minute: 0, whole_day: 0, zone: 0 };

// The time zone of a stamp. Higher numbers are cities, with their position added.
const LOCAL: u32 = 0;
const UTC: u32 = 1;
const STRANGE: u32 = 2;
const CITY: u32 = 3;

// Which part of the file this is.
const OUTSIDE: u32 = 0;
const CALENDAR: u32 = 1;
const EVENT: u32 = 2;
const ALARM: u32 = 3;
/// Something inside one of the others that is passed over. `back` says in which.
const OTHER: u32 = 4;

/// All zero bytes is a valid start.
#[repr(C)]
pub struct Reader {
    line: Text<LINE>,
    /// 1 after the end of a line. A space then says that the line goes on.
    ended: u32,
    /// 1 if the line was longer than there is room for.
    cut: u32,
    inside: u32,
    back: u32,
    depth: u32,
    /// 1 if this is a calendar file at all.
    pub known: u32,
    /// Events, tasks and others that had to be left out.
    pub lost: u32,
    /// Events that are there, but do not repeat as the file says, or last less long.
    pub partly: u32,
    /// Events in a time zone that is not known here.
    pub strange: u32,
    /// Events whose time may be an hour off, because only today's time zone is known.
    pub unsure: u32,

    // The event that is being read.
    event: Event,
    start: Stamp,
    end: Stamp,
    /// Zero, or one more than the minutes it lasts.
    lasts: u32,
    bad: u32,
    cancelled: u32,
    unclear: u32,
    strangely: u32,
    count: u32,
    last_day: Stamp,
    /// The rule says these itself, if they are not zero.
    month_day: i32,
    month: u32,
    /// The number before the weekday in the rule, such as 2 or -1.
    number: i32,
    skips: [Stamp; SKIPS],
    /// The day that this event stands in for, in one that repeats.
    instead: Stamp,
}

/// What a finished event means for the others.
#[derive(Clone, Copy)]
pub struct Found {
    pub event: Event,
    /// Zero, or one more than the day on which the event with the same key does not happen,
    /// because this one takes its place.
    pub instead: u32,
    /// 1 if nothing takes that place: it was cancelled. Then there is no event to add.
    pub gone: u32,
}

impl Found {
    pub const NONE: Self = Found { event: Event::new(), instead: 0, gone: 0 };
}

impl Reader {
    pub fn start(&mut self) {
        self.line.clear();
        self.ended = 0;
        self.cut = 0;
        self.inside = OUTSIDE;
        self.depth = 0;
        self.known = 0;
        self.lost = 0;
        self.partly = 0;
        self.strange = 0;
        self.unsure = 0;
    }

    /// Takes the next byte of the file. `out` gets an event when one is complete, and then
    /// the answer is true.
    pub fn push(&mut self, byte: u8, here: Here, out: &mut Found) -> bool {
        match byte {
            b'\r' => return false,
            b'\n' => {
                // A second one means that the line is empty, so it cannot go on.
                let done = self.ended != 0 && self.read_line(here, out);
                self.ended = 1;
                return done;
            }
            _ => {}
        }
        let mut done = false;
        if self.ended != 0 {
            self.ended = 0;
            if byte == b' ' || byte == b'\t' {
                return false;
            }
            done = self.read_line(here, out);
        }
        if self.line.room() > 0 {
            self.line.push(byte);
        } else {
            self.cut = 1;
        }
        done
    }

    /// The file is over. Its last line may have no end.
    pub fn finish(&mut self, here: Here, out: &mut Found) -> bool {
        let done = self.read_line(here, out);
        // An event without an end was cut off.
        if self.inside == EVENT || self.inside == ALARM {
            self.lost += 1;
        }
        self.inside = OUTSIDE;
        done
    }

    fn read_line(&mut self, here: Here, out: &mut Found) -> bool {
        let line = self.line;
        let cut = self.cut != 0;
        self.line.clear();
        self.cut = 0;
        let mut text = line.bytes();
        // Some programs put a mark at the start of a file that says it is UTF-8.
        while !text.is_empty() && text[0] >= 0x80 {
            text = &text[1..];
        }
        let name_end = parts_end(text, true);
        let colon = parts_end(text, false);
        if colon == text.len() {
            return false;
        }
        let name = &text[..name_end];
        let given = &text[name_end..colon];
        let value = &text[colon + 1..];
        if same_word(name, b"BEGIN") {
            self.begin(value);
        } else if same_word(name, b"END") {
            return self.end(value, here, out);
        } else if self.inside == EVENT {
            self.property(name, given, value, cut);
        } else if self.inside == ALARM && same_word(name, b"TRIGGER") {
            self.trigger(given, value);
        }
        false
    }

    fn begin(&mut self, what: &[u8]) {
        match self.inside {
            OTHER => self.depth = self.depth.saturating_add(1),
            OUTSIDE if same_word(what, b"VCALENDAR") => {
                self.inside = CALENDAR;
                self.known = 1;
            }
            CALENDAR if same_word(what, b"VEVENT") => {
                self.inside = EVENT;
                self.clear_event();
            }
            EVENT if same_word(what, b"VALARM") => self.inside = ALARM,
            inside => {
                if same_word(what, b"VTODO") || same_word(what, b"VJOURNAL") {
                    self.lost += 1;
                }
                self.back = inside;
                self.inside = OTHER;
                self.depth = 1;
            }
        }
    }

    fn end(&mut self, what: &[u8], here: Here, out: &mut Found) -> bool {
        match self.inside {
            OTHER => {
                self.depth -= 1;
                if self.depth == 0 {
                    self.inside = self.back;
                }
            }
            ALARM => self.inside = EVENT,
            EVENT if same_word(what, b"VEVENT") => {
                self.inside = CALENDAR;
                let found = self.put_together(here, out);
                if found {
                    self.partly += self.unclear;
                    self.strange += self.strangely;
                } else {
                    self.lost += 1;
                }
                return found;
            }
            CALENDAR => self.inside = OUTSIDE,
            _ => {}
        }
        false
    }

    fn clear_event(&mut self) {
        self.event = Event::new();
        self.start = NO_STAMP;
        self.end = NO_STAMP;
        self.lasts = 0;
        self.bad = 0;
        self.cancelled = 0;
        self.unclear = 0;
        self.strangely = 0;
        self.count = 0;
        self.last_day = NO_STAMP;
        self.month_day = 0;
        self.month = 0;
        self.number = 0;
        self.instead = NO_STAMP;
    }

    fn property(&mut self, name: &[u8], given: &[u8], value: &[u8], cut: bool) {
        if same_word(name, b"SUMMARY") {
            read_text(&mut self.event.title, value);
        } else if same_word(name, b"LOCATION") {
            read_text(&mut self.event.place, value);
        } else if same_word(name, b"UID") {
            self.event.key = read_key(value);
        } else if same_word(name, b"COLOR") {
            self.event.colour = read_colour(value);
        } else if same_word(name, b"DTSTART") {
            match read_stamp(given, value) {
                Some(stamp) => self.start = stamp,
                None => self.bad = 1,
            }
        } else if same_word(name, b"DTEND") {
            match read_stamp(given, value) {
                Some(stamp) => self.end = stamp,
                None => self.bad = 1,
            }
        } else if same_word(name, b"DURATION") {
            match read_length(value) {
                Some(minutes) if minutes >= 0 => self.lasts = minutes as u32 + 1,
                _ => self.bad = 1,
            }
        } else if same_word(name, b"RRULE") {
            // Two rules for one event are more than there is room for.
            if self.event.repeat != NEVER || cut || !self.rule(given, value) {
                self.unclear = 1;
            }
        } else if same_word(name, b"RDATE") || same_word(name, b"EXRULE") {
            self.unclear = 1;
        } else if same_word(name, b"EXDATE") {
            self.skip(given, value);
            if cut {
                self.unclear = 1;
            }
        } else if same_word(name, b"RECURRENCE-ID") {
            match read_stamp(given, value) {
                Some(stamp) => self.instead = stamp,
                None => self.bad = 1,
            }
        } else if same_word(name, b"STATUS") && same_word(value, b"CANCELLED") {
            self.cancelled = 1;
        }
    }

    /// Days on which it does not happen, with commas between them.
    fn skip(&mut self, given: &[u8], value: &[u8]) {
        let mut rest = value;
        loop {
            let end = find_byte(rest, b',');
            let at = self.event.skip_count as usize;
            match read_stamp(given, &rest[..end]) {
                Some(stamp) if at < SKIPS => {
                    self.skips[at] = stamp;
                    self.event.skip_count += 1;
                }
                _ => self.unclear = 1,
            }
            if end == rest.len() {
                return;
            }
            rest = &rest[end + 1..];
        }
    }

    /// Such as `FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE`. Returns false if it asks for something
    /// that an [`Event`] cannot do. Then it does not repeat at all, which is better than on
    /// the wrong days.
    fn rule(&mut self, given: &[u8], value: &[u8]) -> bool {
        let (mut repeat, mut every, mut by_day) = (NEVER, 1, 0);
        let mut monday_first = true;
        let mut rest = value;
        loop {
            let end = find_byte(rest, b';');
            let part = &rest[..end];
            let middle = find_byte(part, b'=');
            if middle < part.len() {
                let (name, value) = (&part[..middle], &part[middle + 1..]);
                if same_word(name, b"FREQ") {
                    repeat = if same_word(value, b"DAILY") {
                        DAILY
                    } else if same_word(value, b"WEEKLY") {
                        WEEKLY
                    } else if same_word(value, b"MONTHLY") {
                        MONTHLY
                    } else if same_word(value, b"YEARLY") {
                        YEARLY
                    } else {
                        return false;
                    };
                } else if same_word(name, b"INTERVAL") {
                    match read_number(value) {
                        Some(number) if number > 0 => every = number,
                        _ => return false,
                    }
                } else if same_word(name, b"COUNT") {
                    match read_number(value) {
                        Some(number) if number > 0 => self.count = number,
                        _ => return false,
                    }
                } else if same_word(name, b"UNTIL") {
                    match read_stamp(given, value) {
                        Some(stamp) => self.last_day = stamp,
                        None => return false,
                    }
                } else if same_word(name, b"BYDAY") {
                    match self.read_days(value) {
                        Some(days) => by_day = days,
                        None => return false,
                    }
                } else if same_word(name, b"BYMONTHDAY") {
                    match read_signed(value) {
                        Some(day) => self.month_day = day,
                        None => return false,
                    }
                } else if same_word(name, b"BYMONTH") {
                    match read_number(value) {
                        Some(month) => self.month = month,
                        None => return false,
                    }
                } else if same_word(name, b"WKST") {
                    monday_first = same_word(value, b"MO");
                } else {
                    return false;
                }
            }
            if end == rest.len() {
                break;
            }
            rest = &rest[end + 1..];
        }
        match repeat {
            NEVER => return false,
            // Every second week means other days if the week starts on another one.
            WEEKLY if self.number != 0 || every > 1 && !monday_first => return false,
            // Daily on some weekdays is the same as weekly on them.
            DAILY if by_day != 0 && self.number == 0 && every == 1 => repeat = WEEKLY,
            MONTHLY if by_day.count_ones() == 1 && self.number != 0 => repeat = WEEKDAY,
            DAILY | MONTHLY | YEARLY if by_day != 0 => return false,
            _ => {}
        }
        self.event.repeat = repeat;
        self.event.every = every;
        self.event.days = by_day;
        true
    }

    /// Such as `MO,WE` or `-1FR`.
    fn read_days(&mut self, value: &[u8]) -> Option<u32> {
        let mut days = 0;
        let mut rest = value;
        loop {
            let end = find_byte(rest, b',');
            let part = &rest[..end];
            if part.len() < 2 {
                return None;
            }
            let (number, name) = part.split_at(part.len() - 2);
            if !number.is_empty() {
                match read_signed(number) {
                    Some(number) if matches!(number, 1..=4 | -1) => self.number = number,
                    _ => return None,
                }
            }
            let mut day = 0;
            while !same_word(name, day_name(day).bytes()) {
                day += 1;
                if day == 7 {
                    return None;
                }
            }
            days |= 1 << day;
            if end == rest.len() {
                return Some(days);
            }
            rest = &rest[end + 1..];
        }
    }

    /// When the reminder comes. Only the first one counts.
    fn trigger(&mut self, given: &[u8], value: &[u8]) {
        let from_end = has_word(given, b"RELATED=END");
        let Some(minutes) = read_length(value) else { return };
        let before = -minutes;
        if self.event.reminds == 0 && !from_end && before >= -(DAY as i32) && before <= EARLIEST {
            self.event.reminds = 1;
            self.event.before = before;
        }
    }

    /// Checks what was read, now that all of it is there.
    fn put_together(&mut self, here: Here, out: &mut Found) -> bool {
        // Birthdays may lie before the time that counts begin here. Without a start, the year is
        // zero, and there is nothing to move.
        if self.start.year != 0
            && self.start.year < 1970
            && self.event.repeat == YEARLY
            && self.event.every == 1
        {
            let leap = self.start.day == 29 && self.start.month == 2;
            self.start.year = if leap { 1972 } else { 1970 };
            self.unclear |= (self.count != 0) as u32;
            if self.end.year != 0 && self.end.month < self.start.month {
                self.end.year = self.start.year + 1;
            } else if self.end.year != 0 {
                self.end.year = self.start.year;
            }
        }
        if self.bad != 0 || !self.start.is_possible() {
            return false;
        }
        if self.cancelled != 0 && !self.instead.is_possible() {
            return false;
        }
        let event = &mut self.event;
        event.whole_day = self.start.whole_day;
        event.start = self.start.minutes(here);
        self.strangely = (self.start.zone == STRANGE) as u32;
        event.length = if self.end.year != 0 {
            if !self.end.is_possible() {
                return false;
            }
            let end = self.end.minutes(here);
            if end < event.start {
                return false;
            }
            end - event.start
        } else if self.lasts != 0 {
            self.lasts - 1
        } else if event.whole_day != 0 {
            DAY
        } else {
            0
        };
        if event.whole_day != 0 {
            let whole = event.length.div_ceil(DAY) * DAY;
            event.length = if whole == 0 { DAY } else { whole };
        }
        if event.length > LONGEST {
            event.length = LONGEST;
            self.unclear = 1;
        }
        let first = event.start / DAY;
        let [d, m, y] = date(first);
        // The rule may only repeat what the start says already.
        let other_day = self.month_day != 0 && self.month_day != d as i32
            || self.month_day != 0 && event.repeat < MONTHLY
            || self.month != 0 && (self.month != m || event.repeat != YEARLY)
            || event.repeat == WEEKLY && event.days != 0 && event.days & 1 << weekday(first) == 0
            || event.repeat == WEEKDAY && !is_number_right(event, self.number, d, length(m, y));
        if other_day {
            event.repeat = NEVER;
            self.unclear = 1;
        }
        if event.repeat == WEEKDAY {
            event.last = (self.number < 0) as u32;
        }
        event.settle();
        if event.repeat != NEVER && self.count != 0 {
            event.stop_after(self.count);
        } else if event.repeat != NEVER && self.last_day.year != 0 {
            if !self.last_day.is_possible() {
                // So far away that it makes no difference.
                event.until = if self.last_day.year < 1970 { first } else { 0 };
            } else {
                let last = self.last_day.minutes(here);
                let day = last / DAY;
                let too_late = self.last_day.whole_day == 0 && last % DAY < event.start % DAY;
                event.until = if too_late && day > first { day - 1 } else { day };
                if event.until < first {
                    event.until = first;
                }
            }
        }
        let count = event.skip_count as usize;
        event.skip_count = 0;
        let mut i = 0;
        while i < count {
            if self.skips[i].is_possible() {
                event.skip(self.skips[i].minutes(here) / DAY);
            }
            i += 1;
        }
        if event.key == 0 {
            event.key = make_key(event.title.bytes(), event.start as u64);
        }
        self.unsure += self.start.is_unsure(here) as u32;
        out.event = *event;
        out.instead = 0;
        out.gone = self.cancelled;
        if self.instead.is_possible() {
            out.instead = self.instead.minutes(here) / DAY + 1;
        }
        event.is_sound()
    }
}

/// True if the start is on the second Tuesday, or whatever the rule says.
fn is_number_right(event: &Event, number: i32, day: u32, length: u32) -> bool {
    if event.days != 1 << weekday(event.start / DAY) {
        return false;
    }
    if number < 0 { day + 7 > length } else { (day - 1) / 7 + 1 == number as u32 }
}

impl Stamp {
    fn is_possible(&self) -> bool {
        self.year >= 1970 && self.year <= LAST_YEAR
    }

    /// True if the clock there says the same as the clock here, as far as anybody knows.
    fn is_like(&self, here: Here) -> bool {
        match self.zone {
            _ if self.whole_day != 0 => true,
            LOCAL | STRANGE => true,
            UTC => false,
            // Without a chosen city, the same time now has to be enough.
            city => !here.is_sure() && zones::ahead(city - CITY, here.now) == here.zone,
        }
    }

    /// True if the clocks here may change between today and then, and nobody told when.
    fn is_unsure(&self, here: Here) -> bool {
        !self.is_like(here) && !here.is_sure()
    }

    /// Minutes since 1970 on the clock here. Only for possible ones.
    fn minutes(&self, here: Here) -> u32 {
        let wall = (days(self.day, self.month, self.year) * DAY + self.minute) as i64;
        let local = if self.is_like(here) {
            wall
        } else {
            let there = if self.zone == UTC {
                0
            } else {
                let city = self.zone - CITY;
                let about = wall - zones::ahead(city, here.now) as i64;
                let about = if about < 0 { 0 } else { about as u64 * 60 };
                zones::ahead(city, about) as i64
            };
            wall - there + here.ahead(wall - there)
        };
        if local < 0 { 0 } else { local as u32 }
    }
}

// ---- The pieces of a line ----

/// The end of the name (at `;` or `:`) or of everything before the value (at `:`). Between
/// quotes, neither of them counts.
fn parts_end(text: &[u8], of_name: bool) -> usize {
    let mut quoted = 0u32;
    let mut i = 0;
    while i < text.len() {
        let byte = text[i];
        if byte == b':' && quoted == 0 || byte == b';' && of_name {
            return i;
        }
        // As a number, because the GPU compiler got a `bool` here wrong.
        quoted ^= (byte == b'"') as u32;
        i += 1;
    }
    text.len()
}

/// True if one of the things between semicolons is this.
fn has_word(text: &[u8], word: &[u8]) -> bool {
    let mut rest = text;
    loop {
        let end = find_byte(rest, b';');
        if same_word(&rest[..end], word) {
            return true;
        }
        if end == rest.len() {
            return false;
        }
        rest = &rest[end + 1..];
    }
}

fn read_number(text: &[u8]) -> Option<u32> {
    if text.is_empty() || text.len() > 9 {
        return None;
    }
    let mut value = 0;
    let mut i = 0;
    while i < text.len() {
        if !is_digit(text[i]) {
            return None;
        }
        value = value * 10 + (text[i] - b'0') as u32;
        i += 1;
    }
    Some(value)
}

fn read_signed(text: &[u8]) -> Option<i32> {
    if text.is_empty() {
        return None;
    }
    match text[0] {
        b'-' => read_number(&text[1..]).map(|value| -(value as i32)),
        b'+' => read_number(&text[1..]).map(|value| value as i32),
        _ => read_number(text).map(|value| value as i32),
    }
}

/// Such as `20261218`, `20261218T090000` or `20261218T080000Z`. `given` can say in which time
/// zone, such as `;TZID=Europe/Amsterdam`.
fn read_stamp(given: &[u8], text: &[u8]) -> Option<Stamp> {
    if text.len() < 8 {
        return None;
    }
    let mut stamp = NO_STAMP;
    stamp.year = read_number(&text[..4])?;
    stamp.month = read_number(&text[4..6])?;
    stamp.day = read_number(&text[6..8])?;
    if stamp.year == 0 || stamp.month < 1 || stamp.month > 12 {
        return None;
    }
    if stamp.day < 1 || stamp.day > length(stamp.month, stamp.year) {
        return None;
    }
    if text.len() == 8 {
        stamp.whole_day = 1;
        return Some(stamp);
    }
    if text.len() < 15 || text.len() > 16 || text[8] != b'T' {
        return None;
    }
    let (hour, minute) = (read_number(&text[9..11])?, read_number(&text[11..13])?);
    let second = read_number(&text[13..15])?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    stamp.minute = hour * 60 + minute;
    if text.len() == 16 {
        if text[15] != b'Z' {
            return None;
        }
        stamp.zone = UTC;
    } else {
        stamp.zone = read_zone(given);
    }
    Some(stamp)
}

/// Finds the city of `;TZID=Europe/Amsterdam`.
fn read_zone(given: &[u8]) -> u32 {
    let mut rest = given;
    loop {
        let end = find_byte(rest, b';');
        let part = &rest[..end];
        if part.len() > 5 && same_word(&part[..5], b"TZID=") {
            return find_city(&part[5..]);
        }
        if end == rest.len() {
            return LOCAL;
        }
        rest = &rest[end + 1..];
    }
}

fn find_city(name: &[u8]) -> u32 {
    // Only what comes after the last slash counts, without quotes.
    let mut city = Text::<32>::new();
    let mut i = 0;
    while i < name.len() {
        match name[i] {
            b'/' => city.clear(),
            b'"' => {}
            b'_' => city.push(b' '),
            byte => city.push(byte),
        }
        i += 1;
    }
    let city = city.bytes();
    if same_word(city, b"UTC") || same_word(city, b"GMT") {
        return UTC;
    }
    let mut i = 0;
    while i < CITIES.len() {
        if same_word(city, zone_name(CITIES[i].name).bytes()) {
            return CITY + i as u32;
        }
        i += 1;
    }
    STRANGE
}

/// What files call the zone of a city, which is named after another one for some.
fn zone_name(city: Words) -> Words {
    let is = |name: &[u8]| same_word(city.bytes(), name);
    if is(b"Beijing") {
        words!("Shanghai")
    } else if is(b"Chatham Islands") {
        words!("Chatham")
    } else if is(b"Delhi") {
        words!("Kolkata")
    } else if is(b"Lord Howe Island") {
        words!("Lord Howe")
    } else if is(b"St John's") {
        words!("St Johns")
    } else {
        city
    }
}

/// A length such as `PT1H30M`, `-P1D` or `P2W`, in minutes.
fn read_length(text: &[u8]) -> Option<i32> {
    let (mut i, mut sign) = (0, 1);
    if !text.is_empty() && matches!(text[0], b'-' | b'+') {
        sign = if text[0] == b'-' { -1 } else { 1 };
        i = 1;
    }
    if i >= text.len() || text[i] != b'P' {
        return None;
    }
    i += 1;
    // In seconds. No part can be so large that the sum does not fit.
    let (mut all, mut in_time, mut parts) = (0u64, false, 0);
    while i < text.len() {
        if text[i] == b'T' && !in_time {
            in_time = true;
            i += 1;
            continue;
        }
        let from = i;
        while i < text.len() && is_digit(text[i]) {
            i += 1;
        }
        let value = read_number(&text[from..i])? as u64;
        if i == text.len() {
            return None;
        }
        all += value
            * match (text[i], in_time) {
                (b'W', false) => 7 * 86_400,
                (b'D', false) => 86_400,
                (b'H', true) => 3600,
                (b'M', true) => 60,
                (b'S', true) => 1,
                _ => return None,
            };
        parts += 1;
        i += 1;
    }
    let minutes = all / 60;
    if parts == 0 || parts > 5 || minutes > i32::MAX as u64 / 2 {
        return None;
    }
    Some(sign * minutes as i32)
}

/// Takes out the marks that a file puts before commas and others.
fn read_text(name: &mut Text<64>, value: &[u8]) {
    let mut plain = Text::<LINE>::new();
    let mut i = 0;
    while i < value.len() {
        let mut byte = value[i];
        if byte == b'\\' && i + 1 < value.len() {
            i += 1;
            byte = if value[i] | 0x20 == b'n' { b' ' } else { value[i] };
        }
        plain.push(byte);
        i += 1;
    }
    set_name(name, plain.bytes());
}

// ---- Keys ----

/// The name that this program gives its events is their key in letters. Others are turned
/// into a number that is as good as certain to be different for each.
fn read_key(text: &[u8]) -> u64 {
    if text.len() == 21 && same_word(&text[16..], b"@chos") {
        let (mut key, mut i) = (0u64, 0);
        while i < 16 {
            let digit = match text[i] {
                byte @ b'0'..=b'9' => byte - b'0',
                byte @ b'a'..=b'f' => byte - b'a' + 10,
                _ => return make_key(text, 0),
            };
            key = key << 4 | digit as u64;
            i += 1;
        }
        return key;
    }
    make_key(text, 0)
}

/// The "FNV-1a" recipe, with a number put in as well.
pub fn make_key(text: &[u8], number: u64) -> u64 {
    let mut key = 0xcbf2_9ce4_8422_2325 ^ number.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut i = 0;
    while i < text.len() {
        key = (key ^ text[i] as u64).wrapping_mul(0x100_0000_01b3);
        i += 1;
    }
    if key == 0 { 1 } else { key }
}

// ---- Names ----

const fn day_name(day: u32) -> Words {
    match day {
        0 => words!("MO"),
        1 => words!("TU"),
        2 => words!("WE"),
        3 => words!("TH"),
        4 => words!("FR"),
        5 => words!("SA"),
        _ => words!("SU"),
    }
}

/// A name of the web that is close to each of the [`crate::theme::ACCENTS`].
const fn colour_name(colour: u32) -> Words {
    match colour {
        0 => words!("steelblue"),
        1 => words!("teal"),
        2 => words!("forestgreen"),
        3 => words!("orange"),
        4 => words!("tomato"),
        5 => words!("hotpink"),
        6 => words!("slateblue"),
        _ => words!("slategray"),
    }
}

fn read_colour(name: &[u8]) -> u32 {
    let mut colour = crate::agenda::COLOURS;
    while colour > 0 {
        colour -= 1;
        if same_word(name, colour_name(colour).bytes()) {
            return colour;
        }
    }
    0
}

// ---- Writing ----

/// The most bytes that [`write_event`] needs.
pub const ROOM: usize = 2048;

pub fn write_head(out: &mut Text<ROOM>) {
    out.add(b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//chos//Calendar//EN\r\n");
}

pub fn write_end(out: &mut Text<ROOM>) {
    out.add(b"END:VCALENDAR\r\n");
}

/// Adds one event. `now` is the time of writing, in seconds since 1970.
pub fn write_event(event: &Event, now: u64, out: &mut Text<ROOM>) {
    out.add(b"BEGIN:VEVENT\r\nUID:");
    let mut shift = 64;
    while shift > 0 {
        shift -= 4;
        let digit = (event.key >> shift & 15) as u8;
        out.push(if digit < 10 { b'0' + digit } else { b'a' + digit - 10 });
    }
    out.add(b"@chos\r\nDTSTAMP:");
    write_time((now / 60) as u32, out);
    out.add(b"Z\r\nDTSTART");
    write_stamp(event, event.start, out);
    out.add(b"\r\n");
    if event.length > 0 {
        out.add(b"DTEND");
        write_stamp(event, event.start + event.length, out);
        out.add(b"\r\n");
    }
    if event.repeat != NEVER {
        write_rule(event, out);
    }
    let mut i = 0;
    while i < event.skip_count as usize {
        out.add(b"EXDATE");
        write_stamp(event, event.skips[i] * DAY + event.start % DAY, out);
        out.add(b"\r\n");
        i += 1;
    }
    write_text(b"SUMMARY:", event.title.bytes(), out);
    if !event.place.is_empty() {
        write_text(b"LOCATION:", event.place.bytes(), out);
    }
    out.add(b"COLOR:");
    out.add(colour_name(event.colour).bytes());
    out.add(b"\r\n");
    if event.reminds != 0 {
        out.add(b"BEGIN:VALARM\r\nACTION:DISPLAY\r\n");
        write_text(b"DESCRIPTION:", event.title.bytes(), out);
        out.add(if event.before > 0 { b"TRIGGER:-PT".as_slice() } else { b"TRIGGER:PT" });
        out.number(event.before.unsigned_abs() as u64);
        out.add(b"M\r\nEND:VALARM\r\n");
    }
    out.add(b"END:VEVENT\r\n");
}

fn write_rule(event: &Event, out: &mut Text<ROOM>) {
    out.add(b"RRULE:FREQ=");
    out.add(match event.repeat {
        DAILY => b"DAILY".as_slice(),
        WEEKLY => b"WEEKLY",
        MONTHLY | WEEKDAY => b"MONTHLY",
        _ => b"YEARLY",
    });
    if event.every > 1 {
        out.add(b";INTERVAL=");
        out.number(event.every as u64);
    }
    let first = event.start / DAY;
    if event.repeat == WEEKDAY {
        out.add(b";BYDAY=");
        if event.last != 0 {
            out.add(b"-1");
        } else {
            out.number((date(first)[0] as u64 - 1) / 7 + 1);
        }
        out.add(day_name(weekday(first)).bytes());
    }
    if event.repeat == WEEKLY {
        out.add(b";BYDAY");
        let mut day = 0;
        let mut mark = b'=';
        while day < 7 {
            if event.days & 1 << day != 0 {
                out.push(mark);
                out.add(day_name(day).bytes());
                mark = b',';
            }
            day += 1;
        }
    }
    if event.until != 0 {
        // A new line, because all seven days take up most of this one.
        out.add(b"\r\n ;UNTIL=");
        if event.whole_day != 0 {
            write_date(event.until, out);
        } else {
            write_time(event.until * DAY + event.start % DAY, out);
        }
    }
    out.add(b"\r\n");
}

fn write_stamp(event: &Event, at: u32, out: &mut Text<ROOM>) {
    if event.whole_day != 0 {
        out.add(b";VALUE=DATE:");
        write_date(at / DAY, out);
    } else {
        out.push(b':');
        write_time(at, out);
    }
}

fn write_date(day: u32, out: &mut Text<ROOM>) {
    let [d, m, y] = date(day);
    out.number_right(y as u64, 4, b'0');
    out.number_right(m as u64, 2, b'0');
    out.number_right(d as u64, 2, b'0');
}

fn write_time(at: u32, out: &mut Text<ROOM>) {
    write_date(at / DAY, out);
    out.push(b'T');
    out.number_right((at / 60 % 24) as u64, 2, b'0');
    out.number_right((at % 60) as u64, 2, b'0');
    out.add(b"00");
}

/// Lines may not be longer than 75 bytes, so a long one goes on in the next after a space.
fn write_text(name: &[u8], text: &[u8], out: &mut Text<ROOM>) {
    out.add(name);
    let mut used = name.len();
    let mut i = 0;
    while i < text.len() {
        // Never in the middle of a letter, or between a mark and what it is for.
        if used > 70 && !chos_shell::text::is_middle(text[i]) {
            out.add(b"\r\n ");
            used = 1;
        }
        if matches!(text[i], b',' | b';' | b'\\') {
            out.push(b'\\');
            used += 1;
        }
        out.push(text[i]);
        used += 1;
        i += 1;
    }
    out.add(b"\r\n");
}
