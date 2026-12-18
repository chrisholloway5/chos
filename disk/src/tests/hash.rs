//! Our own BLAKE3 against the published test vectors.

use crate::block::Block;
use crate::hash::{join, part, sum};

/// The input of the vectors: 0 to 250, again and again.
fn pattern() -> Block {
    let mut block = Block::empty();
    for (i, byte) in block.bytes_mut().iter_mut().enumerate() {
        *byte = (i % 251) as u8;
    }
    block
}

#[test]
fn it_is_blake3() {
    // From BLAKE3's test_vectors.json, for an input of 4096 bytes.
    let expected = "015094013f57a5277b59d8475c050104";
    let mut text = String::new();
    for word in sum(&pattern()) {
        for byte in word.to_le_bytes() {
            text += &format!("{byte:02x}");
        }
    }
    assert_eq!(text, expected);
}

#[test]
fn parts_and_the_whole_agree() {
    let block = pattern();
    let parts = [part(&block, 0), part(&block, 1), part(&block, 2), part(&block, 3)];
    assert_eq!(join(&parts), sum(&block));
}

#[test]
fn every_bit_counts() {
    let good = sum(&pattern());
    for bit in (0..32768).step_by(7) {
        let mut block = pattern();
        block.words[bit / 32] ^= 1 << (bit % 32);
        assert_ne!(sum(&block), good, "bit {bit}");
    }
}
