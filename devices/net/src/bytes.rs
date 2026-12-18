//! Bytes in a ring, where the place after the last one is the first one again.
//!
//! Positions may run on past the end and start over after the highest number. That only
//! works out if the size of the ring is a power of two.

/// Copies `data` into the ring from `at` on.
pub(crate) fn put(ring: &mut [u8], at: u32, data: &[u8]) {
    let at = at as usize % ring.len();
    let first = (ring.len() - at).min(data.len());
    ring[at..at + first].copy_from_slice(&data[..first]);
    ring[..data.len() - first].copy_from_slice(&data[first..]);
}

/// Copies bytes from `at` on out of the ring.
pub(crate) fn take(ring: &[u8], at: u32, data: &mut [u8]) {
    let at = at as usize % ring.len();
    let count = data.len();
    let first = (ring.len() - at).min(count);
    data[..first].copy_from_slice(&ring[at..at + first]);
    data[first..].copy_from_slice(&ring[..count - first]);
}
