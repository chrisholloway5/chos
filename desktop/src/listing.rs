//! What is in a folder, in the order people see it: folders first, then files.

use chos_shell::files::{ENTRIES, Error, Files, Id};

use crate::apps::ME;
use crate::state::NONE;

#[repr(C)]
pub struct Listing {
    pub folder: Id,
    /// 1 if this shows the Recycle Bin instead of `folder`.
    pub bin: u32,
    pub count: u32,
    rows: [Id; ENTRIES],
}

impl Listing {
    /// Looks at the folder again.
    pub fn refresh(&mut self, files: &Files) -> Result<(), Error> {
        self.count = 0;
        if self.bin == 0 && !files.is_there(self.folder) {
            return Err(Error::Gone);
        }
        self.add(files, true)?;
        self.add(files, false)
    }

    fn add(&mut self, files: &Files, folders: bool) -> Result<(), Error> {
        let mut at =
            if self.bin != 0 { files.first_in_bin(ME) } else { files.first(ME, self.folder)? };
        while at.exists() && (self.count as usize) < ENTRIES {
            if files.is_folder(at) == folders {
                self.rows[self.count as usize] = at;
                self.count += 1;
            }
            at = if self.bin != 0 { files.next_in_bin(ME, at) } else { files.next(at)? };
        }
        Ok(())
    }

    /// The thing in one row. After the last row there is [`Id::NONE`].
    pub fn row(&self, number: u32) -> Id {
        if number < self.count { self.rows[number as usize] } else { Id::NONE }
    }

    /// The row something is in, or [`NONE`].
    pub fn find(&self, id: Id) -> u32 {
        let mut i = 0;
        while i < self.count {
            if self.rows[i as usize] == id {
                return i;
            }
            i += 1;
        }
        NONE
    }
}
