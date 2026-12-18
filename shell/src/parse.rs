//! Takes a command line apart: words, quotes, variables, pipes and redirection.
//!
//! Both families are accepted, so a few rules had to be chosen:
//!
//! - `\` is always part of a path, never an escape. Use quotes instead.
//! - `'single quotes'` keep everything as it is. Inside `"double quotes"`, variables
//!   still work.
//! - `$NAME`, `${NAME}` and `%NAME%` are the same variable, in capitals or not. An
//!   unknown `$NAME` is empty and an unknown `%NAME%` stays as it is, as in each family.
//! - `&` between two commands runs both, as on Windows. At the end of a line it would
//!   mean "in the background" on Linux, which is refused because there is no such thing.

use crate::console::LINE;
use crate::text::{Text, copy, is_digit, is_letter, same_word};

/// How many commands a pipe can join.
pub const STAGES: usize = 6;

pub const END: u32 = 0;
pub const WORD: u32 = 1;
pub const PIPE: u32 = 2;
/// `&&`
pub const AND: u32 = 3;
/// `||`
pub const OR: u32 = 4;
/// `;` or `&`
pub const THEN: u32 = 5;
/// `>`
pub const OUT: u32 = 6;
/// `>>`
pub const APPEND: u32 = 7;
/// `<`
pub const IN: u32 = 8;
/// `2>`
pub const ERRORS: u32 = 9;
/// `2>&1`
pub const ERRORS_TO_OUT: u32 = 10;

/// One piece of a command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Token {
    pub kind: u32,
    pub start: u32,
    /// Also where to look for the next one.
    pub end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum SyntaxError {
    OpenQuote = 1,
    NothingToRun,
    NothingAfter,
    NoFileName,
    TooManyStages,
    Background,
    Substitution,
    HereDocument,
    OtherStream,
    ControlCode,
    TooLong,
    TooManyWords,
    BadVariable,
}

impl SyntaxError {
    pub fn text(self) -> &'static [u8] {
        match self {
            SyntaxError::OpenQuote => b"A quote is opened but never closed.",
            SyntaxError::NothingToRun => b"There is a command missing before | & ; or >.",
            SyntaxError::NothingAfter => b"There is a command missing at the end.",
            SyntaxError::NoFileName => b"There is a file name missing after < or >.",
            SyntaxError::TooManyStages => b"Too many commands joined with |. The limit is 6.",
            SyntaxError::Background => b"Running commands in the background is not supported yet.",
            SyntaxError::Substitution => b"$( ) and ` ` are not supported yet.",
            SyntaxError::HereDocument => b"<< is not supported yet.",
            SyntaxError::OtherStream => b"Only 2> and 2>&1 are supported for errors.",
            SyntaxError::ControlCode => b"The line contains a control code.",
            SyntaxError::TooLong => b"The line is too long once everything is filled in.",
            SyntaxError::TooManyWords => b"There are too many names. Use fewer at a time.",
            SyntaxError::BadVariable => b"${ } needs the name of a variable.",
        }
    }
}

fn byte_at(line: &[u8], at: usize) -> u8 {
    if at < line.len() { line[at] } else { 0 }
}

/// Finds the next piece, starting at `from`.
pub fn next_token(line: &[u8], from: usize) -> Result<Token, SyntaxError> {
    let mut at = from;
    while byte_at(line, at) == b' ' {
        at += 1;
    }
    let found =
        |kind: u32, len: usize| Ok(Token { kind, start: at as u32, end: (at + len) as u32 });
    let next = byte_at(line, at + 1);
    match byte_at(line, at) {
        0 => return found(END, 0),
        b'#' => return Ok(Token { kind: END, start: at as u32, end: line.len() as u32 }),
        b'|' if next == b'|' => return found(OR, 2),
        b'|' if next == b'&' => return Err(SyntaxError::OtherStream),
        b'|' => return found(PIPE, 1),
        b'&' if next == b'&' => return found(AND, 2),
        b'&' if next == b'>' => return Err(SyntaxError::OtherStream),
        b'&' => return found(THEN, 1),
        b';' => return found(THEN, 1),
        b'<' if next == b'<' => return Err(SyntaxError::HereDocument),
        b'<' => return found(IN, 1),
        b'>' if next == b'>' => return found(APPEND, 2),
        b'>' if next == b'&' => return Err(SyntaxError::OtherStream),
        b'>' => return found(OUT, 1),
        b'1' if next == b'>' => {
            let third = byte_at(line, at + 2);
            return match third {
                b'>' => found(APPEND, 3),
                b'&' => Err(SyntaxError::OtherStream),
                _ => found(OUT, 2),
            };
        }
        b'2' if next == b'>' => {
            return match (byte_at(line, at + 2), byte_at(line, at + 3)) {
                (b'&', b'1') => found(ERRORS_TO_OUT, 4),
                (b'&', _) | (b'>', _) => Err(SyntaxError::OtherStream),
                _ => found(ERRORS, 2),
            };
        }
        _ => {}
    }
    let start = at;
    let mut quote = 0;
    while at < line.len() {
        let byte = line[at];
        if byte == b'`' && quote != b'\''
            || byte == b'$' && byte_at(line, at + 1) == b'(' && quote != b'\''
        {
            return Err(SyntaxError::Substitution);
        }
        if quote != 0 {
            if byte == quote {
                quote = 0;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = byte;
        } else if matches!(byte, b' ' | b'|' | b'&' | b';' | b'<' | b'>') {
            break;
        }
        at += 1;
    }
    if quote != 0 {
        return Err(SyntaxError::OpenQuote);
    }
    Ok(Token { kind: WORD, start: start as u32, end: at as u32 })
}

/// Checks a whole line, so that a mistake at the end stops all of it from running.
pub fn check(line: &[u8]) -> Result<(), SyntaxError> {
    let mut i = 0;
    while i < line.len() {
        if line[i] < b' ' || line[i] == 0x7f {
            return Err(SyntaxError::ControlCode);
        }
        i += 1;
    }
    let mut at = 0;
    let mut words = 0;
    let mut stages = 1;
    // The last thing that joins commands. `THEN` may be followed by nothing.
    let mut joiner = THEN;
    let mut last_and = false;
    loop {
        let token = next_token(line, at)?;
        at = token.end as usize;
        match token.kind {
            WORD => words += 1,
            IN | OUT | APPEND | ERRORS => {
                let target = next_token(line, at)?;
                if target.kind != WORD {
                    return Err(SyntaxError::NoFileName);
                }
                at = target.end as usize;
                if words == 0 {
                    // The command may still follow, as in `> file echo hello`.
                    let after = next_token(line, at)?;
                    if after.kind != WORD {
                        return Err(SyntaxError::NothingToRun);
                    }
                }
            }
            ERRORS_TO_OUT => {}
            END => {
                if words == 0 && joiner != THEN {
                    return Err(SyntaxError::NothingAfter);
                }
                if words == 0 && last_and {
                    return Err(SyntaxError::Background);
                }
                return Ok(());
            }
            kind => {
                if words == 0 {
                    return Err(SyntaxError::NothingToRun);
                }
                stages = if kind == PIPE { stages + 1 } else { 1 };
                if stages > STAGES {
                    return Err(SyntaxError::TooManyStages);
                }
                last_and = kind == THEN && line[token.start as usize] == b'&';
                joiner = kind;
                words = 0;
            }
        }
    }
}

// ---- Words ----

/// How many words one set of piped commands can have, after filling in `*`.
pub const WORDS: usize = 600;
const WORD_BYTES: usize = 32 * 1024;
/// The longest single word.
pub const WORD_MAX: usize = LINE;

/// What a word is for. 0 is an ordinary one.
pub const OPTION: u32 = 1;
pub const REDIRECT: u32 = 2;

#[repr(C)]
pub struct Words {
    count: u32,
    used: u32,
    starts: [u32; WORDS],
    lengths: [u32; WORDS],
    /// 1 if any part was in quotes.
    quoted: [u32; WORDS],
    pub marks: [u32; WORDS],
    bytes: [u8; WORD_BYTES],
}

impl Words {
    pub fn clear(&mut self) {
        self.count = 0;
        self.used = 0;
    }

    pub fn count(&self) -> usize {
        self.count as usize
    }

    pub fn get(&self, index: u32) -> &[u8] {
        if index >= self.count {
            return b"";
        }
        let start = self.starts[index as usize] as usize;
        &self.bytes[start..start + self.lengths[index as usize] as usize]
    }

    pub fn is_quoted(&self, index: u32) -> bool {
        index < self.count && self.quoted[index as usize] != 0
    }

    pub fn add(&mut self, word: &[u8], mark: u32, quoted: u32) -> Result<(), SyntaxError> {
        let (index, start) = (self.count as usize, self.used as usize);
        if index >= WORDS || word.len() > WORD_BYTES - start {
            return Err(SyntaxError::TooManyWords);
        }
        self.starts[index] = self.used;
        self.lengths[index] = word.len() as u32;
        self.quoted[index] = quoted;
        self.marks[index] = mark;
        self.used += copy(&mut self.bytes[start..], word) as u32;
        self.count += 1;
        Ok(())
    }
}

// ---- Variables ----

pub const VARIABLES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum VariableError {
    BadName = 1,
    TooLong,
    TooMany,
}

impl VariableError {
    pub fn text(self) -> &'static [u8] {
        match self {
            VariableError::BadName => {
                b"The name of a variable can only have letters, digits and _."
            }
            VariableError::TooLong => b"That is too long for a variable.",
            VariableError::TooMany => b"There are too many variables. Remove one with unset.",
        }
    }
}

#[repr(C)]
pub struct Variables {
    count: u32,
    names: [Text<32>; VARIABLES],
    values: [Text<512>; VARIABLES],
}

/// The length of the variable name at the start of `text`, or 0.
pub fn name_length(text: &[u8]) -> usize {
    let mut len = 0;
    while len < text.len()
        && (is_letter(text[len]) || text[len] == b'_' || len > 0 && is_digit(text[len]))
    {
        len += 1;
    }
    len
}

impl Variables {
    pub fn clear(&mut self) {
        self.count = 0;
    }

    pub fn count(&self) -> usize {
        self.count as usize
    }

    pub fn name(&self, index: usize) -> &[u8] {
        self.names[index].bytes()
    }

    pub fn value(&self, index: usize) -> &[u8] {
        self.values[index].bytes()
    }

    /// Position of a variable, or [`VARIABLES`] if there is none with this name.
    pub fn position(&self, name: &[u8]) -> usize {
        for i in 0..self.count as usize {
            if same_word(self.names[i].bytes(), name) {
                return i;
            }
        }
        VARIABLES
    }

    /// The value, or nothing if there is no such variable.
    pub fn get(&self, name: &[u8]) -> &[u8] {
        let index = self.position(name);
        if index < VARIABLES { self.values[index].bytes() } else { b"" }
    }

    pub fn set(&mut self, name: &[u8], value: &[u8]) -> Result<(), VariableError> {
        if name.is_empty() || name_length(name) != name.len() {
            return Err(VariableError::BadName);
        }
        if name.len() > 32 || value.len() > 512 {
            return Err(VariableError::TooLong);
        }
        let mut index = self.position(name);
        if index == VARIABLES {
            if self.count as usize == VARIABLES {
                return Err(VariableError::TooMany);
            }
            index = self.count as usize;
            self.count += 1;
            self.names[index].set(name);
        }
        self.values[index].set(value);
        Ok(())
    }

    pub fn remove(&mut self, name: &[u8]) {
        let index = self.position(name);
        if index == VARIABLES {
            return;
        }
        self.count -= 1;
        for i in index..self.count as usize {
            self.names[i] = self.names[i + 1];
            self.values[i] = self.values[i + 1];
        }
    }
}

// ---- Filling in ----

/// Stand for a `*` and a `?` that were not in quotes. The line itself cannot contain
/// these codes.
pub const ANY_TEXT: u8 = 1;
pub const ANY_LETTER: u8 = 2;

/// What [`fill_in`] found besides the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Filled {
    /// 1 if any part was in quotes.
    pub quoted: u32,
    /// 1 if there is at least one [`ANY_TEXT`] or [`ANY_LETTER`].
    pub wild: u32,
}

/// Works out what a word means: takes off the quotes and fills in variables and `~`.
pub fn fill_in(
    raw: &[u8],
    variables: &Variables,
    status: u32,
    out: &mut Text<WORD_MAX>,
) -> Result<Filled, SyntaxError> {
    out.clear();
    let mut filled = Filled { quoted: 0, wild: 0 };
    let mut quote = 0;
    let mut at = 0;
    if byte_at(raw, 0) == b'~' && (raw.len() == 1 || crate::text::is_separator(raw[1])) {
        out.add(variables.get(b"HOME"));
        at = 1;
    }
    while at < raw.len() {
        let byte = raw[at];
        at += 1;
        if out.room() == 0 {
            return Err(SyntaxError::TooLong);
        }
        if quote == 0 && (byte == b'"' || byte == b'\'') {
            quote = byte;
            filled.quoted = 1;
        } else if byte == quote {
            quote = 0;
        } else if quote == b'\'' {
            out.push(byte);
        } else if byte == b'$' {
            at = fill_dollar(raw, at, variables, status, out)?;
        } else if byte == b'%' {
            let len = name_length(&raw[at..]);
            let name = &raw[at..at + len];
            let index = variables.position(name);
            if len > 0 && byte_at(raw, at + len) == b'%' {
                if index < VARIABLES {
                    add_value(variables.value(index), out)?;
                    at += len + 1;
                    continue;
                }
                if same_word(name, b"ERRORLEVEL") {
                    add_number(status, out)?;
                    at += len + 1;
                    continue;
                }
            }
            out.push(b'%');
        } else if quote == 0 && byte == b'*' {
            filled.wild = 1;
            out.push(ANY_TEXT);
        } else if quote == 0 && byte == b'?' {
            filled.wild = 1;
            out.push(ANY_LETTER);
        } else {
            out.push(byte);
        }
    }
    Ok(filled)
}

/// Fills in the variable after a `$`. Returns where the text goes on.
fn fill_dollar(
    raw: &[u8],
    from: usize,
    variables: &Variables,
    status: u32,
    out: &mut Text<WORD_MAX>,
) -> Result<usize, SyntaxError> {
    let next = byte_at(raw, from);
    if next == b'?' {
        add_number(status, out)?;
        return Ok(from + 1);
    }
    let braces = next == b'{';
    let start = from + braces as usize;
    let len = name_length(&raw[start..]);
    let name = &raw[start..start + len];
    if braces {
        if len == 0 || byte_at(raw, start + len) != b'}' {
            return Err(SyntaxError::BadVariable);
        }
    } else if len == 0 {
        out.push(b'$');
        return Ok(from);
    }
    add_value(variables.get(name), out)?;
    Ok(start + len + braces as usize)
}

fn add_value(value: &[u8], out: &mut Text<WORD_MAX>) -> Result<(), SyntaxError> {
    if value.len() > out.room() {
        return Err(SyntaxError::TooLong);
    }
    out.add(value);
    Ok(())
}

fn add_number(value: u32, out: &mut Text<WORD_MAX>) -> Result<(), SyntaxError> {
    let mut digits = Text::<20>::new();
    digits.number(value as u64);
    add_value(digits.bytes(), out)
}

/// Turns the stand-ins back into `*` and `?`.
pub fn plain_wildcards(word: &mut [u8]) {
    let mut i = 0;
    while i < word.len() {
        if word[i] == ANY_TEXT {
            word[i] = b'*';
        } else if word[i] == ANY_LETTER {
            word[i] = b'?';
        }
        i += 1;
    }
}
