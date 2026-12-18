//! Magnifier: makes a part of the screen larger.
//!
//! Not built yet, so nobody can see or open it. `mod.rs` says how to go on from here.

use crate::apps::{App, Group, Program};
use crate::icon::Icon;
use crate::words;
use crate::words::Words;

/// What it remembers. All zero bytes must be a valid start.
#[repr(C)]
pub struct State {
    _nothing: u32,
}

/// One for all its windows. Use `[State; WINDOWS]` for one each.
pub type Memory = State;

pub struct This;

impl Program for This {
    const APP: App = App::Magnifier;
    const BUILT: bool = false;
    const NAME: Words = words!("Magnifier");
    const WORDS: Words = words!("zoom enlarge lens larger");
    const GROUP: Group = Group::Ease;
    const ICON: Icon = Icon::Magnifier;
    const SIZE: [i32; 2] = [640, 480];
    const SMALLEST: [i32; 2] = [320, 240];
    const MEMORY: usize = size_of::<State>();
    const ON_TOP: bool = true;
    const TAKES_KEYS: bool = false;
}
