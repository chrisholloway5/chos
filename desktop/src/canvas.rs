//! What Paint does to its pixels: strokes, shapes, filling, letters, and a way back.
//!
//! A [`Canvas`] is three pictures. `now` is what can be seen. `before` is how it was before the
//! stroke that is being drawn, so that a shape can follow the mouse and leave nothing behind,
//! and so that a brush that crosses its own line does not make it darker. `old` is one long row
//! of pixels with everything that can be undone, see [`Undo`].
//!
//! Each job runs on all threads of the GPU, see `pictures.rs`. Everything is worked out in whole
//! numbers, so that the GPU and the processor always agree.
//!
//! The highest eight bits of a pixel in `now` are free. While a brush is down they say which of
//! eight points in the pixel it has touched, and while a colour spreads, where it has been.

use core::sync::atomic::{AtomicU32, Ordering};

use crate::font::{self, Font, next_char};
use crate::geom::{Rect, limit, max, min};
use crate::pictures::{HIGH, Job, Kind, PICTURES, Pictures, WIDE};
use crate::png::AREA;
use crate::state::{NONE, State};

/// The numbers of the three pictures. All [`NONE`] if there is no canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Canvas {
    pub now: u32,
    pub before: u32,
    pub old: u32,
}

impl Canvas {
    pub const NOTHING: Canvas = Canvas { now: NONE, before: NONE, old: NONE };
}

/// The kinds of shape.
pub const LINE: u32 = 0;
pub const BOX: u32 = 1;
pub const ELLIPSE: u32 = 2;

/// How a box or ellipse is filled.
pub const OUTLINE: u32 = 0;
pub const FILLED: u32 = 1;
pub const BOTH: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub form: u32,
    pub fill: u32,
    pub from: [i32; 2],
    pub to: [i32; 2],
    pub width: i32,
    /// The colour of the line, and of the inside if it has both.
    pub colours: [u32; 2],
}

// ---- Going back ----

/// How many steps can be undone, if there is room for them.
pub const STEPS: usize = 64;

/// One change. Its pixels are in `old`, from `at` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Step {
    pub at: u32,
    pub area: Rect,
    /// The size of the picture on the other side of this step, or zeros if it stays the same.
    pub size: [i32; 2],
    /// A number that no other step of this canvas has.
    id: u32,
}

impl Step {
    const NOTHING: Step = Step { at: 0, area: Rect::new(0, 0, 0, 0), size: [0; 2], id: 0 };

    fn len(&self) -> u32 {
        (self.area.w * self.area.h) as u32
    }
}

/// The steps from the oldest to the newest, in a ring. Their pixels are in a ring too, so the
/// oldest make room for new ones.
#[repr(C)]
pub struct Undo {
    steps: [Step; STEPS],
    first: u32,
    count: u32,
    /// How many of them are done. The rest can be done again.
    done: u32,
    /// The last number that was given to a step, and the one of the step that was forgotten
    /// last.
    last: u32,
    forgotten: u32,
}

impl Undo {
    pub fn clear(&mut self) {
        self.first = 0;
        self.count = 0;
        self.done = 0;
        self.last = 0;
        self.forgotten = 0;
    }

    fn step(&self, number: u32) -> &Step {
        &self.steps[(self.first + number) as usize % STEPS]
    }

    /// Makes room for a new step and forgets what was undone. Returns where its pixels go.
    pub fn add(&mut self, area: Rect, size: [i32; 2]) -> u32 {
        self.count = self.done;
        self.last += 1;
        let new = Step { at: 0, area, size, id: self.last };
        let mut at = 0;
        if self.count > 0 {
            let newest = self.step(self.count - 1);
            at = newest.at + newest.len();
            if at + new.len() > AREA as u32 {
                at = 0;
            }
        }
        while self.count as usize == STEPS || self.is_taken(at, at + new.len()) {
            self.forgotten = self.step(0).id;
            self.first = (self.first + 1) % STEPS as u32;
            self.count -= 1;
        }
        self.steps[(self.first + self.count) as usize % STEPS] = Step { at, ..new };
        self.count += 1;
        self.done = self.count;
        at
    }

    /// True if a step has pixels between these places.
    fn is_taken(&self, from: u32, to: u32) -> bool {
        let mut i = 0;
        while i < self.count {
            let step = self.step(i);
            if step.at < to && step.at + step.len() > from {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Says which state of the picture this is, so that it can be known again.
    pub fn place(&self) -> u32 {
        if self.done == 0 { self.forgotten } else { self.step(self.done - 1).id }
    }

    pub fn can_go(&self, back: bool) -> bool {
        if back { self.done > 0 } else { self.done < self.count }
    }

    /// One step back, or forward again. Its pixels must then be exchanged with the canvas.
    pub fn go(&mut self, back: bool) -> Step {
        if !self.can_go(back) {
            return Step::NOTHING;
        }
        self.done = if back { self.done - 1 } else { self.done + 1 };
        *self.step(if back { self.done } else { self.done - 1 })
    }

    /// The picture had this size on this side of the step, for the next time.
    pub fn set_size(&mut self, back: bool, size: [i32; 2]) {
        let number = if back { self.done } else { self.done - 1 };
        self.steps[(self.first + number) as usize % STEPS].size = size;
    }

    pub fn check(&self) -> Result<(), &'static str> {
        if self.count as usize > STEPS || self.done > self.count || self.first as usize >= STEPS {
            return Err("the steps of Paint are damaged");
        }
        let mut i = 0;
        while i < self.count {
            let step = self.step(i);
            if step.area.w < 1 || step.area.h < 1 || step.at + step.len() > AREA as u32 {
                return Err("a step of Paint has no room");
            }
            i += 1;
        }
        Ok(())
    }
}

// ---- What can be asked for ----

/// Everything that a line between two points can touch.
pub fn reach(from: [i32; 2], to: [i32; 2], width: i32) -> Rect {
    let out = width / 2 + 1;
    let (x, y) = (min(from[0], to[0]), min(from[1], to[1]));
    let (right, bottom) = (max(from[0], to[0]), max(from[1], to[1]));
    Rect::new(x - out, y - out, right - x + 1 + 2 * out, bottom - y + 1 + 2 * out)
}

/// The smallest area with both in it. An empty one does not count.
pub fn join(a: &Rect, b: &Rect) -> Rect {
    if a.w <= 0 || a.h <= 0 {
        return *b;
    }
    if b.w <= 0 || b.h <= 0 {
        return *a;
    }
    let (x, y) = (min(a.x, b.x), min(a.y, b.y));
    let (right, bottom) = (max(a.right(), b.right()), max(a.bottom(), b.bottom()));
    Rect::new(x, y, right - x, bottom - y)
}

/// Nothing this far away can be seen, and the sums must not get too large.
fn near(at: [i32; 2]) -> [i32; 2] {
    const FAR: i32 = 2 * WIDE;
    [limit(at[0], -FAR, FAR), limit(at[1], -FAR, FAR)]
}

fn root(value: u64) -> u64 {
    let (mut root, mut bit) = (0u64, 1u64 << 31);
    while bit > 0 {
        if (root + bit) * (root + bit) <= value {
            root += bit;
        }
        bit >>= 1;
    }
    root
}

/// The points in a pixel that are looked at, in parts of 8.
const POINTS: [[i64; 2]; 8] = [[1, 1], [5, 1], [3, 3], [7, 3], [1, 5], [5, 5], [3, 7], [7, 7]];
/// The length of a line is counted in parts of 8 * 16.
const FINE: i64 = 16;

/// The numbers about a line that are the same for every pixel: its ends, and its length.
fn line_job(from: [i32; 2], to: [i32; 2], width: i32) -> Job {
    let ([x, y], [x1, y1]) = (near(from), near(to));
    let (dx, dy) = ((x1 - x) as i64 * 8, (y1 - y) as i64 * 8);
    let length = root(((dx * dx + dy * dy) * FINE * FINE) as u64) as i32;
    let place = Rect::new(x, y, x1, y1);
    Job { place, source: Rect::new(length, 0, 0, 0), width, ..Job::NOTHING }
}

impl State {
    /// One move of the brush. Returns the part of the picture that it can have touched.
    pub fn brush(
        &mut self,
        on: &Canvas,
        from: [i32; 2],
        to: [i32; 2],
        width: i32,
        colour: u32,
    ) -> Rect {
        let width = limit(width, 1, 200);
        let area = reach(near(from), near(to), width).meet(&self.picture(on.now));
        let job = Job {
            kind: Kind::Brush,
            to: on.now,
            from: on.before,
            area,
            colour,
            ..line_job(from, to, width)
        };
        if self.add_job(&job) { area } else { Rect::default() }
    }

    /// Draws a shape over how `area` was before. Returns the part that the shape can have
    /// touched.
    pub fn draw_shape(&mut self, on: &Canvas, shape: &Shape, area: Rect) -> Rect {
        let width = limit(shape.width, 1, 200);
        let whole = self.picture(on.now);
        let touched = reach(near(shape.from), near(shape.to), width).meet(&whole);
        let job = Job {
            kind: Kind::Shape,
            to: on.now,
            from: on.before,
            area: join(&area, &touched).meet(&whole),
            colour: shape.colours[0],
            start: shape.colours[1],
            bits: shape.form,
            down: shape.fill,
            ..line_job(shape.from, shape.to, width)
        };
        if self.add_job(&job) { touched } else { area }
    }

    /// Writes a line of text with its top left corner at `at`, over how `area` was before.
    pub fn draw_words(
        &mut self,
        on: &Canvas,
        area: Rect,
        at: [i32; 2],
        set: u32,
        text: &[u8],
        colour: u32,
    ) {
        self.pictures.words.set(text);
        let area = area.meet(&self.picture(on.now));
        let place = Rect::new(at[0], at[1], 0, 0);
        let job = Job { kind: Kind::Words, to: on.now, from: on.before, ..Job::NOTHING };
        self.add_job(&Job { area, place, bits: set, colour, ..job });
    }

    /// Starts to spread a colour from a place, over everything that looks like it.
    pub fn start_spread(&mut self, on: &Canvas, at: [i32; 2]) {
        let whole = self.picture(on.now);
        if whole.contains(at[0], at[1]) {
            self.pixels[on.now as usize][(at[1] * whole.w + at[0]) as usize] |= MARK;
        }
    }

    /// Lets it spread a few times along all rows and columns. `seed` is the colour that it
    /// started on, and `tolerance` how different the others can be.
    pub fn spread(&mut self, on: &Canvas, seed: u32, tolerance: i32) {
        let whole = self.picture(on.now);
        if whole.w == 0 {
            return;
        }
        self.scratch.grew[on.now as usize] = 0;
        let job = Job { kind: Kind::Spread, to: on.now, from: on.before, ..Job::NOTHING };
        let job = Job { colour: seed, width: tolerance, source: whole, ..job };
        let mut i = 0;
        while i < ROUNDS {
            self.add_job(&Job { area: Rect { w: 1, ..whole }, ..job });
            self.add_job(&Job { area: Rect { h: 1, ..whole }, bits: 1, ..job });
            i += 1;
        }
    }

    /// True if the colour came any further the last time.
    pub fn has_spread(&self, on: &Canvas) -> bool {
        (on.now as usize) < PICTURES && self.scratch.grew[on.now as usize] != 0
    }

    /// Gives a colour to everything that it has spread over.
    pub fn pour(&mut self, on: &Canvas, colour: u32) -> Rect {
        let area = self.picture(on.now);
        let job = Job { kind: Kind::Pour, to: on.now, from: on.before, ..Job::NOTHING };
        self.add_job(&Job { area, colour, ..job });
        area
    }

    /// The stroke is done: keeps how `area` was, from `at` on, and starts from here.
    pub fn keep_step(&mut self, on: &Canvas, area: Rect, at: u32) -> bool {
        let job = Job { kind: Kind::Keep, to: on.now, from: on.before, ..Job::NOTHING };
        self.add_job(&Job { area, third: on.old, start: at, ..job })
    }

    /// Exchanges the pixels of a step with those on the canvas.
    pub fn swap_step(&mut self, on: &Canvas, step: &Step) -> bool {
        let job = Job { kind: Kind::Swap, to: on.now, from: on.before, ..Job::NOTHING };
        self.add_job(&Job { area: step.area, third: on.old, start: step.at, ..job })
    }

    /// Room for everything that can be undone.
    pub fn new_steps(&mut self, slot: u32) -> u32 {
        self.take_picture(slot + 2, WIDE, HIGH)
    }
}

/// How often rows and columns take turns before the GPU gets a rest.
const ROUNDS: u32 = 4;
/// The colour has been here.
const MARK: u32 = 1 << 24;

// ---- Doing it, one pixel for each thread ----

/// Does a job of a canvas for its pixel number `i`.
///
/// # Safety
/// As for [`crate::pictures::work`]. The pictures of the job must be three different ones.
pub unsafe fn work(state: *mut State, pictures: &Pictures, job: &Job, i: u32, font: &[u32]) {
    let area = &job.area;
    let (x, y) = (area.x + i as i32 % area.w, area.y + i as i32 / area.w);
    let at = (y * job.to_wide + x) as usize;
    // SAFETY: the pictures are inside the store, and the area is inside the pictures.
    let pixels = unsafe { core::ptr::addr_of_mut!((*state).pixels).cast::<u32>() };
    // SAFETY: as above.
    let place =
        |number: u32, at: usize| unsafe { pixels.add(number as usize % PICTURES * AREA + at) };
    if matches!(job.kind, Kind::Spread) {
        // SAFETY: each thread has its own row or column, and `grew` is only used like this.
        return unsafe {
            let grew = core::ptr::addr_of_mut!((*state).scratch.grew).cast::<u32>();
            spread(job, place(job.to, 0), place(job.from, 0), x, y, grew.add(job.to as usize));
        };
    }
    let (now, before) = (place(job.to, at), place(job.from, at));
    // SAFETY: only this thread has this pixel, in all three pictures.
    unsafe {
        let was = *before & 0xff_ffff;
        *now = match job.kind {
            Kind::Brush => {
                let mask = *now >> 24 | touched(job, x, y);
                mask << 24 | blend(was, job.colour, mask.count_ones(), 8)
            }
            Kind::Shape => shape(job, was, x, y),
            Kind::Words => {
                let dark = dark(&Font::new(font), job, pictures.words.bytes(), x, y);
                blend(was, job.colour, dark, 255)
            }
            Kind::Pour if *now & MARK != 0 => job.colour & 0xff_ffff,
            Kind::Pour => was,
            Kind::Keep => {
                let clean = *now & 0xff_ffff;
                *place(job.third, job.start as usize + i as usize) = was;
                *before = clean;
                clean
            }
            _ => {
                let old = place(job.third, job.start as usize + i as usize);
                let new = *old;
                *old = was;
                *before = new;
                new
            }
        };
    }
}

/// `share` parts of `of` are `over`, and the rest is `under`.
fn blend(under: u32, over: u32, share: u32, of: u32) -> u32 {
    let one = |shift: u32| {
        let (a, b) = (under >> shift & 0xff, over >> shift & 0xff);
        ((a * (of - share) + b * share + of / 2) / of) << shift
    };
    one(16) | one(8) | one(0)
}

/// The points of a pixel that a line with round ends covers, one bit each.
fn touched(job: &Job, x: i32, y: i32) -> u32 {
    let ends = &job.place;
    let (dx, dy) = ((ends.w - ends.x) as i64 * 8, (ends.h - ends.y) as i64 * 8);
    let (length, width) = (job.source.x as i64, job.width as i64 * 8);
    let (mut mask, mut i) = (0, 0);
    while i < POINTS.len() {
        // The line goes from the middle of one pixel to the middle of another.
        let px = (x - ends.x) as i64 * 8 + POINTS[i][0] - 4;
        let py = (y - ends.y) as i64 * 8 + POINTS[i][1] - 4;
        let along = px * dx + py * dy;
        let inside = if along <= 0 {
            4 * (px * px + py * py) <= width * width
        } else if along >= dx * dx + dy * dy {
            let (qx, qy) = (px - dx, py - dy);
            4 * (qx * qx + qy * qy) <= width * width
        } else {
            2 * FINE * (px * dy - py * dx).abs() <= width * length
        };
        mask |= (inside as u32) << i;
        i += 1;
    }
    mask
}

/// True if a point is in the ellipse that fits in a box. All in parts of 8.
fn in_ellipse(edges: &[i64; 4], x: i64, y: i64) -> bool {
    let (w, h) = (edges[2] - edges[0], edges[3] - edges[1]);
    if w <= 0 || h <= 0 {
        return false;
    }
    let (dx, dy) = (2 * x - edges[0] - edges[2], 2 * y - edges[1] - edges[3]);
    if dx.abs() > w || dy.abs() > h {
        return false;
    }
    let ([w, dx], [h, dy]) = (shorter(w, dx.abs()), shorter(h, dy.abs()));
    dx * dx * h * h + dy * dy * w * w <= w * w * h * h
}

/// The sum of an ellipse only has room for 4096 pixels. A shape that goes far outside its picture
/// can be larger, and then nobody sees the last bits. Only the part that `at` is of `whole` counts.
fn shorter(whole: i64, at: i64) -> [i64; 2] {
    let mut bits = 0;
    while whole >> bits > 0x7fff {
        bits += 1;
    }
    [whole >> bits, at >> bits]
}

/// The colour of a pixel when a shape is drawn over `was`.
fn shape(job: &Job, was: u32, x: i32, y: i32) -> u32 {
    let (colour, inner) = (job.colour, job.start);
    if job.bits == LINE {
        return blend(was, colour, touched(job, x, y).count_ones(), 8);
    }
    let ends = &job.place;
    let outer = [
        min(ends.x, ends.w) as i64 * 8,
        min(ends.y, ends.h) as i64 * 8,
        (max(ends.x, ends.w) as i64 + 1) * 8,
        (max(ends.y, ends.h) as i64 + 1) * 8,
    ];
    let wide = job.width as i64 * 8;
    let inside = [outer[0] + wide, outer[1] + wide, outer[2] - wide, outer[3] - wide];
    let is_in = |edges: &[i64; 4], px: i64, py: i64| {
        if job.bits == ELLIPSE {
            in_ellipse(edges, px, py)
        } else {
            px >= edges[0] && px < edges[2] && py >= edges[1] && py < edges[3]
        }
    };
    let (mut line, mut middle, mut i) = (0, 0, 0);
    while i < POINTS.len() {
        let (px, py) = (x as i64 * 8 + POINTS[i][0], y as i64 * 8 + POINTS[i][1]);
        if is_in(&outer, px, py) {
            if job.down == FILLED || !is_in(&inside, px, py) {
                line += 1;
            } else if job.down == BOTH {
                middle += 1;
            }
        }
        i += 1;
    }
    let one = |shift: u32| {
        let part = |colour: u32| colour >> shift & 0xff;
        let sum = part(was) * (8 - line - middle) + part(colour) * line + part(inner) * middle;
        ((sum + 4) / 8) << shift
    };
    one(16) | one(8) | one(0)
}

/// How dark the letters of a line of text are at a pixel, from 0 to 255.
fn dark(font: &Font, job: &Job, text: &[u8], x: i32, y: i32) -> u32 {
    let set = font.set(job.bits);
    let (x, y) = (x - job.place.x, y - job.place.y - set.ascent as i32);
    let (mut at, mut pen, mut dark) = (0, 0, 0);
    // A letter never leans out further than this.
    while at < text.len() && pen / 64 <= x + 16 {
        let next = next_char(text, at);
        let code = font::code(next.c);
        let glyph = font.glyph(set, code, pen as u32 / 16 % 4);
        dark = dark.max(font.dark(glyph, x - pen / 64, y));
        pen += font.glyph(set, code, 0).advance as i32;
        at += next.bytes;
    }
    dark
}

/// Lets the colour run along one row or column, there and back.
///
/// # Safety
/// `now` and `before` must be whole pictures, and no other thread may have this line.
unsafe fn spread(job: &Job, now: *mut u32, before: *const u32, x: i32, y: i32, grew: *mut u32) {
    let wide = job.to_wide;
    let (count, step, first) =
        if job.bits == 0 { (wide, 1, y * wide) } else { (job.source.h, wide, x) };
    let (mut new, mut back) = (false, 0);
    while back < 2 {
        let (mut on, mut n) = (false, 0);
        while n < count {
            let along = if back == 0 { n } else { count - 1 - n };
            let at = (first + step * along) as usize;
            // SAFETY: the caller promises that this is ours.
            unsafe {
                let mine = *now.add(at);
                if mine & MARK != 0 {
                    on = true;
                } else if on {
                    on = is_like(*before.add(at), job.colour, job.width);
                    if on {
                        *now.add(at) = mine | MARK;
                        new = true;
                    }
                }
            }
            n += 1;
        }
        back += 1;
    }
    if new {
        // SAFETY: while the jobs run, this number is only written to, and always like this.
        unsafe { AtomicU32::from_ptr(grew).store(1, Ordering::Relaxed) };
    }
}

/// True if no part of the two colours is further apart than `tolerance`.
fn is_like(a: u32, b: u32, tolerance: i32) -> bool {
    let far = |shift: u32| ((a >> shift & 0xff) as i32 - (b >> shift & 0xff) as i32).abs();
    far(16) <= tolerance && far(8) <= tolerance && far(0) <= tolerance
}

#[cfg(test)]
mod tests {
    use super::*;

    fn undo() -> Box<Undo> {
        // SAFETY: all zero bytes are a valid start.
        unsafe { Box::new(core::mem::zeroed()) }
    }

    /// Also one that is much larger than any picture, as at the lowest zoom.
    #[test]
    fn an_ellipse_of_any_size_is_round() {
        for size in [800, 8 * 4096, 8 * 4097, 8 * 100_000, 8 * 2_000_000] {
            for (w, h) in [(size, size), (size, 800), (800, size)] {
                let edges = [-w / 2, -h / 2, w / 2, h / 2];
                // At 60 degrees: half of the width, and 0.866 of the height.
                let at = |part: i64| {
                    in_ellipse(&edges, w / 4 * part / 1000, h * 433 / 1000 * part / 1000)
                };
                assert!(in_ellipse(&edges, 0, 0) && at(985), "{w} {h}");
                assert!(!at(1015) && !in_ellipse(&edges, w / 2 - 1, h / 2 - 1), "{w} {h}");
            }
        }
    }

    #[test]
    fn steps_go_back_and_forward() {
        let mut undo = undo();
        let small = Rect::new(3, 4, 10, 10);
        assert!(!undo.can_go(true) && !undo.can_go(false));
        assert_eq!(undo.add(small, [0; 2]), 0);
        let first = undo.place();
        assert_eq!(undo.add(Rect::new(0, 0, 50, 2), [0; 2]), 100);
        assert_eq!(undo.add(small, [7, 8]), 200);
        assert_eq!(undo.go(true).size, [7, 8]);
        assert_eq!(undo.go(true).at, 100);
        assert_eq!(undo.place(), first);
        assert_eq!(undo.go(false).at, 100);
        // Something new is done instead of the last one.
        assert_eq!(undo.add(small, [0; 2]), 200);
        assert!(!undo.can_go(false));
        undo.go(true);
        undo.go(true);
        undo.go(true);
        assert_eq!(undo.place(), 0);
        assert_eq!(undo.go(true), Step::NOTHING);
        undo.check().unwrap();
    }

    #[test]
    fn the_oldest_steps_make_room_and_are_never_mixed_up() {
        let mut undo = undo();
        let mut random = 1u32;
        let mut known: Vec<(u32, u32, u32)> = Vec::new();
        for _ in 0..20_000 {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            let size = random >> 8;
            if size.is_multiple_of(5) {
                undo.go(size & 8 == 0);
            } else {
                let longest = [100, 2000][size as usize % 2];
                let area =
                    Rect::new(0, 0, 1 + size as i32 % longest, 1 + (size >> 10) as i32 % longest);
                let at = undo.add(area, [0; 2]);
                let len = (area.w * area.h) as u32;
                known.retain(|&(_, from, to)| from >= at + len || to <= at);
                known.push((undo.place(), at, at + len));
            }
            undo.check().unwrap();
            for i in 0..undo.count {
                let step = undo.step(i);
                assert!(known.contains(&(step.id, step.at, step.at + step.len())));
            }
        }
        // The largest picture there is fits too, and then nothing else does.
        undo.add(Rect::new(0, 0, AREA as i32, 1), [0; 2]);
        assert_eq!(undo.count, 1);
        assert_ne!(undo.place(), 0);
    }

    #[test]
    fn roots_are_rounded_down() {
        for value in [0, 1, 2, 3, 4, 99, 100, 1 << 40, (1 << 40) - 1, u32::MAX as u64] {
            let root = root(value);
            assert!(root * root <= value && (root + 1) * (root + 1) > value);
        }
    }

    #[test]
    fn a_thick_line_has_soft_edges_and_round_ends() {
        let job = line_job([10, 10], [30, 10], 5);
        assert_eq!(touched(&job, 20, 10), 0xff);
        assert_eq!(touched(&job, 20, 12), 0xff);
        assert_eq!(touched(&job, 20, 13), 0);
        assert_eq!(touched(&job, 33, 10), 0);
        let end = touched(&job, 31, 12).count_ones();
        assert!(end > 0 && end < 8, "{end}");
    }

    #[test]
    fn colours_blend_to_the_ends() {
        assert_eq!(blend(0x102030, 0xffffff, 0, 8), 0x102030);
        assert_eq!(blend(0x102030, 0xfedcba, 8, 8), 0xfedcba);
        assert_eq!(blend(0, 0xffffff, 4, 8), 0x808080);
    }
}
