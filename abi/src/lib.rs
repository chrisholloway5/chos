//! The formats shared by every part of chos: GPU, helper and loader.
//!
//! This crate has no dependencies and makes no operating system calls, so the
//! same code compiles for the GPU and for the processor. See `docs/formats.md`.
#![cfg_attr(not(test), no_std)]

pub mod call;
pub mod capability;
pub mod image;
pub mod message;
pub mod ring;

/// Raised whenever a shared format changes. Once the loader, helper and OS are
/// separate files (Phase 1), each must check it before touching shared memory.
///
/// 2: the kernel's queues are sealed, and there are `HandleClose` and `Random`.
pub const ABI_VERSION: u32 = 2;
