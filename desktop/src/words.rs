//! Fixed text that the GPU can use.
//!
//! The GPU compiler (cuda-oxide 0.5.0) cannot handle a plain `"text"` in code that
//! runs on the GPU. It can handle a finished record with the address and length of
//! the text, which is what [`words!`](crate::words!) makes while compiling.

#[derive(Clone, Copy)]
pub struct Words {
    start: *const u8,
    len: usize,
}

impl Words {
    /// Use [`words!`](crate::words!) instead. Calling this while running brings the
    /// problem back.
    pub const fn new(text: &'static str) -> Self {
        Words { start: text.as_ptr(), len: text.len() }
    }

    pub const fn bytes(&self) -> &'static [u8] {
        // SAFETY: only `new` makes these, from text that lives for ever.
        unsafe { core::slice::from_raw_parts(self.start, self.len) }
    }
}

impl AsRef<[u8]> for Words {
    fn as_ref(&self) -> &[u8] {
        self.bytes()
    }
}

/// Fixed text, ready for the GPU: `words!("About this PC")`.
#[macro_export]
macro_rules! words {
    ($text:expr) => {
        const { $crate::words::Words::new($text) }
    };
}
