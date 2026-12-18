//! The file tree and the command line.
//!
//! Plain logic with fixed sizes: no allocation, no operating system calls and no
//! recursion, so the same code runs on the GPU and on the processor.
//!
//! [`files::Files`] and [`terminal::Terminal`] are large. Never build them on the stack
//! or move them: put them in zeroed memory, where all zero bytes is a valid state, and
//! call their `start` function.
//!
//! The GPU compiler shapes the style here. Text is bytes, not `char` or `str`, and is
//! compared with [`text::same`], not `==`.
#![cfg_attr(not(test), no_std)]

pub mod accounts;
pub mod bulk;
pub mod clock;
mod commands;
pub mod console;
pub mod files;
pub mod help;
pub mod pack;
pub mod parse;
pub mod pattern;
pub mod request;
pub mod shell;
pub mod system;
pub mod terminal;
pub mod text;

#[cfg(test)]
mod tests;
