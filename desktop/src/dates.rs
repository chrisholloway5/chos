//! Dates and times in words. Times are counted in minutes since 1970 on the local clock.

use chos_shell::text::Text;

use crate::words;
use crate::words::Words;

const DAY: u32 = 24 * 60;

/// Day, month and year of a day counted from 1 January 1970.
pub fn date(days: u32) -> [u32; 3] {
    // Years are counted from March, so that the leap day comes last. 719,468 days
    // lie between 1 March of the year 0 and 1 January 1970.
    let days = days + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * from_march + 2) / 5 + 1;
    let month = if from_march < 10 { from_march + 3 } else { from_march - 9 };
    let year = era * 400 + year_of_era + (month <= 2) as u32;
    [day, month, year]
}

/// How many days a month has, from 1 to 12.
pub const fn length(month: u32, year: u32) -> u32 {
    let leap = year.is_multiple_of(4) && !year.is_multiple_of(100) || year.is_multiple_of(400);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The day counted from 1 January 1970: [`date`] the other way round. The year must not be
/// before 1970.
pub fn days(day: u32, month: u32, year: u32) -> u32 {
    let year = if month <= 2 { year - 1 } else { year };
    let from_march = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * from_march + 2) / 5 + day - 1;
    let (era, year_of_era) = (year / 400, year % 400);
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The name of a weekday. The first day of 1970 was a Thursday, which is day 0 here.
pub const fn day_name(days: u32) -> Words {
    match days % 7 {
        0 => words!("Thursday"),
        1 => words!("Friday"),
        2 => words!("Saturday"),
        3 => words!("Sunday"),
        4 => words!("Monday"),
        5 => words!("Tuesday"),
        _ => words!("Wednesday"),
    }
}

/// The name of a month, from 1 to 12.
pub const fn month_name(month: u32) -> Words {
    match month {
        1 => words!("January"),
        2 => words!("February"),
        3 => words!("March"),
        4 => words!("April"),
        5 => words!("May"),
        6 => words!("June"),
        7 => words!("July"),
        8 => words!("August"),
        9 => words!("September"),
        10 => words!("October"),
        11 => words!("November"),
        _ => words!("December"),
    }
}

/// Such as `14:05`, or `2:05 pm` on a clock with half days.
pub fn time<const N: usize>(minutes: u32, half_days: bool, out: &mut Text<N>) {
    let (hour, minute) = (minutes / 60 % 24, minutes % 60);
    if half_days {
        out.number((hour as u64 + 11) % 12 + 1);
    } else {
        out.number_right(hour as u64, 2, b'0');
    }
    out.push(b':');
    out.number_right(minute as u64, 2, b'0');
    if half_days {
        out.add(if hour < 12 { b" am" } else { b" pm" });
    }
}

/// In one of the [`crate::state::DATE_FORMS`]: `Fri 18 Dec`, `18/12/2026` or `2026-12-18`.
pub fn short<const N: usize>(minutes: u32, form: u32, out: &mut Text<N>) {
    let days = minutes / DAY;
    let [day, month, year] = date(days);
    match form {
        0 => {
            out.add(&day_name(days).bytes()[..3]);
            out.push(b' ');
            out.number(day as u64);
            out.push(b' ');
            out.add(&month_name(month).bytes()[..3]);
        }
        1 => {
            out.number_right(day as u64, 2, b'0');
            out.push(b'/');
            out.number_right(month as u64, 2, b'0');
            out.push(b'/');
            out.number(year as u64);
        }
        _ => {
            out.number(year as u64);
            out.push(b'-');
            out.number_right(month as u64, 2, b'0');
            out.push(b'-');
            out.number_right(day as u64, 2, b'0');
        }
    }
}

/// Such as `Friday 18 December 2026`.
pub fn long<const N: usize>(minutes: u32, out: &mut Text<N>) {
    let days = minutes / DAY;
    let [day, month, year] = date(days);
    out.add(day_name(days).bytes());
    out.push(b' ');
    out.number(day as u64);
    out.push(b' ');
    out.add(month_name(month).bytes());
    out.push(b' ');
    out.number(year as u64);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_right() {
        assert_eq!(date(0), [1, 1, 1970]);
        assert_eq!(date(59), [1, 3, 1970]);
        assert_eq!(date(11_016), [29, 2, 2000]);
        assert_eq!(date(11_017), [1, 3, 2000]);
        assert_eq!(date(20_805), [18, 12, 2026]);
        // Every day follows the one before it, for 100 years.
        let mut last = date(0);
        for day in 1..36_525 {
            let now = date(day);
            let next_day = now == [last[0] + 1, last[1], last[2]] && now[0] <= 31;
            let next_month = now == [1, last[1] + 1, last[2]] && last[0] >= 28;
            let next_year = now == [1, 1, last[2] + 1] && last[..2] == [31, 12];
            assert!(next_day || next_month || next_year, "{last:?} then {now:?}");
            assert_eq!(days(now[0], now[1], now[2]), day);
            if next_month || next_year {
                assert_eq!(last[0], length(last[1], last[2]));
            }
            last = now;
        }
    }

    #[test]
    fn dates_and_times_in_words() {
        let words = |write: &dyn Fn(&mut Text<64>)| {
            let mut out = Text::new();
            write(&mut out);
            String::from_utf8(out.bytes().to_vec()).unwrap()
        };
        let at = 20_805 * DAY + 14 * 60 + 5;
        assert_eq!(words(&|out| time(at, false, out)), "14:05");
        assert_eq!(words(&|out| time(at, true, out)), "2:05 pm");
        assert_eq!(words(&|out| time(5, true, out)), "12:05 am");
        assert_eq!(words(&|out| time(12 * 60, true, out)), "12:00 pm");
        assert_eq!(words(&|out| short(at, 0, out)), "Fri 18 Dec");
        assert_eq!(words(&|out| short(at, 1, out)), "18/12/2026");
        assert_eq!(words(&|out| short(at, 2, out)), "2026-12-18");
        assert_eq!(words(&|out| long(at, out)), "Friday 18 December 2026");
    }
}
