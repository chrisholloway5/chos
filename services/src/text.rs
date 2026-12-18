//! Text with a fixed size, and lists of words that can be read and written.

/// A list of choices, each with the word used for it in files and on screen.
/// The first one has number 0, so zeroed memory is always valid.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $word:literal,)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u32)]
        pub enum $name { $($(#[$vdoc])* $variant,)+ }

        impl $name {
            // No list of all of them: the GPU compiler cannot make a fixed list
            // that has pointers in it. Count up with `from_number` instead.
            pub fn word(self) -> &'static [u8] {
                match self { $($name::$variant => $word,)+ }
            }

            pub fn from_word(word: &[u8]) -> Option<Self> {
                $(if $crate::text::same(word, $word) { return Some($name::$variant); })+
                None
            }

            /// Turns an untrusted number into a known choice.
            pub fn from_number(number: u64) -> Option<Self> {
                $(if number == $name::$variant as u64 { return Some($name::$variant); })+
                None
            }
        }
    };
}
pub(crate) use words;

/// Text of at most `N` bytes. Whatever does not fit is dropped.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Text<const N: usize> {
    len: u32,
    bytes: [u8; N],
}

/// The name of a service, a task, an account or an event.
pub type Name = Text<32>;

/// What a command shows. Enough for the longest list.
pub type Page = Text<16384>;

impl<const N: usize> Text<N> {
    pub const fn new() -> Self {
        Text { len: 0, bytes: [0; N] }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// If true, something may have been dropped.
    pub fn is_full(&self) -> bool {
        self.len as usize == N
    }

    pub fn room(&self) -> usize {
        N - self.len as usize
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }

    pub fn push(&mut self, byte: u8) {
        if (self.len as usize) < N {
            self.bytes[self.len as usize] = byte;
            self.len += 1;
        }
    }

    pub fn add(&mut self, text: &[u8]) {
        let mut i = 0;
        while i < text.len() {
            self.push(text[i]);
            i += 1;
        }
    }

    pub fn set(&mut self, text: &[u8]) {
        self.len = 0;
        self.add(text);
    }

    /// Writes over bytes that are there already.
    pub(crate) fn put(&mut self, at: usize, bytes: &[u8]) {
        let mut i = 0;
        while i < bytes.len() && at + i < self.len as usize {
            self.bytes[at + i] = bytes[i];
            i += 1;
        }
    }

    /// Makes room for `note` by taking lines off the end, and adds it.
    pub(crate) fn end_with(&mut self, note: &[u8]) {
        let mut len = (self.len as usize).min(N - note.len());
        while len > 0 && self.bytes[len - 1] != b'\n' {
            len -= 1;
        }
        self.len = len as u32;
        self.add(note);
    }

    /// Adds text from a program that is not trusted. Anything that could move the
    /// cursor or fake another line becomes a question mark.
    pub fn add_safely(&mut self, text: &[u8]) {
        let safe = is_readable(text);
        let mut end = text.len().min(N - self.len as usize);
        // Never cut a character in half.
        while safe && end < text.len() && end > 0 && text[end] & 0xc0 == 0x80 {
            end -= 1;
        }
        let mut i = 0;
        while i < end {
            let plain = text[i] >= 0x20 && text[i] < 0x7f;
            self.push(if safe || plain { text[i] } else { b'?' });
            i += 1;
        }
    }

    /// Adds `text`, filled up to `width` characters, and a space.
    pub fn column(&mut self, text: &[u8], width: usize) {
        self.add(text);
        let mut count = 0;
        let mut i = 0;
        while i < text.len() {
            count += (text[i] & 0xc0 != 0x80) as usize;
            i += 1;
        }
        while count < width {
            self.push(b' ');
            count += 1;
        }
        self.push(b' ');
    }

    pub fn number(&mut self, value: u64) {
        self.digits(value, 1);
    }

    /// Adds a number with at least `width` digits.
    pub fn digits(&mut self, value: u64, width: usize) {
        let mut digits = [0u8; 20];
        let mut count = 0;
        let mut left = value;
        while left > 0 || count < width.min(20) {
            digits[count] = b'0' + (left % 10) as u8;
            left /= 10;
            count += 1;
        }
        while count > 0 {
            count -= 1;
            self.push(digits[count]);
        }
    }

    /// Adds a length of time the way a file has it, such as `90s`: a whole number
    /// of the largest unit that fits exactly.
    pub fn exact_time(&mut self, ms: u64) {
        let (size, unit) = if ms.is_multiple_of(DAY) {
            (DAY, b'd')
        } else if ms.is_multiple_of(HOUR) {
            (HOUR, b'h')
        } else if ms.is_multiple_of(MINUTE) {
            (MINUTE, b'm')
        } else if ms.is_multiple_of(SECOND) {
            (SECOND, b's')
        } else {
            self.number(ms);
            self.add(b"ms");
            return;
        };
        self.number(ms / size);
        self.push(unit);
    }

    /// Adds a rounded length of time for people, such as `2h 5m`.
    pub fn rough_time(&mut self, ms: u64) {
        let (size, unit, small, small_unit) = if ms >= DAY {
            (DAY, b'd', HOUR, b'h')
        } else if ms >= HOUR {
            (HOUR, b'h', MINUTE, b'm')
        } else if ms >= MINUTE {
            (MINUTE, b'm', SECOND, b's')
        } else {
            // Round up, so that a wait never shows as 0s.
            self.number(ms.div_ceil(SECOND));
            self.push(b's');
            return;
        };
        self.number(ms / size);
        self.push(unit);
        self.push(b' ');
        self.number(ms % size / small);
        self.push(small_unit);
    }
}

impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// Only the text counts, not what is left behind it in memory.
impl<const N: usize> PartialEq for Text<N> {
    fn eq(&self, other: &Self) -> bool {
        same(self.bytes(), other.bytes())
    }
}

impl<const N: usize> Eq for Text<N> {}

impl<const N: usize> core::fmt::Debug for Text<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str(core::str::from_utf8(self.bytes()).unwrap_or("(not text)"))
    }
}

pub const SECOND: u64 = 1000;
pub const MINUTE: u64 = 60 * SECOND;
pub const HOUR: u64 = 60 * MINUTE;
pub const DAY: u64 = 24 * HOUR;

/// The two below are the standard `ends_with` and `starts_with`, which the GPU
/// compiler cannot translate.
pub fn ends_with(text: &[u8], end: &[u8]) -> bool {
    text.len() >= end.len() && same(&text[text.len() - end.len()..], end)
}

pub fn starts_with(text: &[u8], start: &[u8]) -> bool {
    text.len() >= start.len() && same(&text[..start.len()], start)
}

pub fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The same, but A and a count as equal.
pub fn same_word(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if lower(a[i]) != lower(b[i]) {
            return false;
        }
        i += 1;
    }
    true
}

fn lower(byte: u8) -> u8 {
    if byte.is_ascii_uppercase() { byte + 32 } else { byte }
}

pub fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\r'
}

pub fn is_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

pub fn trim(text: &[u8]) -> &[u8] {
    let (mut from, mut to) = (0, text.len());
    while from < to && is_space(text[from]) {
        from += 1;
    }
    while to > from && is_space(text[to - 1]) {
        to -= 1;
    }
    &text[from..to]
}

/// Position of the first `byte`, or the length if there is none.
pub fn find(text: &[u8], byte: u8) -> usize {
    let mut i = 0;
    while i < text.len() && text[i] != byte {
        i += 1;
    }
    i
}

/// Takes the next word off the front of `text`. Empty when there are no more.
pub fn next_word<'a>(text: &mut &'a [u8], separator: u8) -> &'a [u8] {
    let all = *text;
    let mut from = 0;
    while from < all.len() && (all[from] == separator || is_space(all[from])) {
        from += 1;
    }
    let rest = &all[from..];
    let end = find(rest, separator);
    *text = &rest[end..];
    trim(&rest[..end])
}

/// Reads a whole number. `None` if there is anything else or it is too big.
pub fn parse_number(text: &[u8]) -> Option<u64> {
    if text.is_empty() || text.len() > 18 {
        return None;
    }
    let mut value = 0;
    let mut i = 0;
    while i < text.len() {
        if !is_digit(text[i]) {
            return None;
        }
        value = value * 10 + (text[i] - b'0') as u64;
        i += 1;
    }
    Some(value)
}

/// Where the number at the start of `text` ends.
fn number_end(text: &[u8]) -> usize {
    let mut end = 0;
    while end < text.len() && is_digit(text[end]) {
        end += 1;
    }
    end
}

/// Reads a length of time such as `500ms`, `30s`, `5m`, `2h` or `1d`.
pub fn parse_time(text: &[u8]) -> Option<u64> {
    let end = number_end(text);
    let unit = &text[end..];
    let size = if same(unit, b"ms") {
        1
    } else if same(unit, b"s") {
        SECOND
    } else if same(unit, b"m") {
        MINUTE
    } else if same(unit, b"h") {
        HOUR
    } else if same(unit, b"d") {
        DAY
    } else {
        return None;
    };
    parse_number(&text[..end])?.checked_mul(size)
}

/// Reads a size such as `512K`, `64M` or `2G` and returns it in KiB.
pub fn parse_size(text: &[u8]) -> Option<u64> {
    let end = number_end(text);
    let unit = &text[end..];
    let size = if same(unit, b"K") {
        1
    } else if same(unit, b"M") {
        1024
    } else if same(unit, b"G") {
        1024 * 1024
    } else {
        return None;
    };
    parse_number(&text[..end])?.checked_mul(size)
}

/// Names are kept simple so that they cannot be mistaken for each other, for an
/// option or for a path.
pub fn is_name(text: &[u8]) -> bool {
    if text.is_empty() || text.len() > 32 {
        return false;
    }
    let mut i = 0;
    while i < text.len() {
        let b = text[i];
        let plain = b.is_ascii_lowercase() || is_digit(b);
        let joining = b == b'-' || b == b'_' || b == b'.';
        if !(plain || joining && i > 0) {
            return false;
        }
        i += 1;
    }
    true
}

/// True for correct UTF-8 without control characters, and without the marks that
/// make text run backwards, which can hide what it really says.
pub fn is_readable(text: &[u8]) -> bool {
    let mut i = 0;
    while i < text.len() {
        let first = text[i] as u32;
        let len;
        let smallest;
        let mut code;
        if first < 0x80 {
            (len, smallest, code) = (1, 0x20, first);
        } else if first & 0xe0 == 0xc0 {
            (len, smallest, code) = (2, 0xa0, first & 0x1f); // Below are control characters.
        } else if first & 0xf0 == 0xe0 {
            (len, smallest, code) = (3, 0x800, first & 0x0f);
        } else if first & 0xf8 == 0xf0 {
            (len, smallest, code) = (4, 0x1_0000, first & 0x07);
        } else {
            return false;
        }
        if text.len() - i < len {
            return false;
        }
        let mut k = 1;
        while k < len {
            if text[i + k] & 0xc0 != 0x80 {
                return false;
            }
            code = code << 6 | (text[i + k] & 0x3f) as u32;
            k += 1;
        }
        let surrogate = (0xd800..0xe000).contains(&code);
        let hidden = matches!(code, 0x7f | 0x200e..=0x200f | 0x2028..=0x202e | 0x2066..=0x2069);
        if code < smallest || code > 0x10_ffff || surrogate || hidden {
            return false;
        }
        i += len;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_sizes_are_read_and_written() {
        for (text, ms) in
            [("500ms", 500), ("30s", 30_000), ("5m", 300_000), ("2h", 7_200_000), ("1d", DAY)]
        {
            assert_eq!(parse_time(text.as_bytes()), Some(ms));
            let mut out = Name::new();
            out.exact_time(ms);
            assert_eq!(out.bytes(), text.as_bytes());
        }
        for bad in ["", "5", "s", "-5s", "5 weeks", "5.5s", "999999999999999999d", "1e3s"] {
            assert_eq!(parse_time(bad.as_bytes()), None, "{bad}");
        }
        assert_eq!(parse_size(b"64M"), Some(65536));
        assert_eq!(parse_size(b"999999999999999999G"), None);
        assert_eq!(parse_size(b"64MB"), None);
        let mut out = Name::new();
        out.rough_time(2 * HOUR + 5 * MINUTE + 1);
        out.push(b' ');
        out.rough_time(1);
        assert_eq!(out.bytes(), b"2h 5m 1s");
    }

    #[test]
    fn the_utf8_check_agrees_with_rust() {
        let mut seed = 1u32;
        let mut good = 0;
        for _ in 0..300_000 {
            let mut bytes = [0u8; 5];
            for b in &mut bytes {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *b = [(seed >> 24) as u8, 0xe2, 0x80, 0xaa, 0xf0, 0xc2, b'a', 0x9f]
                    [(seed >> 13 & 7) as usize];
            }
            let hidden = |c: char| {
                c.is_control()
                    || ('\u{200e}'..='\u{200f}').contains(&c)
                    || ('\u{2028}'..='\u{202e}').contains(&c)
                    || ('\u{2066}'..='\u{2069}').contains(&c)
            };
            let expected = std::str::from_utf8(&bytes).is_ok_and(|t| !t.chars().any(hidden));
            assert_eq!(is_readable(&bytes), expected, "{bytes:x?}");
            good += expected as u32;
        }
        assert!(good > 1000);
    }

    #[test]
    fn hostile_text_cannot_fake_a_line() {
        let mut out = Text::<12>::new();
        out.add_safely(b"a\nb\x1b[2J");
        assert_eq!(out.bytes(), b"a?b?[2J");
        out.clear();
        out.add_safely("abcdefghijk\u{e9}\u{e9}".as_bytes());
        assert_eq!(out.bytes(), b"abcdefghijk");
    }

    #[test]
    fn a_page_that_is_too_long_says_so() {
        let mut out = Text::<20>::new();
        out.add(b"one\ntwo\nthree\nfour\n");
        out.end_with(b"more\n");
        assert_eq!(out.bytes(), b"one\ntwo\nthree\nmore\n");
    }

    #[test]
    fn words_are_split() {
        let mut text: &[u8] = b" a,  b c ,,d";
        for expected in [&b"a"[..], b"b c", b"d", b"", b""] {
            assert_eq!(next_word(&mut text, b','), expected);
        }
    }
}
