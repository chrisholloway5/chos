//! Events in a calendar: when they are, how they repeat and when to remind of them.
//!
//! Days are counted from 1 January 1970 and times in minutes since then, both on the local
//! clock. An event never moves when the clock does.

use chos_shell::text::{Text, decode, encode};

use crate::dates::{date, days, length};
use crate::geom::{max, min};

pub const DAY: u32 = 24 * 60;
/// The longest an event can last.
pub const LONGEST: u32 = 31 * DAY;
/// The last year that events can be in.
pub const LAST_YEAR: u32 = 2199;
/// The most single days that can be taken out of an event that repeats.
pub const SKIPS: usize = 16;
/// The longest time between an event and its reminder.
pub const EARLIEST: i32 = 28 * DAY as i32;
pub const COLOURS: u32 = 8;

// How an event repeats.
pub const NEVER: u32 = 0;
pub const DAILY: u32 = 1;
pub const WEEKLY: u32 = 2;
/// On the same date of the month. Months without that date are left out.
pub const MONTHLY: u32 = 3;
/// On the same weekday of the month, such as the second Tuesday.
pub const WEEKDAY: u32 = 4;
pub const YEARLY: u32 = 5;
pub const REPEATS: u32 = 6;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Event {
    /// Tells it from the others when the same file is read again.
    pub key: u64,
    pub start: u32,
    /// In minutes. Whole days if `whole_day` is set.
    pub length: u32,
    pub whole_day: u32,
    pub repeat: u32,
    /// Every second, third or later day, week, month or year.
    pub every: u32,
    /// For [`WEEKLY`]: one bit for each day, from Monday.
    pub days: u32,
    /// For [`WEEKDAY`]: 1 for the last one of the month.
    pub last: u32,
    /// The last day on which it can start, or zero for ever.
    pub until: u32,
    /// 1 if there is a reminder, which comes `before` minutes ahead. Below zero is after it
    /// started, such as at 9 o'clock on a whole day.
    pub reminds: u32,
    pub before: i32,
    /// A position in [`crate::theme::ACCENTS`].
    pub colour: u32,
    pub skip_count: u32,
    /// Days on which it does not start after all.
    pub skips: [u32; SKIPS],
    pub title: Text<64>,
    pub place: Text<64>,
}

/// From 0 for Monday. Day 0 was a Thursday.
pub const fn weekday(day: u32) -> u32 {
    (day + 3) % 7
}

/// The number of a week that starts on Monday.
const fn week(day: u32) -> u32 {
    (day + 3) / 7
}

/// The months since the year 0.
const fn month_number(month: u32, year: u32) -> u32 {
    year * 12 + month - 1
}

/// The same date some months later, or the last day of that month if it is shorter.
pub fn add_months(day: u32, months: i32) -> u32 {
    let [d, m, y] = date(day);
    let first = month_number(1, 1970) as i32;
    let last = month_number(12, LAST_YEAR) as i32;
    let to = min(max(month_number(m, y) as i32 + months, first), last) as u32;
    let (m, y) = (to % 12 + 1, to / 12);
    days(min(d as i32, length(m, y) as i32) as u32, m, y)
}

/// A day and what the rules need to know about it.
#[derive(Clone, Copy)]
pub struct Day {
    pub number: u32,
    /// The day of the month.
    pub date: u32,
    /// The months since the year 0.
    pub month: u32,
    /// How many days its month has.
    pub length: u32,
}

impl Day {
    pub fn new(number: u32) -> Day {
        let [d, m, y] = date(number);
        Day { number, date: d, month: month_number(m, y), length: length(m, y) }
    }
}

impl Default for Event {
    fn default() -> Self {
        Event::new()
    }
}

impl Event {
    pub const fn new() -> Event {
        Event {
            key: 0,
            start: 0,
            length: 60,
            whole_day: 0,
            repeat: NEVER,
            every: 1,
            days: 0,
            last: 0,
            until: 0,
            reminds: 0,
            before: 0,
            colour: 0,
            skip_count: 0,
            skips: [0; SKIPS],
            title: Text::new(),
            place: Text::new(),
        }
    }

    fn skipped(&self, day: u32) -> bool {
        let mut i = 0;
        while i < self.skip_count as usize {
            if self.skips[i] == day {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Takes one day out. Returns false if there is no room to remember it.
    pub fn skip(&mut self, day: u32) -> bool {
        if self.skipped(day) {
            return true;
        }
        if self.skip_count as usize == SKIPS {
            return false;
        }
        self.skips[self.skip_count as usize] = day;
        self.skip_count += 1;
        true
    }

    /// True if it starts on this day.
    pub fn starts_on(&self, day: u32) -> bool {
        self.starts(&Day::new(day), &Day::new(self.start / DAY))
    }

    /// The same for who asks about many days, and works them out only once. `first` is the
    /// day of [`Event::start`].
    pub fn starts(&self, day: &Day, first: &Day) -> bool {
        if day.number < first.number {
            return false;
        }
        let there = day.number == first.number
            || (self.until == 0 || day.number <= self.until) && self.repeats(day, first);
        there && !self.skipped(day.number)
    }

    /// The same for a day after the first one.
    fn repeats(&self, day: &Day, first: &Day) -> bool {
        let every = max(self.every as i32, 1) as u32;
        let months = day.month - first.month;
        match self.repeat {
            DAILY => (day.number - first.number).is_multiple_of(every),
            WEEKLY => {
                self.days & 1 << weekday(day.number) != 0
                    && (week(day.number) - week(first.number)).is_multiple_of(every)
            }
            MONTHLY => day.date == first.date && months.is_multiple_of(every),
            YEARLY => {
                day.date == first.date
                    && months.is_multiple_of(12)
                    && (months / 12).is_multiple_of(every)
            }
            WEEKDAY if weekday(day.number) == weekday(first.number) => {
                let right = if self.last != 0 {
                    day.date + 7 > day.length
                } else {
                    (day.date - 1) / 7 == (first.date - 1) / 7
                };
                right && months.is_multiple_of(every)
            }
            _ => false,
        }
    }

    /// How many days after the one it starts on it is still there.
    pub fn more_days(&self) -> u32 {
        (self.start % DAY + max(self.length as i32, 1) as u32 - 1) / DAY
    }

    /// Makes the rules agree with the day it starts on.
    pub fn settle(&mut self) {
        let first = self.start / DAY;
        let [d, m, y] = date(first);
        if self.repeat == WEEKLY {
            self.days |= 1 << weekday(first);
        }
        // Not every month has a fifth one, so that means the last.
        if self.repeat == WEEKDAY && d > 28 {
            self.last = 1;
        }
        if d + 7 <= length(m, y) {
            self.last = 0;
        }
        if self.until != 0 && self.until < first {
            self.until = first;
        }
    }

    /// Ends the repeating after it happened `count` times.
    pub fn stop_after(&mut self, count: u32) {
        let first = self.start / DAY;
        let every = max(self.every as i32, 1) as u32;
        // Nothing happens that often before the last year.
        let end = days(31, 12, LAST_YEAR);
        let more = min(max(count as i32, 1), 100_000) as u32 - 1;
        let last = match self.repeat {
            DAILY => first as u64 + more as u64 * every as u64,
            WEEKLY => self.last_weekly(first, every, more),
            MONTHLY | WEEKDAY | YEARLY => self.last_monthly(first, every, more, end) as u64,
            _ => first as u64,
        };
        self.until = if last < end as u64 { last as u32 } else { end };
    }

    fn last_weekly(&self, first: u32, every: u32, more: u32) -> u64 {
        let days = self.days | 1 << weekday(first);
        let each = days.count_ones();
        let monday = first as i64 - weekday(first) as i64;
        // What is left of the first week counts too.
        let before = (days & ((1 << weekday(first)) - 1)).count_ones();
        let number = before + more;
        let (weeks, mut left) = (number / each, number % each);
        let mut day = 0;
        while day < 6 {
            if days & 1 << day != 0 {
                if left == 0 {
                    break;
                }
                left -= 1;
            }
            day += 1;
        }
        (monday + weeks as i64 * every as i64 * 7 + day as i64) as u64
    }

    /// Goes from month to month, because some do not have the day.
    fn last_monthly(&self, first: u32, every: u32, more: u32, end: u32) -> u32 {
        let [d, m, y] = date(first);
        let by = if self.repeat == YEARLY { every as u64 * 12 } else { every as u64 };
        let mut month = month_number(m, y) as u64;
        let (mut left, mut last) = (more, first);
        while left > 0 {
            month += by;
            if month > month_number(12, LAST_YEAR) as u64 {
                return end;
            }
            let (m, y) = (month as u32 % 12 + 1, month as u32 / 12);
            let there = if self.repeat != WEEKDAY {
                if d > length(m, y) {
                    continue;
                }
                d
            } else {
                // The first such weekday of the month, and then whole weeks on.
                let start = weekday(days(1, m, y));
                let one = (weekday(first) + 7 - start) % 7 + 1;
                let mut there = one + (d - 1) / 7 * 7;
                while self.last != 0 && there + 7 <= length(m, y) {
                    there += 7;
                }
                while there > length(m, y) {
                    there -= 7;
                }
                there
            };
            last = days(there, m, y);
            left -= 1;
        }
        last
    }

    /// The start of the one whose reminder comes after `from` and no later than `to`, or
    /// zero.
    pub fn due(&self, from: u32, to: u32) -> u32 {
        if self.reminds == 0 {
            return 0;
        }
        let low = from as i64 + self.before as i64;
        let high = to as i64 + self.before as i64;
        if high < 0 {
            return 0;
        }
        let mut day = if low < 0 { 0 } else { low as u32 / DAY };
        while day <= high as u32 / DAY {
            let start = day * DAY + self.start % DAY;
            if start as i64 > low && start as i64 <= high && self.starts_on(day) {
                return start;
            }
            day += 1;
        }
        0
    }

    /// True if everything in it is possible.
    pub fn is_sound(&self) -> bool {
        self.start / DAY <= days(31, 12, LAST_YEAR)
            && self.length <= LONGEST
            && self.repeat < REPEATS
            && self.every >= 1
            && self.days < 1 << 7
            && self.colour < COLOURS
            && self.skip_count as usize <= SKIPS
            && self.before >= -(DAY as i32)
            && self.before <= EARLIEST
            && (self.whole_day == 0 || self.start.is_multiple_of(DAY))
            && (self.whole_day == 0 || self.length > 0 && self.length.is_multiple_of(DAY))
    }
}

/// Puts text from outside in a short name: whole letters only, and all on one line.
pub fn set_name(name: &mut Text<64>, text: &[u8]) {
    name.clear();
    let mut at = 0;
    while at < text.len() {
        let letter = decode(&text[at..]);
        let code = if letter.code < 32 || letter.code == 127 { b' ' as u32 } else { letter.code };
        let mut bytes = [0u8; 4];
        let len = encode(code, &mut bytes);
        if len > name.room() {
            return;
        }
        name.add(&bytes[..len]);
        at += max(letter.len as i32, 1) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(d: u32, m: u32, y: u32, repeat: u32) -> Event {
        let mut event = Event::new();
        event.start = days(d, m, y) * DAY + 9 * 60;
        event.repeat = repeat;
        event.settle();
        event
    }

    /// The first days on which it starts, as `day.month`.
    fn starts(event: &Event, count: usize) -> Vec<String> {
        let first = event.start / DAY;
        let found = (first..first + 4000).filter(|&day| event.starts_on(day)).take(count);
        found.map(date).map(|[d, m, _]| format!("{d}.{m}")).collect()
    }

    #[test]
    fn events_repeat_as_they_should() {
        assert_eq!(starts(&event(18, 12, 2026, NEVER), 9), ["18.12"]);
        let mut daily = event(30, 12, 2026, DAILY);
        daily.every = 3;
        assert_eq!(starts(&daily, 3), ["30.12", "2.1", "5.1"]);
        // Friday, with Monday added, every second week.
        let mut weekly = event(18, 12, 2026, WEEKLY);
        weekly.days |= 1;
        weekly.every = 2;
        assert_eq!(starts(&weekly, 4), ["18.12", "28.12", "1.1", "11.1"]);
        assert_eq!(starts(&event(31, 12, 2026, MONTHLY), 4), ["31.12", "31.1", "31.3", "31.5"]);
        // The third Friday, and the last Thursday.
        assert_eq!(starts(&event(18, 12, 2026, WEEKDAY), 3), ["18.12", "15.1", "19.2"]);
        let mut last = event(31, 12, 2026, WEEKDAY);
        assert_eq!(last.last, 1);
        assert_eq!(starts(&last, 4), ["31.12", "28.1", "25.2", "25.3"]);
        last.start = days(24, 12, 2026) * DAY;
        last.settle();
        assert_eq!(last.last, 0, "the 24th is not the last Thursday");
        assert_eq!(starts(&event(29, 2, 2028, YEARLY), 3), ["29.2", "29.2", "29.2"]);
    }

    #[test]
    fn single_days_can_be_taken_out() {
        let mut daily = event(18, 12, 2026, DAILY);
        assert!(daily.skip(days(19, 12, 2026)));
        assert!(daily.skip(days(18, 12, 2026)));
        assert_eq!(starts(&daily, 2), ["20.12", "21.12"]);
        for day in 1..15 {
            assert!(daily.skip(days(day, 1, 2027)));
        }
        assert!(!daily.skip(days(20, 1, 2027)), "there is no more room");
        assert!(daily.skip(days(1, 1, 2027)), "but it is out already");
    }

    /// Counting on the fingers gives the same last day.
    #[test]
    fn it_stops_after_so_many_times() {
        let all = [(18, 12, 2026), (31, 1, 2027), (29, 2, 2028), (4, 1, 2027), (1, 8, 2027)];
        for (d, m, y) in all {
            for repeat in DAILY..REPEATS {
                for every in 1..4 {
                    for more_days in [0, 0b001_0101, 0b111_1111] {
                        let mut event = event(d, m, y, repeat);
                        event.every = every;
                        event.days |= more_days;
                        let first = event.start / DAY;
                        let far = first + if repeat == YEARLY { 60_000 } else { 3000 };
                        let end = days(31, 12, LAST_YEAR);
                        let far = far.min(end);
                        let each: Vec<u32> =
                            (first..far).filter(|&day| event.starts_on(day)).take(6).collect();
                        for (i, &day) in each.iter().enumerate() {
                            event.stop_after(i as u32 + 1);
                            let what = format!("{d}.{m}.{y} {repeat} {every} {more_days} {i}");
                            assert_eq!(date(event.until), date(day), "{what}");
                        }
                    }
                }
            }
        }
        for repeat in DAILY..REPEATS {
            let mut event = event(18, 12, 2026, repeat);
            event.every = u32::MAX;
            event.stop_after(u32::MAX);
            assert!(date(event.until)[2] <= LAST_YEAR);
        }
    }

    #[test]
    fn reminders_come_once_for_each_time() {
        let mut daily = event(18, 12, 2026, DAILY);
        daily.reminds = 1;
        for before in [0, 15, DAY as i32, 3 * DAY as i32 + 5, -540, EARLIEST] {
            daily.before = before;
            let first = daily.start - DAY;
            let mut came = Vec::new();
            // The clock does not go by in single minutes when there is much to do.
            for now in (first..first + 4 * DAY).step_by(7) {
                let start = daily.due(now - 7, now);
                if start != 0 {
                    assert!((now as i32 - (start as i32 - before)) < 7);
                    came.push(start);
                }
            }
            assert!(came.len() >= 2 && came.windows(2).all(|two| two[1] == two[0] + DAY));
        }
        // Nothing comes before the day that counts begin.
        let mut early = event(1, 1, 1970, NEVER);
        early.reminds = 1;
        early.before = 2 * DAY as i32;
        assert_eq!(early.due(0, 60), 0);
    }

    #[test]
    fn months_can_be_added() {
        let add = |d, m, y, by| date(add_months(days(d, m, y), by));
        assert_eq!(add(31, 1, 2027, 1), [28, 2, 2027]);
        assert_eq!(add(18, 12, 2026, 1), [18, 1, 2027]);
        assert_eq!(add(18, 1, 2027, -1), [18, 12, 2026]);
        assert_eq!(add(1, 1, 1970, -5), [1, 1, 1970]);
        assert_eq!(add(1, 12, LAST_YEAR, 9), [1, 12, LAST_YEAR]);
    }

    #[test]
    fn names_stay_whole() {
        let mut name = Text::new();
        set_name(&mut name, b"a\nb\tc\xc3\xa9");
        assert_eq!(name.bytes(), b"a b c\xc3\xa9");
        set_name(&mut name, &[0xff; 100]);
        assert!(core::str::from_utf8(name.bytes()).is_ok());
        set_name(&mut name, "\u{e9}".repeat(40).as_bytes());
        assert_eq!(name.len(), 64);
        set_name(&mut name, "x\u{20ac}".repeat(40).as_bytes());
        assert!(core::str::from_utf8(name.bytes()).is_ok());
    }
}
