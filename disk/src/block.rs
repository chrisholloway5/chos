//! One block of 4096 bytes: the unit in which everything is read, written and checked.

pub const BLOCK_BYTES: usize = 4096;
pub const WORDS: usize = BLOCK_BYTES / 4;

#[repr(C, align(8))]
pub struct Block {
    pub words: [u32; WORDS],
}

impl Block {
    pub const fn empty() -> Self {
        Block { words: [0; WORDS] }
    }

    pub fn clear(&mut self) {
        self.clear_from(0);
    }

    /// Zeroes everything from this byte on.
    pub fn clear_from(&mut self, byte: usize) {
        let mut at = byte / 4;
        if !byte.is_multiple_of(4) {
            self.words[at] &= (1 << (byte % 4 * 8)) - 1;
            at += 1;
        }
        while at < WORDS {
            self.words[at] = 0;
            at += 1;
        }
    }

    pub fn long(&self, at: usize) -> u64 {
        self.words[at] as u64 | (self.words[at + 1] as u64) << 32
    }

    pub fn set_long(&mut self, at: usize, value: u64) {
        self.words[at] = value as u32;
        self.words[at + 1] = (value >> 32) as u32;
    }

    /// The same memory as bytes.
    #[allow(unsafe_code)]
    pub fn bytes(&self) -> &[u8; BLOCK_BYTES] {
        // SAFETY: the same size, every value is allowed, and bytes need no alignment.
        unsafe { &*(&raw const self.words).cast() }
    }

    #[allow(unsafe_code)]
    pub fn bytes_mut(&mut self) -> &mut [u8; BLOCK_BYTES] {
        // SAFETY: as above.
        unsafe { &mut *(&raw mut self.words).cast() }
    }
}

/// Copies as much as fits and returns how much that was.
pub fn copy(to: &mut [u8], from: &[u8]) -> usize {
    let count = if to.len() < from.len() { to.len() } else { from.len() };
    let mut i = 0;
    while i < count {
        to[i] = from[i];
        i += 1;
    }
    count
}
