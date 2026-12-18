//! The disaster simulator: pretend programs, some of them hostile, over a bad
//! connection, with crashes at any moment.
//!
//! Everything follows from one seed, so a failure can be repeated exactly. After
//! every step the whole kernel is compared with [`model`], which follows the same
//! rules in the simplest way possible and shares no code with the kernel.

mod audit;
mod client;
mod groups;
mod model;
mod world;

pub use client::Client;
pub use groups::{GroupTally, Groups, empty_groups, run_groups};
pub use world::{Tally, run, set_taken};

use std::alloc::{Layout, alloc_zeroed, handle_alloc_error};
use std::sync::atomic::AtomicU64;

use crate::{Fresh, Kernel};

/// Numbers that look random but follow from the seed (splitmix64).
#[derive(Clone)]
pub struct Chance(u64);

impl Chance {
    pub fn new(seed: u64) -> Self {
        Chance(seed)
    }

    pub fn any(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 up to, but not including, `end`.
    pub fn below(&mut self, end: u64) -> u64 {
        ((self.any() as u128 * end as u128) >> 64) as u64
    }

    /// True this many times in a hundred.
    pub fn percent(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn pick<'a, T>(&mut self, from: &'a [T]) -> Option<&'a T> {
        if from.is_empty() { None } else { from.get(self.below(from.len() as u64) as usize) }
    }
}

/// A kernel that has not been started: all zeros, and too big for the stack.
pub fn empty_kernel() -> Box<Kernel> {
    let layout = Layout::new::<Kernel>();
    // SAFETY: the kernel holds only plain numbers, so zeros are a valid one, and the
    // memory comes from the same allocator that `Box` gives it back to.
    unsafe {
        let memory = alloc_zeroed(layout).cast::<Kernel>();
        if memory.is_null() {
            handle_alloc_error(layout);
        }
        Box::from_raw(memory)
    }
}

/// Memory for this many pages, all zeros.
pub fn empty_pool(pages: usize) -> Vec<AtomicU64> {
    (0..Kernel::pool_words(pages)).map(|_| AtomicU64::new(0)).collect()
}

/// What the helper would bring for a new run. Here it follows from the seed.
pub fn fresh(chance: &mut Chance) -> Fresh {
    let mut seed = || std::array::from_fn(|_| chance.any() as u32);
    Fresh { seeds: [seed(), seed(), seed()], number: chance.any() }
}

/// The bytes of a kernel. There is no padding in it, so they are all set.
pub fn bytes(kernel: &Kernel) -> &[u8] {
    // SAFETY: plain numbers without padding can be read as bytes.
    unsafe {
        std::slice::from_raw_parts(std::ptr::from_ref(kernel).cast::<u8>(), size_of::<Kernel>())
    }
}

/// Checks that the tables of a kernel fit together, without a model to compare with.
pub fn check_tables(kernel: &Kernel) -> Result<(), String> {
    audit::count(kernel).map(|_| ())
}

/// Every word of the pool that belongs to a free page, and must be zero.
pub fn free_words(kernel: &Kernel) -> impl Iterator<Item = usize> {
    let taken = audit::count(kernel).map(|held| held.page_taken).unwrap_or_default();
    (0..taken.len() * crate::PAGE_WORDS).filter(move |word| !taken[word / crate::PAGE_WORDS])
}
