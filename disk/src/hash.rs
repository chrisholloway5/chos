//! The checksum of a block: the first 16 bytes of its BLAKE3 hash.
//!
//! BLAKE3 was chosen because a block can be cut into four parts that are hashed at the
//! same time, because it uses only simple 32-bit steps, which the GPU is good at, and
//! because nobody can make two blocks with the same checksum. So the checksum at the top
//! of the tree vouches for everything below it.

use crate::block::{Block, WORDS};

/// A block is hashed in this many parts, each by a GPU thread of its own.
pub const PARTS: usize = 4;
pub type Part = [u32; 8];
pub type Sum = [u32; 4];

const START: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];
const CHUNK_START: u32 = 1;
const CHUNK_END: u32 = 2;
const PARENT: u32 = 4;
const ROOT: u32 = 8;

macro_rules! mix {
    ($s:ident, $a:expr, $b:expr, $c:expr, $d:expr, $x:expr, $y:expr) => {
        $s[$a] = $s[$a].wrapping_add($s[$b]).wrapping_add($x);
        $s[$d] = ($s[$d] ^ $s[$a]).rotate_right(16);
        $s[$c] = $s[$c].wrapping_add($s[$d]);
        $s[$b] = ($s[$b] ^ $s[$c]).rotate_right(12);
        $s[$a] = $s[$a].wrapping_add($s[$b]).wrapping_add($y);
        $s[$d] = ($s[$d] ^ $s[$a]).rotate_right(8);
        $s[$c] = $s[$c].wrapping_add($s[$d]);
        $s[$b] = ($s[$b] ^ $s[$c]).rotate_right(7);
    };
}

/// One of the seven rounds. The numbers say which words of the message it takes. They are
/// written out, because a GPU thread is slow at looking things up in a table.
macro_rules! round {
    ($s:ident, $m:ident, $($i:expr),*) => {
        round!(@ $s, $m, [$($i),*])
    };
    (@ $s:ident, $m:ident, [$a:expr, $b:expr, $c:expr, $d:expr, $e:expr, $f:expr, $g:expr,
        $h:expr, $i:expr, $j:expr, $k:expr, $l:expr, $n:expr, $o:expr, $p:expr, $q:expr]) => {
        mix!($s, 0, 4, 8, 12, $m[$a], $m[$b]);
        mix!($s, 1, 5, 9, 13, $m[$c], $m[$d]);
        mix!($s, 2, 6, 10, 14, $m[$e], $m[$f]);
        mix!($s, 3, 7, 11, 15, $m[$g], $m[$h]);
        mix!($s, 0, 5, 10, 15, $m[$i], $m[$j]);
        mix!($s, 1, 6, 11, 12, $m[$k], $m[$l]);
        mix!($s, 2, 7, 8, 13, $m[$n], $m[$o]);
        mix!($s, 3, 4, 9, 14, $m[$p], $m[$q]);
    };
}

fn compress(chain: &Part, m: &[u32; 16], chunk: u32, flags: u32) -> Part {
    let mut s = [
        chain[0], chain[1], chain[2], chain[3], chain[4], chain[5], chain[6], chain[7], START[0],
        START[1], START[2], START[3], chunk, 0, 64, flags,
    ];
    round!(s, m, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
    round!(s, m, 2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8);
    round!(s, m, 3, 4, 10, 12, 13, 2, 7, 14, 6, 5, 9, 0, 11, 15, 8, 1);
    round!(s, m, 10, 7, 12, 9, 14, 3, 13, 15, 4, 0, 11, 2, 5, 8, 1, 6);
    round!(s, m, 12, 13, 9, 11, 15, 10, 14, 8, 7, 2, 5, 3, 0, 1, 6, 4);
    round!(s, m, 9, 14, 11, 5, 8, 12, 15, 1, 13, 3, 0, 10, 2, 6, 4, 7);
    round!(s, m, 11, 15, 5, 0, 1, 9, 8, 6, 14, 10, 2, 12, 3, 4, 7, 13);
    [
        s[0] ^ s[8],
        s[1] ^ s[9],
        s[2] ^ s[10],
        s[3] ^ s[11],
        s[4] ^ s[12],
        s[5] ^ s[13],
        s[6] ^ s[14],
        s[7] ^ s[15],
    ]
}

/// Hashes one quarter of a block.
pub fn part(block: &Block, number: usize) -> Part {
    let from = number * WORDS / PARTS;
    let mut chain = START;
    let mut i = 0;
    while i < 16 {
        let mut m = [0; 16];
        let mut j = 0;
        while j < 16 {
            m[j] = block.words[from + 16 * i + j];
            j += 1;
        }
        let first = if i == 0 { CHUNK_START } else { 0 };
        let last = if i == 15 { CHUNK_END } else { 0 };
        chain = compress(&chain, &m, number as u32, first | last);
        i += 1;
    }
    chain
}

fn pair(a: &Part, b: &Part, flags: u32) -> Part {
    let m = [
        a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], b[0], b[1], b[2], b[3], b[4], b[5], b[6],
        b[7],
    ];
    compress(&START, &m, 0, PARENT | flags)
}

/// Joins the four parts.
pub fn join(parts: &[Part; PARTS]) -> Sum {
    let left = pair(&parts[0], &parts[1], 0);
    let right = pair(&parts[2], &parts[3], 0);
    let all = pair(&left, &right, ROOT);
    [all[0], all[1], all[2], all[3]]
}

pub fn sum(block: &Block) -> Sum {
    join(&[part(block, 0), part(block, 1), part(block, 2), part(block, 3)])
}

pub fn same(a: &Sum, b: &Sum) -> bool {
    a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3]
}
