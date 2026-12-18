//! The wrapper around an OS image, as stored on its drive partition.
//!
//! One 4096-byte header, then the contents. Numbers are little-endian.
//!
//! | Bytes | Field |
//! |---|---|
//! | 0 to 7 | [`MAGIC`] |
//! | 8 to 11 | [`IMAGE_VERSION`], the version of this layout |
//! | 12 to 15 | `ABI_VERSION`, the formats the OS inside was built for |
//! | 16 to 23 | length of the contents in bytes |
//! | 24 to 55 | SHA-256 of the contents |
//! | 56 to 63 | version of the OS, which only ever goes up |
//! | 64 to 79 | name of the key that signed it |
//! | 80 to 83 | [`SIGNATURE_LEN`] |
//! | 84 to 511 | zero |
//! | 512 to 3884 | the two signatures: ML-DSA-65, then Ed25519 |
//! | 3885 to 4095 | zero |
//!
//! The signatures cover bytes 0 to 511, and so also the contents, through their
//! hash. The rest can only be a signature or zeros. Nothing is left unchecked.
//!
//! This file only reads and writes the layout. Success here never means that an
//! image can be trusted: `loader/src/trust.rs` decides that.

use crate::ABI_VERSION;

pub const MAGIC: [u8; 8] = *b"chos-os\0";

/// Version 1 had no signatures. This is not `ABI_VERSION`, so that a new image
/// layout does not change the version of every other format.
pub const IMAGE_VERSION: u32 = 2;

/// One full block on every kind of drive.
pub const HEADER_LEN: usize = 4096;

/// The signatures cover this much of the header.
pub const SIGNED_LEN: usize = 512;

pub const POST_QUANTUM_LEN: usize = 3309;
pub const CLASSIC_LEN: usize = 64;
pub const SIGNATURE_LEN: usize = POST_QUANTUM_LEN + CLASSIC_LEN;

const SIGNATURE_END: usize = SIGNED_LEN + SIGNATURE_LEN;

/// The bytes of both signatures, ML-DSA-65 first.
pub type Signature = [u8; SIGNATURE_LEN];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Length of the contents in bytes, without this header.
    pub length: u64,
    pub sha256: [u8; 32],
    pub os_version: u64,
    /// Says which key to try. It proves nothing: anyone can write any name here.
    pub key_name: [u8; 16],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderError {
    /// The magic bytes are wrong.
    NotAnImage,
    /// A different version of this layout.
    WrongVersion(u32),
    /// The OS inside was made for a different version of the shared formats.
    WrongAbi(u32),
    /// Something is stored where this version keeps zeros.
    NotZero,
    /// Empty, or longer than the space it is stored in.
    BadLength(u64),
    /// There is no signature at all.
    NotSigned,
    /// The header says that its signatures have an impossible length.
    BadSignatureLength(u32),
    /// Something is stored after the signatures.
    SignatureTooLong,
}

impl Header {
    /// The part that gets signed, with the place for the signatures still empty.
    pub fn to_bytes(&self) -> [u8; HEADER_LEN] {
        let mut bytes = [0; HEADER_LEN];
        bytes[..8].copy_from_slice(&MAGIC);
        bytes[8..12].copy_from_slice(&IMAGE_VERSION.to_le_bytes());
        bytes[12..16].copy_from_slice(&ABI_VERSION.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.length.to_le_bytes());
        bytes[24..56].copy_from_slice(&self.sha256);
        bytes[56..64].copy_from_slice(&self.os_version.to_le_bytes());
        bytes[64..80].copy_from_slice(&self.key_name);
        bytes[80..84].copy_from_slice(&(SIGNATURE_LEN as u32).to_le_bytes());
        bytes
    }

    /// Checks untrusted bytes. `room` is the size in bytes of the partition that
    /// holds the header and the contents. Always does the same small amount of
    /// work, whatever the bytes say.
    ///
    /// Success does not mean the image is good: the signatures and the hash of
    /// the contents still have to be checked.
    pub fn parse(bytes: &[u8; HEADER_LEN], room: u64) -> Result<Self, HeaderError> {
        if bytes[..8] != MAGIC {
            return Err(HeaderError::NotAnImage);
        }
        let version = u32::from_le_bytes(part(bytes, 8));
        if version != IMAGE_VERSION {
            return Err(HeaderError::WrongVersion(version));
        }
        let abi = u32::from_le_bytes(part(bytes, 12));
        if abi != ABI_VERSION {
            return Err(HeaderError::WrongAbi(abi));
        }
        if !all_zero(&bytes[84..SIGNED_LEN]) {
            return Err(HeaderError::NotZero);
        }
        let length = u64::from_le_bytes(part(bytes, 16));
        if length == 0 || length > room.saturating_sub(HEADER_LEN as u64) {
            return Err(HeaderError::BadLength(length));
        }
        if all_zero(&bytes[SIGNED_LEN..]) {
            return Err(HeaderError::NotSigned);
        }
        let signature_len = u32::from_le_bytes(part(bytes, 80));
        if signature_len != SIGNATURE_LEN as u32 {
            return Err(HeaderError::BadSignatureLength(signature_len));
        }
        if !all_zero(&bytes[SIGNATURE_END..]) {
            return Err(HeaderError::SignatureTooLong);
        }
        Ok(Header {
            length,
            sha256: part(bytes, 24),
            os_version: u64::from_le_bytes(part(bytes, 56)),
            key_name: part(bytes, 64),
        })
    }
}

/// The bytes that the signatures cover.
pub fn signed_part(bytes: &[u8; HEADER_LEN]) -> [u8; SIGNED_LEN] {
    part(bytes, 0)
}

pub fn signature(bytes: &[u8; HEADER_LEN]) -> Signature {
    part(bytes, SIGNED_LEN)
}

pub fn set_signature(bytes: &mut [u8; HEADER_LEN], signature: &Signature) {
    bytes[SIGNED_LEN..SIGNATURE_END].copy_from_slice(signature);
}

/// Copies `N` bytes, starting at `at`. Every caller uses fixed positions.
fn part<const N: usize>(bytes: &[u8; HEADER_LEN], at: usize) -> [u8; N] {
    let mut part = [0; N];
    part.copy_from_slice(&bytes[at..at + N]);
    part
}

fn all_zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&byte| byte == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: Header =
        Header { length: 1000, sha256: [0xab; 32], os_version: 7, key_name: [0xcd; 16] };
    const ROOM: u64 = 1 << 20;

    fn signed(header: &Header) -> [u8; HEADER_LEN] {
        let mut bytes = header.to_bytes();
        set_signature(&mut bytes, &[0xef; SIGNATURE_LEN]);
        bytes
    }

    #[test]
    fn survives_a_round_trip() {
        assert_eq!(Header::parse(&signed(&GOOD), ROOM), Ok(GOOD));
        assert_eq!(signature(&signed(&GOOD)), [0xef; SIGNATURE_LEN]);
        assert_eq!(signed_part(&signed(&GOOD)), GOOD.to_bytes()[..SIGNED_LEN]);
    }

    #[test]
    fn layout_never_moves_by_accident() {
        let bytes = signed(&GOOD);
        assert_eq!(&bytes[..16], b"chos-os\0\x02\0\0\0\x03\0\0\0");
        assert_eq!(&bytes[16..24], &[0xe8, 3, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&bytes[24..56], &[0xab; 32]);
        assert_eq!(&bytes[56..64], &[7, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&bytes[64..80], &[0xcd; 16]);
        assert_eq!(&bytes[80..84], &[0x2d, 0x0d, 0, 0]);
        assert!(all_zero(&bytes[84..512]));
        assert!(bytes[512..3885].iter().all(|&byte| byte == 0xef));
        assert!(all_zero(&bytes[3885..]));
    }

    /// No bit is ignored: each one is refused here, changes what we read, or
    /// changes a signature. The signature check then catches the last two.
    #[test]
    fn every_single_bit_matters() {
        let good = signed(&GOOD);
        for bit in 0..HEADER_LEN * 8 {
            let mut bytes = good;
            bytes[bit / 8] ^= 1 << (bit % 8);
            let same = Header::parse(&bytes, ROOM) == Ok(GOOD);
            assert_eq!(same, signature(&bytes) != signature(&good), "bit {bit}");
        }
    }

    #[test]
    fn length_must_fit_the_partition() {
        let parse = |length, room| Header::parse(&signed(&Header { length, ..GOOD }), room);
        let full = ROOM - HEADER_LEN as u64;
        assert!(parse(full, ROOM).is_ok());
        for length in [0, full + 1, ROOM, u64::MAX - 4095, u64::MAX] {
            assert_eq!(parse(length, ROOM), Err(HeaderError::BadLength(length)));
        }
        for room in [0, 1, 4095, 4096] {
            assert_eq!(parse(1, room), Err(HeaderError::BadLength(1)));
        }
    }

    #[test]
    fn each_kind_of_damage_has_its_own_name() {
        let damage = |at: usize| {
            let mut bytes = signed(&GOOD);
            bytes[at] ^= 0x80;
            Header::parse(&bytes, ROOM).unwrap_err()
        };
        assert_eq!(damage(0), HeaderError::NotAnImage);
        assert_eq!(damage(8), HeaderError::WrongVersion(IMAGE_VERSION ^ 0x80));
        assert_eq!(damage(12), HeaderError::WrongAbi(ABI_VERSION ^ 0x80));
        assert_eq!(damage(80), HeaderError::BadSignatureLength(SIGNATURE_LEN as u32 ^ 0x80));
        for at in [84, 511] {
            assert_eq!(damage(at), HeaderError::NotZero);
        }
        for at in [3885, 4095] {
            assert_eq!(damage(at), HeaderError::SignatureTooLong);
        }
        assert_eq!(Header::parse(&GOOD.to_bytes(), ROOM), Err(HeaderError::NotSigned));
    }
}
