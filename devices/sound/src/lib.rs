//! Sound: a mixer for all programs, and a driver for the sound chip.
//!
//! - [`mixer::Mixer`] joins the sound of several programs into one stream. It
//!   knows nothing about hardware, so USB sound can use it too.
//! - [`resample::Resampler`] changes the sample rate. The mixer has one for each
//!   program, and a recorder can use one to get the rate it wants.
//! - [`hda::Hda`] drives Intel High Definition Audio, which is built into almost
//!   every PC. It plays and records blocks of 48,000 Hz stereo.
//!
//! Everything here is a fixed size, changes in place and never waits. All of it
//! is also valid when its memory is all zero, so nothing big has to be copied.
//!
//! Written from Intel's "High Definition Audio Specification", revision 1.0a.
#![cfg_attr(not(test), no_std, forbid(unsafe_code))]

pub mod hda;
#[cfg(test)]
mod measure;
pub mod mixer;
pub mod resample;

/// One moment of stereo sound: left, then right.
pub type Frame = [i16; 2];

/// Sound is handed over this many frames at a time, 1.3 ms at 48,000 Hz.
pub const BLOCK: usize = 64;
pub type Block = [Frame; BLOCK];

pub const SILENCE: Block = [[0; 2]; BLOCK];
