//! Numbers that nobody outside can guess, made from secrets that came from outside.
//!
//! SipHash-2-4 by Aumasson and Bernstein turns a secret and a question into a number.
//! Without the secret, seeing many of these numbers says nothing about the next one.
//! RFC 9293 section 3.4.1 asks for this where TCP connections get their first number.

/// Four numbers nobody can guess, different at every start. The kernel supplies them.
/// After a start from a saved state, give new ones with [`crate::Network::renew`].
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Secrets(pub [u64; 4]);

/// What a number is for. The same question for two uses gives two unrelated numbers.
#[derive(Clone, Copy)]
#[repr(u32)]
pub(crate) enum Use {
    Sequence = 1,
    Port = 2,
    Row = 3,
    Lane = 4,
    Other = 5,
}

impl Secrets {
    pub(crate) fn number(&self, what: Use, words: &[u64; 5]) -> u64 {
        // The first secret makes IPv6 addresses, in `setup.rs`.
        sip([self.0[1] ^ self.0[2], self.0[3]], what as u64, words)
    }
}

fn round(v: &mut [u64; 4]) {
    let [mut a, mut b, mut c, mut d] = *v;
    a = a.wrapping_add(b);
    c = c.wrapping_add(d);
    b = b.rotate_left(13) ^ a;
    d = d.rotate_left(16) ^ c;
    a = a.rotate_left(32).wrapping_add(d);
    c = c.wrapping_add(b);
    b = b.rotate_left(17) ^ c;
    d = d.rotate_left(21) ^ a;
    *v = [a, b, c.rotate_left(32), d];
}

fn sip(secret: [u64; 2], first: u64, words: &[u64; 5]) -> u64 {
    let mut v = [
        secret[0] ^ 0x736f_6d65_7073_6575,
        secret[1] ^ 0x646f_7261_6e64_6f6d,
        secret[0] ^ 0x6c79_6765_6e65_7261,
        secret[1] ^ 0x7465_6462_7974_6573,
    ];
    let mut i = 0;
    while i < 7 {
        let word = match i {
            0 => first,
            6 => 48 << 56, // The length in bytes.
            _ => words[i - 1],
        };
        v[3] ^= word;
        round(&mut v);
        round(&mut v);
        v[0] ^= word;
        i += 1;
    }
    v[2] ^= 0xff;
    i = 0;
    while i < 4 {
        round(&mut v);
        i += 1;
    }
    v[0] ^ v[1] ^ v[2] ^ v[3]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(deprecated)]
    use std::hash::{Hasher, SipHasher};

    /// The standard library still has the same function, under an old name.
    #[test]
    #[allow(deprecated)]
    fn gives_the_same_answer_as_the_standard_library() {
        for seed in 0..1000u64 {
            let words = [1, 2, 3, 4, 5].map(|n| (seed + n).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut standard = SipHasher::new_with_keys(seed, !seed);
            standard.write(&seed.to_le_bytes());
            words.iter().for_each(|word| standard.write(&word.to_le_bytes()));
            assert_eq!(sip([seed, !seed], seed, &words), standard.finish());
        }
    }

    #[test]
    fn every_secret_and_every_use_counts() {
        let words = [1, 2, 3, 4, 5];
        let number = Secrets([1, 2, 3, 4]).number(Use::Port, &words);
        for other in [[1, 9, 3, 4], [1, 2, 9, 4], [1, 2, 3, 9]] {
            assert_ne!(Secrets(other).number(Use::Port, &words), number);
        }
        assert_ne!(Secrets([1, 2, 3, 4]).number(Use::Sequence, &words), number);
    }
}
