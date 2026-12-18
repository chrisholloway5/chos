//! The file system. It runs on the GPU, and keeps files safe on a drive.
//!
//! [`Disk`] decides everything and never waits. It asks for reads and writes through a
//! queue, and whoever owns the drive carries them out:
//!
//! 1. [`Disk::turn`]: one thread decides what to do next.
//! 2. [`hash_part`] and [`hash_join`]: many threads hash the blocks that it lists.
//! 3. [`Disk::take_request`] until there is none, and [`Disk::finished`] for each answer.
//!
//! Between turns, programs use it like the shell's file tree: `find`, `read`, `write` and
//! so on. If something is not in memory yet, the answer is [`Error::Later`]. Nothing has
//! changed then, and the same call works some turns later.
//!
//! What was written is safe from a power cut after [`Disk::save`] has said so.
//!
//! The format and the reasons for it are in `docs/files.md`.
//!
//! A `Disk` is one block of plain numbers without pointers. Zeroed memory is a valid one,
//! which is empty until [`Disk::format`] or [`Disk::open`].
#![cfg_attr(not(any(test, feature = "sim")), no_std)]
#![deny(unsafe_code)]

mod block;
mod cache;
mod clean;
mod copying;
mod disk;
mod error;
mod files;
mod fold_table;
mod hash;
mod head;
mod map;
mod names;
mod node;
mod paths;
mod save;
mod scrub;
mod shares;
mod snapshots;
mod tree;

#[cfg(any(test, feature = "sim"))]
pub mod sim;
#[cfg(test)]
mod tests;

pub use block::{BLOCK_BYTES, Block, WORDS, copy};
pub use cache::{Act, OUTBOX, Request};
pub use disk::{Disk, JOBS, State, Usage, hash_join, hash_part};
pub use error::Error;
pub use files::{
    ADMIN, CALL_MAX, DEPTH_MAX, FILE, FOLDER, Id, Info, PASS, PIECES, Piece, READ, SIZE_MAX,
    STICKY, WRITE, Who, fill,
};
pub use hash::{PARTS, Part, Sum, sum};
pub use head::{MAX_BLOCKS, MIN_BLOCKS};
pub use names::{NAME_MAX, Name, check_name, fold, order};
pub use paths::{PATH_MAX, Place, Style};
pub use scrub::Report;
pub use snapshots::Snapshot;
