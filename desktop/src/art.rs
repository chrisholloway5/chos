//! Our own icons, as lists of simple parts on a grid of 24 by 24.
//!
//! A whole icon is one shape in the [`crate::list::List`]. The GPU goes through its
//! parts for each pixel, so icons are sharp at every size and cost little to draw.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Form {
    /// A line between two points, with round ends.
    Line = 0,
    /// Part of a ring: the centre, the direction of its middle and how far it reaches
    /// to each side, both in radians. Zero points right.
    Arc = 1,
    /// The outline of a rectangle with round corners.
    Frame = 2,
    /// A filled rectangle with round corners.
    Block = 3,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Part {
    pub form: Form,
    pub at: [f32; 4],
    /// Of the ring, or of the corners.
    pub radius: f32,
    /// Width of the stroke. Zero for the one that the caller asks for.
    pub weight: f32,
    /// At the top and the bottom. Zero for the colour that the caller asks for.
    pub colours: [u32; 2],
}

const PLAIN: Part =
    Part { form: Form::Line, at: [0.0; 4], radius: 0.0, weight: 0.0, colours: [0; 2] };
const RIGHT: f32 = 0.0;
const DOWN: f32 = core::f32::consts::FRAC_PI_2;
const LEFT: f32 = core::f32::consts::PI;
const UP: f32 = -DOWN;
/// All the way round.
pub const ROUND: f32 = LEFT;

const fn line(x0: f32, y0: f32, x1: f32, y1: f32) -> Part {
    Part { at: [x0, y0, x1, y1], ..PLAIN }
}

const fn arc(x: f32, y: f32, radius: f32, direction: f32, reach: f32) -> Part {
    Part { form: Form::Arc, at: [x, y, direction, reach], radius, ..PLAIN }
}

const fn ring(x: f32, y: f32, radius: f32) -> Part {
    arc(x, y, radius, RIGHT, ROUND)
}

const fn frame(x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> Part {
    Part { form: Form::Frame, at: [x0, y0, x1, y1], radius, ..PLAIN }
}

/// `at` is left, top, right and bottom. Sizes that can be divided by 1.5 fall exactly
/// between pixels at 16, 32 and 48 pixels.
const fn block(at: [f32; 4], radius: f32, top: u32, bottom: u32) -> Part {
    Part { form: Form::Block, at, radius, weight: 0.0, colours: [top, bottom] }
}

/// One of the thick lines that fill a square standing on its corner, for card suits. `place` is
/// -3, -1, 1 or 3. The lines at -3 and 3 of both kinds are its edges.
const fn slant(x: f32, y: f32, place: f32) -> Part {
    let (aside, along) = (place * 0.718, 2.153);
    line(x - aside - along, y + aside - along, x - aside + along, y + aside + along).weight(2.4)
}

/// The same across.
const fn slope(x: f32, y: f32, place: f32) -> Part {
    let (aside, along) = (place * 0.718, 2.153);
    line(x - aside - along, y - aside + along, x - aside + along, y - aside - along).weight(2.4)
}

/// One of the thick lines that fill a tall diamond. `place` goes from 0 to 1.
const fn facet(place: f32) -> Part {
    let (x, y) = (12.0 - 5.4 * place, 5.0 + 7.0 * place);
    line(x, y, x + 5.4, y + 7.0).weight(2.5)
}

const fn dot(x: f32, y: f32, size: f32) -> Part {
    line(x, y, x, y).weight(size)
}

impl Part {
    const fn weight(self, weight: f32) -> Part {
        Part { weight, ..self }
    }

    const fn colour(self, colour: u32) -> Part {
        Part { colours: [colour, colour], ..self }
    }
}

macro_rules! icons {
    ($($(#[$doc:meta])* $name:ident = $number:literal [$($part:expr,)+])+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u32)]
        pub enum Icon { $($(#[$doc])* $name = $number,)+ }

        impl Icon {
            pub const ALL: &'static [Icon] = &[$(Icon::$name,)+];
        }

        const ICONS: &[(u32, &[Part])] = &[$(($number, &[$($part,)+]),)+];
    };
}

const COUNT: usize = {
    let (mut count, mut i) = (0, 0);
    while i < ICONS.len() {
        count += ICONS[i].1.len();
        i += 1;
    }
    count
};

/// The parts of all icons in one row, and for each number where its parts start and
/// how many there are. The GPU compiler cannot take the lists as they are above.
const fn table() -> ([Part; COUNT], [[u32; 2]; NUMBERS]) {
    let mut all = [PLAIN; COUNT];
    let mut spans = [[0; 2]; NUMBERS];
    let (mut at, mut i) = (0, 0);
    while i < ICONS.len() {
        let (number, parts) = ICONS[i];
        spans[number as usize] = [at as u32, parts.len() as u32];
        let mut n = 0;
        while n < parts.len() {
            all[at] = parts[n];
            at += 1;
            n += 1;
        }
        i += 1;
    }
    (all, spans)
}
const PARTS: &[Part; COUNT] = &table().0;
const SPANS: &[[u32; 2]; NUMBERS] = &table().1;

/// The parts of the icon with this number, from back to front.
pub fn parts(icon: u32) -> &'static [Part] {
    let [start, count] = SPANS[icon as usize];
    &PARTS[start as usize..][..count as usize]
}

/// One more than the highest number of an icon.
const NUMBERS: usize = 135;
const INK: u32 = 0xff8296b2;
const TOOTH: u32 = 0xff61738c;
const KEY: u32 = 0xfff4fcf8;
const SIGN: u32 = 0xffffc65c;

icons! {
    // ---- Lines in one colour ----

    /// The mark of chos: an open ring with the spark that starts it.
    Mark = 0 [arc(11.0, 12.0, 7.6, LEFT, 2.25), line(18.9, 12.0, 18.9, 12.0).weight(4.2),]
    Sliders = 1 [
        line(3.5, 7.5, 11.5, 7.5),
        line(18.0, 7.5, 20.5, 7.5),
        ring(14.7, 7.5, 2.7),
        line(3.5, 16.5, 6.0, 16.5),
        line(12.5, 16.5, 20.5, 16.5),
        ring(9.3, 16.5, 2.7),
    ]
    Computer = 2 [
        frame(3.0, 4.5, 21.0, 16.5, 2.0),
        line(12.0, 16.5, 12.0, 20.5),
        line(8.0, 20.5, 16.0, 20.5),
    ]
    Search = 3 [ring(10.5, 10.5, 6.2), line(15.2, 15.2, 20.0, 20.0),]
    Sun = 4 [
        ring(12.0, 12.0, 4.0),
        line(12.0, 2.8, 12.0, 4.4),
        line(12.0, 19.6, 12.0, 21.2),
        line(2.8, 12.0, 4.4, 12.0),
        line(19.6, 12.0, 21.2, 12.0),
        line(5.5, 5.5, 6.6, 6.6),
        line(17.4, 17.4, 18.5, 18.5),
        line(5.5, 18.5, 6.6, 17.4),
        line(17.4, 6.6, 18.5, 5.5),
    ]
    // Two arcs that meet in the same two points.
    Moon = 5 [arc(12.0, 12.0, 8.0, 2.356, 2.108), arc(16.4, 7.6, 7.2, 2.356, 1.27),]
    Power = 6 [arc(12.0, 13.0, 7.4, DOWN, 2.5), line(12.0, 3.8, 12.0, 11.5),]
    Tick = 7 [line(5.0, 12.5, 10.0, 17.5), line(10.0, 17.5, 19.5, 7.0),]
    Prompt = 8 [
        line(5.0, 6.5, 10.5, 12.0),
        line(10.5, 12.0, 5.0, 17.5),
        line(13.0, 17.5, 19.5, 17.5),
    ]
    Chart = 9 [
        frame(3.0, 4.5, 21.0, 19.5, 2.0),
        line(7.5, 12.0, 7.5, 16.0),
        line(12.0, 8.0, 12.0, 16.0),
        line(16.5, 10.0, 16.5, 16.0),
    ]
    Bin = 10 [
        line(4.0, 6.5, 20.0, 6.5),
        arc(12.0, 6.5, 2.8, UP, 1.57),
        line(6.0, 6.5, 7.2, 19.2),
        line(7.2, 19.2, 8.5, 20.5),
        line(8.5, 20.5, 15.5, 20.5),
        line(15.5, 20.5, 16.8, 19.2),
        line(16.8, 19.2, 18.0, 6.5),
        line(10.5, 11.0, 10.5, 16.0),
        line(13.5, 11.0, 13.5, 16.0),
    ]
    Folder = 11 [
        line(3.0, 17.5, 3.0, 6.0),
        line(3.0, 6.0, 4.5, 4.5),
        line(4.5, 4.5, 9.0, 4.5),
        line(9.0, 4.5, 11.5, 7.5),
        line(11.5, 7.5, 19.5, 7.5),
        line(19.5, 7.5, 21.0, 9.0),
        line(21.0, 9.0, 21.0, 17.5),
        line(21.0, 17.5, 19.5, 19.0),
        line(19.5, 19.0, 4.5, 19.0),
        line(4.5, 19.0, 3.0, 17.5),
    ]
    NewFolder = 12 [
        line(3.0, 17.5, 3.0, 6.0),
        line(3.0, 6.0, 4.5, 4.5),
        line(4.5, 4.5, 9.0, 4.5),
        line(9.0, 4.5, 11.5, 7.5),
        line(11.5, 7.5, 21.0, 7.5),
        line(21.0, 7.5, 21.0, 10.5),
        line(3.0, 17.5, 4.5, 19.0),
        line(4.5, 19.0, 11.5, 19.0),
        line(17.5, 14.0, 17.5, 21.0),
        line(14.0, 17.5, 21.0, 17.5),
    ]
    Page = 13 [
        line(13.5, 3.0, 6.0, 3.0),
        line(6.0, 3.0, 4.5, 4.5),
        line(4.5, 4.5, 4.5, 19.5),
        line(4.5, 19.5, 6.0, 21.0),
        line(6.0, 21.0, 18.0, 21.0),
        line(18.0, 21.0, 19.5, 19.5),
        line(19.5, 19.5, 19.5, 9.0),
        line(19.5, 9.0, 13.5, 3.0),
        line(13.5, 3.0, 13.5, 9.0),
        line(13.5, 9.0, 19.5, 9.0),
    ]
    NewPage = 14 [
        line(12.0, 3.0, 6.0, 3.0),
        line(6.0, 3.0, 4.5, 4.5),
        line(4.5, 4.5, 4.5, 19.5),
        line(4.5, 19.5, 6.0, 21.0),
        line(6.0, 21.0, 11.5, 21.0),
        line(18.0, 9.0, 12.0, 3.0),
        line(12.0, 3.0, 12.0, 9.0),
        line(12.0, 9.0, 18.0, 9.0),
        line(18.0, 9.0, 18.0, 11.0),
        line(17.5, 14.0, 17.5, 21.0),
        line(14.0, 17.5, 21.0, 17.5),
    ]
    Left = 15 [
        line(4.5, 12.0, 19.5, 12.0),
        line(4.5, 12.0, 10.5, 6.0),
        line(4.5, 12.0, 10.5, 18.0),
    ]
    Right = 16 [
        line(4.5, 12.0, 19.5, 12.0),
        line(19.5, 12.0, 13.5, 6.0),
        line(19.5, 12.0, 13.5, 18.0),
    ]
    Up = 17 [
        line(12.0, 4.5, 12.0, 19.5),
        line(12.0, 4.5, 6.0, 10.5),
        line(12.0, 4.5, 18.0, 10.5),
    ]
    Cut = 18 [
        ring(7.0, 17.8, 2.7),
        ring(17.0, 17.8, 2.7),
        line(8.4, 15.4, 16.5, 3.5),
        line(15.6, 15.4, 7.5, 3.5),
    ]
    Copy = 19 [
        frame(8.5, 7.5, 19.5, 21.0, 2.0),
        line(4.5, 16.5, 4.5, 4.5),
        line(4.5, 4.5, 6.0, 3.0),
        line(6.0, 3.0, 15.0, 3.0),
    ]
    Paste = 20 [
        frame(4.5, 4.5, 19.5, 21.0, 2.0),
        frame(9.0, 3.0, 15.0, 6.0, 1.0),
        line(8.5, 12.0, 15.5, 12.0),
        line(8.5, 16.5, 13.5, 16.5),
    ]
    Rename = 21 [
        line(4.0, 20.0, 5.2, 15.3),
        line(5.2, 15.3, 16.0, 4.5),
        line(16.0, 4.5, 19.5, 8.0),
        line(19.5, 8.0, 8.7, 18.8),
        line(8.7, 18.8, 4.0, 20.0),
    ]
    Save = 22 [
        frame(3.0, 3.0, 21.0, 21.0, 2.0),
        line(7.5, 3.0, 7.5, 9.0),
        line(7.5, 9.0, 16.5, 9.0),
        line(16.5, 9.0, 16.5, 3.0),
        line(7.5, 21.0, 7.5, 13.5),
        line(7.5, 13.5, 16.5, 13.5),
        line(16.5, 13.5, 16.5, 21.0),
    ]
    Undo = 23 [
        line(4.5, 9.0, 14.5, 9.0),
        line(4.5, 9.0, 9.0, 4.5),
        line(4.5, 9.0, 9.0, 13.5),
        arc(14.5, 14.25, 5.0, RIGHT, 1.57),
        line(14.5, 19.5, 9.0, 19.5),
    ]
    Redo = 24 [
        line(19.5, 9.0, 9.5, 9.0),
        line(19.5, 9.0, 15.0, 4.5),
        line(19.5, 9.0, 15.0, 13.5),
        arc(9.5, 14.25, 5.0, LEFT, 1.57),
        line(9.5, 19.5, 15.0, 19.5),
    ]
    Home = 25 [
        line(3.5, 12.0, 12.0, 4.0),
        line(12.0, 4.0, 20.5, 12.0),
        line(6.0, 10.0, 6.0, 20.0),
        line(6.0, 20.0, 18.0, 20.0),
        line(18.0, 20.0, 18.0, 10.0),
    ]
    Note = 26 [
        ring(7.0, 17.4, 2.8),
        ring(16.8, 15.6, 2.8),
        line(9.8, 17.4, 9.8, 6.0),
        line(19.6, 15.6, 19.6, 4.5),
        line(9.8, 6.0, 19.6, 4.5),
    ]
    Picture = 27 [
        frame(3.0, 4.5, 21.0, 19.5, 2.0),
        ring(8.5, 9.5, 1.5),
        line(5.0, 18.0, 13.0, 12.0),
        line(13.0, 12.0, 20.0, 18.0),
    ]
    Film = 28 [
        frame(3.0, 4.5, 21.0, 19.5, 2.0),
        line(10.0, 8.5, 10.0, 15.5),
        line(10.0, 8.5, 15.5, 12.0),
        line(15.5, 12.0, 10.0, 15.5),
    ]
    Download = 29 [
        line(12.0, 3.5, 12.0, 15.0),
        line(12.0, 15.0, 6.5, 9.5),
        line(12.0, 15.0, 17.5, 9.5),
        line(4.5, 20.0, 19.5, 20.0),
    ]
    Drive = 30 [
        frame(3.0, 7.5, 21.0, 16.5, 2.0),
        line(6.5, 12.0, 11.0, 12.0),
        line(17.0, 12.0, 17.0, 12.0),
    ]
    Plus = 31 [line(4.5, 12.0, 19.5, 12.0), line(12.0, 4.5, 12.0, 19.5),]
    Minus = 32 [line(4.5, 12.0, 19.5, 12.0),]
    Cross = 33 [line(6.0, 6.0, 18.0, 18.0), line(6.0, 18.0, 18.0, 6.0),]
    Divide = 34 [
        line(4.5, 12.0, 19.5, 12.0),
        line(12.0, 6.5, 12.0, 6.5).weight(2.8),
        line(12.0, 17.5, 12.0, 17.5).weight(2.8),
    ]
    Equals = 35 [line(5.0, 9.0, 19.0, 9.0), line(5.0, 15.0, 19.0, 15.0),]
    Window = 36 [frame(3.0, 4.5, 21.0, 19.5, 2.0), line(3.0, 9.0, 21.0, 9.0),]
    NewWindow = 37 [
        line(21.0, 10.5, 21.0, 4.5),
        line(21.0, 4.5, 3.0, 4.5),
        line(3.0, 4.5, 3.0, 19.0),
        line(3.0, 19.0, 11.5, 19.0),
        line(3.0, 9.0, 21.0, 9.0),
        line(17.5, 14.0, 17.5, 21.0),
        line(14.0, 17.5, 21.0, 17.5),
    ]
    Square = 38 [frame(4.5, 4.5, 19.5, 19.5, 2.0),]
    Stop = 39 [ring(12.0, 12.0, 8.5), line(6.0, 6.0, 18.0, 18.0),]
    About = 40 [
        ring(12.0, 12.0, 8.8),
        line(12.0, 11.0, 12.0, 16.5),
        line(12.0, 7.6, 12.0, 7.6).weight(2.2),
    ]
    Link = 41 [
        arc(8.0, 12.0, 4.5, LEFT, 1.57),
        line(8.0, 7.5, 10.5, 7.5),
        line(8.0, 16.5, 10.5, 16.5),
        arc(16.0, 12.0, 4.5, RIGHT, 1.57),
        line(16.0, 7.5, 13.5, 7.5),
        line(16.0, 16.5, 13.5, 16.5),
        line(8.5, 12.0, 15.5, 12.0),
    ]
    /// Four corners around something.
    Select = 42 [
        line(4.5, 8.5, 4.5, 4.5),
        line(4.5, 4.5, 8.5, 4.5),
        line(15.5, 4.5, 19.5, 4.5),
        line(19.5, 4.5, 19.5, 8.5),
        line(19.5, 15.5, 19.5, 19.5),
        line(19.5, 19.5, 15.5, 19.5),
        line(8.5, 19.5, 4.5, 19.5),
        line(4.5, 19.5, 4.5, 15.5),
        line(9.0, 12.0, 15.0, 12.0),
    ]

    Down = 43 [line(5.5, 9.0, 12.0, 15.5), line(12.0, 15.5, 18.5, 9.0),]
    Higher = 44 [line(5.5, 15.5, 12.0, 9.0), line(12.0, 9.0, 18.5, 15.5),]
    More = 45 [
        line(5.0, 12.0, 5.0, 12.0).weight(3.2),
        line(12.0, 12.0, 12.0, 12.0).weight(3.2),
        line(19.0, 12.0, 19.0, 12.0).weight(3.2),
    ]
    Bell = 46 [
        arc(12.0, 10.0, 6.0, UP, 1.571),
        line(6.0, 10.0, 6.0, 14.5),
        line(18.0, 10.0, 18.0, 14.5),
        line(6.0, 14.5, 4.2, 17.5),
        line(18.0, 14.5, 19.8, 17.5),
        line(4.2, 17.5, 19.8, 17.5),
        line(10.5, 20.8, 13.5, 20.8),
    ]
    /// A drawing pin.
    Pin = 47 [
        line(8.5, 3.5, 15.5, 3.5),
        line(9.5, 3.5, 9.5, 9.5),
        line(14.5, 3.5, 14.5, 9.5),
        line(9.5, 9.5, 6.5, 13.5),
        line(14.5, 9.5, 17.5, 13.5),
        line(6.5, 13.5, 17.5, 13.5),
        line(12.0, 13.5, 12.0, 20.5),
    ]
    Unpin = 48 [
        line(8.5, 3.5, 15.5, 3.5),
        line(9.5, 3.5, 9.5, 7.0),
        line(14.5, 3.5, 14.5, 9.5),
        line(14.5, 9.5, 17.5, 13.5),
        line(6.5, 13.5, 13.5, 13.5),
        line(12.0, 15.5, 12.0, 20.5),
        line(4.0, 4.0, 20.0, 20.0),
    ]
    Camera = 49 [
        frame(3.0, 7.0, 21.0, 19.5, 2.2),
        line(8.0, 7.0, 9.5, 4.5),
        line(9.5, 4.5, 14.5, 4.5),
        line(14.5, 4.5, 16.0, 7.0),
        ring(12.0, 13.0, 3.4),
    ]

    // ---- Pictures and drawing, in one colour ----

    ZoomIn = 110 [
        ring(10.5, 10.5, 6.2),
        line(15.2, 15.2, 20.0, 20.0),
        line(7.8, 10.5, 13.2, 10.5),
        line(10.5, 7.8, 10.5, 13.2),
    ]
    ZoomOut = 111 [
        ring(10.5, 10.5, 6.2),
        line(15.2, 15.2, 20.0, 20.0),
        line(7.8, 10.5, 13.2, 10.5),
    ]
    /// As large as fits.
    Fit = 112 [
        line(13.5, 10.5, 19.5, 4.5),
        line(19.5, 4.5, 14.5, 4.5),
        line(19.5, 4.5, 19.5, 9.5),
        line(10.5, 13.5, 4.5, 19.5),
        line(4.5, 19.5, 9.5, 19.5),
        line(4.5, 19.5, 4.5, 14.5),
    ]
    /// A quarter to the right.
    Turn = 113 [
        arc(12.0, 13.0, 7.0, 2.356, 2.4),
        line(12.3, 6.0, 15.5, 6.0),
        line(15.5, 6.0, 12.3, 2.8),
        line(15.5, 6.0, 12.3, 9.2),
    ]
    Brush = 114 [
        line(20.0, 4.0, 11.0, 13.0),
        ring(8.2, 15.8, 3.0),
        line(6.0, 18.0, 3.8, 20.2),
    ]
    Eraser = 115 [
        line(4.5, 14.5, 13.5, 5.5),
        line(13.5, 5.5, 19.5, 11.5),
        line(19.5, 11.5, 11.0, 20.0),
        line(11.0, 20.0, 10.0, 20.0),
        line(10.0, 20.0, 4.5, 14.5),
        line(9.0, 10.0, 15.0, 16.0),
        line(11.0, 20.0, 20.0, 20.0),
    ]
    /// A tin of paint with a drop.
    Bucket = 116 [
        line(10.0, 4.5, 17.5, 12.0),
        line(17.5, 12.0, 10.5, 19.0),
        line(10.5, 19.0, 3.5, 12.0),
        line(3.5, 12.0, 10.0, 4.5),
        line(3.5, 12.0, 17.5, 12.0),
        line(20.4, 16.0, 20.4, 18.0).weight(3.0),
    ]
    /// Picks up a colour.
    Dropper = 117 [
        line(4.5, 19.5, 5.5, 15.5),
        line(5.5, 15.5, 12.5, 8.5),
        line(4.5, 19.5, 8.5, 18.5),
        line(8.5, 18.5, 15.5, 11.5),
        line(11.0, 7.0, 17.0, 13.0),
        line(15.0, 9.0, 18.5, 5.5).weight(4.4),
    ]
    Ellipse = 118 [ring(12.0, 12.0, 8.0),]
    Stroke = 119 [line(4.5, 19.5, 19.5, 4.5),]
    /// The letter A.
    Letter = 120 [
        line(5.0, 19.5, 12.0, 4.5),
        line(12.0, 4.5, 19.0, 19.5),
        line(7.6, 14.0, 16.4, 14.0),
    ]
    /// A small square that becomes a large one.
    NewSize = 121 [
        frame(3.5, 10.5, 13.5, 20.5, 1.5),
        line(12.5, 11.5, 20.0, 4.0),
        line(20.0, 4.0, 14.5, 4.0),
        line(20.0, 4.0, 20.0, 9.5),
    ]
    /// Left becomes right.
    Across = 124 [
        line(12.0, 3.5, 12.0, 20.5),
        line(8.5, 6.5, 8.5, 17.5),
        line(8.5, 17.5, 3.0, 17.5),
        line(3.0, 17.5, 8.5, 6.5),
        line(15.5, 6.5, 15.5, 17.5),
        line(15.5, 17.5, 21.0, 17.5),
        line(21.0, 17.5, 15.5, 6.5),
    ]
    /// The top becomes the bottom.
    Over = 125 [
        line(3.5, 12.0, 20.5, 12.0),
        line(6.5, 8.5, 17.5, 8.5),
        line(17.5, 8.5, 17.5, 3.0),
        line(17.5, 3.0, 6.5, 8.5),
        line(6.5, 15.5, 17.5, 15.5),
        line(17.5, 15.5, 17.5, 21.0),
        line(17.5, 21.0, 6.5, 15.5),
    ]
    /// Two arrows that change places.
    Swap = 126 [
        line(4.0, 8.0, 19.5, 8.0),
        line(19.5, 8.0, 15.5, 4.0),
        line(20.0, 16.0, 4.5, 16.0),
        line(4.5, 16.0, 8.5, 20.0),
    ]
    /// Only a part stays.
    Crop = 127 [
        line(7.0, 3.0, 7.0, 17.0),
        line(7.0, 17.0, 21.0, 17.0),
        line(3.0, 7.0, 17.0, 7.0),
        line(17.0, 7.0, 17.0, 21.0),
    ]
    /// The key that takes away the last letter.
    Rubout = 122 [
        line(8.5, 6.0, 20.5, 6.0),
        line(20.5, 6.0, 20.5, 18.0),
        line(20.5, 18.0, 8.5, 18.0),
        line(8.5, 18.0, 3.5, 12.0),
        line(3.5, 12.0, 8.5, 6.0),
        line(11.5, 9.5, 16.5, 14.5),
        line(16.5, 9.5, 11.5, 14.5),
    ]
    EnterKey = 123 [
        line(19.5, 5.5, 19.5, 13.0),
        line(19.5, 13.0, 5.0, 13.0),
        line(5.0, 13.0, 9.5, 8.5),
        line(5.0, 13.0, 9.5, 17.5),
    ]

    // ---- Pictures in colour ----

    YellowFolder = 60 [
        block([1.5, 4.5, 10.5, 10.5], 1.8, 0xffe5a83a, 0xffdb9a2c),
        block([1.5, 6.0, 22.5, 19.5], 1.8, 0xffe5a83a, 0xffcb8620),
        block([1.5, 9.0, 22.5, 19.5], 1.8, 0xffffda7c, 0xfff6b840),
    ]
    Paper = 61 [
        block([4.5, 1.5, 19.5, 22.5], 2.2, 0xff9db0c8, 0xff7f94b0),
        block([6.0, 3.0, 18.0, 21.0], 1.0, 0xffffffff, 0xffecf1f7),
        line(8.5, 7.5, 15.5, 7.5).weight(1.3).colour(INK),
        line(8.5, 11.0, 15.5, 11.0).weight(1.3).colour(INK),
        line(8.5, 14.5, 12.5, 14.5).weight(1.3).colour(INK),
    ]
    /// A folder with a sheet of paper in it.
    Files = 62 [
        block([1.5, 3.0, 10.5, 12.0], 2.0, 0xffe2a233, 0xffd9962a),
        block([1.5, 4.5, 22.5, 21.0], 2.0, 0xffe2a233, 0xffc57f1c),
        block([4.5, 6.0, 19.5, 15.0], 1.0, 0xffffffff, 0xffe3ebf5),
        block([1.5, 9.0, 22.5, 21.0], 2.0, 0xffffda7c, 0xfff2ae33),
        block([9.0, 15.0, 15.0, 16.5], 0.8, 0xffc98520, 0xffc98520),
    ]
    Terminal = 63 [
        block([1.5, 3.0, 22.5, 21.0], 3.2, 0xff74839a, 0xff4c586b),
        block([3.0, 4.5, 21.0, 19.5], 2.0, 0xff2a3340, 0xff141920),
        line(6.8, 8.6, 10.2, 12.0).weight(2.0).colour(0xff76e0ae),
        line(10.2, 12.0, 6.8, 15.4).weight(2.0).colour(0xff76e0ae),
        line(12.8, 15.4, 17.0, 15.4).weight(1.8).colour(0xfff2f5f9),
    ]
    /// A page with a blue top, and a pencil.
    Editor = 64 [
        block([3.0, 1.5, 19.5, 22.5], 2.4, 0xff4a94ee, 0xff9aaec9),
        block([4.5, 6.0, 18.0, 21.0], 1.0, 0xffffffff, 0xffe9eff7),
        line(7.2, 10.2, 15.0, 10.2).weight(1.4).colour(INK),
        line(7.2, 13.6, 12.0, 13.6).weight(1.4).colour(INK),
        line(7.2, 17.0, 9.5, 17.0).weight(1.4).colour(INK),
        line(20.4, 10.2, 13.9, 16.7).weight(5.0).colour(0xffffffff),
        line(13.4, 17.2, 12.2, 18.4).weight(2.2).colour(0xff46536a),
        line(20.4, 10.2, 14.2, 16.4).weight(3.4).colour(0xfff4a42c),
        line(21.0, 9.6, 20.6, 10.0).weight(3.4).colour(0xffe2606e),
    ]
    Calculator = 65 [
        block([3.0, 1.5, 21.0, 22.5], 3.0, 0xff3fb488, 0xff176c53),
        block([6.0, 4.5, 18.0, 9.0], 1.0, 0xffe4fff2, 0xffbce9d5),
        block([6.0, 12.0, 9.0, 15.0], 0.7, KEY, KEY),
        block([10.5, 12.0, 13.5, 15.0], 0.7, KEY, KEY),
        block([15.0, 12.0, 18.0, 15.0], 0.7, SIGN, SIGN),
        block([6.0, 16.5, 9.0, 19.5], 0.7, KEY, KEY),
        block([10.5, 16.5, 13.5, 19.5], 0.7, KEY, KEY),
        block([15.0, 16.5, 18.0, 19.5], 0.7, SIGN, SIGN),
    ]
    Tasks = 66 [
        block([1.5, 3.0, 22.5, 21.0], 3.2, 0xff9474ea, 0xff4c35a2),
        block([6.0, 12.0, 9.0, 18.0], 0.8, 0xffe9e2ff, 0xffc3b3f7),
        block([10.5, 6.0, 13.5, 18.0], 0.8, 0xffffffff, 0xffd3c7fb),
        block([15.0, 9.0, 18.0, 18.0], 0.8, 0xfff6f2ff, 0xffcbbdf9),
    ]
    /// A gear wheel.
    Settings = 67 [
        line(12.0, 2.9, 12.0, 21.1).weight(4.4).colour(TOOTH),
        line(2.9, 12.0, 21.1, 12.0).weight(4.4).colour(TOOTH),
        line(5.6, 5.6, 18.4, 18.4).weight(4.4).colour(TOOTH),
        line(5.6, 18.4, 18.4, 5.6).weight(4.4).colour(TOOTH),
        ring(12.0, 12.0, 4.2).weight(8.4).colour(TOOTH),
        ring(12.0, 12.0, 5.4).weight(2.2).colour(0xffa9bad0),
        line(12.0, 12.0, 12.0, 12.0).weight(6.6).colour(0xffeaf0f7),
        line(12.0, 12.0, 12.0, 12.0).weight(3.0).colour(0xff3d8fd6),
    ]
    /// A screen on a foot.
    Monitor = 68 [
        block([10.5, 16.5, 13.5, 21.0], 0.0, 0xff71839b, 0xff9aabc1),
        block([6.0, 19.5, 18.0, 21.0], 0.8, 0xff93a5bc, 0xff8295ae),
        block([1.5, 3.0, 22.5, 18.0], 2.4, 0xff54657e, 0xff323f53),
        block([3.0, 4.5, 21.0, 16.5], 1.2, 0xff49c9c0, 0xff1c6f9c),
        arc(11.3, 10.5, 3.0, LEFT, 2.2).weight(1.7).colour(0xffffffff),
        line(14.6, 10.5, 14.6, 10.5).weight(2.0).colour(0xffffffff),
    ]
    EmptyBin = 69 [
        block([9.0, 1.5, 15.0, 6.0], 1.4, 0xff9fb2c9, 0xff9fb2c9),
        block([4.5, 4.5, 19.5, 22.5], 2.8, 0xffe3ebf4, 0xff94a9c2),
        block([3.0, 3.0, 21.0, 6.0], 1.4, 0xffc6d4e3, 0xffa3b6cc),
        line(8.6, 10.0, 8.6, 18.5).weight(1.5).colour(0xff7b90ab),
        line(12.0, 10.0, 12.0, 18.5).weight(1.5).colour(0xff7b90ab),
        line(15.4, 10.0, 15.4, 18.5).weight(1.5).colour(0xff7b90ab),
    ]
    /// The lid is off, and paper sticks out.
    FullBin = 70 [
        line(8.5, 5.0, 8.5, 10.0).weight(6.4).colour(0xffd3deea),
        line(15.0, 4.6, 15.0, 10.0).weight(6.8).colour(0xfff4f7fb),
        line(11.8, 6.4, 11.8, 10.0).weight(5.6).colour(0xffffffff),
        block([4.5, 8.0, 19.5, 22.5], 2.8, 0xffe3ebf4, 0xff94a9c2),
        block([3.0, 7.5, 21.0, 10.5], 1.4, 0xffc6d4e3, 0xffa3b6cc),
        line(8.6, 13.5, 8.6, 18.8).weight(1.5).colour(0xff7b90ab),
        line(12.0, 13.5, 12.0, 18.8).weight(1.5).colour(0xff7b90ab),
        line(15.4, 13.5, 15.4, 18.8).weight(1.5).colour(0xff7b90ab),
    ]
    /// A shield with a keyhole. Not a tick, which would say that all is well.
    Security = 71 [
        block([3.0, 3.0, 21.0, 13.5], 2.4, 0xff3fa9e0, 0xff2b86c8),
        line(7.2, 11.4, 12.0, 18.0).weight(8.4).colour(0xff2678b8),
        line(16.8, 11.4, 12.0, 18.0).weight(8.4).colour(0xff2678b8),
        line(12.0, 9.0, 12.0, 9.0).weight(5.0).colour(0xffffffff),
        line(12.0, 10.0, 12.0, 14.6).weight(2.4).colour(0xffffffff),
    ]
    /// A palette with three colours, and a brush.
    Paint = 72 [
        ring(11.0, 13.0, 4.6).weight(9.2).colour(0xfff0e2cf),
        ring(11.0, 13.0, 8.6).weight(1.6).colour(0xffd6bd9c),
        line(6.0, 11.6, 6.0, 11.6).weight(3.6).colour(0xffe0526a),
        line(8.0, 16.8, 8.0, 16.8).weight(3.6).colour(0xff3a9be0),
        line(13.6, 17.4, 13.6, 17.4).weight(3.6).colour(0xff45b079),
        line(20.4, 3.6, 13.0, 11.0).weight(2.6).colour(0xff7a5634),
        line(13.4, 10.6, 11.4, 12.6).weight(4.0).colour(0xfff4a42c),
    ]
    /// Hills under a sun, in a frame.
    Photos = 73 [
        block([1.5, 3.0, 22.5, 21.0], 2.6, 0xfff5f8fc, 0xffcfdae7),
        block([3.0, 4.5, 21.0, 19.5], 1.4, 0xff7cc7f2, 0xffc3e6f7),
        line(16.5, 8.8, 16.5, 8.8).weight(4.2).colour(0xffffc94a),
        line(8.4, 12.6, 5.6, 17.0).weight(4.6).colour(0xff3f9d6d),
        line(8.4, 12.6, 12.6, 17.0).weight(4.6).colour(0xff3f9d6d),
        line(15.4, 14.6, 18.4, 17.0).weight(4.6).colour(0xff2f7f58),
        block([3.0, 16.5, 21.0, 19.5], 1.2, 0xff2f7f58, 0xff256a49),
    ]
    ClockFace = 74 [
        ring(12.0, 12.0, 5.2).weight(10.4).colour(0xfff6f9fc),
        ring(12.0, 12.0, 9.4).weight(2.2).colour(0xff3c76c9),
        line(12.0, 12.0, 12.0, 6.6).weight(1.9).colour(0xff2c3a4e),
        line(12.0, 12.0, 15.8, 14.2).weight(1.9).colour(0xff2c3a4e),
        line(12.0, 12.0, 12.0, 12.0).weight(2.8).colour(0xffe2606e),
    ]
    Calendar = 75 [
        block([3.0, 3.0, 21.0, 22.5], 2.6, 0xffe4ebf3, 0xffb5c3d4),
        block([4.5, 4.5, 19.5, 21.0], 1.2, 0xffffffff, 0xffeef3f8),
        block([3.0, 3.0, 21.0, 9.0], 2.6, 0xffe8606a, 0xffc94451),
        line(8.0, 2.6, 8.0, 4.8).weight(1.9).colour(0xff53627a),
        line(16.0, 2.6, 16.0, 4.8).weight(1.9).colour(0xff53627a),
        block([6.0, 12.0, 9.0, 14.2], 0.5, INK, INK),
        block([10.5, 12.0, 13.5, 14.2], 0.5, INK, INK),
        block([15.0, 12.0, 18.0, 14.2], 0.5, INK, INK),
        block([6.0, 16.5, 9.0, 18.7], 0.5, INK, INK),
        block([10.5, 16.5, 13.5, 18.7], 0.5, 0xffe8606a, 0xffc94451),
    ]
    StickyNote = 76 [
        block([3.0, 3.0, 21.0, 21.0], 1.8, 0xffffe27a, 0xfff7c948),
        block([3.0, 3.0, 21.0, 6.0], 1.6, 0xfff2bd38, 0xfff2bd38),
        line(6.6, 10.5, 17.0, 10.5).weight(1.5).colour(0xffa67b1c),
        line(6.6, 14.0, 17.0, 14.0).weight(1.5).colour(0xffa67b1c),
        line(6.6, 17.5, 12.0, 17.5).weight(1.5).colour(0xffa67b1c),
    ]
    /// A camera with a blue lens.
    Screenshot = 77 [
        block([7.5, 3.0, 16.5, 9.0], 1.8, 0xff6c7c92, 0xff55657b),
        block([1.5, 6.0, 22.5, 21.0], 3.0, 0xff6c7c92, 0xff3d4a5d),
        ring(12.0, 13.5, 3.0).weight(6.0).colour(0xff8fd0f5),
        ring(12.0, 13.5, 4.9).weight(1.8).colour(0xfff2f6fa),
        line(18.6, 9.4, 18.6, 9.4).weight(2.0).colour(0xffffc65c),
    ]
    /// The letters that are hard to type.
    Characters = 78 [
        block([1.5, 3.0, 22.5, 21.0], 3.2, 0xff4db3a8, 0xff20786f),
        arc(8.2, 11.4, 3.2, UP, 2.5).weight(1.9).colour(0xffffffff),
        line(4.9, 16.5, 7.2, 16.5).weight(1.9).colour(0xffffffff),
        line(9.2, 16.5, 11.5, 16.5).weight(1.9).colour(0xffffffff),
        line(15.0, 8.2, 18.8, 8.2).weight(1.9).colour(0xffffe08a),
        line(16.9, 8.2, 16.9, 16.5).weight(1.9).colour(0xffffe08a),
        line(15.0, 16.5, 18.8, 16.5).weight(1.9).colour(0xffffe08a),
    ]
    Magnifier = 79 [
        line(15.6, 15.6, 20.4, 20.4).weight(4.2).colour(0xff8a5a3a),
        ring(10.2, 10.2, 3.6).weight(7.2).colour(0xffcdebfa),
        ring(10.2, 10.2, 7.2).weight(2.4).colour(0xff5d6f88),
        line(10.2, 7.0, 10.2, 13.4).weight(1.9).colour(0xff2b86c8),
        line(7.0, 10.2, 13.4, 10.2).weight(1.9).colour(0xff2b86c8),
    ]
    /// A keyboard.
    Keys = 80 [
        block([1.5, 6.0, 22.5, 19.5], 2.6, 0xff78889f, 0xff4b5a6f),
        block([3.9, 8.4, 6.6, 11.1], 0.6, 0xffffffff, 0xffdfe7f0),
        block([8.1, 8.4, 10.8, 11.1], 0.6, 0xffffffff, 0xffdfe7f0),
        block([12.3, 8.4, 15.0, 11.1], 0.6, 0xffffffff, 0xffdfe7f0),
        block([16.5, 8.4, 20.1, 11.1], 0.6, 0xff7fd0f2, 0xff58b4e0),
        block([3.9, 13.8, 6.6, 16.8], 0.6, 0xffffffff, 0xffdfe7f0),
        block([8.1, 13.8, 15.9, 16.8], 0.6, 0xffffffff, 0xffdfe7f0),
        block([17.4, 13.8, 20.1, 16.8], 0.6, 0xffffffff, 0xffdfe7f0),
    ]
    /// Two playing cards, the front one with a diamond.
    Cards = 81 [
        block([3.0, 3.0, 15.0, 19.5], 1.8, 0xff4c7fd0, 0xff2c549d),
        block([8.2, 4.5, 21.0, 22.5], 1.8, 0xff9fb0c6, 0xff8497b1),
        block([9.0, 5.2, 20.2, 21.8], 1.2, 0xffffffff, 0xffeef2f7),
        line(14.6, 11.0, 14.6, 16.0).weight(1.6).colour(0xffd83a4e),
        line(14.6, 10.8, 12.4, 13.5).weight(2.4).colour(0xffd83a4e),
        line(14.6, 10.8, 16.8, 13.5).weight(2.4).colour(0xffd83a4e),
        line(14.6, 16.2, 12.4, 13.5).weight(2.4).colour(0xffd83a4e),
        line(14.6, 16.2, 16.8, 13.5).weight(2.4).colour(0xffd83a4e),
    ]
    /// Squares, one of them opened, and a flag.
    Mines = 82 [
        block([1.5, 1.5, 22.5, 22.5], 3.0, 0xff7f90a8, 0xff5b6b82),
        block([3.6, 3.6, 11.4, 11.4], 1.0, 0xffdfe7f0, 0xffbccadb),
        block([12.6, 3.6, 20.4, 11.4], 1.0, 0xff9cd28a, 0xff73b65e),
        block([3.6, 12.6, 11.4, 20.4], 1.0, 0xff9cd28a, 0xff73b65e),
        block([12.6, 12.6, 20.4, 20.4], 1.0, 0xffdfe7f0, 0xffbccadb),
        line(15.4, 14.4, 15.4, 18.8).weight(1.4).colour(0xff3d4a5d),
        line(16.2, 15.2, 17.6, 15.9).weight(2.4).colour(0xffd83a4e),
    ]
    /// A window with a line to type a command in.
    RunBox = 83 [
        block([1.5, 4.5, 22.5, 19.5], 2.6, 0xff5d8fdb, 0xff3560a8),
        block([3.0, 8.4, 21.0, 18.0], 1.2, 0xffffffff, 0xffe9eff7),
        block([5.4, 11.1, 18.6, 15.3], 0.8, 0xffcfdbe9, 0xffcfdbe9),
        line(7.4, 13.2, 11.0, 13.2).weight(1.7).colour(0xff2c3a4e),
        line(13.2, 12.4, 13.2, 14.0).weight(1.4).colour(0xffe2606e),
    ]
    /// Two wheels that turn each other.
    Services = 84 [
        line(8.4, 3.6, 8.4, 15.6).weight(3.2).colour(TOOTH),
        line(2.4, 9.6, 14.4, 9.6).weight(3.2).colour(TOOTH),
        line(4.2, 5.4, 12.6, 13.8).weight(3.2).colour(TOOTH),
        line(4.2, 13.8, 12.6, 5.4).weight(3.2).colour(TOOTH),
        ring(8.4, 9.6, 2.8).weight(5.6).colour(TOOTH),
        line(8.4, 9.6, 8.4, 9.6).weight(4.2).colour(0xffeaf0f7),
        line(17.2, 12.0, 17.2, 21.6).weight(2.8).colour(0xff3d8fd6),
        line(12.4, 16.8, 22.0, 16.8).weight(2.8).colour(0xff3d8fd6),
        line(13.8, 13.4, 20.6, 20.2).weight(2.8).colour(0xff3d8fd6),
        line(13.8, 20.2, 20.6, 13.4).weight(2.8).colour(0xff3d8fd6),
        line(17.2, 16.8, 17.2, 16.8).weight(3.4).colour(0xffeaf0f7),
    ]
    /// A book with dots and lines, one for each thing that happened.
    Journal = 85 [
        block([3.0, 1.5, 21.0, 22.5], 2.4, 0xff8a6fd0, 0xff58409c),
        block([6.0, 3.0, 19.5, 21.0], 1.0, 0xffffffff, 0xffece8f7),
        line(8.6, 7.5, 8.6, 7.5).weight(2.0).colour(0xff45b079),
        line(11.6, 7.5, 16.8, 7.5).weight(1.4).colour(INK),
        line(8.6, 12.0, 8.6, 12.0).weight(2.0).colour(0xfff4a42c),
        line(11.6, 12.0, 16.8, 12.0).weight(1.4).colour(INK),
        line(8.6, 16.5, 8.6, 16.5).weight(2.0).colour(0xffd83a4e),
        line(11.6, 16.5, 16.8, 16.5).weight(1.4).colour(INK),
    ]
    /// A chip with an i on it.
    Information = 86 [
        line(7.5, 2.4, 7.5, 21.6).weight(1.6).colour(0xffc9a44a),
        line(12.0, 2.4, 12.0, 21.6).weight(1.6).colour(0xffc9a44a),
        line(16.5, 2.4, 16.5, 21.6).weight(1.6).colour(0xffc9a44a),
        line(2.4, 7.5, 21.6, 7.5).weight(1.6).colour(0xffc9a44a),
        line(2.4, 12.0, 21.6, 12.0).weight(1.6).colour(0xffc9a44a),
        line(2.4, 16.5, 21.6, 16.5).weight(1.6).colour(0xffc9a44a),
        block([4.5, 4.5, 19.5, 19.5], 2.0, 0xff3f9d8d, 0xff1d675d),
        line(12.0, 8.4, 12.0, 8.4).weight(2.4).colour(0xffffffff),
        line(12.0, 11.6, 12.0, 16.0).weight(2.1).colour(0xffffffff),
    ]
    /// A line that goes up and down.
    Curve = 87 [
        block([1.5, 3.0, 22.5, 21.0], 3.2, 0xff2f4058, 0xff18222f),
        line(4.5, 12.0, 19.5, 12.0).weight(1.0).colour(0xff47597a),
        line(4.8, 16.2, 8.4, 11.4).weight(1.9).colour(0xff5fd0f5),
        line(8.4, 11.4, 11.4, 14.4).weight(1.9).colour(0xff5fd0f5),
        line(11.4, 14.4, 15.0, 7.2).weight(1.9).colour(0xff5fd0f5),
        line(15.0, 7.2, 19.2, 12.6).weight(1.9).colour(0xff5fd0f5),
    ]
    /// A flag at the start.
    Startup = 88 [
        block([1.5, 1.5, 22.5, 22.5], 4.5, 0xff57b98a, 0xff25805a),
        line(8.0, 6.0, 8.0, 18.6).weight(2.0).colour(0xffffffff),
        block([8.0, 6.0, 17.4, 12.6], 1.0, 0xffffffff, 0xffd9f2e6),
    ]
    /// A clock in front of a calendar.
    Planned = 89 [
        block([1.5, 3.0, 18.0, 19.5], 2.4, 0xffe4ebf3, 0xffb5c3d4),
        block([1.5, 3.0, 18.0, 8.4], 2.4, 0xff4c8fd8, 0xff3570b4),
        block([4.5, 11.1, 7.5, 13.2], 0.5, INK, INK),
        block([9.0, 11.1, 12.0, 13.2], 0.5, INK, INK),
        ring(16.5, 16.5, 3.0).weight(6.0).colour(0xffffffff),
        ring(16.5, 16.5, 5.2).weight(1.6).colour(0xff3c4b60),
        line(16.5, 16.5, 16.5, 13.6).weight(1.4).colour(0xff3c4b60),
        line(16.5, 16.5, 18.6, 17.4).weight(1.4).colour(0xff3c4b60),
    ]
    /// Two people.
    People = 90 [
        line(16.6, 8.4, 16.6, 8.4).weight(5.6).colour(0xff7fb4e6),
        block([11.4, 12.0, 22.5, 19.5], 4.0, 0xff7fb4e6, 0xff5a93cb),
        line(8.8, 7.2, 8.8, 7.2).weight(7.6).colour(0xfff3c49b),
        block([1.5, 12.6, 16.2, 22.5], 5.0, 0xff3f7fd0, 0xff2a5ca4),
    ]
    /// Switches that stand in different places.
    Toggles = 91 [
        block([1.5, 3.0, 22.5, 21.0], 3.2, 0xfff4f7fb, 0xffc9d5e3),
        line(7.5, 8.4, 16.5, 8.4).weight(5.0).colour(0xff3d8fd6),
        line(16.4, 8.4, 16.4, 8.4).weight(3.4).colour(0xffffffff),
        line(7.5, 15.6, 16.5, 15.6).weight(5.0).colour(0xff8fa1b8),
        line(7.6, 15.6, 7.6, 15.6).weight(3.4).colour(0xffffffff),
    ]
    /// A drive, partly full.
    Storage = 92 [
        block([1.5, 6.0, 22.5, 18.0], 2.8, 0xffe3ebf4, 0xff9db0c7),
        block([4.5, 9.0, 19.5, 12.0], 1.2, 0xff8fa1b8, 0xff8fa1b8),
        block([4.5, 9.0, 13.5, 12.0], 1.2, 0xff4aa3ea, 0xff2f80c6),
        line(18.4, 15.0, 18.4, 15.0).weight(1.8).colour(0xff45b079),
    ]
    /// A folder with a zip down the middle.
    Zip = 93 [
        block([1.5, 4.5, 10.5, 10.5], 1.8, 0xffe5a83a, 0xffdb9a2c),
        block([1.5, 6.0, 22.5, 19.5], 1.8, 0xffffda7c, 0xfff2ae33),
        line(12.0, 7.2, 13.4, 7.2).weight(1.4).colour(0xff6c5320),
        line(10.6, 9.0, 12.0, 9.0).weight(1.4).colour(0xff6c5320),
        line(12.0, 10.8, 13.4, 10.8).weight(1.4).colour(0xff6c5320),
        line(10.6, 12.6, 12.0, 12.6).weight(1.4).colour(0xff6c5320),
        block([10.5, 13.8, 13.5, 18.0], 0.9, 0xff8a6a2a, 0xff6c5320),
    ]

    // ---- For games ----

    /// Round and back to the start.
    Back = 109 [
        arc(12.0, 12.5, 7.0, RIGHT, 2.5),
        line(6.4, 16.7, 6.4, 11.6),
        line(6.4, 16.7, 11.4, 16.7),
    ]
    Flag = 128 [
        line(8.0, 4.0, 8.0, 20.5).weight(2.0),
        line(6.0, 20.5, 12.0, 20.5).weight(2.0),
        line(9.6, 5.4, 17.0, 8.6).weight(2.6).colour(0xffe2485a),
        line(9.6, 7.6, 16.0, 8.8).weight(2.6).colour(0xffe2485a),
        line(9.6, 9.8, 16.0, 9.2).weight(2.6).colour(0xffe2485a),
        line(9.6, 12.2, 17.0, 9.0).weight(2.6).colour(0xffe2485a),
    ]
    Mine = 129 [
        line(12.0, 3.0, 12.0, 21.0).weight(2.0),
        line(3.0, 12.0, 21.0, 12.0).weight(2.0),
        line(5.8, 5.8, 18.2, 18.2).weight(2.0),
        line(5.8, 18.2, 18.2, 5.8).weight(2.0),
        dot(12.0, 12.0, 12.0),
        dot(9.8, 9.8, 2.8).colour(0xffffffff),
    ]
    Spade = 130 [
        slant(12.0, 9.3, -3.0),
        slant(12.0, 9.3, -1.0),
        slant(12.0, 9.3, 1.0),
        slant(12.0, 9.3, 3.0),
        slope(12.0, 9.3, -3.0),
        slope(12.0, 9.3, 3.0),
        dot(9.0, 12.3, 8.5),
        dot(15.0, 12.3, 8.5),
        line(12.0, 13.0, 12.0, 20.4).weight(2.2),
        line(9.4, 20.4, 14.6, 20.4).weight(1.8),
    ]
    Heart = 131 [
        slant(12.0, 14.0, -3.0),
        slant(12.0, 14.0, -1.0),
        slant(12.0, 14.0, 1.0),
        slant(12.0, 14.0, 3.0),
        slope(12.0, 14.0, -3.0),
        slope(12.0, 14.0, 3.0),
        dot(9.0, 11.0, 8.5),
        dot(15.0, 11.0, 8.5),
    ]
    Diamond = 132 [
        facet(0.0),
        facet(0.25),
        facet(0.5),
        facet(0.75),
        facet(1.0),
        line(12.0, 5.0, 6.6, 12.0).weight(2.5),
        line(17.4, 12.0, 12.0, 19.0).weight(2.5),
    ]
    Club = 133 [
        dot(12.0, 7.6, 8.2),
        dot(7.7, 13.6, 8.2),
        dot(16.3, 13.6, 8.2),
        dot(12.0, 12.0, 5.0),
        line(12.0, 12.0, 12.0, 20.4).weight(2.2),
        line(9.4, 20.4, 14.6, 20.4).weight(1.8),
    ]

    /// [`Icon::Zip`] as an outline, for menus.
    ZipLine = 134 [
        line(3.0, 17.5, 3.0, 6.0),
        line(3.0, 6.0, 4.5, 4.5),
        line(4.5, 4.5, 8.0, 4.5),
        line(8.0, 4.5, 10.0, 7.0),
        line(10.0, 7.0, 19.5, 7.0),
        line(19.5, 7.0, 21.0, 8.5),
        line(21.0, 8.5, 21.0, 17.5),
        line(21.0, 17.5, 19.5, 19.0),
        line(19.5, 19.0, 4.5, 19.0),
        line(4.5, 19.0, 3.0, 17.5),
        line(14.5, 7.0, 14.5, 10.0),
        line(14.5, 12.0, 14.5, 12.5),
        line(13.0, 15.0, 16.0, 15.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_parts_and_stays_on_its_grid() {
        for &icon in Icon::ALL {
            let parts = parts(icon as u32);
            assert!(!parts.is_empty(), "{icon:?} is empty");
            for part in parts {
                // The line width of the thickest use of an icon in one colour.
                let half = if part.weight > 0.0 { part.weight } else { 3.4 } / 2.0;
                let [a, b, c, d] = part.at;
                let reach = match part.form {
                    Form::Block => [a, b, c, d],
                    Form::Arc => {
                        let r = part.radius;
                        [a - r, b - r, a + r, b + r]
                    }
                    _ => [a.min(c) - half, b.min(d) - half, a.max(c) + half, b.max(d) + half],
                };
                for v in reach {
                    assert!((0.0..=24.0).contains(&v), "{icon:?} sticks out: {reach:?}");
                }
            }
        }
    }
}
