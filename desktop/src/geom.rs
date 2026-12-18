//! Rectangles in whole pixels, and the scale that turns design sizes into them.

/// `x` and `y` are the top left corner. The right and bottom edges are outside.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Smaller by `by` on every side, or larger if `by` is negative.
    pub const fn inset(&self, by: i32) -> Rect {
        Rect { x: self.x + by, y: self.y + by, w: self.w - 2 * by, h: self.h - 2 * by }
    }

    pub const fn moved(&self, dx: i32, dy: i32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, w: self.w, h: self.h }
    }

    /// The part both rectangles share. May be empty.
    pub fn meet(&self, other: &Rect) -> Rect {
        let (x, y) = (max(self.x, other.x), max(self.y, other.y));
        let (right, bottom) =
            (min(self.right(), other.right()), min(self.bottom(), other.bottom()));
        Rect { x, y, w: max(right - x, 0), h: max(bottom - y, 0) }
    }

    /// A `w` by `h` rectangle in the middle of this one.
    pub const fn middle(&self, w: i32, h: i32) -> Rect {
        Rect { x: self.x + (self.w - w) / 2, y: self.y + (self.h - h) / 2, w, h }
    }
}

pub const fn min(a: i32, b: i32) -> i32 {
    if a < b { a } else { b }
}

pub const fn max(a: i32, b: i32) -> i32 {
    if a > b { a } else { b }
}

/// Like `i32::clamp`, but when the limits cross, the lower one wins instead of
/// stopping the program.
pub const fn limit(value: i32, low: i32, high: i32) -> i32 {
    max(low, min(value, high))
}

/// The three sizes everything can be shown at. Text is drawn from letters made
/// for exactly these sizes, which is why there are only three.
pub const SCALES: [i32; 3] = [100, 125, 150];

/// Turns a size from the design, made for 100%, into pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale {
    /// A position in [`SCALES`].
    pub step: u32,
}

impl Scale {
    pub const fn percent(self) -> i32 {
        SCALES[self.step as usize]
    }

    pub const fn px(self, size: i32) -> i32 {
        (size * self.percent() + 50).div_euclid(100)
    }

    pub const fn rect(self, r: Rect) -> Rect {
        Rect { x: self.px(r.x), y: self.px(r.y), w: self.px(r.w), h: self.px(r.h) }
    }
}
