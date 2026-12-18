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

use std::alloc::{Layout, alloc_zeroed, dealloc, handle_alloc_error};
use std::ops::{Deref, DerefMut};
use std::ptr;
use std::sync::atomic::AtomicU64;

use crate::home::TABLE_WORDS;
use crate::{Fresh, Home, Homes, Kernel};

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

/// Homes for this many kernels. Dropping it frees them.
pub struct OwnHomes(Homes<'static>);

impl OwnHomes {
    pub fn empty(count: usize) -> Self {
        // SAFETY: zeros are kernels that have not been started. The memory is freed below,
        // and lent out only together with `self`.
        unsafe { OwnHomes(Homes::new(zeros(Self::layout(count)).cast(), count)) }
    }

    fn layout(count: usize) -> Layout {
        Layout::array::<Home>(count).expect("a sane size")
    }
}

impl Drop for OwnHomes {
    fn drop(&mut self) {
        let layout = Self::layout(self.0.len());
        // SAFETY: this memory came from `zeros` with the same layout.
        unsafe { dealloc(self.0.as_mut_ptr().cast(), layout) };
    }
}

impl Deref for OwnHomes {
    type Target = Homes<'static>;

    fn deref(&self) -> &Homes<'static> {
        &self.0
    }
}

impl DerefMut for OwnHomes {
    fn deref_mut(&mut self) -> &mut Homes<'static> {
        &mut self.0
    }
}

/// One kernel in a home of its own.
pub struct OwnKernel(OwnHomes);

impl Deref for OwnKernel {
    type Target = Kernel;

    fn deref(&self) -> &Kernel {
        &self.0[0]
    }
}

impl DerefMut for OwnKernel {
    fn deref_mut(&mut self) -> &mut Kernel {
        &mut self.0[0]
    }
}

fn zeros(layout: Layout) -> *mut u8 {
    // SAFETY: nobody asks for nothing.
    let memory = unsafe { alloc_zeroed(layout) };
    if memory.is_null() {
        handle_alloc_error(layout);
    }
    memory
}

/// A kernel that has not been started: all zeros.
pub fn empty_kernel() -> OwnKernel {
    OwnKernel(OwnHomes::empty(1))
}

/// Copies the whole state, as a copy of all its bytes would.
pub fn copy_kernel(from: &Kernel, to: &mut Kernel) {
    let home = to.home();
    // SAFETY: both are whole kernels, and two different ones. The addresses are put back.
    unsafe {
        ptr::copy_nonoverlapping(from.tables(), to.tables(), TABLE_WORDS);
        ptr::copy_nonoverlapping(from, to, 1);
        to.find_tables(home);
    }
}

/// Fills a kernel with nonsense. It must not be used again after this.
pub fn scramble(kernel: &mut Kernel) {
    let home = kernel.home();
    // SAFETY: any bytes are valid numbers. The addresses are put back.
    unsafe {
        ptr::write_bytes(kernel.tables(), 0xff, TABLE_WORDS);
        ptr::write_bytes(kernel, 0xff, 1);
        kernel.find_tables(home);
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

/// The bytes of a kernel at home, without the addresses. There is no padding in it, so they
/// are all set.
pub fn bytes(kernel: &Kernel) -> Vec<u8> {
    let mut copy = OwnHomes::empty(1);
    copy_kernel(kernel, &mut copy[0]);
    let home = copy.as_mut_ptr();
    // SAFETY: plain numbers without padding can be read as bytes.
    unsafe {
        Kernel::forget_tables(Home::moving_part(home));
        std::slice::from_raw_parts(home.cast::<u8>(), size_of::<Home>()).to_vec()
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
