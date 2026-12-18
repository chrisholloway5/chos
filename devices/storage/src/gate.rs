//! The safety gate: decides whether a write may happen at all.
//!
//! Both drivers build a write command from a [`Permit`], and only this file can
//! make one. The command takes its block numbers from the permit, so a write that
//! was not checked cannot be expressed. The check runs when the command is handed
//! to the drive, not only when the caller asks, so locking also stops writes that
//! are still waiting.

use crate::hardware::{Error, Identity, same, trim};

pub struct Gate {
    first: u64,
    /// Zero means locked.
    blocks: u64,
}

/// Leave to write these blocks. It can be neither copied nor made elsewhere.
pub struct Permit {
    first: u64,
    blocks: u32,
}

impl Permit {
    pub fn first(&self) -> u64 {
        self.first
    }

    pub fn blocks(&self) -> u32 {
        self.blocks
    }
}

impl Gate {
    pub const fn locked() -> Self {
        Gate { first: 0, blocks: 0 }
    }

    pub fn lock(&mut self) {
        *self = Gate::locked();
    }

    /// A refused request leaves the gate locked, even if it was open before.
    pub fn unlock(
        &mut self,
        drive: &Identity,
        serial: &[u8],
        first: u64,
        blocks: u64,
    ) -> Result<(), Error> {
        self.lock();
        let named = trim(serial);
        if named.is_empty() || !same(named, trim(&drive.serial)) {
            return Err(Error::WrongSerial);
        }
        // A serial number does not say which part of a divided drive is meant.
        if drive.divided {
            return Err(Error::Unsupported);
        }
        if !inside(first, blocks, 0, drive.blocks) {
            return Err(Error::BadRange);
        }
        *self = Gate { first, blocks };
        Ok(())
    }

    pub fn permit(&self, first: u64, blocks: u32) -> Result<Permit, Error> {
        if inside(first, blocks as u64, self.first, self.blocks) {
            Ok(Permit { first, blocks })
        } else {
            Err(Error::ReadOnly)
        }
    }
}

/// Whether some blocks, at least one, all lie inside a range. Written without
/// additions, so that no number can overflow it.
pub fn inside(first: u64, blocks: u64, range_first: u64, range_blocks: u64) -> bool {
    blocks > 0
        && blocks <= range_blocks
        && first >= range_first
        && first - range_first <= range_blocks - blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive() -> Identity {
        let mut drive = Identity::unknown();
        drive.serial = *b"  CHOS-1            ";
        drive.blocks = 1000;
        drive
    }

    #[test]
    fn starts_locked() {
        let gate = Gate::locked();
        for (first, blocks) in [(0, 0), (0, 1), (5, 1), (u64::MAX, 1), (0, u32::MAX)] {
            assert_eq!(gate.permit(first, blocks).err(), Some(Error::ReadOnly));
        }
    }

    #[test]
    fn opens_only_for_the_exact_serial_number() {
        let mut gate = Gate::locked();
        for wrong in [&b""[..], b" ", b"CHOS-", b"CHOS-11", b"chos-1", b"CHOS-1\x01", b"CHOS -1"] {
            assert_eq!(gate.unlock(&drive(), wrong, 0, 10), Err(Error::WrongSerial));
            assert!(gate.permit(0, 1).is_err());
        }
        assert_eq!(gate.unlock(&drive(), b"CHOS-1", 0, 10), Ok(()));
        assert_eq!(gate.unlock(&drive(), b" CHOS-1 ", 0, 10), Ok(()));
        // A drive with no serial number can never be named.
        let mut nameless = drive();
        for blank in [b' ', 0] {
            nameless.serial = [blank; 20];
            for name in [&b""[..], b"  ", &[0; 20]] {
                assert_eq!(gate.unlock(&nameless, name, 0, 10), Err(Error::WrongSerial));
            }
        }
    }

    #[test]
    fn a_refused_unlock_closes_an_open_gate() {
        let mut gate = Gate::locked();
        let mut divided = drive();
        divided.divided = true;
        for (drive, serial, first, blocks, why) in [
            (drive(), &b"OTHER"[..], 0, 10, Error::WrongSerial),
            (divided, b"CHOS-1", 0, 10, Error::Unsupported),
            (drive(), b"CHOS-1", 0, 0, Error::BadRange),
            (drive(), b"CHOS-1", 0, 1001, Error::BadRange),
            (drive(), b"CHOS-1", 1000, 1, Error::BadRange),
            (drive(), b"CHOS-1", 999, 2, Error::BadRange),
            (drive(), b"CHOS-1", u64::MAX, 2, Error::BadRange),
            (drive(), b"CHOS-1", 2, u64::MAX, Error::BadRange),
        ] {
            gate.unlock(&self::drive(), b"CHOS-1", 0, 1000).unwrap();
            assert!(gate.permit(0, 1).is_ok());
            assert_eq!(gate.unlock(&drive, serial, first, blocks), Err(why));
            assert!(gate.permit(0, 1).is_err());
        }
    }

    /// Compares every small case with the plainest possible definition.
    #[test]
    fn permits_exactly_the_blocks_inside_the_range() {
        let mut gate = Gate::locked();
        let mut small = drive();
        small.blocks = 12;
        for range_first in 0..14 {
            for range_blocks in 0..14 {
                let opened = gate.unlock(&small, b"CHOS-1", range_first, range_blocks).is_ok();
                assert_eq!(opened, range_blocks > 0 && range_first + range_blocks <= 12);
                let open = range_first..range_first + range_blocks;
                for first in 0..15 {
                    for blocks in 0..15 {
                        let all = opened && blocks > 0;
                        let all = all && (first..first + blocks as u64).all(|b| open.contains(&b));
                        let permit = gate.permit(first, blocks);
                        assert_eq!(permit.is_ok(), all);
                        if let Ok(permit) = permit {
                            assert_eq!((permit.first(), permit.blocks()), (first, blocks));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn huge_numbers_do_not_wrap_round() {
        let mut gate = Gate::locked();
        let mut huge = drive();
        huge.blocks = u64::MAX;
        gate.unlock(&huge, b"CHOS-1", u64::MAX - 8, 8).unwrap();
        assert!(gate.permit(u64::MAX - 8, 8).is_ok());
        for (first, blocks) in [(u64::MAX, 1), (u64::MAX - 1, 2), (u64::MAX - 8, 9), (0, 1)] {
            assert!(gate.permit(first, blocks).is_err());
        }
    }
}
