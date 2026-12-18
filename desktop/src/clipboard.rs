//! The clipboard that every app shares. It holds text, or a list of files.

use chos_shell::files::{ENTRIES, Id, TEXT_MAX};

/// As much text as an editor can hold.
pub const TEXT: usize = TEXT_MAX;

pub const NOTHING: u32 = 0;
pub const HAS_TEXT: u32 = 1;
/// Files to be copied when they are pasted.
pub const COPIED_FILES: u32 = 2;
/// Files to be moved when they are pasted.
pub const CUT_FILES: u32 = 3;

#[repr(C)]
pub struct Clipboard {
    holds: u32,
    len: u32,
    count: u32,
    files: [Id; ENTRIES],
    text: [u8; TEXT],
}

impl Clipboard {
    pub fn holds(&self) -> u32 {
        self.holds
    }

    /// The text, or nothing if it holds something else.
    pub fn text(&self) -> &[u8] {
        let len = if self.holds == HAS_TEXT { self.len as usize } else { 0 };
        &self.text[..len]
    }

    /// Gets ready for new text. Write it in the buffer, then call [`Clipboard::keep`].
    pub fn buffer(&mut self) -> &mut [u8] {
        self.holds = NOTHING;
        &mut self.text
    }

    /// Keeps the first `len` bytes of the buffer. Keeping none leaves it empty.
    pub fn keep(&mut self, len: usize) {
        self.len = len as u32;
        self.holds = if len > 0 { HAS_TEXT } else { NOTHING };
    }

    pub fn set(&mut self, text: &[u8]) {
        let len = chos_shell::text::copy(self.buffer(), text);
        self.keep(len);
    }

    pub fn clear(&mut self) {
        self.holds = NOTHING;
    }

    /// Clears it and wipes the text as well, so that nothing of it stays in memory.
    pub fn forget(&mut self) {
        let mut i = 0;
        while i < self.len as usize && i < TEXT {
            self.text[i] = 0;
            i += 1;
        }
        self.len = 0;
        self.holds = NOTHING;
    }

    /// Starts a list of files: `holds` is [`COPIED_FILES`] or [`CUT_FILES`].
    pub fn start_files(&mut self, holds: u32) {
        self.holds = holds;
        self.count = 0;
    }

    pub fn add_file(&mut self, id: Id) {
        if (self.count as usize) < ENTRIES {
            self.files[self.count as usize] = id;
            self.count += 1;
        }
    }

    pub fn file_count(&self) -> u32 {
        if self.holds == COPIED_FILES || self.holds == CUT_FILES { self.count } else { 0 }
    }

    pub fn file(&self, number: u32) -> Id {
        self.files[number as usize]
    }

    /// True if this file was cut and is waiting to be pasted.
    pub fn is_cut(&self, id: Id) -> bool {
        let mut i = 0;
        while self.holds == CUT_FILES && i < self.count {
            if self.file(i) == id {
                return true;
            }
            i += 1;
        }
        false
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let ok = self.holds <= CUT_FILES
            && self.len as usize <= TEXT
            && self.count as usize <= ENTRIES
            && (self.holds != HAS_TEXT || self.len > 0);
        if ok { Ok(()) } else { Err("the clipboard is damaged") }
    }
}
