//! Cities, their distance from UTC, and when their clocks go forward and back.
//!
//! Source: the tz database that IANA publishes, release 2026f, read on 18 December 2026. Only
//! the rules that count from then on are here, so this must not be used for earlier times.
//! Governments change such rules at short notice, and then this table needs a new release.
//! `desktop/tests/data/zones.txt` has every change until 2040, worked out by another program.

use crate::dates;
use crate::words;
use crate::words::Words;

/// Where the table comes from, for the screen.
pub const SOURCE: Words = words!("Time zones: IANA tz database 2026f, read on 18 December 2026.");

pub struct City {
    pub name: Words,
    /// Minutes ahead of UTC in winter.
    ahead: i16,
    /// A position in [`RULES`] plus one, or zero if the clocks never change.
    rule: u8,
}

/// When summer time starts and ends.
struct Rule {
    start: Change,
    end: Change,
    /// How far the clocks go forward, in minutes.
    by: u8,
    /// It is summer time without a break until then, in seconds since 1970.
    stays: u64,
}

/// The `week`th time that this weekday comes in a month. The fifth means the last.
#[derive(Clone, Copy)]
struct Change {
    month: u8,
    week: u8,
    /// Sunday is 0.
    day: u8,
    /// Minutes after midnight on the clock before the change. It may be another day.
    minute: i16,
}

const fn rule(start: [i16; 4], end: [i16; 4], by: u8) -> Rule {
    Rule { start: change(start), end: change(end), by, stays: 0 }
}

const fn change([month, week, day, minute]: [i16; 4]) -> Change {
    Change { month: month as u8, week: week as u8, day: day as u8, minute }
}

const fn city(name: Words, ahead: i16, rule: u8) -> City {
    City { name, ahead, rule }
}

const RULES: [Rule; 15] = [
    // Amsterdam, Berlin, Brussels and others.
    rule([3, 5, 0, 120], [10, 5, 0, 180], 60),
    // Anchorage, Chicago, Denver and others.
    rule([3, 2, 0, 120], [11, 1, 0, 120], 60),
    // Athens, Bucharest, Helsinki and others.
    rule([3, 5, 0, 180], [10, 5, 0, 240], 60),
    // Auckland.
    rule([9, 5, 0, 120], [4, 1, 0, 180], 60),
    // Azores.
    rule([3, 5, 0, 0], [10, 5, 0, 60], 60),
    // Beirut.
    rule([3, 5, 0, 0], [10, 5, 0, 0], 60),
    // Cairo.
    rule([4, 5, 5, 0], [10, 5, 4, 1440], 60),
    // Chatham Islands.
    rule([9, 5, 0, 165], [4, 1, 0, 225], 60),
    // Dublin, Lisbon, London.
    rule([3, 5, 0, 60], [10, 5, 0, 120], 60),
    // Havana. Cuba leaves out the winter of 2026 and keeps summer time until 7 November 2027.
    Rule { stays: 1_825_563_600, ..rule([3, 2, 0, 0], [11, 1, 0, 60], 60) },
    // Jerusalem.
    rule([3, 4, 4, 1560], [10, 5, 0, 120], 60),
    // Lord Howe Island.
    rule([10, 1, 0, 120], [4, 1, 0, 120], 30),
    // Melbourne, Sydney.
    rule([10, 1, 0, 120], [4, 1, 0, 180], 60),
    // Nuuk.
    rule([3, 5, 0, -60], [10, 5, 0, 0], 60),
    // Santiago.
    rule([9, 1, 6, 1440], [4, 1, 6, 1440], 60),
];

/// In the order of the alphabet.
pub const CITIES: [City; 79] = [
    city(words!("Amsterdam"), 60, 1),
    city(words!("Anchorage"), -540, 2),
    city(words!("Athens"), 120, 3),
    city(words!("Auckland"), 720, 4),
    city(words!("Azores"), -60, 5),
    city(words!("Bangkok"), 420, 0),
    city(words!("Beijing"), 480, 0),
    city(words!("Beirut"), 120, 6),
    city(words!("Berlin"), 60, 1),
    city(words!("Bogota"), -300, 0),
    city(words!("Brisbane"), 600, 0),
    city(words!("Brussels"), 60, 1),
    city(words!("Bucharest"), 120, 3),
    city(words!("Budapest"), 60, 1),
    city(words!("Buenos Aires"), -180, 0),
    city(words!("Cairo"), 120, 7),
    city(words!("Caracas"), -240, 0),
    city(words!("Casablanca"), 0, 0),
    city(words!("Chatham Islands"), 765, 8),
    city(words!("Chicago"), -360, 2),
    city(words!("Copenhagen"), 60, 1),
    city(words!("Darwin"), 570, 0),
    city(words!("Delhi"), 330, 0),
    city(words!("Denver"), -420, 2),
    city(words!("Dhaka"), 360, 0),
    city(words!("Dubai"), 240, 0),
    city(words!("Dublin"), 0, 9),
    city(words!("Halifax"), -240, 2),
    city(words!("Havana"), -300, 10),
    city(words!("Helsinki"), 120, 3),
    city(words!("Hong Kong"), 480, 0),
    city(words!("Honolulu"), -600, 0),
    city(words!("Istanbul"), 180, 0),
    city(words!("Jakarta"), 420, 0),
    city(words!("Jerusalem"), 120, 11),
    city(words!("Johannesburg"), 120, 0),
    city(words!("Kabul"), 270, 0),
    city(words!("Karachi"), 300, 0),
    city(words!("Kathmandu"), 345, 0),
    city(words!("Kyiv"), 120, 3),
    city(words!("Lagos"), 60, 0),
    city(words!("Lima"), -300, 0),
    city(words!("Lisbon"), 0, 9),
    city(words!("London"), 0, 9),
    city(words!("Lord Howe Island"), 630, 12),
    city(words!("Los Angeles"), -480, 2),
    city(words!("Madrid"), 60, 1),
    city(words!("Manila"), 480, 0),
    city(words!("Melbourne"), 600, 13),
    city(words!("Mexico City"), -360, 0),
    city(words!("Moscow"), 180, 0),
    city(words!("Mumbai"), 330, 0),
    city(words!("Nairobi"), 180, 0),
    city(words!("New York"), -300, 2),
    city(words!("Nuuk"), -120, 14),
    city(words!("Oslo"), 60, 1),
    city(words!("Paris"), 60, 1),
    city(words!("Perth"), 480, 0),
    city(words!("Phoenix"), -420, 0),
    city(words!("Prague"), 60, 1),
    city(words!("Reykjavik"), 0, 0),
    city(words!("Riyadh"), 180, 0),
    city(words!("Rome"), 60, 1),
    city(words!("Santiago"), -240, 15),
    city(words!("Sao Paulo"), -180, 0),
    city(words!("Seoul"), 540, 0),
    city(words!("Singapore"), 480, 0),
    city(words!("St John's"), -210, 2),
    city(words!("Stockholm"), 60, 1),
    city(words!("Sydney"), 600, 13),
    city(words!("Taipei"), 480, 0),
    city(words!("Tehran"), 210, 0),
    city(words!("Tokyo"), 540, 0),
    city(words!("Toronto"), -300, 2),
    city(words!("Vancouver"), -420, 0),
    city(words!("Vienna"), 60, 1),
    city(words!("Warsaw"), 60, 1),
    city(words!("Yangon"), 390, 0),
    city(words!("Zurich"), 60, 1),
];

impl Change {
    /// The minute since 1970 on the local clock at which it comes in this year.
    fn minute(self, year: u32) -> i64 {
        let first = dates::days(1, self.month as u32, year);
        // The first day of 1970 was a Thursday.
        let weekday = (first + 4) % 7;
        let mut day = first + (self.day as u32 + 7 - weekday) % 7 + (self.week as u32 - 1) * 7;
        if day >= first + dates::length(self.month as u32, year) {
            day -= 7;
        }
        day as i64 * 24 * 60 + self.minute as i64
    }
}

/// How many minutes the clocks of a city are ahead of UTC at a time in seconds since 1970.
pub fn ahead(city: u32, now: u64) -> i32 {
    let city = &CITIES[city as usize % CITIES.len()];
    let usual = city.ahead as i32;
    if city.rule == 0 {
        return usual;
    }
    let rule = &RULES[city.rule as usize - 1];
    let local = (now / 60) as i64 + usual as i64;
    let [_, _, year] = dates::date((local.max(0) / (24 * 60)) as u32);
    // The end is written down on the summer clock. South of the equator, summer ends early in
    // the year and starts late.
    let start = rule.start.minute(year);
    let end = rule.end.minute(year) - rule.by as i64;
    let in_year =
        if start < end { local >= start && local < end } else { local >= start || local < end };
    let summer = in_year || now < rule.stays;
    if summer { usual + rule.by as i32 } else { usual }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_in_order() {
        let names: Vec<_> = CITIES.iter().map(|c| c.name.bytes()).collect();
        assert!(names.is_sorted());
        assert!(CITIES.iter().all(|c| c.rule as usize <= RULES.len()));
    }

    /// Compares with a list that Python's `zoneinfo` made from the same release.
    #[test]
    fn every_change_until_2040_comes_at_the_right_second() {
        let file = include_str!("../tests/data/zones.txt");
        assert_eq!(file.lines().count(), CITIES.len());
        let mut changes = 0;
        for (line, city) in file.lines().zip(0..) {
            let mut parts = line.split('|');
            let name = parts.next().unwrap();
            assert_eq!(name.as_bytes(), CITIES[city as usize].name.bytes());
            let mut now: i32 = parts.next().unwrap().parse().unwrap();
            let mut from = 1_796_083_200; // 1 December 2026
            for part in parts.chain(["2208988800:0"]) {
                // The last one is 1 January 2040.
                let (at, next) = part.split_once(':').unwrap();
                let at: u64 = at.parse().unwrap();
                assert!(at > from);
                for moment in [from, from + 1, (from + at) / 2, at - 1] {
                    assert_eq!(ahead(city, moment), now, "{name} at {moment}");
                }
                (from, now) = (at, next.parse().unwrap());
                changes += 1;
            }
        }
        assert!(changes > 1000, "{changes}");
    }
}
