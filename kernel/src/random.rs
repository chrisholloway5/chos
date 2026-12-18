//! Random numbers: the ChaCha20 block function of RFC 8439, used with fast key erasure
//! (Bernstein, 2017). Every use makes 64 new bytes. The first 32 replace the key, so
//! nobody can work out earlier numbers from a later key.
//!
//! **A copy of a kernel never repeats the numbers of the original.** A kernel can only
//! run with a [`Run`], which is not part of its state, so no saved copy contains one.
//! Every block is made from the key in the kernel *and* from the number of the run and
//! a count that only the run has. Carrying on from a copy takes a new run, or the same
//! one further on, and either gives other numbers, even with the same key.

use crate::group::World;
use crate::kernel::Kernel;

/// Where randomness can come from: for example the processor, the TPM and, for now, the
/// operating system below us.
pub const SOURCES: usize = 3;
/// How many different ones a run must have heard from before it answers anybody. One
/// source can be broken without anyone noticing.
pub const ENOUGH: u32 = 2;
/// New randomness is wanted after this long.
pub const RESEED_US: u64 = 60_000_000;

/// What a kernel needs each time it starts to run, also when it carries on from a copy.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Fresh {
    /// Never the same twice. The helper counts starts, or takes a long random number.
    pub number: u64,
    /// One for each source. All zeros if it has nothing to give.
    pub seeds: [[u32; 8]; SOURCES],
}

/// What a kernel has only while it runs: its place among the others, and what makes
/// its random numbers different from those of any copy.
pub struct Run<'a> {
    pub(crate) world: World<'a>,
    pub(crate) number: u64,
    /// Blocks made in this run.
    pub(crate) made: u64,
    /// One bit for each source it has heard from.
    sources: u32,
}

impl Run<'_> {
    /// Has it heard from enough sources to make random numbers?
    pub(crate) fn has_enough(&self) -> bool {
        self.sources.count_ones() >= ENOUGH
    }
}

/// What a block is for, in the low byte of its counter. So no two uses can get the same
/// block.
const DRAW: u32 = 0;
const BEGIN: u32 = 1;
/// Plus the number of the source.
const SEED: u32 = 2;

#[inline(always)]
fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// The ChaCha20 block function, exactly as in RFC 8439, section 2.3.
pub(crate) fn block(key: &[u32; 8], counter: u32, nonce: &[u32; 3]) -> [u32; 16] {
    let start = [
        0x6170_7865,
        0x3320_646e,
        0x7962_2d32,
        0x6b20_6574,
        key[0],
        key[1],
        key[2],
        key[3],
        key[4],
        key[5],
        key[6],
        key[7],
        counter,
        nonce[0],
        nonce[1],
        nonce[2],
    ];
    let mut s = start;
    for _ in 0..10 {
        quarter(&mut s, 0, 4, 8, 12);
        quarter(&mut s, 1, 5, 9, 13);
        quarter(&mut s, 2, 6, 10, 14);
        quarter(&mut s, 3, 7, 11, 15);
        quarter(&mut s, 0, 5, 10, 15);
        quarter(&mut s, 1, 6, 11, 12);
        quarter(&mut s, 2, 7, 8, 13);
        quarter(&mut s, 3, 4, 9, 14);
    }
    for (word, start) in s.iter_mut().zip(start) {
        *word = word.wrapping_add(start);
    }
    s
}

/// A source that says the same thing everywhere is broken.
fn looks_broken(seed: &[u32; 8]) -> bool {
    for word in seed {
        if *word != seed[0] {
            return false;
        }
    }
    true
}

impl Kernel {
    /// Starts a run of a kernel that is alone. See [`Kernel::begin_in`].
    pub fn begin(&mut self, fresh: &Fresh) -> Run<'static> {
        self.begin_in(World::alone(core::ptr::from_ref(fresh).addr()), fresh)
    }

    /// Must come before anything else each time this kernel starts to run, whether it
    /// is new, carries on after a stop, or is a copy of an older state.
    pub fn begin_in<'a>(&mut self, world: World<'a>, fresh: &Fresh) -> Run<'a> {
        let mut run = Run { world, number: fresh.number, made: 0, sources: 0 };
        self.left = 0;
        self.come_back(&run);
        // With the group, so that groups started together do not share a key.
        self.mix(&mut run, &[self.group, 0, 0, 0, 0, 0, 0, 0], BEGIN);
        for (source, seed) in fresh.seeds.iter().enumerate() {
            self.seed(&mut run, source, seed);
        }
        run
    }

    /// Mixes in new randomness. It adds to what is there, so a bad source does no harm
    /// as long as another one is good. Returns false if it cannot be any good.
    pub fn seed(&mut self, run: &mut Run, source: usize, seed: &[u32; 8]) -> bool {
        if source >= SOURCES || looks_broken(seed) {
            return false;
        }
        self.mix(run, seed, SEED + source as u32);
        run.sources |= 1 << source;
        self.seeded_at = self.clock;
        self.tell_seeded();
        true
    }

    /// Is it time for new randomness? The kernel goes on without it, because its
    /// numbers stay good if the key was ever good.
    pub fn wants_seed(&self, run: &Run) -> bool {
        !run.has_enough() || self.clock - self.seeded_at >= RESEED_US
    }

    fn mix(&mut self, run: &mut Run, with: &[u32; 8], purpose: u32) {
        for (word, with) in self.key.iter_mut().zip(with) {
            *word ^= with;
        }
        self.next_block(run, purpose);
    }

    /// Makes a block and replaces the key. Returns the rest of the block.
    fn next_block(&mut self, run: &mut Run, purpose: u32) -> [u32; 6] {
        let nonce = [run.number as u32, (run.number >> 32) as u32, run.made as u32];
        // The rest of the count goes above the purpose, so that it never starts again.
        let counter = purpose | ((run.made >> 32) as u32) << 8;
        run.made += 1;
        let made = block(&self.key, counter, &nonce);
        self.key = [made[0], made[1], made[2], made[3], made[4], made[5], made[6], made[7]];
        [made[8], made[9], made[10], made[11], made[12], made[13]]
    }

    /// 24 bytes nobody can guess. `None` if this run has not heard from enough sources.
    pub(crate) fn draw(&mut self, run: &mut Run) -> Option<[u64; 3]> {
        if !run.has_enough() {
            return None;
        }
        let [a, b, c, d, e, f] = self.next_block(run, DRAW);
        let pair = |low: u32, high: u32| low as u64 | (high as u64) << 32;
        Some([pair(a, b), pair(c, d), pair(e, f)])
    }
}
