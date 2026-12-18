//! Services, scheduled tasks and the system log: the job that Windows gives to
//! Services, Task Scheduler and Event Viewer, and Linux to systemd.
//!
//! This only decides. The kernel tells the [`engine::Engine`] what happened and
//! carries out what it answers:
//!
//! 1. `install` the files, `fact(&Fact::time(..))`, then `begin`.
//! 2. After every `fact`, request or command, carry out `next_action` until there
//!    are no more.
//! 3. Send the time at least once a second.
//!
//! It runs on one GPU thread or on a processor with the same result. Nothing here
//! allocates memory, and the work of each call has a fixed upper limit.
#![cfg_attr(not(test), no_std)]

pub mod clock;
pub mod commands;
pub mod define;
pub mod engine;
pub mod graph;
pub mod log;
pub mod save;
pub mod service;
pub mod task;
pub mod text;

#[cfg(test)]
mod tests;
