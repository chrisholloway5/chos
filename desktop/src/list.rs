//! The list of shapes that makes up one picture.
//!
//! One thread writes the list. Then the screen is split into small squares, each
//! square gets its own short list of the shapes that touch it ([`Bin`]), and
//! every pixel only looks at the list of its square.

use crate::geom::{Rect, max, min};
use crate::pictures::PICTURES;
use crate::theme::Look;

pub const SHAPES: usize = 8192;
/// Characters of text in one picture.
pub const TEXT: usize = 1 << 17;
/// Side of one square, in pixels.
pub const TILE: i32 = 32;
const BIN: usize = 126;
/// Too many shapes touch this square, so its pixels must go through all of them.
/// The picture stays right and only takes longer.
pub const CROWDED: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Form {
    /// The whole wallpaper.
    Wallpaper = 0,
    /// A softened wallpaper with `colour` laid over it.
    Glass = 1,
    /// A rectangle with round corners, from `colour` at the top to `colour2`.
    Fill = 2,
    /// Its outline, `width` pixels wide, just inside the edge.
    Outline = 3,
    /// A soft shadow reaching `width` pixels outside the rectangle.
    Shadow = 4,
    /// From the first two numbers of `area` to the last two.
    Line = 5,
    /// Part of a ring. `area` is the centre, the direction of its middle and how
    /// far it reaches to each side, both in radians.
    Arc = 6,
    /// Text with its own place for every letter.
    Text = 7,
    /// Text in equal cells.
    Mono = 8,
    /// The mouse pointer, with its tip at the start of `area`.
    Arrow = 9,
    /// The icon with the number `set`, see [`crate::art`]. `width` is the width of
    /// its lines on its own grid.
    Icon = 10,
    /// Text made smaller. `radius` is how many pixels of the letters fit in one pixel
    /// of the screen.
    Tiny = 11,
    /// A small wallpaper. `set` is its position in [`crate::theme::TINTS`].
    Scene = 12,
    /// The picture with the number `set` in [`crate::pictures`], stretched to `area`.
    Picture = 13,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Shape {
    pub form: Form,
    pub colour: u32,
    pub colour2: u32,
    /// Corner radius, or half the width of a line.
    pub radius: f32,
    pub width: f32,
    /// Usually left, top, right and bottom.
    pub area: [f32; 4],
    /// Nothing is drawn outside this rectangle, which can have round corners too.
    pub clip: [i16; 4],
    /// Below zero, only the two corners at the bottom are round.
    pub clip_radius: f32,
    /// For text: which letters, and where they start in the list. Only `set` is also
    /// used by others.
    pub set: u32,
    pub first: u32,
    pub count: u32,
}

/// A part of the screen that shows another part of it enlarged, see `apps/magnifier.rs`.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Lens {
    pub area: Rect,
    /// The first pixel that it shows.
    pub from: [i32; 2],
    /// How many times as large. Zero if there is no lens.
    pub zoom: i32,
    /// Its own shapes, from the first to before `end`. It looks through these, and the ones
    /// after them cover it.
    pub first: u32,
    pub end: u32,
}

impl Lens {
    pub const NONE: Lens =
        Lens { area: Rect::new(0, 0, 0, 0), from: [0; 2], zoom: 0, first: 0, end: 0 };

    pub const fn shows(&self, x: i32, y: i32) -> bool {
        self.zoom > 0 && self.area.contains(x, y)
    }

    pub const fn owns(&self, shape: u32) -> bool {
        self.zoom > 0 && shape >= self.first && shape < self.end
    }
}

#[repr(C)]
pub struct List {
    pub width: i32,
    pub height: i32,
    pub look: Look,
    /// How large each picture is.
    pub pictures: [[i32; 2]; PICTURES],
    pub count: u32,
    pub text_count: u32,
    pub lens: Lens,
    /// Where the typing mark is, or what else the keyboard is on. `i32::MIN` if nowhere.
    pub mark: [i32; 2],
    /// Shapes or letters that did not fit. Always zero, or something is missing.
    pub lost: u32,
    pub shapes: [Shape; SHAPES],
    /// Which letter, as a position in its set.
    pub codes: [u8; TEXT],
    /// Where each letter starts, in quarters of a pixel from the start of its text.
    pub places: [u16; TEXT],
}

/// The shapes that touch one square, from back to front.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Bin {
    pub count: u32,
    pub shapes: [u16; BIN],
}

const _: () = assert!(size_of::<Bin>() == 256 && SHAPES <= 1 << 16);

impl List {
    pub fn clear(&mut self, width: i32, height: i32, look: Look) {
        self.width = width;
        self.height = height;
        self.look = look;
        self.lens = Lens::NONE;
        self.mark = [i32::MIN; 2];
        self.count = 0;
        self.text_count = 0;
        self.lost = 0;
    }

    pub fn push(&mut self, shape: &Shape) {
        if self.count as usize == SHAPES {
            self.lost += 1;
            return;
        }
        self.shapes[self.count as usize] = *shape;
        self.count += 1;
    }
}

/// How many squares are needed for `pixels`.
pub const fn tiles(pixels: i32) -> i32 {
    (pixels + TILE - 1) / TILE
}

impl Shape {
    /// The only pixels this shape can change.
    pub fn bounds(&self) -> Rect {
        let [x0, y0, x1, y1] = self.area;
        let (left, top, right, bottom) = match self.form {
            Form::Shadow => (x0 - self.width, y0 - self.width, x1 + self.width, y1 + self.width),
            Form::Line => {
                let r = self.radius + 1.0;
                (x0.min(x1) - r, y0.min(y1) - r, x0.max(x1) + r, y0.max(y1) + r)
            }
            Form::Arc => {
                let r = self.radius + self.width + 1.0;
                (x0 - r, y0 - r, x0 + r, y0 + r)
            }
            // Letters may lean a little outside their own space.
            Form::Text | Form::Mono | Form::Tiny => (x0 - 4.0, y0 - 4.0, x1 + 4.0, y1 + 4.0),
            _ => (x0, y0, x1, y1),
        };
        let (x, y) = (left as i32 - 1, top as i32 - 1);
        let area = Rect::new(x, y, right as i32 + 2 - x, bottom as i32 + 2 - y);
        area.meet(&self.clip_rect())
    }

    pub fn clip_rect(&self) -> Rect {
        let [x, y, right, bottom] = self.clip;
        Rect::new(x as i32, y as i32, right as i32 - x as i32, bottom as i32 - y as i32)
    }

    /// True if nothing behind this shape can be seen anywhere in `tile`.
    fn hides(&self, tile: &Rect) -> bool {
        let solid = match self.form {
            Form::Wallpaper | Form::Glass => true,
            Form::Fill => self.colour >> 24 == 255 && self.colour2 >> 24 == 255,
            _ => false,
        };
        if !solid {
            return false;
        }
        let [x0, y0, x1, y1] = self.area;
        let r = self.radius;
        let clip = self.clip_rect().inset(self.clip_radius.abs() as i32);
        tile.x as f32 >= x0 + r
            && tile.y as f32 >= y0 + r
            && tile.right() as f32 <= x1 - r
            && tile.bottom() as f32 <= y1 - r
            && clip.meet(tile) == *tile
    }
}

impl Bin {
    pub const EMPTY: Bin = Bin { count: 0, shapes: [0; BIN] };

    /// Finds the shapes for the square in column `column` and row `row`.
    pub fn fill(&mut self, list: &List, column: i32, row: i32) {
        let x = column * TILE;
        let y = row * TILE;
        // Only the part that is on the screen needs to be hidden.
        let (w, h) = (min(TILE, list.width - x), min(TILE, list.height - y));
        let tile = Rect::new(x, y, max(w, 0), max(h, 0));
        let mut count = 0;
        let mut i = 0;
        while i < list.count {
            let shape = &list.shapes[i as usize];
            let touched = shape.bounds().meet(&tile);
            if touched.w > 0 && touched.h > 0 {
                // What is behind the lens can be seen through it.
                if shape.hides(&tile) && !list.lens.owns(i) {
                    count = 0;
                }
                if count < BIN as u32 {
                    self.shapes[count as usize] = i as u16;
                    count += 1;
                } else {
                    count = CROWDED;
                }
            }
            i += 1;
        }
        self.count = count;
    }
}
