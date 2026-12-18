//! A stretch of memory addresses.

/// Memory is kept apart in pages of this size, and no finer.
pub const PAGE: u64 = 4096;

/// Never runs past the last address. An empty one starts at 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Range {
    start: u64,
    length: u64,
}

impl Range {
    pub const EMPTY: Range = Range { start: 0, length: 0 };

    pub const fn new(start: u64, length: u64) -> Option<Range> {
        if length == 0 || start > u64::MAX - (length - 1) {
            return None;
        }
        Some(Range { start, length })
    }

    pub const fn start(self) -> u64 {
        self.start
    }

    pub const fn length(self) -> u64 {
        self.length
    }

    pub const fn is_empty(self) -> bool {
        self.length == 0
    }

    /// The last address inside. Only for ranges that are not empty.
    const fn last(self) -> u64 {
        self.start + (self.length - 1)
    }

    pub const fn contains(self, inner: Range) -> bool {
        !self.is_empty()
            && !inner.is_empty()
            && self.start <= inner.start
            && inner.last() <= self.last()
    }

    /// True if both have something in the same page. The hardware cannot keep two
    /// owners of one page apart, so that counts as an overlap.
    pub const fn shares_page(self, other: Range) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.start / PAGE <= other.last() / PAGE
            && other.start / PAGE <= self.last() / PAGE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_the_end_of_memory() {
        let r = |start, length| Range::new(start, length).unwrap();
        assert_eq!(Range::new(5, 0), None);
        assert_eq!(Range::new(u64::MAX, 2), None);
        let top = r(u64::MAX, 1);
        assert!(r(0x1000, 0x1000).contains(r(0x1fff, 1)));
        assert!(!r(0x1000, 0x1000).contains(r(0x1fff, 2)));
        assert!(!r(0x1000, 0x1000).shares_page(r(0x2000, 1)));
        assert!(r(0x1000, 1).shares_page(r(0x1fff, 1)));
        assert!(top.shares_page(r(u64::MAX - 4095, 1)));
        assert!(!top.shares_page(Range::EMPTY) && !Range::EMPTY.contains(Range::EMPTY));
    }
}
