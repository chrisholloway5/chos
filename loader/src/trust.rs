//! Decides whether an OS image may be started. `chos-pack check` uses this too.

use crate::signature::{self, PublicKey, Verdict};
use crate::stop::Stop;
use chos_abi::image::{self, HEADER_LEN, Header};

/// Enough to replace a key: the old one, the new one, and two spare.
pub const MAX_KEYS: usize = 4;

#[derive(Clone, Copy)]
pub struct Trusted<'a> {
    /// Any one of these may sign. Only the first [`MAX_KEYS`] are looked at.
    pub keys: &'a [PublicKey],
    /// Older versions are refused, even with good signatures. Raise it when an
    /// old version turns out to have a hole.
    pub lowest_version: u64,
}

impl Trusted<'_> {
    /// Checks everything except the contents, which must still match the hash in
    /// the answer. `room` is the size in bytes of the partition.
    pub fn check(&self, bytes: &[u8; HEADER_LEN], room: u64) -> Result<Header, Stop> {
        let header = Header::parse(bytes, room)?;
        let mut keys = self.keys.iter().take(MAX_KEYS);
        let key = keys.find(|key| signature::key_name(key) == header.key_name);
        let key = key.ok_or(Stop::UnknownKey(header.key_name))?;
        match signature::check(key, &image::signed_part(bytes), &image::signature(bytes)) {
            Verdict { post_quantum: true, classic: true } => {}
            Verdict { post_quantum: false, classic: true } => return Err(Stop::BadPostQuantum),
            Verdict { post_quantum: true, classic: false } => return Err(Stop::BadClassic),
            Verdict { post_quantum: false, classic: false } => return Err(Stop::BadSignatures),
        }
        // Only now is the version known to be the one that was signed.
        if header.os_version < self.lowest_version {
            return Err(Stop::TooOld { version: header.os_version, lowest: self.lowest_version });
        }
        Ok(header)
    }
}
