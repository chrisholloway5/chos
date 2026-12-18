//! The brush that the desktop and its apps draw with. It only adds shapes to the
//! list; nothing is coloured until the GPU works through them.

use crate::font::{self, Face, Font, next_char, set_number};
use crate::geom::{Rect, Scale, limit, max, min};
use crate::icon::{Icon, WEIGHT};
use crate::list::{Form, Lens, List, SHAPES, Shape, TEXT};
use crate::state::WINDOWS;
use crate::theme::{Look, Role};

pub struct Painter<'a> {
    list: &'a mut List,
    font: &'a Font<'a>,
    pub look: Look,
    pub scale: Scale,
    clip: Rect,
    clip_radius: i32,
    /// Where the mouse is, if it is on what is being drawn now. Otherwise far away.
    pub mouse: [i32; 2],
    /// False while drawing a window that does not have the keyboard.
    pub in_use: bool,
    /// Areas that something solid will be drawn over later. What lies completely
    /// behind one of them is left out.
    covers: [Rect; WINDOWS],
    cover_count: usize,
    /// All that can be drawn in. Usually the screen.
    bounds: Rect,
    small: Small,
}

/// How to draw a small copy of a window.
#[derive(Clone, Copy)]
struct Small {
    /// Its size, as a part of the real one. 1 for the real thing.
    by: f32,
    /// The corner of the window, and where that goes.
    from: [f32; 2],
    to: [f32; 2],
    /// The copy stays in here.
    clip: Rect,
}

impl Small {
    /// Moves and shrinks a shape that is drawn as if at its real place.
    fn apply(&self, shape: &mut Shape) {
        let place = |v: f32, side: usize| self.to[side] + (v - self.from[side]) * self.by;
        let [x0, y0, x1, y1] = shape.area;
        shape.area[0] = place(x0, 0);
        shape.area[1] = place(y0, 1);
        if shape.form != Form::Arc {
            shape.area[2] = place(x1, 0);
            shape.area[3] = place(y1, 1);
        }
        if matches!(shape.form, Form::Text | Form::Mono) {
            shape.form = Form::Tiny;
            shape.radius = 1.0 / self.by;
        } else {
            shape.radius *= self.by;
        }
        if shape.form != Form::Icon {
            shape.width *= self.by;
        }
        let [x0, y0, x1, y1] = shape.clip;
        // The tiny extra makes the GPU and the processor agree on which way to round.
        let near = |v: i16, side: usize| (place(v as f32, side) + 0.01) as i32;
        let (x, y) = (near(x0, 0), near(y0, 1));
        let clip = Rect::new(x, y, near(x1, 0) + 1 - x, near(y1, 1) + 1 - y).meet(&self.clip);
        shape.clip = [clip.x as i16, clip.y as i16, clip.right() as i16, clip.bottom() as i16];
        shape.clip_radius *= self.by;
    }
}

/// Nowhere near anything.
pub const AWAY: [i32; 2] = [i32::MIN, i32::MIN];

/// The area that could be drawn in before [`Painter::narrow`].
#[derive(Clone, Copy)]
pub struct Clip {
    area: Rect,
    radius: i32,
}

/// Letters in equal cells, while they are being put in the list.
pub struct Cells {
    first: u32,
    count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Align {
    Left = 0,
    Middle = 1,
    Right = 2,
}

/// Letters already placed in the list.
struct Run {
    set: u32,
    first: u32,
    count: u32,
    width: i32,
}

const ELLIPSIS: u32 = '…' as u32;

impl<'a> Painter<'a> {
    pub fn new(list: &'a mut List, font: &'a Font<'a>) -> Self {
        let clip = Rect::new(0, 0, list.width, list.height);
        let look = list.look;
        let scale = Scale { step: look.scale };
        let covers = [Rect::new(0, 0, 0, 0); WINDOWS];
        Painter {
            list,
            font,
            look,
            scale,
            clip,
            clip_radius: 0,
            mouse: AWAY,
            in_use: true,
            covers,
            cover_count: 0,
            bounds: clip,
            small: Small { by: 1.0, from: [0.0; 2], to: [0.0; 2], clip },
        }
    }

    // ---- The lens of the magnifier ----

    /// Says where the typing mark is, also while it is dark, or what else the keyboard is on.
    pub fn mark_at(&mut self, area: Rect) {
        if self.in_use && self.small.by == 1.0 {
            self.list.mark = [area.x + area.w / 2, area.y + area.h / 2];
        }
    }

    pub fn mark(&self) -> Option<[i32; 2]> {
        if self.list.mark[0] == i32::MIN { None } else { Some(self.list.mark) }
    }

    /// `area` enlarges what is behind the shapes from `first` to the last one so far.
    pub fn lens(&mut self, area: Rect, zoom: i32, first: u32) {
        if self.small.by == 1.0 && area.w >= zoom && area.h >= zoom {
            let area = area.meet(&Rect::new(0, 0, self.list.width, self.list.height));
            self.list.lens = Lens { area, zoom, first, end: self.list.count, ..Lens::NONE };
        }
    }

    /// Puts this place in the middle of the lens, or near it at the edge of the screen.
    pub fn aim_lens(&mut self, [x, y]: [i32; 2]) {
        let (w, h) = (self.list.width, self.list.height);
        let lens = &mut self.list.lens;
        if lens.zoom > 0 {
            // The last pixel may be only partly in view.
            let wide = (lens.area.w + lens.zoom - 1) / lens.zoom;
            let high = (lens.area.h + lens.zoom - 1) / lens.zoom;
            lens.from = [limit(x - wide / 2, 0, w - wide), limit(y - high / 2, 0, h - high)];
        }
    }

    // ---- Small copies of windows ----

    /// True if the list has room for another window with this many letters.
    pub fn has_room(&self, letters: i32) -> bool {
        const MOST: usize = 1024;
        self.list.count as usize + MOST < SHAPES
            && self.list.text_count as usize + (letters as usize) < TEXT / 2
    }

    /// From now on, what is drawn in `from` appears in `to`, which is smaller but has
    /// the same form. Until [`Painter::grow`].
    pub fn shrink(&mut self, from: Rect, to: Rect) {
        self.small = Small {
            by: to.w as f32 / from.w as f32,
            from: [from.x as f32, from.y as f32],
            to: [to.x as f32, to.y as f32],
            clip: to,
        };
        // Parts outside the screen can be seen in the copy.
        self.bounds = from;
        self.unclip();
    }

    /// How many shapes there are. With this before and after drawing something, it can
    /// be repeated.
    pub fn count(&self) -> u32 {
        self.list.count
    }

    /// Draws the shapes from number `first` up to `end` once more, as small as
    /// [`Painter::shrink`] says. Much quicker than finding the place of each letter again.
    pub fn repeat(&mut self, [first, end]: [u32; 2]) {
        let mut i = first;
        while i < end {
            let mut shape = self.list.shapes[i as usize];
            self.small.apply(&mut shape);
            self.list.push(&shape);
            i += 1;
        }
    }

    pub fn grow(&mut self) {
        self.small.by = 1.0;
        self.bounds = Rect::new(0, 0, self.list.width, self.list.height);
        self.unclip();
    }

    // ---- Leaving out what cannot be seen ----

    pub fn forget_covers(&mut self) {
        self.cover_count = 0;
    }

    pub fn cover(&mut self, area: Rect) {
        if self.cover_count < WINDOWS {
            self.covers[self.cover_count] = area;
            self.cover_count += 1;
        }
    }

    /// True if an area will be covered completely, or lies outside the clip.
    pub fn hidden(&self, area: &Rect) -> bool {
        let seen = area.meet(&self.clip);
        if seen.w == 0 || seen.h == 0 {
            return true;
        }
        let mut i = 0;
        while i < self.cover_count {
            if self.covers[i].meet(&seen) == seen {
                return true;
            }
            i += 1;
        }
        false
    }

    /// The part of a line of text that is worth drawing: without its covered ends.
    pub fn seen(&self, line: &Rect) -> Rect {
        let mut seen = line.meet(&self.clip);
        // Cutting off one end can bring the next cover to the edge, so look twice.
        let mut i = 0;
        while i < 2 * self.cover_count {
            let cover = &self.covers[i % self.cover_count];
            if cover.y <= seen.y && cover.bottom() >= seen.bottom() {
                if cover.x <= seen.x {
                    let cut = min(max(cover.right() - seen.x, 0), seen.w);
                    seen = Rect { x: seen.x + cut, w: seen.w - cut, ..seen };
                } else if cover.right() >= seen.right() {
                    seen.w = min(max(cover.x - seen.x, 0), seen.w);
                }
            }
            i += 1;
        }
        seen
    }

    /// True if the mouse is on this part of what is being drawn.
    pub fn over(&self, area: &Rect) -> bool {
        let [x, y] = self.mouse;
        area.contains(x, y) && self.clip.contains(x, y)
    }

    pub fn px(&self, size: i32) -> i32 {
        self.scale.px(size)
    }

    pub fn colour(&self, role: Role) -> u32 {
        self.look.colour(role)
    }

    /// From now on, draws only inside `area`.
    pub fn clip(&mut self, area: Rect, radius: i32) {
        self.clip = area.meet(&self.bounds);
        // Round corners only make sense where the real corners are.
        self.clip_radius = if self.clip == area { radius } else { 0 };
    }

    /// Also leaves out everything above `y`. The new corners at the top are not round.
    pub fn clip_below(&mut self, y: i32) {
        let hidden = max(y - self.clip.y, 0);
        if hidden > 0 {
            self.clip_radius = -self.clip_radius.abs();
        }
        self.clip.y += hidden;
        self.clip.h = max(self.clip.h - hidden, 0);
    }

    /// Draws only inside `area` too, until [`Painter::widen`].
    pub fn narrow(&mut self, area: Rect) -> Clip {
        let old = Clip { area: self.clip, radius: self.clip_radius };
        self.clip = self.clip.meet(&area);
        if self.clip != old.area {
            self.clip_radius = 0;
        }
        old
    }

    pub fn widen(&mut self, old: Clip) {
        self.clip = old.area;
        self.clip_radius = old.radius;
    }

    pub fn unclip(&mut self) {
        self.clip = self.bounds;
        self.clip_radius = 0;
    }

    fn push(&mut self, form: Form, area: [f32; 4], radius: f32, width: f32, colours: [u32; 2]) {
        self.push_text(
            form,
            area,
            radius,
            width,
            colours,
            &Run { set: 0, first: 0, count: 0, width: 0 },
        );
    }

    fn push_text(
        &mut self,
        form: Form,
        area: [f32; 4],
        radius: f32,
        width: f32,
        colours: [u32; 2],
        run: &Run,
    ) {
        let c = self.clip;
        let mut shape = Shape {
            form,
            colour: colours[0],
            colour2: colours[1],
            radius,
            width,
            area,
            clip: [c.x as i16, c.y as i16, c.right() as i16, c.bottom() as i16],
            clip_radius: self.clip_radius as f32,
            set: run.set,
            first: run.first,
            count: run.count,
        };
        if self.hidden(&shape.bounds()) {
            return;
        }
        if self.small.by < 1.0 {
            self.small.apply(&mut shape);
        }
        self.list.push(&shape);
    }

    pub fn wallpaper(&mut self) {
        let area = corners(&self.clip);
        self.push(Form::Wallpaper, area, 0.0, 0.0, [0, 0]);
    }

    pub fn glass(&mut self, area: Rect, radius: i32, role: Role) {
        let colour = self.colour(role);
        self.push(Form::Glass, corners(&area), radius as f32, 0.0, [colour, colour]);
    }

    pub fn fill(&mut self, area: Rect, radius: i32, colour: u32) {
        self.push(Form::Fill, corners(&area), radius as f32, 0.0, [colour, colour]);
    }

    pub fn gradient(&mut self, area: Rect, radius: i32, top: u32, bottom: u32) {
        self.push(Form::Fill, corners(&area), radius as f32, 0.0, [top, bottom]);
    }

    /// `width` may be part of a pixel. It is measured in real pixels.
    pub fn outline(&mut self, area: Rect, radius: i32, width: f32, colour: u32) {
        self.push(Form::Outline, corners(&area), radius as f32, width, [colour, colour]);
    }

    pub fn shadow(&mut self, area: Rect, radius: i32, reach: i32, colour: u32) {
        self.push(Form::Shadow, corners(&area), radius as f32, reach as f32, [colour, colour]);
    }

    pub fn line(&mut self, ends: [f32; 4], width: f32, colour: u32) {
        self.push(Form::Line, ends, width * 0.5, 0.0, [colour, colour]);
    }

    /// Part of a ring: its middle points in `direction`, and it reaches `reach` to
    /// each side. Both are in radians, and zero points right.
    pub fn arc(&mut self, centre: [f32; 2], radius: f32, turn: [f32; 2], width: f32, colour: u32) {
        let area = [centre[0], centre[1], turn[0], turn[1]];
        self.push(Form::Arc, area, radius, width, [colour, colour]);
    }

    /// An icon that fills `area`, which should be square. `weight` is the width of its
    /// lines on its grid of 24 by 24.
    pub fn icon(&mut self, icon: Icon, area: Rect, weight: f32, colour: u32) {
        let run = Run { set: icon as u32, first: 0, count: 0, width: 0 };
        self.push_text(Form::Icon, corners(&area), 0.0, weight, [colour, colour], &run);
    }

    /// A small wallpaper. `tint` is its position in [`crate::theme::TINTS`].
    pub fn scene(&mut self, area: Rect, radius: i32, tint: u32) {
        let run = Run { set: tint, first: 0, count: 0, width: 0 };
        self.push_text(Form::Scene, corners(&area), radius as f32, 0.0, [0, 0], &run);
    }

    /// A picture from video memory, stretched to fill `area`. To show only a part of it, make
    /// `area` larger and [`Painter::narrow`] what can be seen. A number that has no picture
    /// draws nothing.
    pub fn picture(&mut self, area: Rect, radius: i32, number: u32) {
        if (number as usize) < self.list.pictures.len()
            && self.list.pictures[number as usize][0] > 0
        {
            let run = Run { set: number, first: 0, count: 0, width: 0 };
            self.push_text(Form::Picture, corners(&area), radius as f32, 0.0, [0, 0], &run);
        }
    }

    /// The mouse pointer with its tip at `x`, `y`. `percent` is how large it is at 100%.
    pub fn arrow(&mut self, x: i32, y: i32, percent: i32) {
        let size = (self.scale.percent() * percent) as f32 / 10_000.0;
        // The outline sticks out a little, so leave room for it.
        let edge = size + 1.0;
        let tip = [x as f32, y as f32];
        let area = [tip[0], tip[1], tip[0] + 12.0 * size + edge, tip[1] + 19.0 * size + edge];
        self.push(Form::Arrow, area, size, 0.0, [0xffffffff, 0xff15181d]);
    }

    /// How wide text is, in pixels.
    pub fn width(&self, face: Face, text: impl AsRef<[u8]>) -> i32 {
        let set = self.font.set(set_number(face, self.look.scale));
        let text = text.as_ref();
        let (mut at, mut pen) = (0, 0);
        while at < text.len() {
            let next = next_char(text, at);
            pen += self.font.glyph(set, font::code(next.c), 0).advance as i32;
            at += next.bytes;
        }
        (pen + 63) / 64
    }

    /// Height of one line of text, in pixels.
    pub fn line_height(&self, face: Face) -> i32 {
        self.font.set(set_number(face, self.look.scale)).line as i32
    }

    // ---- Text in equal cells ----

    /// Starts a row of letters in [`Face::Mono`].
    pub fn cells(&self) -> Cells {
        Cells { first: self.list.text_count, count: 0 }
    }

    pub fn put_cell(&mut self, cells: &mut Cells, letter: u32) {
        let at = cells.first + cells.count;
        if at as usize >= TEXT {
            self.list.lost += 1;
            return;
        }
        self.list.codes[at as usize] = font::code(letter);
        cells.count += 1;
    }

    /// Draws the row with its top left corner at `x`, `y`.
    pub fn draw_cells(&mut self, cells: &Cells, x: i32, y: i32, colour: u32) {
        let number = set_number(Face::Mono, self.look.scale);
        let set = self.font.set(number);
        let width = cells.count as i32 * (self.font.glyph(set, 0, 0).advance as i32 / 64);
        let place = corners(&Rect::new(x, y, width, set.line as i32));
        self.list.text_count = cells.first + cells.count;
        let run = Run { set: number, first: cells.first, count: cells.count, width };
        if cells.count > 0 {
            self.push_text(Form::Mono, place, 0.0, 0.0, [colour, colour], &run);
        }
    }

    /// Puts letters in the list. If they need more than `room` pixels, the end is
    /// cut off and replaced by "…".
    fn set_text(&mut self, face: Face, text: &[u8], room: i32) -> Run {
        let number = set_number(face, self.look.scale);
        let set = self.font.set(number);
        let first = self.list.text_count;
        let ellipsis = self.font.glyph(set, font::code(ELLIPSIS), 0).advance as i32;
        let room = max(room, 0) * 64;
        let (mut at, mut pen, mut count) = (0, 0, 0);
        // The last place where the text could be cut and "…" would still fit.
        let (mut cut_count, mut cut_pen) = (0, 0);
        while at < text.len() {
            if (first + count) as usize >= TEXT {
                self.list.lost += 1;
                break;
            }
            let next = next_char(text, at);
            at += next.bytes;
            let code = font::code(next.c);
            let advance = self.font.glyph(set, code, 0).advance as i32;
            if pen + ellipsis <= room {
                (cut_count, cut_pen) = (count, pen);
            }
            if pen + advance > room {
                (count, pen) = (cut_count, cut_pen);
                if ellipsis <= room {
                    self.put(first + count, font::code(ELLIPSIS), pen);
                    count += 1;
                    pen += ellipsis;
                }
                break;
            }
            self.put(first + count, code, pen);
            count += 1;
            pen += advance;
        }
        self.list.text_count = first + count;
        Run { set: number, first, count, width: (pen + 63) / 64 }
    }

    fn put(&mut self, at: u32, code: u8, pen: i32) {
        self.list.codes[at as usize] = code;
        self.list.places[at as usize] = ((pen + 8) / 16) as u16;
    }

    /// Text on one line, centred from top to bottom in `area`.
    /// Damaged text from outside is fine: it shows as "unknown" characters.
    pub fn text(
        &mut self,
        face: Face,
        area: Rect,
        align: Align,
        text: impl AsRef<[u8]>,
        colour: u32,
    ) {
        // Letters may lean out a little, and a line can be taller than its place.
        if self.hidden(&area.inset(-4)) {
            return;
        }
        let run = self.set_text(face, text.as_ref(), area.w);
        if run.count == 0 {
            return;
        }
        let set = self.font.set(run.set);
        let x = match align {
            Align::Left => area.x,
            Align::Middle => area.x + (area.w - run.width) / 2,
            Align::Right => area.right() - run.width,
        };
        // Centre the capitals, because that looks centred to the eye.
        let y = area.y + (area.h - set.cap as i32 + 1) / 2 + set.cap as i32 - set.ascent as i32;
        let form = if face as u32 == Face::Mono as u32 { Form::Mono } else { Form::Text };
        let place = corners(&Rect::new(x, y, run.width, set.line as i32));
        self.push_text(form, place, 0.0, 0.0, [colour, colour], &run);
    }
}

/// Things that look the same in every app.
impl Painter<'_> {
    /// The soft highlight of something that can be clicked.
    pub fn hover(&mut self, area: Rect, round: i32, pressed: bool) {
        if self.over(&area) {
            self.fill(area, round, self.colour(if pressed { Role::Press } else { Role::Hover }));
        }
    }

    /// A button with a name on it. `main` is for the one that Enter presses.
    pub fn button(&mut self, area: Rect, name: impl AsRef<[u8]>, main: bool, pressed: bool) {
        let round = self.px(5);
        let (back, ink) = if main {
            (self.look.accent(), self.look.on_accent())
        } else {
            (self.colour(Role::Control), self.colour(Role::Text))
        };
        self.fill(area, round, back);
        if !main {
            self.outline(area, round, 1.0, self.colour(Role::Outline));
        }
        self.hover(area, round, pressed);
        self.text(Face::Body, area.inset(self.px(4)), Align::Middle, name, ink);
    }

    /// A row in a list that is chosen, or that the mouse is on.
    pub fn row(&mut self, area: Rect, chosen: bool, active: bool) {
        let round = self.px(4);
        if chosen {
            let colour = if active { self.look.selection() } else { self.colour(Role::Chosen) };
            self.fill(area, round, colour);
        }
        self.hover(area, round, false);
    }

    /// An icon and a name after it. Without a name, the icon is in the middle.
    pub fn labelled(&mut self, area: Rect, picture: Icon, name: &[u8], ink: u32) {
        let size = self.px(16);
        let left = if name.is_empty() { area.x + (area.w - size) / 2 } else { area.x + self.px(8) };
        let mark = Rect::new(left, area.y + (area.h - size) / 2, size, size);
        self.icon(picture, mark, WEIGHT, ink);
        if !name.is_empty() {
            let x = mark.right() + self.px(6);
            // A little more room than measured, so that rounding never adds "…".
            let rest = Rect { x, w: area.right() - x, ..area };
            self.text(Face::Body, rest, Align::Left, name, ink);
        }
    }
}

fn corners(r: &Rect) -> [f32; 4] {
    [r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32]
}

/// A short piece of text put together from parts.
#[derive(Clone, Copy)]
pub struct Line {
    bytes: [u8; 64],
    len: usize,
}

impl Line {
    pub const EMPTY: Line = Line { bytes: [0; 64], len: 0 };

    /// Adds text. What does not fit is left out, never half a character.
    pub fn add(&mut self, text: impl AsRef<[u8]>) {
        let text = text.as_ref();
        let mut at = 0;
        while at < text.len() {
            let next = next_char(text, at);
            if self.len + next.bytes > self.bytes.len() {
                return;
            }
            let mut i = 0;
            while i < next.bytes {
                self.bytes[self.len + i] = text[at + i];
                i += 1;
            }
            self.len += next.bytes;
            at += next.bytes;
        }
    }

    /// Adds a number, with zeros in front until it has `digits` digits.
    pub fn number(&mut self, value: u32, digits: usize) {
        let mut reversed = [0u8; 10];
        let (mut rest, mut count) = (value, 0);
        while count < reversed.len() && (rest > 0 || count < digits || count == 0) {
            reversed[count] = b'0' + (rest % 10) as u8;
            rest /= 10;
            count += 1;
        }
        while count > 0 {
            count -= 1;
            if self.len < self.bytes.len() {
                self.bytes[self.len] = reversed[count];
                self.len += 1;
            }
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
