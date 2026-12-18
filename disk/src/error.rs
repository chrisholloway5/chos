//! What can go wrong. The first ones mean the same as in the shell's file tree.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Error {
    NotFound = 1,
    NotFolder,
    IsFolder,
    Exists,
    NotAllowed,
    BadName,
    NameTooLong,
    PathTooLong,
    /// There is no room, apart from what is kept back for cleaning up.
    DiskFull,
    NotEmpty,
    /// A folder cannot be put inside itself.
    IntoItself,
    /// It was deleted while something was still using it.
    Gone,
    NoDrive,
    NoNetwork,
    /// The folder it was deleted from is not there any more.
    OldFolderGone,
    /// Writing would leave a gap after the end of the file.
    BadOffset,
    BadMode,
    /// Not an error: something has to come from the drive or go to it first. Nothing has
    /// changed. Ask for exactly the same again after the next turns.
    Later,
    /// The drive gave back something else than what was written, and there is no good copy.
    Damaged,
    /// Snapshots cannot be changed, and neither can a drive that was opened for reading.
    ReadOnly,
    /// The drive failed while saving. Nothing more is written. What was promised is safe:
    /// open the drive again.
    Stopped,
    /// More than one call can take. Cut it up.
    TooBig,
    /// There is no chos file system here, or none that can be read.
    NoFileSystem,
    /// It was made by a newer version that this one does not understand.
    TooNew,
}

impl Error {
    pub fn text(self) -> &'static [u8] {
        match self {
            Error::NotFound => b"There is no such file or folder.",
            Error::NotFolder => b"This is a file, not a folder.",
            Error::IsFolder => b"This is a folder.",
            Error::Exists => b"Something with this name is already there.",
            Error::NotAllowed => b"You do not have permission.",
            Error::BadName => {
                b"A name cannot contain / \\ : * ? \" < > | or end with a dot or a space."
            }
            Error::NameTooLong => b"The name is too long. The limit is 255 bytes.",
            Error::PathTooLong => b"The path is too long, or too many folders deep.",
            Error::DiskFull => b"The drive is full. Delete something or empty the Recycle Bin.",
            Error::NotEmpty => b"The folder is not empty.",
            Error::IntoItself => b"A folder cannot be put inside itself.",
            Error::Gone => b"It has been deleted.",
            Error::NoDrive => b"There is no such drive. The only drive is C:.",
            Error::NoNetwork => b"Network folders are not supported yet.",
            Error::OldFolderGone => b"The folder it came from is gone.",
            Error::BadOffset => b"The position is after the end of the file.",
            Error::BadMode => b"This is not a valid permission.",
            Error::Later => b"Waiting for the drive.",
            Error::Damaged => b"This part of the drive is damaged, and there is no good copy.",
            Error::ReadOnly => b"This cannot be changed.",
            Error::Stopped => {
                b"The drive failed while saving. What was saved before is safe. Open it again."
            }
            Error::TooBig => b"This is too much at once.",
            Error::NoFileSystem => b"There is no chos file system on this drive.",
            Error::TooNew => b"A newer version of chos made this drive.",
        }
    }
}
