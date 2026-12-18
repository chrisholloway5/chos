//! The kernel core: who may touch what, who gets memory, and who runs next.
//!
//! All state sits in one [`Home`] of fixed size and is changed in place, so the
//! same code runs on the GPU and on the processor, and a stopped kernel carries on
//! from its own memory. Nothing here allocates, and no step does unlimited work.
//! See `docs/kernel.md`.
#![cfg_attr(not(any(test, feature = "sim")), no_std)]

mod call;
mod channel;
mod group;
#[cfg(test)]
mod group_tests;
mod home;
mod kernel;
mod look;
mod pages;
mod place;
mod program;
mod random;
#[cfg(any(test, feature = "sim"))]
pub mod sim;
mod table;
mod task;
#[cfg(test)]
mod tests;

pub use call::reaches_others;
pub use group::{ASKS, Board, GROUPS, MAILS, Post, World, has_news, saved_together};
pub use home::{Home, Homes};
pub use kernel::{Answered, Ends, Kernel, MOST_REPLIES, Port, Served};
pub use place::find_place;
pub use program::Limits;
pub use random::{ENOUGH, Fresh, RESEED_US, Run, SOURCES};
pub use task::{LEAST_US, LEVELS, Outcome, PIECE_US, Piece, STOPPED};

/// Programs that can exist at once.
pub const PROGRAMS: usize = 16;
/// Rows in each program's handle table.
pub const ROWS: usize = 320;
/// The rows a program can fill by itself. The others are kept for handles that
/// other programs give it.
pub const OWN_ROWS: usize = 128;
/// How many handles one program may have given to another at one time. Without
/// this, one program could fill another's table.
pub const GIFTS: usize = 8;
/// How many programs from other groups may have gifts with one program at one time.
pub const GUESTS: usize = 8;
const _: () = assert!(OWN_ROWS + (PROGRAMS + GUESTS) * GIFTS <= ROWS);
/// How many times a handle can be copied from a copy. Every use of a handle checks
/// this many rows at most, which is what makes cancelling take effect at once.
pub const MAX_DEPTH: u32 = 8;

pub const TASKS: usize = 64;
pub const CHANNELS: usize = 64;
/// Messages a channel holds in each direction.
pub const CHANNEL_DEPTH: usize = 8;
/// Requests of one program that can be waiting for something at once.
pub const WAITS: usize = 8;
/// Log lines kept for each program. New ones replace its own oldest.
pub const LOG_LINES: usize = 16;

pub const PAGE_BYTES: u64 = 64 * 1024;
pub const PAGE_WORDS: usize = PAGE_BYTES as usize / 8;
/// 1 GB for now. Raise this for the whole card: each page costs 16 bytes here.
pub const MAX_PAGES: usize = 1 << MAX_ORDER;
const MAX_ORDER: u32 = 14;

/// Task time limits are counted over stretches this long.
pub const PERIOD_US: u64 = 100_000;
/// If the clock jumps ahead by more than this, the rest is ignored. A long stop
/// then delays time limits instead of making them all run out at once.
pub const MAX_JUMP_US: u64 = 1_000_000;

/// Requests answered for one program before the next gets its turn.
pub const BATCH: u32 = 8;
/// Small pieces of clean-up done in every step.
pub const CLEAN_UNITS: u32 = 4;
/// Words zeroed in one piece of clean-up.
pub const ZERO_WORDS: usize = 64;

/// A link to a row, task or page: its number plus one. Zero means none, so memory
/// full of zeros is a valid empty table.
type Link = u32;

const fn link(index: usize) -> Link {
    index as u32 + 1
}

const fn at(link: Link) -> usize {
    link as usize - 1
}
