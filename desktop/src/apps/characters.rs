//! Character Map: every letter the fonts have, to copy.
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
    const APP: App = App::Characters;
    const BUILT: bool = false;
    const NAME: Words = words!("Character Map");
    const WORDS: Words = words!("symbols letters accents unicode special");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::Characters;
    const SIZE: [i32; 2] = [640, 480];
    const SMALLEST: [i32; 2] = [320, 240];
    const MEMORY: usize = size_of::<State>();
}
