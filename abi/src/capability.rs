//! Capabilities: the only way a program can reach anything.
//!
//! The kernel keeps a table of [`Capability`] records for each program. The
//! program only ever sees a [`Handle`], which names a row in its own table.
//! Making up a handle therefore gains nothing: the kernel looks it up in the
//! caller's own table and checks the generation number.
//!
//! These follow the rules of CHERI in software: a capability has bounds, it can
//! only ever be weakened, and it can be cancelled.

use crate::call::Status;

/// What a program holds: a row in its own table, plus the generation that row
/// had when the handle was issued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    pub index: u32,
    pub generation: u32,
}

impl Handle {
    /// Never valid, because live rows start at generation 1.
    pub const NONE: Handle = Handle { index: 0, generation: 0 };

    pub const fn to_u64(self) -> u64 {
        ((self.generation as u64) << 32) | self.index as u64
    }

    pub const fn from_u64(raw: u64) -> Self {
        Handle { index: raw as u32, generation: (raw >> 32) as u32 }
    }
}

/// A set of permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Rights(u32);

impl Rights {
    pub const NONE: Rights = Rights(0);
    pub const READ: Rights = Rights(1 << 0);
    pub const WRITE: Rights = Rights(1 << 1);
    /// May run code from this memory.
    pub const RUN: Rights = Rights(1 << 2);
    /// May pass the capability to another program.
    pub const SHARE: Rights = Rights(1 << 3);
    /// May cancel the capability and its copies.
    pub const REVOKE: Rights = Rights(1 << 4);

    const KNOWN: u32 = 0b1_1111;

    pub const fn or(self, other: Rights) -> Rights {
        Rights(self.0 | other.0)
    }

    /// True if `self` includes every permission in `wanted`.
    pub const fn includes(self, wanted: Rights) -> bool {
        self.0 & wanted.0 == wanted.0
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Refuses bits that have no meaning yet, so they can be given one later.
    pub const fn from_bits(bits: u32) -> Option<Rights> {
        if bits & !Self::KNOWN == 0 { Some(Rights(bits)) } else { None }
    }
}

/// Which start of which machine issued a capability.
///
/// On one machine `machine` is 0. Both fields exist from the start so that a
/// cluster does not need a new format, and so that a restart makes every older
/// capability stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Issuer {
    pub machine: u32,
    pub boot: u32,
}

/// One row of a program's table. Only the kernel can see this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Capability {
    pub issuer: Issuer,
    /// The thing this refers to.
    pub object: u64,
    /// First byte that may be touched, counted from the start of the object.
    pub start: u64,
    /// How many bytes may be touched.
    pub length: u64,
    /// Must match the handle. Belongs to the row, not to the thing referred to.
    /// Raised with [`next_generation`] every time the row is cancelled. Zero means
    /// this capability is not in a table, so no handle can reach it.
    pub generation: u32,
    pub rights: Rights,
}

/// The generation a row gets when it is cancelled. `None` means the numbers have
/// run out: the row must not be used again until a restart, because starting
/// over would bring old handles back to life.
pub const fn next_generation(generation: u32) -> Option<u32> {
    generation.checked_add(1)
}

impl Capability {
    /// Checks that `handle` is current and was issued since the last restart.
    pub const fn check_current(&self, handle: Handle, now: Issuer) -> Result<(), Status> {
        if handle.generation == 0 {
            return Err(Status::BadHandle);
        }
        if self.issuer.machine != now.machine || self.issuer.boot != now.boot {
            return Err(Status::StaleHandle);
        }
        if handle.generation > self.generation {
            return Err(Status::BadHandle); // This row has never got that far.
        }
        if handle.generation < self.generation {
            return Err(Status::StaleHandle);
        }
        Ok(())
    }

    /// Checks one access. `offset` counts from the start of this capability.
    /// Returns the position inside the object.
    pub const fn check_access(
        &self,
        offset: u64,
        length: u64,
        wanted: Rights,
    ) -> Result<u64, Status> {
        if !self.rights.includes(wanted) {
            return Err(Status::NotAllowed);
        }
        // Written as subtractions so that huge values cannot wrap round.
        if offset > self.length || length > self.length - offset {
            return Err(Status::OutOfRange);
        }
        match self.start.checked_add(offset) {
            Some(position) => Ok(position),
            None => Err(Status::OutOfRange),
        }
    }

    /// Makes a weaker copy. There is no way to make a stronger one.
    ///
    /// The copy has generation 0, so it cannot be used until the table gives it a
    /// row and that row's generation.
    pub const fn narrow(
        &self,
        offset: u64,
        length: u64,
        rights: Rights,
    ) -> Result<Capability, Status> {
        match self.check_access(offset, length, rights) {
            Ok(start) => Ok(Capability { start, length, rights, generation: 0, ..*self }),
            Err(status) => Err(status),
        }
    }
}

const _: () = assert!(size_of::<Capability>() == 40);

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Issuer = Issuer { machine: 0, boot: 7 };
    const RW: Rights = Rights::READ.or(Rights::WRITE);

    fn cap() -> Capability {
        Capability { issuer: NOW, object: 5, start: 4096, length: 8192, generation: 3, rights: RW }
    }

    #[test]
    fn made_up_old_and_pre_restart_handles_are_refused() {
        let ok = Handle { index: 0, generation: 3 };
        assert_eq!(cap().check_current(ok, NOW), Ok(()));
        assert_eq!(Handle::from_u64(ok.to_u64()), ok);
        assert_eq!(cap().check_current(Handle::NONE, NOW), Err(Status::BadHandle));
        let old = Handle { index: 0, generation: 2 };
        assert_eq!(cap().check_current(old, NOW), Err(Status::StaleHandle));
        let restarted = Issuer { machine: 0, boot: 8 };
        assert_eq!(cap().check_current(ok, restarted), Err(Status::StaleHandle));
        let elsewhere = Issuer { machine: 1, boot: 7 };
        assert_eq!(cap().check_current(ok, elsewhere), Err(Status::StaleHandle));
    }

    #[test]
    fn an_empty_row_never_matches() {
        let empty = Capability { generation: 0, ..cap() };
        assert_eq!(empty.check_current(Handle::NONE, NOW), Err(Status::BadHandle));
        let guess = Handle { index: 0, generation: 1 };
        assert_eq!(empty.check_current(guess, NOW), Err(Status::BadHandle));
    }

    #[test]
    fn a_handle_from_the_future_is_made_up_not_old() {
        let guess = Handle { index: 0, generation: 4 };
        assert_eq!(cap().check_current(guess, NOW), Err(Status::BadHandle));
    }

    #[test]
    fn a_copy_does_not_bring_a_cancelled_handle_back() {
        // A copy of a generation 3 capability goes into another row, whose own
        // generation 3 handle has been cancelled.
        let cancelled = Handle { index: 9, generation: 3 };
        let copy = cap().narrow(0, 10, Rights::READ).unwrap();
        assert!(copy.check_current(cancelled, NOW).is_err());
        let row = Capability { generation: next_generation(3).unwrap(), ..copy };
        assert_eq!(row.check_current(cancelled, NOW), Err(Status::StaleHandle));
        assert_eq!(row.check_current(Handle { index: 9, generation: 4 }, NOW), Ok(()));
    }

    #[test]
    fn generations_run_out_instead_of_starting_over() {
        assert_eq!(next_generation(1), Some(2));
        assert_eq!(next_generation(u32::MAX), None);
    }

    #[test]
    fn access_stops_at_the_last_byte() {
        assert_eq!(cap().check_access(0, 8192, RW), Ok(4096));
        assert_eq!(cap().check_access(8191, 1, RW), Ok(4096 + 8191));
        assert_eq!(cap().check_access(8192, 0, RW), Ok(4096 + 8192));
        assert_eq!(cap().check_access(8192, 1, RW), Err(Status::OutOfRange));
        assert_eq!(cap().check_access(1, 8192, RW), Err(Status::OutOfRange));
        assert_eq!(cap().check_access(u64::MAX, 2, RW), Err(Status::OutOfRange));
        assert_eq!(cap().check_access(1, u64::MAX, RW), Err(Status::OutOfRange));
        assert_eq!(cap().check_access(0, 1, Rights::RUN), Err(Status::NotAllowed));
    }

    #[test]
    fn copies_can_only_get_weaker() {
        let small = cap().narrow(100, 50, Rights::READ).unwrap();
        assert_eq!((small.start, small.length, small.rights), (4196, 50, Rights::READ));
        assert_eq!(small.narrow(0, 51, Rights::READ), Err(Status::OutOfRange));
        assert_eq!(small.narrow(0, 10, RW), Err(Status::NotAllowed));
        assert_eq!(cap().narrow(0, 1, Rights::SHARE), Err(Status::NotAllowed));
    }

    #[test]
    fn unknown_permission_bits_are_refused() {
        assert_eq!(Rights::from_bits(RW.bits()), Some(RW));
        assert_eq!(Rights::from_bits(1 << 5), None);
    }
}
