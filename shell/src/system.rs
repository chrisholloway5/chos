//! What the command line needs to know about the rest of the system. The desktop
//! fills this in and keeps it up to date. All zero bytes is a valid empty start.

use crate::files::Id;
use crate::text::Text;

pub const TASKS: usize = 64;

/// What `kill` has asked for. The desktop does it and then removes the task, so a
/// task that is still in the list is still running.
pub const ASK_NOTHING: u32 = 0;
/// Please close. A program may save its work first.
pub const ASK_CLOSE: u32 = 1;
/// Stop now.
pub const ASK_STOP: u32 = 2;

/// A running program.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Task {
    /// Never 0, and not used again for another program while the PC is on.
    pub id: u32,
    /// The user it belongs to.
    pub user: u32,
    pub name: Text<32>,
    pub memory_kib: u64,
    /// Not 0 for a part of the OS that must not be ended.
    pub protected: u32,
    /// Set by `kill` to one of the `ASK_` values.
    pub ask: u32,
}

#[repr(C)]
pub struct System {
    /// Seconds since 1970, UTC.
    pub now: u64,
    /// How many minutes the local time is ahead of UTC.
    pub zone: i32,
    /// How many of `tasks` are in use. They come first.
    pub task_count: u32,
    pub memory_total_kib: u64,
    pub memory_used_kib: u64,
    /// What `open` has asked for, or [`Id::NONE`]. The desktop opens it and clears this.
    pub open: Id,
    /// The kind of processor the OS runs on, for `uname -m`. Such as `nvptx64`.
    pub machine: Text<32>,
    pub tasks: [Task; TASKS],
}

impl System {
    /// The tasks in use. Copes with a count that is too high.
    pub fn count(&self) -> usize {
        let count = self.task_count as usize;
        if count < TASKS { count } else { TASKS }
    }
}
