//! The colour of one pixel. The GPU runs this for every pixel at once.

use crate::art;
use crate::font::{Face, Font};
use crate::geom::Rect;
use crate::geom::SCALES;
use crate::list::{Bin, CROWDED, Form, List, Shape, TILE, tiles};
use crate::pictures::{Store, sample};
use crate::theme::{TINTS, Tint};
use libm::{cosf, floorf, sinf, sqrtf};

/// Red, green and blue, from 0 to 255.
type Rgb = [f32; 3];

fn rgb(colour: u32) -> Rgb {
    let part = |shift: u32| (colour >> shift & 0xff) as f32;
    [part(16), part(8), part(0)]
}

fn mix(a: Rgb, b: Rgb, share: f32) -> Rgb {
    let one = |i: usize| a[i] + (b[i] - a[i]) * share;
    [one(0), one(1), one(2)]
}

fn unit(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

/// Lays `colour` over `under`, hiding `cover` of it.
fn lay(under: &mut Rgb, colour: u32, cover: f32) {
    let alpha = (colour >> 24) as f32 * cover / 255.0;
    *under = mix(*under, rgb(colour), alpha);
}

/// How far a point is outside a rectangle with round corners. Negative inside.
fn outside(x: f32, y: f32, area: &[f32; 4], radius: f32) -> f32 {
    let [x0, y0, x1, y1] = *area;
    let qx = (x - (x0 + x1) * 0.5).abs() - (x1 - x0) * 0.5 + radius;
    let qy = (y - (y0 + y1) * 0.5).abs() - (y1 - y0) * 0.5 + radius;
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    sqrtf(ox * ox + oy * oy) + qx.max(qy).min(0.0) - radius
}

/// How much of a pixel is covered when its middle is `distance` outside an edge.
fn cover(distance: f32) -> f32 {
    unit(0.5 - distance)
}

fn to_segment(x: f32, y: f32, ends: &[f32; 4]) -> f32 {
    let [x0, y0, x1, y1] = *ends;
    let (dx, dy) = (x1 - x0, y1 - y0);
    let length = (dx * dx + dy * dy).max(0.0001);
    let along = unit(((x - x0) * dx + (y - y0) * dy) / length);
    let (ex, ey) = (x - x0 - dx * along, y - y0 - dy * along);
    sqrtf(ex * ex + ey * ey)
}

/// `arc` is the centre, the direction of the middle, and how far it reaches.
fn to_arc(x: f32, y: f32, arc: &[f32; 4], radius: f32) -> f32 {
    let [cx, cy, direction, reach] = *arc;
    let (px, py) = (x - cx, y - cy);
    if reach >= art::ROUND {
        // A whole ring has no ends to look for.
        return (sqrtf(px * px + py * py) - radius).abs();
    }
    let (dx, dy) = (cosf(direction), sinf(direction));
    // Turn the point so that the middle of the arc lies straight ahead, and fold
    // the two halves together.
    let ahead = px * dx + py * dy;
    let aside = (px * dy - py * dx).abs();
    let (end_aside, end_ahead) = (sinf(reach), cosf(reach));
    if end_ahead * aside > end_aside * ahead {
        let (ex, ey) = (aside - end_aside * radius, ahead - end_ahead * radius);
        sqrtf(ex * ex + ey * ey)
    } else {
        (sqrtf(px * px + py * py) - radius).abs()
    }
}

/// The pointer's outline for a size of 1, going round clockwise.
const ARROW: [[f32; 2]; 7] =
    [[0.0, 0.0], [11.6, 11.2], [6.7, 11.6], [9.5, 17.6], [7.0, 18.8], [4.2, 12.8], [0.0, 16.0]];

/// How far a point is outside the pointer.
fn outside_arrow(x: f32, y: f32) -> f32 {
    let mut nearest = 1.0e9_f32;
    let mut inside = false;
    let mut i = 0;
    while i < ARROW.len() {
        let a = ARROW[i];
        let b = ARROW[if i + 1 < ARROW.len() { i + 1 } else { 0 }];
        nearest = nearest.min(to_segment(x, y, &[a[0], a[1], b[0], b[1]]));
        if (a[1] > y) != (b[1] > y) {
            let crossing = a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if x < crossing {
                inside = !inside;
            }
        }
        i += 1;
    }
    if inside { -nearest } else { nearest }
}

/// The sky at a height from 0 at the top to 1.
fn sky(tint: &Tint, v: f32) -> Rgb {
    // Two steps, because halfway from blue to orange lies a muddy grey.
    let t = unit(v * 1.7);
    if t < 0.5 {
        mix(rgb(tint.sky[0]), rgb(tint.sky[1]), t * 2.0)
    } else {
        mix(rgb(tint.sky[1]), rgb(tint.sky[2]), t * 2.0 - 1.0)
    }
}

/// Our own wallpaper: soft waves under a wide sky, worked out from scratch for
/// every pixel, so it is sharp at any size. `x` and `y` are inside a picture of `w`
/// by `h` pixels.
fn wallpaper(tint: &Tint, dark: bool, x: f32, y: f32, [w, h]: [f32; 2]) -> Rgb {
    // Counted from the middle, so that the waves do not slide when the screen
    // gets wider.
    let u = (x - w * 0.5) / h;
    let v = y / h;
    let mut c = sky(tint, v);
    // A glow where a sun would be.
    let (gx, gy) = (u - 0.38, v - 0.34);
    let glow = 1.0 / (1.0 + 10.0 * (gx * gx + gy * gy));
    c = mix(c, [255.0, 250.0, 240.0], glow * glow * 0.6);

    // Shadows take the colour of the nearest wave, because grey ones look dirty.
    let deep = rgb(tint.waves[2]).map(|v| v * 0.75);
    const WAVES: u32 = 7;
    let mut i = 0;
    while i < WAVES {
        let n = i as f32;
        let depth = n / (WAVES - 1) as f32;
        let crest = 0.40
            + 0.085 * n
            + (0.105 - 0.006 * n) * sinf(u * (1.25 + 0.21 * n) + n * 2.1 + 0.6)
            + 0.028 * sinf(u * (3.1 + 0.37 * n) + n * 1.3);
        let below = v - crest;
        // The wave in front darkens what is just behind it. This goes on under the
        // wave itself, so that nothing jumps at its edge.
        let shade = unit(1.0 + below * 16.0);
        c = mix(c, deep, shade * shade * (0.06 + 0.12 * depth));
        let body = waves(tint, depth);
        let light = 1.0 / (1.0 + 120.0 * below * below);
        let lit = mix(body, rgb(tint.sky[2]), light * (0.50 - 0.22 * depth));
        c = mix(c, lit, unit(below * h + 0.5) * 0.95);
        i += 1;
    }
    night(dark, c)
}

/// The colour of a wave: 0 is the one furthest away, 1 the nearest.
fn waves(tint: &Tint, depth: f32) -> Rgb {
    let [back, middle, front] = tint.waves;
    if depth < 0.5 {
        mix(rgb(back), rgb(middle), depth * 2.0)
    } else {
        mix(rgb(middle), rgb(front), depth * 2.0 - 1.0)
    }
}

/// The dark theme shows the same wallpaper in moonlight: less bright, and most of it
/// blue.
fn night(dark: bool, c: Rgb) -> Rgb {
    if !dark {
        return c;
    }
    let light = 0.3 * c[0] + 0.55 * c[1] + 0.15 * c[2];
    let moon = mix(c, [light * 0.62, light * 0.86, light * 1.36], 0.42);
    [moon[0] * 0.34, moon[1] * 0.34, moon[2] * 0.42]
}

/// The wallpaper as it would look through frosted glass.
fn soft_wallpaper(list: &List, y: f32) -> Rgb {
    let tint = &TINTS[list.look.tint as usize];
    let v = y / list.height as f32;
    let sea = waves(tint, unit(v * 1.6 - 0.6));
    night(list.look.dark != 0, mix(sky(tint, v), sea, unit(v * 1.5 - 0.35)))
}

/// Moves one end of a stroke so that a line of `thick` whole pixels falls exactly on
/// pixels, and does not smear over two of them.
fn snap(v: f32, thick: i32) -> f32 {
    // The tiny extra makes the GPU and the processor agree on which way to round.
    if thick & 1 == 1 { floorf(v + 0.01) + 0.5 } else { floorf(v + 0.51) }
}

/// An icon, see [`crate::art`].
fn icon(c: &mut Rgb, shape: &Shape, x: f32, y: f32, seen: f32) {
    let [left, top, right, _] = shape.area;
    let grid = (right - left) / 24.0;
    // In the small copies of windows there are no pixels to line up with.
    let crisp = grid > 0.6;
    let parts = art::parts(shape.set);
    // Strokes in one colour are laid on together, so that the places where they meet
    // are not darker when they are see-through.
    let mut ink = 0.0_f32;
    let mut i = 0;
    while i < parts.len() {
        let part = &parts[i];
        let weight = if part.weight > 0.0 { part.weight } else { shape.width } * grid;
        let weight = if crisp { weight.max(1.0) } else { weight };
        let thick = floorf(weight + 0.5) as i32;
        let [x0, y0, x1, y1] = part.at;
        let at = [left + x0 * grid, top + y0 * grid, left + x1 * grid, top + y1 * grid];
        let place = |thick: i32| if crisp { at.map(|v| snap(v, thick)) } else { at };
        let distance = match part.form {
            art::Form::Line => {
                let ends = place(thick);
                let straight = ends[0] == ends[2] || ends[1] == ends[3];
                let width = if crisp && straight { thick as f32 } else { weight };
                to_segment(x, y, &ends) - width * 0.5
            }
            art::Form::Arc => {
                let arc = [at[0], at[1], x1, y1];
                to_arc(x, y, &arc, part.radius * grid) - weight * 0.5
            }
            art::Form::Frame => {
                let width = if crisp { thick as f32 } else { weight };
                outside(x, y, &place(thick), part.radius * grid).abs() - width * 0.5
            }
            art::Form::Block => outside(x, y, &place(0), part.radius * grid),
        };
        let covered = cover(distance);
        let [first, last] = part.colours;
        if first == 0 {
            ink = ink.max(covered);
        } else if covered > 0.0 {
            let down = if first == last { 0.0 } else { (y - at[1]) / (at[3] - at[1]) };
            *c = mix(*c, mix(rgb(first), rgb(last), unit(down)), covered * seen);
        }
        i += 1;
    }
    lay(c, shape.colour, seen * ink);
}

/// Text in a small copy of a window: the average of 16 places in each pixel. These are
/// found with whole numbers, because a place exactly between two pixels of a letter
/// must count for the same one on the GPU and on the processor.
fn tiny(list: &List, font: &Font, shape: &Shape, x: i32, y: i32) -> f32 {
    const STEPS: i32 = 4;
    /// Parts of a pixel that a place is counted in, and of the size of the letters.
    const PART: i32 = 64;
    const SIZE: i32 = 4096;
    let whole = |v: f32, parts: i32| floorf(v * parts as f32 + 0.51) as i32;
    let (left, top) = (whole(shape.area[0], PART), whole(shape.area[1], PART));
    let size = whole(shape.radius, SIZE);
    let place = |v: i32, step: i32, from: i32| {
        ((v * PART + (2 * step + 1) * PART / (2 * STEPS) - from) * size).div_euclid(PART * SIZE)
    };
    let mut sum = 0.0;
    let mut i = 0;
    while i < STEPS * STEPS {
        let (px, py) = (place(x, i % STEPS, left), place(y, i / STEPS, top));
        sum += letters(list, font, shape, px, py);
        i += 1;
    }
    sum / (STEPS * STEPS) as f32
}

/// How dark the letters of a text are at a pixel, from 0 to 1. `x` and `y` are counted
/// from the top left corner of the text.
fn letters(list: &List, font: &Font, shape: &Shape, x: i32, y: i32) -> f32 {
    let set = font.set(shape.set);
    let y = y - set.ascent as i32;
    let first = shape.first as usize;
    let mono = shape.set / SCALES.len() as u32 == Face::Mono as u32;
    let cell = font.glyph(set, 0, 0).advance as i32 / 64;

    // Count the letters that start at or before this pixel.
    let started = if mono {
        ((x + cell) / cell).max(0).min(shape.count as i32) as usize
    } else {
        let (mut low, mut high) = (0, shape.count as usize);
        while low < high {
            let middle = (low + high) / 2;
            if (list.places[first + middle] >> 2) as i32 <= x {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    };
    // Letters may lean into each other, so look at the neighbours too.
    let mut dark = 0;
    let mut i = started.saturating_sub(2);
    while i <= started && i < shape.count as usize {
        let place = if mono { i as u32 * cell as u32 * 4 } else { list.places[first + i] as u32 };
        let glyph = font.glyph(set, list.codes[first + i], place & 3);
        dark = dark.max(font.dark(glyph, x - (place >> 2) as i32, y));
        i += 1;
    }
    let dark = dark as f32 / 255.0;
    // Thin dark strokes on a light page look too pale, so make them a bit heavier.
    let green = shape.colour >> 8 & 0xff;
    if green < 128 { dark + 0.3 * dark * (1.0 - dark) } else { dark }
}

/// The colour of a picture in video memory at a pixel of the screen.
fn picture(list: &List, store: &Store, shape: &Shape, x: i32, y: i32) -> Rgb {
    // In parts of 64, and rounded like in `tiny`.
    let [left, top, right, bottom] = shape.area.map(|v| floorf(v * 64.0 + 0.51) as i64);
    let number = shape.set as usize;
    let [w, h] = list.pictures[number];
    let at = [x as i64 * 64 - left, y as i64 * 64 - top];
    let size = [(right - left).max(1), (bottom - top).max(1)];
    rgb(sample(&store[number], w, &Rect::new(0, 0, w, h), at, size))
}

fn paint(c: &mut Rgb, list: &List, store: &Store, font: &Font, shape: &Shape, x: i32, y: i32) {
    if !shape.clip_rect().contains(x, y) {
        return;
    }
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let mut seen = 1.0;
    if shape.clip_radius != 0.0 {
        let clip = shape.clip;
        let round = shape.clip_radius.abs();
        // Move the corners at the top out of sight if they should not be round.
        let top = clip[1] as f32 - if shape.clip_radius < 0.0 { 2.0 * round } else { 0.0 };
        let area = [clip[0] as f32, top, clip[2] as f32, clip[3] as f32];
        seen = cover(outside(fx, fy, &area, round));
    }
    match shape.form {
        Form::Wallpaper => {
            let size = [list.width as f32, list.height as f32];
            let tint = &TINTS[list.look.tint as usize];
            *c = wallpaper(tint, list.look.dark != 0, fx, fy, size);
        }
        Form::Scene => {
            let [left, top, right, bottom] = shape.area;
            let covered = seen * cover(outside(fx, fy, &shape.area, shape.radius));
            if covered > 0.0 {
                let (tint, dark) = (&TINTS[shape.set as usize], list.look.dark != 0);
                let size = [right - left, bottom - top];
                *c = mix(*c, wallpaper(tint, dark, fx - left, fy - top, size), covered);
            }
        }
        Form::Picture => {
            let covered = seen * cover(outside(fx, fy, &shape.area, shape.radius));
            if covered > 0.0 {
                *c = mix(*c, picture(list, store, shape, x, y), covered);
            }
        }
        Form::Glass => {
            let alpha = (shape.colour >> 24) as f32 / 255.0;
            let glass = mix(soft_wallpaper(list, fy), rgb(shape.colour), alpha);
            *c = mix(*c, glass, seen * cover(outside(fx, fy, &shape.area, shape.radius)));
        }
        Form::Fill => {
            let covered = seen * cover(outside(fx, fy, &shape.area, shape.radius));
            if shape.colour == shape.colour2 {
                lay(c, shape.colour, covered);
            } else {
                let [_, top, _, bottom] = shape.area;
                let down = unit((fy - top) / (bottom - top).max(1.0));
                let colour = mix(rgb(shape.colour), rgb(shape.colour2), down);
                let (a, b) = ((shape.colour >> 24) as f32, (shape.colour2 >> 24) as f32);
                *c = mix(*c, colour, covered * (a + (b - a) * down) / 255.0);
            }
        }
        Form::Outline => {
            let d = outside(fx, fy, &shape.area, shape.radius);
            lay(c, shape.colour, seen * (cover(d) - cover(d + shape.width)));
        }
        Form::Shadow => {
            let d = outside(fx, fy, &shape.area, shape.radius) / shape.width;
            let t = unit((1.0 - d) / 1.35);
            lay(c, shape.colour, seen * t * t * t);
        }
        Form::Line => {
            lay(c, shape.colour, seen * cover(to_segment(fx, fy, &shape.area) - shape.radius));
        }
        Form::Arc => {
            let distance = to_arc(fx, fy, &shape.area, shape.radius);
            lay(c, shape.colour, seen * cover(distance - shape.width * 0.5));
        }
        Form::Text | Form::Mono => {
            let (x, y) = (x - shape.area[0] as i32, y - shape.area[1] as i32);
            lay(c, shape.colour, seen * letters(list, font, shape, x, y));
        }
        Form::Tiny => lay(c, shape.colour, seen * tiny(list, font, shape, x, y)),
        Form::Icon => icon(c, shape, fx, fy, seen),
        Form::Arrow => {
            let size = shape.radius;
            let d = outside_arrow((fx - shape.area[0]) / size, (fy - shape.area[1]) / size) * size;
            lay(c, shape.colour2, seen * cover(d - size));
            lay(c, shape.colour, seen * cover(d));
        }
    }
}

/// Small steps between -0.5 and 0.5 that hide the bands in wide, faint
/// gradients. They leave plain colours exactly as they are.
fn dither(x: i32, y: i32) -> f32 {
    const ORDER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    ORDER[((y & 3) * 4 + (x & 3)) as usize] as f32 / 16.0 - 0.47
}

/// The colour of the pixel at `x`, `y`, as `0x00RRGGBB`. `bins` holds one entry
/// for each square, row by row, and `store` the pictures.
pub fn shade(list: &List, store: &Store, bins: &[Bin], font: &Font, x: i32, y: i32) -> u32 {
    let lens = &list.lens;
    // In the lens, first another pixel is worked out, as if the lens was not there. Then comes
    // what is in front of it.
    let mut inside = lens.shows(x, y);
    let (mut at_x, mut at_y, mut from) = (x, y, 0);
    if inside {
        at_x = lens.from[0] + (x - lens.area.x) / lens.zoom;
        at_y = lens.from[1] + (y - lens.area.y) / lens.zoom;
    }
    let mut c = [0.0; 3];
    loop {
        let bin = &bins[(at_y / TILE * tiles(list.width) + at_x / TILE) as usize];
        let crowded = bin.count == CROWDED;
        let count = if crowded { list.count } else { bin.count };
        let mut i = 0;
        while i < count {
            let number = if crowded { i } else { bin.shapes[i as usize] as u32 };
            if number >= from && !(inside && lens.owns(number)) {
                paint(&mut c, list, store, font, &list.shapes[number as usize], at_x, at_y);
            }
            i += 1;
        }
        if !inside {
            break;
        }
        (inside, at_x, at_y, from) = (false, x, y, lens.end);
    }
    let step = dither(x, y) + 0.5;
    let part = |value: f32| (value + step).clamp(0.0, 255.0) as u32;
    part(c[0]) << 16 | part(c[1]) << 8 | part(c[2])
}
