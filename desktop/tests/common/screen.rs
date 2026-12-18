//! The whole picture on the processor. The tests there use it, and those that compare the GPU
//! with the processor.

use chos_desktop::behave;
use chos_desktop::event::{Event, Kind};
use chos_desktop::font::{self, Font};
use chos_desktop::layout::layout;
use chos_desktop::list::{Bin, List, TILE, tiles};
use chos_desktop::pictures::{self, Store};
use chos_desktop::shade::shade;
use chos_desktop::state::State;

/// Colours a picture.
pub fn colour(list: &List, store: &Store) -> Vec<u32> {
    let (columns, rows) = (tiles(list.width), tiles(list.height));
    let mut bins = vec![Bin::EMPTY; (columns * rows) as usize];
    for (i, bin) in bins.iter_mut().enumerate() {
        bin.fill(list, i as i32 % columns, i as i32 / columns);
    }
    let width = list.width as usize;
    let mut picture = vec![0; width * list.height as usize];
    let bins = &bins;
    std::thread::scope(|s| {
        for (band, pixels) in picture.chunks_mut(width * TILE as usize).enumerate() {
            s.spawn(move || {
                let font = Font::new(font::file());
                for (i, pixel) in pixels.iter_mut().enumerate() {
                    let (x, y) = (i % width, band * TILE as usize + i / width);
                    *pixel = shade(list, store, bins, &font, x as i32, y as i32);
                }
            });
        }
    });
    picture
}

/// Handles an event like the GPU does: what it asks for about pictures is done before
/// anything else happens.
pub fn event(state: &mut State, list: &mut List, event: &Event) {
    let mut screen = Vec::new();
    if event.kind == Kind::Captured && state.pictures.wants_screen != 0 {
        layout(state, &Font::new(font::file()), list);
        screen = colour(list, &state.pixels);
    }
    event_with(state, event, &screen);
}

/// The same, where `screen` is what the screen shows, if the event asks for a copy of it.
pub fn event_with(state: &mut State, event: &Event, screen: &[u32]) {
    behave::event(state, event);
    pictures::finish(state, screen);
}
