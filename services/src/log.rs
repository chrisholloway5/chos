//! The system log: what Windows shows in Event Viewer and Linux in `journalctl`.
//!
//! It has room for a fixed number of entries. When it is full, the oldest entry of
//! whichever source has the most makes room. So a noisy service pushes out its own
//! entries, and one with no more than [`SAFE`] entries never loses any.

use crate::text::{Name, Text, words};

pub const ENTRIES: usize = 1024;
/// 64 services, 32 tasks and the system itself.
pub const SOURCES: usize = 97;
/// The source for everything that is not about one service or task.
pub const SYSTEM: u32 = 96;
/// How many of its entries every source is sure to keep.
pub const SAFE: usize = ENTRIES / SOURCES;

words! {
    /// How bad it is, from best to worst.
    Level {
        Debug = b"debug",
        Info = b"info",
        Warning = b"warning",
        Error = b"error",
        Critical = b"critical",
    }
}

impl Level {
    /// The number `journalctl -p` uses, where lower is worse.
    pub fn number(self) -> u64 {
        [7, 6, 4, 3, 2][self as usize]
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Entry {
    /// Goes up by one for every entry, and is never used again.
    pub number: u64,
    /// Seconds since 1970, or 0 if the clock was not set yet.
    pub utc: u64,
    /// Milliseconds since the engine's clock began.
    pub up_ms: u64,
    pub level: Level,
    pub(crate) source: u32,
    /// Kept here because the source may have been removed since.
    pub name: Name,
    pub text: Text<160>,
    // Places in `entries`, counted from 1. Zero is none.
    older: u32,
    newer: u32,
    /// The next one from the same source.
    newer_same: u32,
    unused: u32,
}

/// All zero bytes is an empty log.
#[repr(C)]
pub struct Log {
    entries: [Entry; ENTRIES],
    used: u32,
    oldest: u32,
    newest: u32,
    unused: u32,
    last_number: u64,
    /// How many entries had to make room, in total.
    pub dropped: u64,
    first_of: [u32; SOURCES],
    last_of: [u32; SOURCES],
    count_of: [u32; SOURCES],
    unused2: u32,
}

impl Log {
    /// Adds an entry and returns its text, for the caller to fill in.
    pub fn add(
        &mut self,
        level: Level,
        source: u32,
        name: &Name,
        utc: u64,
        up_ms: u64,
    ) -> &mut Text<160> {
        let source = source.min(SYSTEM);
        let place = if (self.used as usize) < ENTRIES {
            self.used += 1;
            self.used
        } else {
            self.make_room(source)
        };
        self.last_number += 1;
        let last = self.newest;
        let last_same = self.last_of[source as usize];
        if last == 0 {
            self.oldest = place;
        } else {
            self.entries[last as usize - 1].newer = place;
        }
        if last_same == 0 {
            self.first_of[source as usize] = place;
        } else {
            self.entries[last_same as usize - 1].newer_same = place;
        }
        self.newest = place;
        self.last_of[source as usize] = place;
        self.count_of[source as usize] += 1;

        let entry = &mut self.entries[place as usize - 1];
        entry.number = self.last_number;
        entry.utc = utc;
        entry.up_ms = up_ms;
        entry.level = level;
        entry.source = source;
        entry.name = *name;
        entry.older = last;
        entry.newer = 0;
        entry.newer_same = 0;
        entry.text.clear();
        &mut entry.text
    }

    /// Takes out the oldest entry of the source that has the most, and returns its
    /// place. The source that is adding one goes first if it is among the largest.
    fn make_room(&mut self, adding: u32) -> u32 {
        let mut most = adding as usize;
        let mut i = 0;
        while i < SOURCES {
            if self.count_of[i] > self.count_of[most] {
                most = i;
            }
            i += 1;
        }
        let place = self.first_of[most];
        let Entry { older, newer, newer_same, .. } = self.entries[place as usize - 1];
        self.count_of[most] -= 1;
        self.first_of[most] = newer_same;
        if newer_same == 0 {
            self.last_of[most] = 0;
        }
        if older == 0 {
            self.oldest = newer;
        } else {
            self.entries[older as usize - 1].newer = newer;
        }
        if newer == 0 {
            self.newest = older;
        } else {
            self.entries[newer as usize - 1].older = older;
        }
        self.dropped += 1;
        place
    }

    /// The place of the newest entry, for [`Log::get`]. Zero if there is none.
    pub fn newest(&self) -> u32 {
        self.newest
    }

    pub fn oldest(&self) -> u32 {
        self.oldest
    }

    /// The entry at a place that `newest`, `oldest`, `before` or `after` returned.
    pub fn get(&self, place: u32) -> &Entry {
        &self.entries[place as usize - 1]
    }

    /// The place of the entry just before this one, or 0.
    pub fn before(&self, place: u32) -> u32 {
        self.get(place).older
    }

    pub fn after(&self, place: u32) -> u32 {
        self.get(place).newer
    }

    pub fn count(&self) -> usize {
        self.used as usize
    }

    pub fn last_number(&self) -> u64 {
        self.last_number
    }

    /// Lets a restored entry keep its number. Numbers only ever go up.
    pub(crate) fn skip_to(&mut self, number: u64) {
        self.last_number = self.last_number.max(number);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn empty() -> Box<Log> {
        // SAFETY: zero bytes are a valid empty log.
        unsafe { Box::<Log>::new_zeroed().assume_init() }
    }

    /// Follows every link and compares with the counts.
    pub fn check(log: &Log) {
        let mut seen = [0u32; SOURCES];
        let (mut place, mut last, mut number) = (log.oldest(), 0, 0);
        while place != 0 {
            let entry = log.get(place);
            assert!(entry.number > number, "the log is out of order");
            assert_eq!(entry.older, last);
            seen[entry.source as usize] += 1;
            (number, last) = (entry.number, place);
            place = log.after(place);
        }
        assert_eq!(log.newest(), last);
        assert_eq!(seen, log.count_of);
        assert_eq!(seen.iter().sum::<u32>() as usize, log.count());
        for (source, count) in seen.iter().enumerate() {
            let mut place = log.first_of[source];
            for _ in 0..*count {
                assert_eq!(log.get(place).source as usize, source);
                last = place;
                place = log.get(place).newer_same;
            }
            assert_eq!(place, 0);
            assert_eq!(log.last_of[source], if *count > 0 { last } else { 0 });
        }
    }

    fn write(log: &mut Log, source: u32, text: &[u8]) {
        let mut name = Name::new();
        name.number(source as u64);
        log.add(Level::Info, source, &name, 0, 0).add(text);
    }

    #[test]
    fn a_noisy_source_cannot_push_out_the_others() {
        let mut log = empty();
        for source in 0..SYSTEM {
            for _ in 0..SAFE {
                write(&mut log, source, b"quiet");
            }
        }
        for _ in 0..100_000 {
            write(&mut log, SYSTEM, b"noise");
        }
        check(&log);
        assert_eq!(log.count(), ENTRIES);
        for source in 0..SYSTEM {
            assert_eq!(log.count_of[source as usize] as usize, SAFE);
        }
        assert_eq!(log.dropped as usize + log.count(), 96 * SAFE + 100_000);
    }

    #[test]
    fn every_source_keeps_its_newest_entries() {
        let mut log = empty();
        let mut seed = 7u32;
        let mut wrote = [0usize; SOURCES];
        for i in 0..60_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // Low numbers write far more often than high ones.
            let spread = (seed >> 16) % 97;
            let source = (spread * ((seed >> 8) % 97)) / 97;
            write(&mut log, source, b"x");
            wrote[source as usize] += 1;
            if i % 997 == 0 {
                check(&log);
                for (source, &wrote) in wrote.iter().enumerate() {
                    assert!(log.count_of[source] as usize >= wrote.min(SAFE));
                }
            }
        }
    }
}
