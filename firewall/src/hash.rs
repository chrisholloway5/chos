//! SipHash-1-3, the hash Rust and Linux use for tables that strangers can fill.
//!
//! Without the secret, nobody outside can choose addresses and ports that all
//! land in the same part of the table.

struct Sip {
    v: [u64; 4],
}

impl Sip {
    fn round(&mut self) {
        let [mut a, mut b, mut c, mut d] = self.v;
        a = a.wrapping_add(b);
        c = c.wrapping_add(d);
        b = b.rotate_left(13) ^ a;
        d = d.rotate_left(16) ^ c;
        a = a.rotate_left(32).wrapping_add(d);
        c = c.wrapping_add(b);
        b = b.rotate_left(17) ^ c;
        d = d.rotate_left(21) ^ a;
        self.v = [a, b, c.rotate_left(32), d];
    }

    fn word(&mut self, word: u64) {
        self.v[3] ^= word;
        self.round();
        self.v[0] ^= word;
    }
}

pub fn hash(secret: [u64; 2], words: &[u64; 5]) -> u64 {
    let [k0, k1] = secret;
    let mut sip = Sip {
        v: [
            k0 ^ 0x736f_6d65_7073_6575,
            k1 ^ 0x646f_7261_6e64_6f6d,
            k0 ^ 0x6c79_6765_6e65_7261,
            k1 ^ 0x7465_6462_7974_6573,
        ],
    };
    for &word in words {
        sip.word(word);
    }
    sip.word((words.len() as u64 * 8) << 56);
    sip.v[2] ^= 0xff;
    sip.round();
    sip.round();
    sip.round();
    sip.v[0] ^ sip.v[1] ^ sip.v[2] ^ sip.v[3]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{DefaultHasher, Hasher};

    /// Rust's own hasher is SipHash-1-3 with a secret of zero.
    #[test]
    fn gives_the_same_answer_as_the_standard_library() {
        for seed in 0..1000u64 {
            let words = [1, 2, 3, 4, 5].map(|n| (seed + n).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut standard = DefaultHasher::new();
            words.iter().for_each(|w| standard.write(&w.to_le_bytes()));
            assert_eq!(hash([0, 0], &words), standard.finish());
            assert_ne!(hash([0, 0], &words), hash([1, 0], &words));
            assert_ne!(hash([0, 0], &words), hash([0, 1], &words));
        }
    }
}
