//! What programs hold: numbers for their connections, ports and look-ups.

use chos_firewall::Program;

/// Why something could not be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Error {
    /// No address that could reach the other side.
    NoNetwork = 1,
    TooMany = 2,
    PortTaken = 3,
    BadAddress = 4,
    BadName = 5,
    /// No such connection, or not this program's.
    NotYours = 6,
    Closed = 7,
    /// The firewall said no.
    Blocked = 8,
    /// Try again when the previous one is finished.
    Busy = 9,
    TooLong = 10,
}

impl Error {
    /// For showing to a person.
    pub const fn words(self) -> &'static str {
        match self {
            Error::NoNetwork => "There is no network that leads there",
            Error::TooMany => "Too many connections are open",
            Error::PortTaken => "Another program is already using this port",
            Error::BadAddress => "That is not the address of another computer",
            Error::BadName => "That is not a valid name",
            Error::NotYours => "This connection does not exist",
            Error::Closed => "The connection is closed",
            Error::Blocked => "The firewall blocks this connection",
            Error::Busy => "The previous one is not finished yet",
            Error::TooLong => "That is too long to send in one piece",
        }
    }
}

/// A connection, a port or a look-up. `turn` differs every time a place is used again,
/// so an old handle never reaches somebody else's connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Handle {
    pub(crate) index: u32,
    pub(crate) turn: u32,
}

impl Handle {
    /// As plain numbers, for programs that keep it in shared memory.
    pub const fn parts(self) -> [u32; 2] {
        [self.index, self.turn]
    }

    /// Any numbers are safe here. Wrong ones belong to nobody.
    pub const fn from_parts(parts: [u32; 2]) -> Handle {
        Handle { index: parts[0], turn: parts[1] }
    }
}

/// Who uses a place, and since when. All zero is a free place.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct User {
    pub program: Program,
    pub turn: u32,
    pub port: u16,
    /// It was opened to wait for visitors.
    pub listens: bool,
    /// The program will not look at it again.
    pub forgotten: bool,
    pub blocked: bool,
    /// The program has stopped, and the other side does not know it yet.
    pub ended: bool,
    /// When the program closed it, or zero. The other side may not know yet.
    pub closed_at: u64,
}

pub(crate) const NO_USER: User = User {
    program: Program::NONE,
    turn: 0,
    port: 0,
    listens: false,
    forgotten: false,
    blocked: false,
    ended: false,
    closed_at: 0,
};

impl User {
    pub fn is_free(&self) -> bool {
        self.program == Program::NONE
    }

    /// Takes the place and returns its handle.
    pub fn begin(&mut self, index: usize, program: Program, port: u16) -> Handle {
        let turn = self.turn.wrapping_add(1);
        *self = User { program, turn, port, ..NO_USER };
        Handle { index: index as u32, turn }
    }

    pub fn end(&mut self) {
        *self = User { turn: self.turn, ..NO_USER };
    }
}

pub(crate) fn free_place(users: &[User]) -> Result<usize, Error> {
    let mut i = 0;
    while i < users.len() {
        if users[i].is_free() {
            return Ok(i);
        }
        i += 1;
    }
    Err(Error::TooMany)
}

pub(crate) fn find(users: &[User], program: Program, handle: Handle) -> Result<usize, Error> {
    let index = handle.index as usize;
    if index < users.len() {
        let user = &users[index];
        if !user.is_free() && user.program == program && user.turn == handle.turn {
            return Ok(index);
        }
    }
    Err(Error::NotYours)
}
