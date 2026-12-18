//! The two signatures on an OS image, combined as RFC 10073 describes for
//! `id-MLDSA65-Ed25519-SHA512`.
//!
//! ML-DSA-65 is built to resist quantum computers, but it is new. Ed25519 is
//! well tested, but a quantum computer could break it. Both must be right, so
//! an attacker has to break both.
//!
//! Neither algorithm signs the header directly. They sign [`bind`]'s answer,
//! which also names the pair and the purpose. So one half cannot be passed off
//! as an ordinary signature, and nothing signed for another purpose passes here.

use chos_abi::image::{CLASSIC_LEN, POST_QUANTUM_LEN, SIGNED_LEN, Signature};
use ml_dsa::MlDsa65;
use sha2::{Digest, Sha256, Sha512};

const POST_QUANTUM_KEY_LEN: usize = 1952;
const CLASSIC_KEY_LEN: usize = 32;
pub const PUBLIC_KEY_LEN: usize = POST_QUANTUM_KEY_LEN + CLASSIC_KEY_LEN;

/// Both public keys, ML-DSA-65 first, as RFC 10073 stores them.
pub type PublicKey = [u8; PUBLIC_KEY_LEN];

/// Says what our signatures are for. Anything else we ever sign needs its own.
pub const PURPOSE: &[u8] = b"chos OS image";

const PREFIX: &[u8; 32] = b"CompositeAlgorithmSignatures2025";
/// Given to ML-DSA as well, so that it only accepts signatures from this pair.
pub const LABEL: &[u8; 30] = b"COMPSIG-MLDSA65-Ed25519-SHA512";
const HASH_LEN: usize = 64;

/// What both algorithms sign: prefix, label, length of the purpose, the purpose,
/// and the hash of the message.
pub struct Bound {
    bytes: [u8; Self::MAX_LEN],
    len: usize,
}

impl Bound {
    const MAX_LEN: usize = PREFIX.len() + LABEL.len() + 1 + u8::MAX as usize + HASH_LEN;

    fn add(&mut self, part: &[u8]) {
        self.bytes[self.len..][..part.len()].copy_from_slice(part);
        self.len += part.len();
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// `None` if the purpose is longer than the 255 bytes that the RFC allows.
pub fn bind(purpose: &[u8], message: &[u8]) -> Option<Bound> {
    let purpose_len = u8::try_from(purpose.len()).ok()?;
    let mut bound = Bound { bytes: [0; Bound::MAX_LEN], len: 0 };
    bound.add(PREFIX);
    bound.add(LABEL);
    bound.add(&[purpose_len]);
    bound.add(purpose);
    bound.add(&Sha512::digest(message));
    Some(bound)
}

/// Which of the two signatures are right. The details are only for the message
/// on the screen: an image needs both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub post_quantum: bool,
    pub classic: bool,
}

pub fn check(key: &PublicKey, signed: &[u8; SIGNED_LEN], signature: &Signature) -> Verdict {
    check_for(PURPOSE, key, signed, signature)
}

fn check_for(purpose: &[u8], key: &PublicKey, message: &[u8], signature: &Signature) -> Verdict {
    let Some(bound) = bind(purpose, message) else {
        return Verdict { post_quantum: false, classic: false };
    };
    let (post_quantum_key, classic_key) = key.split_at(POST_QUANTUM_KEY_LEN);
    let (post_quantum, classic) = signature.split_at(POST_QUANTUM_LEN);
    Verdict {
        post_quantum: check_post_quantum(post_quantum_key, bound.bytes(), post_quantum).is_some(),
        classic: check_classic(classic_key, bound.bytes(), classic).is_some(),
    }
}

// These two are never merged into their caller, so that the large values in one
// are off the stack before the other starts. UEFI only promises 128 KiB of it.
#[inline(never)]
fn check_post_quantum(key: &[u8], message: &[u8], signature: &[u8]) -> Option<()> {
    let key = ml_dsa::VerifyingKey::<MlDsa65>::decode(key.try_into().ok()?);
    let signature = ml_dsa::Signature::<MlDsa65>::decode(signature.try_into().ok()?)?;
    key.verify_with_context(message, LABEL, &signature).then_some(())
}

#[inline(never)]
fn check_classic(key: &[u8], message: &[u8], signature: &[u8]) -> Option<()> {
    let key: &[u8; CLASSIC_KEY_LEN] = key.try_into().ok()?;
    let signature: &[u8; CLASSIC_LEN] = signature.try_into().ok()?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(key).ok()?;
    // Strict: also refuses weak keys that would accept many messages.
    key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(signature)).ok()
}

/// A key's name is the start of its SHA-256 hash, so nobody has to invent one.
pub fn key_name(key: &PublicKey) -> [u8; 16] {
    let mut name = [0; 16];
    name.copy_from_slice(&Sha256::digest(key)[..16]);
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A public key and two signatures published in appendix E of RFC 10073.
    /// They were made by its authors' own program, not by the code we use.
    const PUBLISHED: &[u8; PUBLIC_KEY_LEN + 2 * 3373] = include_bytes!("../tests/rfc10073.bin");
    const MESSAGE: &[u8] = b"The quick brown fox jumps over the lazy dog.";
    const PUBLISHED_PURPOSE: &[u8] =
        b"The lethargic, colorless dog sat beneath the energetic, stationary fox.";

    const BOTH: Verdict = Verdict { post_quantum: true, classic: true };
    const NEITHER: Verdict = Verdict { post_quantum: false, classic: false };

    fn published() -> (&'static PublicKey, [&'static Signature; 2]) {
        let (key, signatures) = PUBLISHED.split_first_chunk().unwrap();
        let (first, second) = signatures.split_first_chunk().unwrap();
        (key, [first, second.try_into().unwrap()])
    }

    #[test]
    fn accepts_the_examples_published_in_the_rfc() {
        let (key, [plain, with_purpose]) = published();
        assert_eq!(check_for(b"", key, MESSAGE, plain), BOTH);
        assert_eq!(check_for(PUBLISHED_PURPOSE, key, MESSAGE, with_purpose), BOTH);
    }

    #[test]
    fn a_signature_made_for_another_purpose_is_refused() {
        let (key, [plain, with_purpose]) = published();
        assert_eq!(check_for(PUBLISHED_PURPOSE, key, MESSAGE, plain), NEITHER);
        assert_eq!(check_for(b"", key, MESSAGE, with_purpose), NEITHER);
        assert_eq!(check_for(PURPOSE, key, MESSAGE, plain), NEITHER);
        assert_eq!(check_for(&[0; 256], key, MESSAGE, plain), NEITHER);
    }

    #[test]
    fn each_half_is_judged_by_itself() {
        let (key, [plain, with_purpose]) = published();
        let mut mixed = *plain;
        mixed[POST_QUANTUM_LEN..].copy_from_slice(&with_purpose[POST_QUANTUM_LEN..]);
        let only_post_quantum = Verdict { post_quantum: true, classic: false };
        assert_eq!(check_for(b"", key, MESSAGE, &mixed), only_post_quantum);
        let only_classic = Verdict { post_quantum: false, classic: true };
        assert_eq!(check_for(PUBLISHED_PURPOSE, key, MESSAGE, &mixed), only_classic);
    }

    /// With this key, one signature fits every message, unless the check is strict.
    #[test]
    fn a_weak_ed25519_key_is_refused() {
        let mut signature = [0; CLASSIC_LEN];
        signature[0] = 1;
        let key = &signature[..CLASSIC_KEY_LEN];
        let weak = ed25519_dalek::VerifyingKey::from_bytes(key.try_into().unwrap()).unwrap();
        assert!(weak.is_weak());
        assert_eq!(check_classic(key, MESSAGE, &signature), None);
    }

    /// The layout from section 2.2 of the RFC.
    #[test]
    fn what_gets_signed_never_changes_by_accident() {
        let bound = bind(b"abc", b"").unwrap();
        let (start, hash) = bound.bytes().split_at(32 + 30 + 1 + 3);
        assert_eq!(start, b"CompositeAlgorithmSignatures2025COMPSIG-MLDSA65-Ed25519-SHA512\x03abc");
        assert_eq!(hash, &Sha512::digest(b"")[..]);
        assert_eq!(bind(&[0; 255], b"").unwrap().bytes().len(), Bound::MAX_LEN);
        assert!(bind(&[0; 256], b"").is_none());
    }
}
