//! Dates, and when a timetable next comes round.
//!
//! Local time is counted in seconds since the start of 1970, as the clock on the
//! wall shows it. Comparing with that clock, rather than with UTC, is what makes
//! the change to and from summer time come out right: see [`crate::task`].

use crate::text::{Text, find, next_word, parse_number, parse_time, words};

pub const DAY_SECONDS: i64 = 86_400;
/// The end of the year 9999. Later times count as this one.
pub const LAST: i64 = 253_402_300_799;
/// For a timetable that has no next time.
pub const NEVER: i64 = i64::MAX;

words! {
    /// The days, from Sunday, which is 0.
    Weekday {
        Sunday = b"sun", Monday = b"mon", Tuesday = b"tue", Wednesday = b"wed",
        Thursday = b"thu", Friday = b"fri", Saturday = b"sat",
    }
}

words! {
    /// What sets a task off.
    Kind {
        /// One time only, at `at`.
        Once = b"once",
        /// Again and again, `every_ms` apart.
        Every = b"every",
        /// At `second` of every day.
        Daily = b"daily",
        /// At `second` on the days in `days`, where bit 0 is Sunday.
        Weekly = b"weekly",
        /// At `second` on day `days` of the month. If the month is shorter, on its
        /// last day.
        Monthly = b"monthly",
        /// When chos has started.
        Startup = b"startup",
        /// When the kernel reports the event with the task's event name.
        Event = b"event",
    }
}

/// When a task runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct When {
    pub kind: Kind,
    pub second: u32,
    pub days: u32,
    unused: u32,
    pub every_ms: u64,
    pub at: i64,
}

impl When {
    pub const EMPTY: When =
        When { kind: Kind::Once, second: 0, days: 0, unused: 0, every_ms: 0, at: 0 };

    /// True if this goes by the clock on the wall.
    pub fn uses_clock(&self) -> bool {
        matches!(self.kind, Kind::Once | Kind::Daily | Kind::Weekly | Kind::Monthly)
    }

    /// The first time after `local`, or [`NEVER`].
    pub fn next(&self, local: i64) -> i64 {
        let local = local.clamp(0, LAST);
        let today = local / DAY_SECONDS;
        let second = self.second as i64;
        match self.kind {
            Kind::Once if self.at > local => self.at,
            Kind::Daily | Kind::Weekly => {
                // Today's time may have passed, so this can be a week from now.
                let mut day = today;
                while day <= today + 7 {
                    let at = day * DAY_SECONDS + second;
                    let listed = self.kind == Kind::Daily || self.days >> weekday(day) & 1 != 0;
                    if at > local && listed {
                        return at;
                    }
                    day += 1;
                }
                NEVER
            }
            Kind::Monthly => {
                let (mut year, mut month, _) = date(today);
                let mut tries = 0;
                while tries < 2 {
                    let day = self.days.min(days_in(year, month));
                    let at = day_number(year, month, day) * DAY_SECONDS + second;
                    if at > local {
                        return at;
                    }
                    (year, month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
                    tries += 1;
                }
                NEVER
            }
            _ => NEVER,
        }
    }

    /// Writes it the way [`When::parse`] reads it, except for the event's name.
    pub fn write<const N: usize>(&self, out: &mut Text<N>) {
        out.add(self.kind.word());
        match self.kind {
            Kind::Once => {
                out.push(b' ');
                write_minute(self.at, out);
            }
            Kind::Every => {
                out.push(b' ');
                out.exact_time(self.every_ms);
            }
            Kind::Weekly => {
                let mut mark = b' ';
                let mut day = 0;
                while let Some(name) = Weekday::from_number(day) {
                    if self.days >> day & 1 != 0 {
                        out.push(mark);
                        out.add(name.word());
                        mark = b',';
                    }
                    day += 1;
                }
            }
            Kind::Monthly => {
                out.push(b' ');
                out.number(self.days as u64);
            }
            Kind::Daily | Kind::Startup | Kind::Event => {}
        }
        if matches!(self.kind, Kind::Daily | Kind::Weekly | Kind::Monthly) {
            out.push(b' ');
            write_time(self.second, out);
        }
    }

    /// Reads the value of `when`. An event's name is put in `event`.
    pub fn parse<'a>(text: &'a [u8], event: &mut &'a [u8]) -> Option<When> {
        let mut rest = text;
        let mut when = When { kind: Kind::from_word(next_word(&mut rest, b' '))?, ..When::EMPTY };
        match when.kind {
            Kind::Once => {
                let day = parse_date(next_word(&mut rest, b' '))?;
                when.at = day * DAY_SECONDS + parse_clock(next_word(&mut rest, b' '))? as i64;
            }
            Kind::Every => {
                when.every_ms = parse_time(next_word(&mut rest, b' '))?;
                // A shorter wait is a job for a service, not a timetable.
                if when.every_ms < 1000 || when.every_ms > 365 * crate::text::DAY {
                    return None;
                }
            }
            Kind::Daily => when.second = parse_clock(next_word(&mut rest, b' '))?,
            Kind::Weekly => {
                let mut list = next_word(&mut rest, b' ');
                loop {
                    let word = next_word(&mut list, b',');
                    if word.is_empty() {
                        break;
                    }
                    when.days |= 1 << Weekday::from_word(word)? as u32;
                }
                if when.days == 0 {
                    return None;
                }
                when.second = parse_clock(next_word(&mut rest, b' '))?;
            }
            Kind::Monthly => {
                let day = parse_number(next_word(&mut rest, b' '))?;
                if !(1..=31).contains(&day) {
                    return None;
                }
                when.days = day as u32;
                when.second = parse_clock(next_word(&mut rest, b' '))?;
            }
            Kind::Startup => {}
            Kind::Event => *event = next_word(&mut rest, b' '),
        }
        if next_word(&mut rest, b' ').is_empty() { Some(when) } else { None }
    }
}

/// The day of the week, where 0 is Sunday.
fn weekday(day: i64) -> i64 {
    (day + 4) % 7
}

fn days_in(year: u32, month: u32) -> u32 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 => 28 + leap as u32,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since the start of 1970.
fn day_number(year: u32, month: u32, day: u32) -> i64 {
    // Counting years from 1 March puts the leap day at the end of a year.
    let years = if month > 2 { year } else { year - 1 } as i64;
    let months = if month > 2 { month - 3 } else { month + 9 } as i64;
    let leap_days = years / 4 - years / 100 + years / 400;
    years * 365 + leap_days + (153 * months + 2) / 5 + day as i64 - 1 - 719_468
}

/// Year, month and day of a number of days since the start of 1970.
fn date(day: i64) -> (u32, u32, u32) {
    let shifted = day as u32 + 719_468; // Days since 1 March of the year 0.
    let in_era = shifted % 146_097; // One era is 400 years.
    let year = (in_era - in_era / 1460 + in_era / 36_524 - in_era / 146_096) / 365;
    let from_march = in_era - (365 * year + year / 4 - year / 100);
    let index = (5 * from_march + 2) / 153; // The month, with March as 0.
    let month = if index < 10 { index + 3 } else { index - 9 };
    let year = shifted / 146_097 * 400 + year + (month <= 2) as u32;
    (year, month, from_march - (153 * index + 2) / 5 + 1)
}

/// Reads `2026-12-24`.
fn parse_date(text: &[u8]) -> Option<i64> {
    if text.len() != 10 || text[4] != b'-' || text[7] != b'-' {
        return None;
    }
    let year = parse_number(&text[..4])? as u32;
    let month = parse_number(&text[5..7])? as u32;
    let day = parse_number(&text[8..])? as u32;
    if year < 1970 || !(1..=12).contains(&month) || !(1..=days_in(year, month)).contains(&day) {
        return None;
    }
    Some(day_number(year, month, day))
}

/// Reads `02:30` as seconds since midnight.
fn parse_clock(text: &[u8]) -> Option<u32> {
    let colon = find(text, b':');
    if colon == 0 || colon > 2 || text.len() != colon + 3 {
        return None;
    }
    let hour = parse_number(&text[..colon])?;
    let minute = parse_number(&text[colon + 1..])?;
    if hour > 23 || minute > 59 { None } else { Some((hour * 3600 + minute * 60) as u32) }
}

fn write_time<const N: usize>(second: u32, out: &mut Text<N>) {
    out.digits(second as u64 / 3600, 2);
    out.push(b':');
    out.digits(second as u64 / 60 % 60, 2);
}

/// Writes a local time as `2026-12-24 18:00`.
pub fn write_minute<const N: usize>(local: i64, out: &mut Text<N>) {
    let local = local.clamp(0, LAST);
    let (year, month, day) = date(local / DAY_SECONDS);
    out.digits(year as u64, 4);
    out.push(b'-');
    out.digits(month as u64, 2);
    out.push(b'-');
    out.digits(day as u64, 2);
    out.push(b' ');
    write_time((local % DAY_SECONDS) as u32, out);
}

/// The same with seconds.
pub fn write_second<const N: usize>(local: i64, out: &mut Text<N>) {
    write_minute(local, out);
    out.push(b':');
    out.digits((local.clamp(0, LAST) % 60) as u64, 2);
}

/// Writes the start of a `crontab` line, or returns false if cron has no way to
/// say this.
pub fn write_cron<const N: usize>(when: &When, out: &mut Text<N>) -> bool {
    match when.kind {
        Kind::Startup => {
            out.add(b"@reboot");
            return true;
        }
        Kind::Every => {
            let minutes = when.every_ms / crate::text::MINUTE;
            let whole = when.every_ms.is_multiple_of(crate::text::MINUTE) && minutes > 0;
            // Cron starts counting again every hour and every day, so only lengths
            // that fit a whole number of times are the same there.
            if whole && minutes < 60 && 60 % minutes == 0 {
                out.add(b"*/");
                out.number(minutes);
                out.add(b" * * * *");
            } else if whole && minutes.is_multiple_of(60) && 1440 % minutes == 0 {
                out.add(b"0 */");
                out.number(minutes / 60);
                out.add(b" * * *");
            } else {
                return false;
            }
            return true;
        }
        Kind::Daily | Kind::Weekly => {}
        // Cron leaves out months without this day, and we do not.
        Kind::Monthly if when.days <= 28 => {}
        _ => return false,
    }
    out.number(when.second as u64 / 60 % 60);
    out.push(b' ');
    out.number(when.second as u64 / 3600);
    out.push(b' ');
    if when.kind == Kind::Monthly {
        out.number(when.days as u64);
    } else {
        out.push(b'*');
    }
    out.add(b" * ");
    if when.kind != Kind::Weekly {
        out.push(b'*');
        return true;
    }
    let mut left = when.days;
    while left != 0 {
        out.number(left.trailing_zeros() as u64);
        left &= left - 1;
        if left != 0 {
            out.push(b',');
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Option<When> {
        When::parse(text.as_bytes(), &mut &b""[..])
    }

    fn at(text: &str) -> i64 {
        parse(&format!("once {text}")).unwrap().at
    }

    fn next(when: &str, after: &str) -> String {
        let next = parse(when).unwrap().next(at(after));
        if next == NEVER {
            return "never".into();
        }
        let mut out = Text::<32>::new();
        write_minute(next, &mut out);
        format!("{out:?}")
    }

    #[test]
    fn every_day_survives_the_trip() {
        let (mut year, mut month, mut day) = (1970, 1, 1);
        for number in 0..=LAST / DAY_SECONDS {
            assert_eq!(date(number), (year, month, day));
            assert_eq!(day_number(year, month, day), number);
            day += 1;
            if day > days_in(year, month) {
                (day, month) = (1, month + 1);
            }
            if month > 12 {
                (month, year) = (1, year + 1);
            }
        }
        assert_eq!((year, month, day), (10_000, 1, 1));
    }

    #[test]
    fn the_next_time_is_found() {
        // 18 December 2026 is a Friday.
        assert_eq!(next("daily 02:30", "2026-12-18 02:29"), "2026-12-18 02:30");
        assert_eq!(next("daily 02:30", "2026-12-18 02:30"), "2026-12-19 02:30");
        assert_eq!(next("weekly fri 09:00", "2026-12-18 08:00"), "2026-12-18 09:00");
        assert_eq!(next("weekly fri 09:00", "2026-12-18 09:00"), "2026-12-25 09:00");
        assert_eq!(next("weekly mon,thu 09:00", "2026-12-18 09:00"), "2026-12-21 09:00");
        assert_eq!(next("monthly 31 04:00", "2027-01-31 04:00"), "2027-02-28 04:00");
        assert_eq!(next("monthly 31 04:00", "2028-01-31 04:00"), "2028-02-29 04:00");
        assert_eq!(next("monthly 1 00:00", "2026-12-18 02:30"), "2027-01-01 00:00");
        assert_eq!(next("once 2026-12-24 18:00", "2026-12-18 02:30"), "2026-12-24 18:00");
        assert_eq!(next("once 2026-12-24 18:00", "2026-12-24 18:00"), "never");
        assert_eq!(next("startup", "2026-12-24 18:00"), "never");
    }

    #[test]
    fn nonsense_is_refused() {
        for bad in [
            "",
            "daily",
            "daily 24:00",
            "daily 02:60",
            "daily 2:3",
            "daily 02:30 extra",
            "weekly 09:00",
            "weekly , 09:00",
            "weekly funday 09:00",
            "weekly mon",
            "monthly 0 04:00",
            "monthly 32 04:00",
            "once 2026-02-29 18:00",
            "once 2026-13-01 18:00",
            "once 18:00",
            "every",
            "every 0s",
            "every 999ms",
            "every 366d",
            "startup now",
            "event a b",
            "hourly",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn timetables_are_written_as_they_are_read() {
        for (text, cron) in [
            ("once 2026-12-24 18:00", ""),
            ("every 15m", "*/15 * * * *"),
            ("every 2h", "0 */2 * * *"),
            ("every 5h", ""),
            ("every 7m", ""),
            ("every 30s", ""),
            ("daily 02:30", "30 2 * * *"),
            ("weekly mon,thu 09:05", "5 9 * * 1,4"),
            ("monthly 1 04:00", "0 4 1 * *"),
            ("monthly 31 04:00", ""),
            ("startup", "@reboot"),
        ] {
            let when = parse(text).unwrap();
            let mut out = Text::<64>::new();
            when.write(&mut out);
            assert_eq!(format!("{out:?}"), text);
            out.clear();
            assert_eq!(write_cron(&when, &mut out), !cron.is_empty(), "{text}");
            assert_eq!(format!("{out:?}"), cron);
        }
    }
}
