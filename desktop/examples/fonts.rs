//! Makes `assets/font.bin`: every letter drawn at every size the desktop uses.
//!
//! The fonts are free (see `assets/`), but the originals are not kept here. Get
//! them from the pages named in `assets/README.md`, then run:
//!
//! `cargo run --release --example fonts -- selawk.ttf selawksb.ttf CascadiaMono-Regular.ttf desktop/assets/font.bin`

use std::error::Error;

use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont, point};
use chos_desktop::font::{ASCII, CHARS, EXTRA, Face, Glyph, Set};
use chos_desktop::geom::SCALES;

struct Style {
    face: Face,
    font: usize,
    size: f32,
    shifts: u16,
}

/// In the order of `Face`. Big letters need fewer shifts, because an uneven gap
/// of part of a pixel is harder to see.
const STYLES: [Style; 6] = [
    Style { face: Face::Caption, font: 0, size: 12.0, shifts: 4 },
    Style { face: Face::Body, font: 0, size: 14.0, shifts: 4 },
    Style { face: Face::Strong, font: 1, size: 14.0, shifts: 4 },
    Style { face: Face::Subtitle, font: 1, size: 20.0, shifts: 2 },
    Style { face: Face::Title, font: 1, size: 28.0, shifts: 2 },
    Style { face: Face::Mono, font: 2, size: 14.0, shifts: 1 },
];

fn character(code: usize) -> char {
    if code < ASCII { (b' ' + code as u8) as char } else { EXTRA[code - ASCII] }
}

/// Height of a letter's picture as a share of the font size.
fn height(font: &FontVec, letter: char) -> f32 {
    let outline = font.outline(font.glyph_id(letter)).expect("the font has no letters");
    outline.bounds.max.y.max(outline.bounds.min.y) / font.units_per_em().unwrap()
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [regular, strong, mono, output] = args.as_slice() else {
        return Err("give three font files and the file to write".into());
    };
    let mut fonts = Vec::new();
    for path in [regular, strong, mono] {
        fonts.push(FontVec::try_from_vec(std::fs::read(path)?)?);
    }

    let (mut sets, mut glyphs, mut pixels) = (Vec::new(), Vec::new(), Vec::new());
    for (number, style) in STYLES.iter().enumerate() {
        assert_eq!(number, style.face as usize);
        let font = &fonts[style.font];
        let to_scale = font.height_unscaled() / font.units_per_em().unwrap();
        for percent in SCALES {
            let size = style.size * percent as f32 / 100.0;
            // Stretch letters slightly so that small ones are a whole number of
            // pixels high. Their tops and feet then stay sharp.
            let x_height = height(font, 'x') * size;
            let tall = size * x_height.round() / x_height;
            let scale = PxScale { x: size * to_scale, y: tall * to_scale };
            let scaled = font.as_scaled(scale);
            let space = scaled.h_advance(font.glyph_id(' '));
            let is_mono = matches!(style.face, Face::Mono);

            let ascent = scaled.ascent().round();
            let cap = (height(font, 'H') * tall).round();
            let line = (size * if is_mono { 1.25 } else { 1.4 }).round();
            // Centre the letters in their line.
            let spare = line - (ascent - scaled.descent());
            let set = Set {
                first: glyphs.len() as u32,
                shifts: style.shifts,
                ascent: (ascent + (spare / 2.0).floor()) as i16,
                cap: cap as i16,
                line: line as i16,
            };
            sets.push(set);

            for shift in 0..style.shifts {
                for code in 0..CHARS {
                    let c = character(code);
                    let mut id = font.glyph_id(c);
                    // The monospaced font has symbols that the others lack.
                    let mut from = font;
                    if id == GlyphId(0) {
                        from = &fonts[2];
                        id = from.glyph_id(c);
                        assert_ne!(id, GlyphId(0), "no font has {c:?}");
                    }
                    let scaled = from.as_scaled(scale);
                    let advance = if is_mono { space.round() } else { scaled.h_advance(id) };
                    let mut glyph = Glyph {
                        start: pixels.len() as u32,
                        advance: (advance * 64.0).round() as u16,
                        ..Glyph::default()
                    };
                    let moved = shift as f32 / style.shifts as f32;
                    let placed = id.with_scale_and_position(scale, point(moved, 0.0));
                    if let Some(outline) = from.outline_glyph(placed) {
                        let bounds = outline.px_bounds();
                        (glyph.w, glyph.h) = (bounds.width() as u8, bounds.height() as u8);
                        (glyph.left, glyph.top) = (bounds.min.x as i8, bounds.min.y as i8);
                        let start = pixels.len();
                        pixels.resize(start + glyph.w as usize * glyph.h as usize, 0u8);
                        outline.draw(|x, y, dark| {
                            let at = start + (y * glyph.w as u32 + x) as usize;
                            pixels[at] = (dark.clamp(0.0, 1.0) * 255.0).round() as u8;
                        });
                    }
                    glyphs.push(glyph);
                }
            }
        }
    }

    let mut file = (glyphs.len() as u32).to_le_bytes().to_vec();
    for set in &sets {
        file.extend(set.first.to_le_bytes());
        file.extend(set.shifts.to_le_bytes());
        for value in [set.ascent, set.cap, set.line] {
            file.extend(value.to_le_bytes());
        }
    }
    for glyph in &glyphs {
        file.extend(glyph.start.to_le_bytes());
        file.extend([glyph.w, glyph.h, glyph.left as u8, glyph.top as u8]);
        file.extend(glyph.advance.to_le_bytes());
        file.extend([0, 0]);
    }
    file.extend(&pixels);
    file.resize(file.len().next_multiple_of(4), 0);
    std::fs::write(output, &file)?;
    println!("{} sets, {} glyphs, {} bytes", sets.len(), glyphs.len(), file.len());
    Ok(())
}
