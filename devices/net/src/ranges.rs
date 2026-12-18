//! Pieces of a stream of bytes that arrived ahead of the rest.
//!
//! TCP numbers every byte, and the numbers start over after the highest. All numbers in
//! one list lie within half of that circle, so "before" and "after" make sense.

/// The most separate pieces. Whoever sends more on purpose only loses the rest.
pub(crate) const RANGES: usize = 16;

/// True if `a` comes after `b`.
pub(crate) fn after(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 > 0
}

pub(crate) fn later(a: u32, b: u32) -> u32 {
    if after(a, b) { a } else { b }
}

pub(crate) fn earlier(a: u32, b: u32) -> u32 {
    if after(a, b) { b } else { a }
}

/// Sorted, and never touching each other. Each has a start, and the end after its last
/// byte. All zero is an empty list.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Ranges {
    count: u32,
    list: [[u32; 2]; RANGES],
}

impl Ranges {
    pub const EMPTY: Ranges = Ranges { count: 0, list: [[0; 2]; RANGES] };

    pub fn all(&self) -> &[[u32; 2]] {
        &self.list[..self.count as usize]
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Adds a piece and joins it with those it touches. False if there is no room, and
    /// then nothing has changed.
    pub fn add(&mut self, mut start: u32, mut end: u32) -> bool {
        let count = self.count as usize;
        // Those before `first` end before the new piece, and those from `last` on start
        // after it. The ones between become part of it.
        let mut first = 0;
        while first < count && after(start, self.list[first][1]) {
            first += 1;
        }
        let mut last = first;
        while last < count && !after(self.list[last][0], end) {
            start = earlier(start, self.list[last][0]);
            end = later(end, self.list[last][1]);
            last += 1;
        }
        if first == last {
            if count == RANGES {
                return false;
            }
            let mut i = count;
            while i > first {
                self.list[i] = self.list[i - 1];
                i -= 1;
            }
            self.count += 1;
        } else {
            let gone = last - first - 1;
            let mut i = last;
            while gone > 0 && i < count {
                self.list[i - gone] = self.list[i];
                i += 1;
            }
            self.count -= gone as u32;
        }
        self.list[first] = [start, end];
        true
    }

    /// Forgets everything before `start`.
    pub fn forget_before(&mut self, start: u32) {
        let count = self.count as usize;
        let mut gone = 0;
        while gone < count && !after(self.list[gone][1], start) {
            gone += 1;
        }
        let mut i = gone;
        while gone > 0 && i < count {
            self.list[i - gone] = self.list[i];
            i += 1;
        }
        self.count -= gone as u32;
        if self.count > 0 {
            self.list[0][0] = later(self.list[0][0], start);
        }
    }

    /// How many bytes from `start` to `end` are in the list.
    pub fn bytes(&self, start: u32, end: u32) -> u32 {
        let mut total = 0;
        for range in self.all() {
            let (from, to) = (later(range[0], start), earlier(range[1], end));
            if after(to, from) {
                total += to.wrapping_sub(from);
            }
        }
        total
    }

    /// The first byte from `at` on that is not in the list.
    pub fn skip(&self, at: u32) -> u32 {
        for range in self.all() {
            if !after(range[0], at) && after(range[1], at) {
                return range[1];
            }
        }
        at
    }

    /// Where the next piece after `at` starts, or `limit` if that is earlier.
    pub fn next_start(&self, at: u32, limit: u32) -> u32 {
        for range in self.all() {
            if after(range[0], at) {
                return earlier(range[0], limit);
            }
        }
        limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::pretend::Random;

    /// Against the simplest model there is: one mark for every byte.
    #[test]
    fn the_list_agrees_with_one_mark_per_byte() {
        let mut random = Random(5);
        for round in 0..3000 {
            // Also where the numbers start over.
            let base = [0, u32::MAX - 100, 1 << 31, 12345][round % 4];
            let mut marks = [false; 200];
            let mut list = Ranges::EMPTY;
            for _ in 0..random.below(60) {
                let start = random.below(199) as usize;
                let end = start + 1 + random.below((199 - start as u64).min(12)) as usize;
                let at = |i: usize| base.wrapping_add(i as u32);
                if random.below(8) == 0 {
                    list.forget_before(at(start));
                    marks[..start].fill(false);
                } else if list.add(at(start), at(end)) {
                    marks[start..end].fill(true);
                } else {
                    assert_eq!(list.all().len(), RANGES);
                }
                let count = |marks: &[bool]| marks.iter().filter(|mark| **mark).count() as u32;
                assert_eq!(list.bytes(at(0), at(200)), count(&marks));
                assert_eq!(list.bytes(at(start), at(end)), count(&marks[start..end]));
                let free = (start..200).find(|i| !marks[*i]).unwrap_or(200);
                assert_eq!(list.skip(at(start)), at(free));
                let pieces = marks.windows(2).filter(|pair| !pair[0] && pair[1]).count();
                assert_eq!(list.all().len(), pieces + marks[0] as usize);
                if !marks[start] {
                    let next = (start..200).find(|i| marks[*i]).unwrap_or(200);
                    assert_eq!(list.next_start(at(start), at(200)), at(next));
                }
            }
        }
    }
}
