//! What the boot loader decides, kept apart from how it talks to the PC.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod approved;
pub mod gpt;
pub mod signature;
pub mod stop;
pub mod trust;
