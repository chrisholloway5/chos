//! Colours. Everything on screen takes its colour from here, so that light, dark
//! and accent colours change the whole desktop at once.
//!
//! A colour is `0xAARRGGBB`, where `AA` is how solid it is.

use crate::words;
use crate::words::Words;

/// What the owner chose in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Look {
    /// 1 for the dark theme, 0 for the light one.
    pub dark: u32,
    /// A position in [`ACCENTS`].
    pub accent: u32,
    /// A position in [`TINTS`].
    pub tint: u32,
    /// A position in [`crate::geom::SCALES`].
    pub scale: u32,
    /// 1 for strong contrast: black and white, and clear edges.
    pub contrast: u32,
}

/// What a colour is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Role {
    Text = 0,
    /// Less important text.
    Quiet = 1,
    /// Laid over the softened wallpaper behind bars and title bars.
    Glass = 2,
    /// The same for windows that are not in use.
    GlassIdle = 3,
    /// The inside of a window.
    Page = 4,
    /// A group of things on a page.
    Card = 5,
    Outline = 6,
    /// Around windows and menus, which need more contrast with what is behind.
    Edge = 7,
    /// Buttons and boxes to type in.
    Control = 8,
    /// Laid over anything the pointer is on.
    Hover = 9,
    /// Laid over anything being pressed.
    Press = 10,
    Menu = 11,
    Shadow = 12,
    /// Laid over something chosen, such as the open folder at the side.
    Chosen = 13,
}

const LIGHT: [u32; 14] = [
    0xff1a1c20, 0xff5a5f68, 0xe6f0f4f9, 0xf5f1f3f6, 0xfff8f9fb, 0xffffffff, 0xffe1e4e9, 0x380f1a2a,
    0xffffffff, 0x0f000000, 0x1a000000, 0xfffbfcfd, 0x520b1422, 0x12000000,
];
const DARK: [u32; 14] = [
    0xfff5f6f8, 0xffb3b9c3, 0xe61c2028, 0xf51e2126, 0xff22252b, 0xff2b2f36, 0xff3a3f48, 0x40c8d4e6,
    0xff343942, 0x17ffffff, 0x0dffffff, 0xff2a2e35, 0x9e000000, 0x1effffff,
];

/// For marks beside what works, and what needs a look.
pub const GREEN: u32 = 0xff2f9e5f;
pub const AMBER: u32 = 0xffd08a1c;
// The same for strong contrast. Glass is solid, and edges are as clear as text.
const LIGHT_STRONG: [u32; 14] = [
    0xff000000, 0xff262626, 0xffffffff, 0xffe6e6e6, 0xffffffff, 0xffffffff, 0xff595959, 0xff000000,
    0xffffffff, 0x24000000, 0x3d000000, 0xffffffff, 0x66000000, 0x2e000000,
];
const DARK_STRONG: [u32; 14] = [
    0xffffffff, 0xffe6e6e6, 0xff000000, 0xff262626, 0xff000000, 0xff000000, 0xffb3b3b3, 0xffffffff,
    0xff000000, 0x33ffffff, 0x4dffffff, 0xff000000, 0x99000000, 0x40ffffff,
];

/// The red of a close button under the pointer.
pub const CLOSE: u32 = 0xffc83434;
pub const WHITE: u32 = 0xffffffff;

pub struct Accent {
    pub name: Words,
    /// Dark enough for white text on top.
    light: u32,
    /// Bright enough for black text on top.
    dark: u32,
}

pub const ACCENTS: [Accent; 8] = [
    Accent { name: words!("Harbour"), light: 0xff1f69ad, dark: 0xff74bbf2 },
    Accent { name: words!("Lagoon"), light: 0xff0c7478, dark: 0xff5fd0cb },
    Accent { name: words!("Leaf"), light: 0xff2e7639, dark: 0xff7ccf86 },
    Accent { name: words!("Amber"), light: 0xff8f5600, dark: 0xfff2b457 },
    Accent { name: words!("Coral"), light: 0xffb83c28, dark: 0xffff9c86 },
    Accent { name: words!("Rose"), light: 0xffae2f66, dark: 0xfff58bb8 },
    Accent { name: words!("Violet"), light: 0xff664bbd, dark: 0xffb5a2fa },
    Accent { name: words!("Slate"), light: 0xff4b5767, dark: 0xffaab6c6 },
];

/// Colours of the wallpaper: the sky from top to bottom, then the waves from back
/// to front.
pub struct Tint {
    pub name: Words,
    pub sky: [u32; 3],
    pub waves: [u32; 3],
}

pub const TINTS: [Tint; 6] = [
    Tint {
        name: words!("Dawn"),
        sky: [0x5f9fdc, 0xbcdcf4, 0xffe7d3],
        waves: [0xf9bd9f, 0xd07f9b, 0x2b4a9c],
    },
    Tint {
        name: words!("Lagoon"),
        sky: [0x55aee0, 0xb4e2ee, 0xf1fbef],
        waves: [0x8cdac9, 0x2aa1b6, 0x0b4878],
    },
    Tint {
        name: words!("Meadow"),
        sky: [0x6fbfd6, 0xc4e9df, 0xfdf8d4],
        waves: [0xc4de8e, 0x58ae74, 0x12575a],
    },
    Tint {
        name: words!("Dusk"),
        sky: [0x4d51b5, 0xa987d6, 0xffc9cc],
        waves: [0xe794b5, 0x8f57b2, 0x23276d],
    },
    Tint {
        name: words!("Dune"),
        sky: [0x93bbdc, 0xd9e5e6, 0xfff0d4],
        waves: [0xf4cc90, 0xd28c5a, 0x6b363a],
    },
    Tint {
        name: words!("Graphite"),
        sky: [0x98a4b3, 0xcdd4dc, 0xf3f5f7],
        waves: [0xaeb7c3, 0x707d8d, 0x2b3442],
    },
];

impl Look {
    pub const fn colour(&self, role: Role) -> u32 {
        let role = role as usize;
        match (self.dark != 0, self.contrast != 0) {
            (false, false) => LIGHT[role],
            (true, false) => DARK[role],
            (false, true) => LIGHT_STRONG[role],
            (true, true) => DARK_STRONG[role],
        }
    }

    pub const fn accent(&self) -> u32 {
        self.accent_number(self.accent)
    }

    pub const fn accent_number(&self, number: u32) -> u32 {
        let accent = &ACCENTS[number as usize];
        match (self.dark != 0, self.contrast != 0) {
            (false, false) => accent.light,
            (true, false) => accent.dark,
            (false, true) => towards(accent.light, 0, 35),
            (true, true) => towards(accent.dark, 255, 45),
        }
    }

    /// Behind the chosen rows of a list.
    pub const fn selection(&self) -> u32 {
        fade(self.accent(), if self.dark != 0 { 22 } else { 18 })
    }

    /// For text and marks on top of the accent colour.
    pub const fn on_accent(&self) -> u32 {
        if self.dark == 0 {
            WHITE
        } else if self.contrast != 0 {
            0xff000000
        } else {
            0xff101418
        }
    }
}

/// A solid colour, `percent` of the way to black (0) or white (255).
const fn towards(colour: u32, end: u32, percent: u32) -> u32 {
    let (mut mixed, mut shift) = (0xff, 24);
    while shift > 0 {
        shift -= 8;
        let part = colour >> shift & 0xff;
        mixed = (mixed << 8) | ((part * (100 - percent) + end * percent) / 100);
    }
    mixed
}

/// The same colour, `percent` as solid.
pub const fn fade(colour: u32, percent: u32) -> u32 {
    let alpha = (colour >> 24) * percent / 100;
    colour & 0xff_ffff | alpha << 24
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contrast as defined by the WCAG accessibility guidelines.
    fn contrast(a: u32, b: u32) -> f64 {
        let light = |c: u32| {
            let part = |shift: u32, weight: f64| {
                let v = (c >> shift & 0xff) as f64 / 255.0;
                weight * if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            part(16, 0.2126) + part(8, 0.7152) + part(0, 0.0722) + 0.05
        };
        let (a, b) = (light(a), light(b));
        if a > b { a / b } else { b / a }
    }

    #[test]
    fn text_is_readable_in_both_themes_and_every_accent() {
        for dark in 0..2 {
            let look = Look { dark, accent: 0, tint: 0, scale: 0, contrast: 0 };
            for back in [Role::Page, Role::Card, Role::Control, Role::Menu] {
                for text in [Role::Text, Role::Quiet] {
                    let c = contrast(look.colour(text), look.colour(back));
                    assert!(c >= 4.5, "{text:?} on {back:?}, dark {dark}: {c:.2}");
                }
            }
            for accent in 0..ACCENTS.len() as u32 {
                let look = Look { accent, ..look };
                let c = contrast(look.on_accent(), look.accent());
                assert!(c >= 4.5, "on accent {accent}, dark {dark}: {c:.2}");
                let c = contrast(look.accent(), look.colour(Role::Card));
                assert!(c >= 3.0, "accent {accent} on a card, dark {dark}: {c:.2}");
            }
        }
    }

    /// The guidelines ask for 7 where contrast matters most, and 4.5 for marks and edges.
    #[test]
    fn strong_contrast_is_strong() {
        for dark in 0..2 {
            let look = Look { dark, accent: 0, tint: 0, scale: 0, contrast: 1 };
            for back in [Role::Page, Role::Card, Role::Control, Role::Menu, Role::Glass] {
                for text in [Role::Text, Role::Quiet] {
                    let c = contrast(look.colour(text), look.colour(back));
                    assert!(c >= 12.0, "{text:?} on {back:?}, dark {dark}: {c:.2}");
                }
                let c = contrast(look.colour(Role::Outline), look.colour(back));
                assert!(c >= 4.5, "an edge on {back:?}, dark {dark}: {c:.2}");
            }
            for accent in 0..ACCENTS.len() as u32 {
                let look = Look { accent, ..look };
                let c = contrast(look.on_accent(), look.accent());
                assert!(c >= 7.0, "on accent {accent}, dark {dark}: {c:.2}");
                let c = contrast(look.accent(), look.colour(Role::Card));
                assert!(c >= 7.0, "accent {accent} on a card, dark {dark}: {c:.2}");
            }
        }
    }
}
