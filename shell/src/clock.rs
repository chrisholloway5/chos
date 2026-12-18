//! Turns seconds since 1970 into dates people can read.

use crate::text::Text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Date {
    pub year: u32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 is Sunday.
    pub weekday: u32,
    /// 1 to 366.
    pub day_of_year: u32,
}

/// Times after the year 9999 show as the end of that year.
const LAST: u64 = 253_402_300_799;

/// The number of days from 1 January 1970 to a date from that day on. The other way round
/// from [`date`].
pub fn days(year: u32, month: u32, day: u32) -> u32 {
    // A year that starts on 1 March, as below.
    let (year, index) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let leaps = year / 4 - year / 100 + year / 400;
    365 * year + leaps + (153 * index + 2) / 5 + day - 1 - 719_468
}

/// `zone` is how many minutes the local time is ahead of UTC.
pub fn date(seconds: u64, zone: i32) -> Date {
    let capped = if seconds > LAST { LAST } else { seconds };
    let moved = capped as i64 + zone as i64 * 60;
    let local = if moved < 0 { 0 } else { moved as u64 };
    let days = (local / 86_400) as u32;
    let rest = (local % 86_400) as u32;

    // Counting years from 1 March puts the leap day at the end of a year.
    let shifted = days + 719_468; // Days since 1 March of the year 0.
    let era = shifted / 146_097; // One era is 400 years.
    let in_era = shifted % 146_097;
    let year_of_era = (in_era - in_era / 1460 + in_era / 36_524 - in_era / 146_096) / 365;
    let from_march = in_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let index = (5 * from_march + 2) / 153; // Month, with March as 0.
    let day = from_march - (153 * index + 2) / 5 + 1;
    let month = if index < 10 { index + 3 } else { index - 9 };
    let year = era * 400 + year_of_era + (month <= 2) as u32;
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let day_of_year = if month > 2 { from_march + 60 + leap as u32 } else { from_march - 306 + 1 };
    Date {
        year,
        month,
        day,
        hour: rest / 3600,
        minute: rest / 60 % 60,
        second: rest % 60,
        weekday: (days + 4) % 7,
        day_of_year,
    }
}

pub fn month_name(month: u32) -> &'static [u8] {
    match month {
        1 => b"January",
        2 => b"February",
        3 => b"March",
        4 => b"April",
        5 => b"May",
        6 => b"June",
        7 => b"July",
        8 => b"August",
        9 => b"September",
        10 => b"October",
        11 => b"November",
        _ => b"December",
    }
}

pub fn day_name(weekday: u32) -> &'static [u8] {
    match weekday {
        0 => b"Sunday",
        1 => b"Monday",
        2 => b"Tuesday",
        3 => b"Wednesday",
        4 => b"Thursday",
        5 => b"Friday",
        _ => b"Saturday",
    }
}

fn two<const N: usize>(out: &mut Text<N>, value: u32) {
    out.number_right(value as u64, 2, b'0');
}

/// Adds the name of the time zone, such as UTC or UTC+05:30.
fn zone_name<const N: usize>(zone: i32, out: &mut Text<N>) {
    out.add(b"UTC");
    if zone != 0 {
        out.push(if zone < 0 { b'-' } else { b'+' });
        two(out, zone.unsigned_abs() / 60);
        out.push(b':');
        two(out, zone.unsigned_abs() % 60);
    }
}

/// Writes a date the way `date +FORMAT` does. Returns false if the format has a
/// code this does not know.
pub fn format<const N: usize>(format: &[u8], seconds: u64, zone: i32, out: &mut Text<N>) -> bool {
    let d = date(seconds, zone);
    let mut at = 0;
    while at < format.len() {
        let byte = format[at];
        at += 1;
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        if at == format.len() {
            return false;
        }
        match format[at] {
            b'Y' => out.number(d.year as u64),
            b'y' => two(out, d.year % 100),
            b'm' => two(out, d.month),
            b'd' => two(out, d.day),
            b'e' => out.number_right(d.day as u64, 2, b' '),
            b'H' => two(out, d.hour),
            b'I' => two(out, (d.hour + 11) % 12 + 1),
            b'M' => two(out, d.minute),
            b'S' => two(out, d.second),
            b'p' => out.add(if d.hour < 12 { b"AM" } else { b"PM" }),
            b'j' => out.number_right(d.day_of_year as u64, 3, b'0'),
            b'A' => out.add(day_name(d.weekday)),
            b'a' => out.add(&day_name(d.weekday)[..3]),
            b'B' => out.add(month_name(d.month)),
            b'b' => out.add(&month_name(d.month)[..3]),
            b's' => out.number(seconds),
            b'Z' => zone_name(zone, out),
            b'F' => {
                out.number(d.year as u64);
                out.push(b'-');
                two(out, d.month);
                out.push(b'-');
                two(out, d.day);
            }
            b'T' => {
                two(out, d.hour);
                out.push(b':');
                two(out, d.minute);
                out.push(b':');
                two(out, d.second);
            }
            b'n' => out.push(b'\n'),
            b'%' => out.push(b'%'),
            _ => return false,
        }
        at += 1;
    }
    true
}
