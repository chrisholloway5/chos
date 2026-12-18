//! Draws the icons from [`crate::art`], and the marks on title bars.

pub use crate::art::Icon;
use crate::draw::Painter;
use crate::geom::{Rect, Scale};

/// Width of the lines in small icons, on their grid of 24 by 24.
pub const WEIGHT: f32 = 1.75;

/// Draws a picture that has its own colours.
pub fn picture(painter: &mut Painter, icon: Icon, area: Rect) {
    painter.icon(icon, area, WEIGHT, 0xffffffff);
}

/// The small marks on a title bar, lined up with the pixels so they stay crisp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Control {
    Minimise = 0,
    Maximise = 1,
    Restore = 2,
    Close = 3,
}

pub fn control(painter: &mut Painter, which: Control, button: Rect, colour: u32) {
    let size = painter.px(10);
    let a = button.middle(size, size);
    let line = if painter.scale == (Scale { step: 2 }) { 1.5 } else { 1.0 };
    match which {
        Control::Minimise => painter.fill(Rect::new(a.x, a.y + size / 2, size, 1), 0, colour),
        Control::Maximise => painter.outline(a, painter.px(2), line, colour),
        Control::Restore => {
            let small = size - painter.px(2);
            let back = Rect::new(a.x + painter.px(2), a.y, small, small);
            let front = Rect::new(a.x, a.y + painter.px(2), small, small);
            // Only the part of the back square that sticks out is visible.
            let (x, y) = (back.x as f32 + 0.5, back.y as f32 + 0.5);
            let (right, bottom) = (back.right() as f32 - 0.5, back.bottom() as f32 - 0.5);
            painter.line([x, y, right, y], line, colour);
            painter.line([right, y, right, bottom], line, colour);
            painter.outline(front, painter.px(1), line, colour);
        }
        Control::Close => {
            let (x, y) = (a.x as f32 + 0.5, a.y as f32 + 0.5);
            let (right, bottom) = (a.right() as f32 - 0.5, a.bottom() as f32 - 0.5);
            painter.line([x, y, right, bottom], line * 1.1, colour);
            painter.line([x, bottom, right, y], line * 1.1, colour);
        }
    }
}
