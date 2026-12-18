//! Everything in `bulk.rs` against the simplest way to do the same, for every length and
//! every way the bytes can lie between addresses that are a multiple of eight.

use super::Random;
use crate::bulk::*;

/// Bytes at the edges of what is told apart, and a few others.
const EDGES: &[u8] = b"\0\t\n\x0b\r\x1f !/059:@AZ[^_`az{~\x7f\x80\x8a\xa0\xc3\xff";

fn bytes(random: &mut Random, len: usize) -> Vec<u8> {
    (0..len).map(|_| EDGES[random.below(EDGES.len())]).collect()
}

#[test]
fn copies_are_the_same_at_every_address() {
    let mut random = Random(1);
    for len in (0..100).chain([255, 256, 257, 1000]) {
        for from in 0..9 {
            for to in 0..9 {
                let source = bytes(&mut random, from + len + 9);
                let mut place = bytes(&mut random, to + len + 9);
                let mut expected = place.clone();
                expected[to..to + len].copy_from_slice(&source[from..from + len]);
                assert_eq!(copy(&mut place[to..to + len], &source[from..]), len);
                assert!(place == expected, "{len} bytes from {from} to {to}");
                assert_eq!(copy(&mut place[to..], &source[from..from + len]), len);
                assert!(place == expected, "{len} bytes from {from} to {to}");
            }
        }
    }
}

#[test]
fn moving_inside_the_same_bytes_may_overlap() {
    let mut random = Random(2);
    for len in (0..80).chain([256, 300]) {
        for from in 0..41 {
            for to in 0..41 {
                let mut place = bytes(&mut random, len + 41);
                let mut expected = place.clone();
                expected.copy_within(from..from + len, to);
                shift(&mut place, from, to, len);
                assert!(place == expected, "{len} bytes from {from} to {to}");
            }
        }
    }
}

#[test]
#[should_panic]
fn moving_past_the_end_is_refused() {
    shift(&mut [0; 40], 0, 8, 33);
}

#[test]
fn every_byte_is_judged_right_in_every_place() {
    type Judge = (fn(u64) -> u64, fn(u8) -> bool);
    let judges: [Judge; 4] = [
        (plain, |c| (0x20..=0x7f).contains(&c)),
        (blank, |c| b" \t\n\r".contains(&c)),
        (in_words, |c| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80),
        (|w| is(w, b'\n'), |c| c == b'\n'),
    ];
    let mut random = Random(3);
    for (fast, simple) in judges {
        for byte in 0..=255u8 {
            for at in 0..8 {
                // The others are at the edges, so that a wrong carry would show.
                let mut eight: [u8; 8] = bytes(&mut random, 8).try_into().unwrap();
                eight[at] = byte;
                let expected = eight.map(|c| if simple(c) { 0x80 } else { 0 });
                assert_eq!(fast(u64::from_le_bytes(eight)).to_le_bytes(), expected, "{eight:?}");
            }
        }
    }
}

#[test]
fn runs_end_where_they_should_and_everything_is_counted() {
    let mut random = Random(4);
    let line = |w| !is(w, b'\n');
    for len in 0..70 {
        for start in 0..8 {
            for _ in 0..40 {
                let mut text = vec![b'x'; start + len];
                for _ in 0..random.below(4) * len.min(1) {
                    text[start + random.below(len)] = b'\n';
                }
                let text = &text[start..];
                let first = text.iter().position(|&c| c == b'\n').unwrap_or(len);
                let last = text.iter().rev().position(|&c| c == b'\n').unwrap_or(len);
                assert_eq!((run(text, line), run_back(text, line)), (first, last));
                assert_eq!(count(text, b'\n'), text.iter().filter(|&&c| c == b'\n').count());
            }
        }
    }
}
