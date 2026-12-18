//! Fixed text that the GPU can use.
//!
//! The GPU compiler (cuda-oxide 0.5.0) cannot handle a plain `"text"` in code that
//! runs on the GPU. It can handle a finished record with the address and length of
//! the text, which is what [`words!`](crate::words!) makes while compiling.

use chos_shell::text::Text;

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

/// Adds an amount of memory, such as `1.5 MB`. Small amounts are in KB, rounded up.
pub fn amount<const N: usize>(bytes: u64, out: &mut Text<N>) {
    const MB: u64 = 1024 * 1024;
    if bytes < MB {
        out.number(bytes.div_ceil(1024));
        out.add(b" KB");
        return;
    }
    let large = bytes >= 1024 * MB;
    let unit = if large { 1024 * MB } else { MB };
    let tenths = (bytes * 10 + unit / 2) / unit;
    out.number(tenths / 10);
    if !tenths.is_multiple_of(10) {
        out.push(b'.');
        out.number(tenths % 10);
    }
    out.add(if large { b" GB" } else { b" MB" });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_short_and_right() {
        let say = |bytes: u64| {
            let mut out = Text::<32>::new();
            amount(bytes, &mut out);
            String::from_utf8(out.bytes().to_vec()).unwrap()
        };
        assert_eq!(say(0), "0 KB");
        assert_eq!(say(1), "1 KB");
        assert_eq!(say(1024 * 1024 - 1), "1024 KB");
        assert_eq!(say(1024 * 1024), "1 MB");
        assert_eq!(say(1024 * 1536), "1.5 MB");
        assert_eq!(say(128 * 1024 * 1024), "128 MB");
        assert_eq!(say(1023 * 1024 * 1024), "1023 MB");
        assert_eq!(say(1024 * 1024 * 1024), "1 GB");
        assert_eq!(say(36_943_528 * 1024), "35.2 GB");
    }
}
