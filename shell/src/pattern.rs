//! Two kinds of matching: wildcards for file names, and search patterns for `grep`.

use crate::text::{decode, is_digit, is_letter, is_middle, lower};

/// Matches a name against a pattern where `*` is any text and `?` is one character.
/// Takes at most about `pattern` times `name` steps, however nasty the pattern.
pub fn wildcard(pattern: &[u8], name: &[u8], ignore_case: bool) -> bool {
    let (mut p, mut n) = (0, 0);
    // Where to go back to: just after the last `*`, and how much it has taken.
    let mut star = usize::MAX;
    let mut taken = 0;
    while n < name.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            p += 1;
            star = p;
            taken = n;
        } else if p < pattern.len() && pattern[p] == b'?' {
            p += 1;
            n += decode(&name[n..]).len as usize;
        } else if p < pattern.len()
            && (pattern[p] == name[n] || ignore_case && lower(pattern[p]) == lower(name[n]))
        {
            p += 1;
            n += 1;
        } else if star != usize::MAX {
            taken += decode(&name[taken..]).len as usize;
            n = taken;
            p = star;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum PatternError {
    TooLong = 1,
    /// Round brackets and counts such as `{3}`.
    Groups,
    UnknownEscape,
    OpenBracket,
    NothingToRepeat,
}

impl PatternError {
    pub fn text(self) -> &'static [u8] {
        match self {
            PatternError::TooLong => b"The search text is too long. The limit is about 60 bytes.",
            PatternError::Groups => b"Groups ( ) and counts { } are not supported yet.",
            PatternError::UnknownEscape => b"The search text has a \\ code that is not supported.",
            PatternError::OpenBracket => b"The search text has a [ without a matching ].",
            PatternError::NothingToRepeat => b"There is nothing to repeat before * + or ?.",
        }
    }
}

/// How to read a search text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Reading {
    /// Every character stands for itself.
    pub plain: bool,
    /// `+`, `?`, `|`, `(` and `{` work without a `\`, as in `grep -E`.
    pub extended: bool,
    pub ignore_case: bool,
    /// A space separates alternatives, as in `findstr "one two"`.
    pub split_at_spaces: bool,
}

/// How many steps a pattern can have.
const STEPS: usize = 64;

/// A search pattern: `.` `*` `[ ]` `^` `$` `\w` `\s`, alternatives, and `+` and `?`.
///
/// Step number `i` of the pattern is bit `i` of a word. All the ways the text so far
/// could match are followed at the same time, so the work for each byte is small and
/// fixed and no pattern can be slow.
#[repr(C)]
pub struct Pattern {
    /// For each byte, the steps that accept it.
    accepts: [u64; 256],
    /// Steps that can repeat.
    repeats: u64,
    /// Steps that can be left out.
    optional: u64,
    /// First steps of each alternative, at the start of a line and anywhere else.
    starts: u64,
    starts_anywhere: u64,
    /// Where an alternative is complete, and the same but only at the end of a line.
    ends: u64,
    ends_at_line_end: u64,
    steps: u32,
}

/// How far the search in one line has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Search {
    active: u64,
    /// As wide as `active`, so there is no gap of unknown bytes after it.
    found: u64,
}

/// A set of bytes.
#[derive(Clone, Copy)]
struct Set([u32; 8]);

impl Set {
    const EMPTY: Set = Set([0; 8]);

    fn add(&mut self, byte: u8) {
        self.0[byte as usize / 32] |= 1 << (byte % 32);
    }

    fn add_range(&mut self, from: u8, to: u8) {
        for byte in from as u32..to as u32 + 1 {
            self.add(byte as u8);
        }
    }

    fn has(&self, byte: u8) -> bool {
        self.0[byte as usize / 32] & 1 << (byte % 32) != 0
    }

    /// Letters, digits and `_`.
    fn add_word(&mut self) {
        self.add_range(b'a', b'z');
        self.add_range(b'A', b'Z');
        self.add_range(b'0', b'9');
        self.add(b'_');
    }

    fn add_space(&mut self) {
        self.add(b' ');
        self.add_range(9, 13);
    }
}

impl Pattern {
    fn add_step(&mut self, set: &Set, repeats: bool, optional: bool) -> Result<(), PatternError> {
        // The last step is kept free for the end of the pattern.
        if self.steps as usize >= STEPS - 1 {
            return Err(PatternError::TooLong);
        }
        let bit = 1u64 << self.steps;
        for byte in 0..256 {
            if set.has(byte as u8) {
                self.accepts[byte] |= bit;
            }
        }
        self.repeats |= if repeats { bit } else { 0 };
        self.optional |= if optional { bit } else { 0 };
        self.steps += 1;
        Ok(())
    }

    /// Reads a search text. The pattern can only be used if this succeeds.
    pub fn read(&mut self, text: &[u8], how: Reading) -> Result<(), PatternError> {
        for i in 0..256 {
            self.accepts[i] = 0;
        }
        self.repeats = 0;
        self.optional = 0;
        self.starts = 0;
        self.starts_anywhere = 0;
        self.ends = 0;
        self.ends_at_line_end = 0;
        self.steps = 0;

        let mut at = 0;
        while how.split_at_spaces && at < text.len() && text[at] == b' ' {
            at += 1;
        }
        loop {
            at = self.read_alternative(text, at, how)?;
            if at == usize::MAX {
                return Ok(());
            }
        }
    }

    /// Reads up to the next `|`. Returns where the next alternative starts, or
    /// `usize::MAX` after the last one.
    fn read_alternative(
        &mut self,
        text: &[u8],
        from: usize,
        how: Reading,
    ) -> Result<usize, PatternError> {
        let mut at = from;
        let first = 1u64 << self.steps;
        self.starts |= first;
        if !how.plain && at < text.len() && text[at] == b'^' {
            at += 1;
        } else {
            self.starts_anywhere |= first;
        }
        let mut next = usize::MAX;
        let mut at_line_end = false;
        let mut can_repeat = false;
        while at < text.len() {
            let mut set = Set::EMPTY;
            let byte = text[at];
            at += 1;
            if how.split_at_spaces && byte == b' ' {
                while at < text.len() && text[at] == b' ' {
                    at += 1;
                }
                if at < text.len() {
                    next = at;
                }
                break;
            }
            if how.plain {
                self.add_letter(byte, how)?;
                continue;
            }
            let mut escaped = false;
            let mut byte = byte;
            if byte == b'\\' {
                if at == text.len() {
                    return Err(PatternError::UnknownEscape);
                }
                escaped = true;
                byte = text[at];
                at += 1;
            }
            // In plain `grep`, these only work with a `\`. In `grep -E`, only without.
            let special = escaped != how.extended;
            if byte == b'|' && special {
                next = at;
                break;
            }
            if matches!(byte, b'(' | b')' | b'{' | b'}') && special {
                return Err(PatternError::Groups);
            }
            if byte == b'*' && !escaped || matches!(byte, b'+' | b'?') && special {
                if !can_repeat {
                    // Plain `grep` takes a star at the start as it is.
                    if byte == b'*' && !how.extended {
                        self.add_letter(byte, how)?;
                        can_repeat = true;
                        continue;
                    }
                    return Err(PatternError::NothingToRepeat);
                }
                self.repeat_last(byte)?;
                can_repeat = false;
                continue;
            }
            if byte == b'$' && !escaped {
                let more = at < text.len()
                    && !(how.extended && text[at] == b'|')
                    && !(how.split_at_spaces && text[at] == b' ')
                    && !(!how.extended
                        && at + 1 < text.len()
                        && text[at] == b'\\'
                        && text[at + 1] == b'|');
                if !more {
                    at_line_end = true;
                    continue;
                }
            }
            can_repeat = true;
            if byte == b'.' && !escaped {
                set.add_range(0, 255);
                self.add_whole_letters(&mut set)?;
            } else if byte == b'[' && !escaped {
                at = read_set(text, at, how.ignore_case, &mut set)?;
                self.add_whole_letters(&mut set)?;
            } else if escaped && byte == b'w' {
                set.add_word();
                self.add_step(&set, false, false)?;
            } else if escaped && byte == b's' {
                set.add_space();
                self.add_step(&set, false, false)?;
            } else if escaped && (is_letter(byte) || is_digit(byte) || matches!(byte, b'<' | b'>'))
            {
                return Err(PatternError::UnknownEscape);
            } else {
                self.add_letter(byte, how)?;
                // Only the last byte of a letter such as é would repeat.
                can_repeat = byte < 0x80;
            }
        }
        let end = 1u64 << self.steps;
        if at_line_end {
            self.ends_at_line_end |= end;
        } else {
            self.ends |= end;
        }
        // The end takes up a step of its own, so that alternatives do not touch.
        if next != usize::MAX {
            self.add_step(&Set::EMPTY, false, false)?;
        }
        Ok(next)
    }

    fn add_letter(&mut self, byte: u8, how: Reading) -> Result<(), PatternError> {
        let mut set = Set::EMPTY;
        set.add(byte);
        if how.ignore_case && is_letter(byte) {
            set.add(byte ^ 32);
        }
        self.add_step(&set, false, false)
    }

    /// Adds a step for a set that may include letters of more than one byte: the first
    /// byte, then any bytes that continue it.
    fn add_whole_letters(&mut self, set: &mut Set) -> Result<(), PatternError> {
        let long = set.has(0xff);
        for byte in 0x80..0xc0u32 {
            set.0[byte as usize / 32] &= !(1 << (byte % 32));
        }
        self.add_step(set, false, false)?;
        if long {
            let mut rest = Set::EMPTY;
            rest.add_range(0x80, 0xbf);
            self.add_step(&rest, true, true)?;
        }
        Ok(())
    }

    /// Makes the last thing repeat (`*`), repeat at least once (`+`) or optional (`?`).
    fn repeat_last(&mut self, how: u8) -> Result<(), PatternError> {
        let mut last = 1u64 << (self.steps - 1);
        // A set of whole letters is two steps.
        let whole = self.repeats & last != 0;
        if whole {
            last >>= 1;
        }
        if how == b'?' {
            self.optional |= last;
            return Ok(());
        }
        if how == b'+' {
            // Once, and then the same again any number of times.
            if self.steps as usize >= STEPS - 1 {
                return Err(PatternError::TooLong);
            }
            let again = 1u64 << self.steps;
            for i in 0..256 {
                if self.accepts[i] & last != 0 || whole && is_middle(i as u8) {
                    self.accepts[i] |= again;
                }
            }
            self.repeats |= again;
            self.optional |= again;
            self.steps += 1;
            return Ok(());
        }
        self.repeats |= last;
        self.optional |= last;
        if whole {
            for i in 0x80..0xc0 {
                self.accepts[i] |= last;
            }
        }
        Ok(())
    }

    /// Adds the steps that can be reached by leaving optional ones out.
    fn reach(&self, active: u64) -> u64 {
        let mut all = active;
        for _ in 0..STEPS {
            let more = all | (all & self.optional) << 1;
            if more == all {
                break;
            }
            all = more;
        }
        all
    }

    /// Starts on a new line.
    pub fn begin(&self) -> Search {
        let active = self.reach(self.starts);
        Search { active, found: (active & self.ends != 0) as u64 }
    }

    /// Takes one more byte of the line.
    pub fn feed(&self, search: &mut Search, byte: u8) {
        if search.found != 0 {
            return;
        }
        let matched = search.active & self.accepts[byte as usize];
        let next = matched & self.repeats | (matched & !self.repeats) << 1;
        search.active = self.reach(next | self.starts_anywhere);
        search.found = (search.active & self.ends != 0) as u64;
    }

    /// True if the line, which is now complete, has a match.
    pub fn finish(&self, search: &Search) -> bool {
        search.found != 0 || search.active & self.ends_at_line_end != 0
    }
}

/// Reads the inside of `[...]`. Returns the position after the `]`.
fn read_set(
    text: &[u8],
    from: usize,
    ignore_case: bool,
    set: &mut Set,
) -> Result<usize, PatternError> {
    let mut at = from;
    let inverted = at < text.len() && text[at] == b'^';
    if inverted {
        at += 1;
    }
    let first = at;
    loop {
        if at >= text.len() {
            return Err(PatternError::OpenBracket);
        }
        let byte = text[at];
        at += 1;
        if byte == b']' && at - 1 > first {
            break;
        }
        if byte >= 0x80 {
            // A letter such as é is two bytes, and a set works with single bytes.
            return Err(PatternError::UnknownEscape);
        }
        if byte == b'[' && at < text.len() && text[at] == b':' {
            at = read_class(text, at + 1, set)?;
            continue;
        }
        let range = at + 1 < text.len() && text[at] == b'-' && text[at + 1] != b']';
        if range {
            set.add_range(byte, text[at + 1]);
            at += 2;
        } else {
            set.add(byte);
        }
    }
    if ignore_case {
        for byte in b'a'..b'z' + 1 {
            if set.has(byte) || set.has(byte - 32) {
                set.add(byte);
                set.add(byte - 32);
            }
        }
    }
    if inverted {
        for word in 0..8 {
            set.0[word] = !set.0[word];
        }
    }
    Ok(at)
}

/// Reads a name such as `digit:]`. Returns the position after it.
fn read_class(text: &[u8], from: usize, set: &mut Set) -> Result<usize, PatternError> {
    use crate::text::{find_byte, same};
    let end = from + find_byte(&text[from..], b':');
    if end + 1 >= text.len() || text[end + 1] != b']' {
        return Err(PatternError::OpenBracket);
    }
    let name = &text[from..end];
    let letters = same(name, b"alpha") || same(name, b"alnum");
    if letters || same(name, b"lower") {
        set.add_range(b'a', b'z');
    }
    if letters || same(name, b"upper") {
        set.add_range(b'A', b'Z');
    }
    if same(name, b"digit") || same(name, b"alnum") {
        set.add_range(b'0', b'9');
    }
    if same(name, b"space") {
        set.add_space();
    }
    let known = letters
        || same(name, b"lower")
        || same(name, b"upper")
        || same(name, b"digit")
        || same(name, b"space");
    if known { Ok(end + 2) } else { Err(PatternError::UnknownEscape) }
}
