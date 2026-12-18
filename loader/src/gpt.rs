//! Reads a GPT partition table. Every number in it may be hostile.
//!
//! Only the main copy at the start of the drive is used. If it is damaged we
//! stop, because using the spare copy would be a guess.

use crate::stop::Stop;
use uguid::{Guid, guid};

/// The partition type that marks a chos OS image. Made up at random for chos.
pub const CHOS_OS: Guid = guid!("af837cf2-3497-42e7-beb2-04241c4b6094");

/// A standard list of partitions is 16 KiB. This allows for far bigger ones.
const MAX_ENTRIES_LEN: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table {
    pub disk: Guid,
    /// Where the list of partitions starts, in blocks.
    pub entries_at: u64,
    /// Length of that list in bytes.
    pub entries_len: usize,
    entry_len: usize,
    entries_crc: u32,
    first_usable: u64,
    last_usable: u64,
}

/// Always at least one block long, and always inside the drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partition {
    /// First block, counted from the start of the drive.
    pub first: u64,
    pub blocks: u64,
}

impl Table {
    /// Checks the drive's second block, which holds the table's header.
    pub fn parse(block: &[u8], last_block: u64) -> Option<Table> {
        if !(512..=4096).contains(&block.len()) || !block.len().is_power_of_two() {
            return None;
        }
        let header_len = u32_at(block, 12) as usize;
        if &block[..8] != b"EFI PART"
            || u32_at(block, 8) != 0x0001_0000
            || !(92..=block.len()).contains(&header_len)
            || u64_at(block, 24) != 1
        {
            return None;
        }
        // The checksum is worked out as if its own four bytes were zero.
        if crc32(&[&block[..16], &[0; 4], &block[20..header_len]]) != u32_at(block, 16) {
            return None;
        }
        let (first_usable, last_usable) = (u64_at(block, 40), u64_at(block, 48));
        let entries_at = u64_at(block, 72);
        let (count, entry_len) = (u32_at(block, 80), u32_at(block, 84));
        let entries_len = u64::from(count) * u64::from(entry_len);
        if !(128..=4096).contains(&entry_len)
            || !entry_len.is_power_of_two()
            || !(1..=MAX_ENTRIES_LEN).contains(&entries_len)
        {
            return None;
        }
        let entries_end = entries_at.checked_add(entries_len.div_ceil(block.len() as u64))?;
        if entries_at < 2
            || entries_end > first_usable
            || first_usable > last_usable
            || last_usable > last_block
        {
            return None;
        }
        Some(Table {
            disk: guid_at(block, 56),
            entries_at,
            entries_len: entries_len as usize,
            entry_len: entry_len as usize,
            entries_crc: u32_at(block, 88),
            first_usable,
            last_usable,
        })
    }

    /// Finds the approved partition. `entries` is the list of partitions, exactly
    /// `entries_len` bytes.
    pub fn find(&self, entries: &[u8], wanted: Guid) -> Result<Partition, Stop> {
        if entries.len() != self.entries_len || crc32(&[entries]) != self.entries_crc {
            return Err(Stop::BadPartitionTable);
        }
        let used = entries.chunks_exact(self.entry_len).filter(|e| guid_at(e, 0) != Guid::ZERO);
        let mut matches = used.filter(|entry| guid_at(entry, 16) == wanted);
        let entry = matches.next().ok_or(Stop::NoPartition)?;
        let (first, last) = (u64_at(entry, 32), u64_at(entry, 40));
        if matches.next().is_some()
            || first < self.first_usable
            || first > last
            || last > self.last_usable
        {
            return Err(Stop::BadPartitionTable);
        }
        if guid_at(entry, 0) != CHOS_OS {
            return Err(Stop::WrongPartitionType);
        }
        Ok(Partition { first, blocks: last - first + 1 })
    }
}

fn bytes_at<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&bytes[at..at + N]);
    out
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes_at(bytes, at))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes_at(bytes, at))
}

fn guid_at(bytes: &[u8], at: usize) -> Guid {
    Guid::from_bytes(bytes_at(bytes, at))
}

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = !0u32;
    for &byte in parts.iter().copied().flatten() {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISK: Guid = guid!("11111111-2222-3333-4444-555555555555");
    const OS: Guid = guid!("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
    const DATA: Guid = guid!("99999999-bbbb-cccc-dddd-eeeeeeeeeeee");
    const LAST: u64 = 9999;

    /// A drive with two partitions, as raw bytes that tests can damage.
    struct Drive {
        header: Vec<u8>,
        entries: Vec<u8>,
    }

    impl Drive {
        fn new() -> Self {
            let mut entries = vec![0; 128 * 128];
            put_entry(&mut entries, 0, DATA, DATA, 34, 99);
            put_entry(&mut entries, 5, CHOS_OS, OS, 100, 299);
            let mut header = vec![0; 512];
            put(&mut header, 0, b"EFI PART");
            put(&mut header, 8, &0x0001_0000u32.to_le_bytes());
            put(&mut header, 12, &92u32.to_le_bytes());
            put(&mut header, 24, &1u64.to_le_bytes());
            put(&mut header, 40, &34u64.to_le_bytes());
            put(&mut header, 48, &(LAST - 33).to_le_bytes());
            put(&mut header, 56, &DISK.to_bytes());
            put(&mut header, 72, &2u64.to_le_bytes());
            put(&mut header, 80, &128u32.to_le_bytes());
            put(&mut header, 84, &128u32.to_le_bytes());
            let mut drive = Drive { header, entries };
            drive.sign();
            drive
        }

        /// Makes both checksums right again, as an attacker would.
        fn sign(&mut self) {
            let crc = crc32(&[&self.entries]);
            put(&mut self.header, 88, &crc.to_le_bytes());
            put(&mut self.header, 16, &[0; 4]);
            let len = (u32_at(&self.header, 12) as usize).min(self.header.len());
            let crc = crc32(&[&self.header[..len]]);
            put(&mut self.header, 16, &crc.to_le_bytes());
        }

        fn find(&self) -> Result<Partition, Stop> {
            let table = Table::parse(&self.header, LAST).ok_or(Stop::BadPartitionTable)?;
            table.find(&self.entries, OS)
        }
    }

    fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
        bytes[at..at + value.len()].copy_from_slice(value);
    }

    fn put_entry(entries: &mut [u8], row: usize, kind: Guid, id: Guid, first: u64, last: u64) {
        let entry = &mut entries[row * 128..][..128];
        put(entry, 0, &kind.to_bytes());
        put(entry, 16, &id.to_bytes());
        put(entry, 32, &first.to_le_bytes());
        put(entry, 40, &last.to_le_bytes());
    }

    #[test]
    fn checksum_is_the_standard_one() {
        assert_eq!(crc32(&[b"12345", b"6789"]), 0xcbf4_3926);
    }

    #[test]
    fn finds_the_partition_on_both_block_sizes() {
        let mut drive = Drive::new();
        assert_eq!(drive.find(), Ok(Partition { first: 100, blocks: 200 }));
        assert_eq!(Table::parse(&drive.header, LAST).unwrap().disk, DISK);
        drive.header.resize(4096, 0);
        assert_eq!(drive.find(), Ok(Partition { first: 100, blocks: 200 }));
    }

    #[test]
    fn any_flipped_bit_is_caught() {
        for bit in 0..92 * 8 {
            let mut drive = Drive::new();
            drive.header[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(drive.find(), Err(Stop::BadPartitionTable), "header bit {bit}");
        }
        let mut drive = Drive::new();
        for bit in (0..drive.entries.len() * 8).step_by(61) {
            drive.entries[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(drive.find(), Err(Stop::BadPartitionTable), "entry bit {bit}");
            drive.entries[bit / 8] ^= 1 << (bit % 8);
        }
    }

    /// Checksums are no protection against someone who recalculates them.
    #[test]
    fn hostile_numbers_are_refused_even_with_good_checksums() {
        let small = u32::to_le_bytes;
        let big = u64::to_le_bytes;
        let cases: &[(&str, usize, &[u8])] = &[
            ("header too short", 12, &small(91)),
            ("header longer than its block", 12, &small(513)),
            ("header of 4 GiB", 12, &small(u32::MAX)),
            ("header for another place", 24, &big(2)),
            ("partitions on top of the list", 40, &big(33)),
            ("partitions start nowhere", 40, &big(u64::MAX)),
            ("partitions past the end of the drive", 48, &big(LAST + 1)),
            ("partitions end nowhere", 48, &big(u64::MAX)),
            ("list on top of the header", 72, &big(1)),
            ("list nowhere", 72, &big(u64::MAX)),
            ("no entries", 80, &small(0)),
            ("too many entries", 80, &small(u32::MAX)),
            ("entries of no size", 84, &small(0)),
            ("entries too small", 84, &small(64)),
            ("entries of an odd size", 84, &small(129)),
            ("entries too big", 84, &small(1 << 31)),
            ("biggest list there is", 80, &[0xff; 8]),
        ];
        for (name, at, value) in cases {
            let mut drive = Drive::new();
            put(&mut drive.header, *at, value);
            drive.sign();
            assert_eq!(drive.find(), Err(Stop::BadPartitionTable), "{name}");
        }
    }

    #[test]
    fn partition_must_lie_inside_the_drive() {
        for (first, last) in [(33, 50), (0, 50), (200, 199), (100, LAST - 32), (0, u64::MAX)] {
            let mut drive = Drive::new();
            put_entry(&mut drive.entries, 5, CHOS_OS, OS, first, last);
            drive.sign();
            assert_eq!(drive.find(), Err(Stop::BadPartitionTable), "{first} to {last}");
        }
    }

    #[test]
    fn refuses_a_missing_repeated_or_ordinary_partition() {
        let find = |row, kind, id| {
            let mut drive = Drive::new();
            put_entry(&mut drive.entries, row, kind, id, 100, 299);
            drive.sign();
            drive.find()
        };
        assert_eq!(find(5, CHOS_OS, DATA), Err(Stop::NoPartition));
        assert_eq!(find(5, Guid::ZERO, OS), Err(Stop::NoPartition));
        assert_eq!(find(5, DATA, OS), Err(Stop::WrongPartitionType));
        assert_eq!(find(9, CHOS_OS, OS), Err(Stop::BadPartitionTable));
    }

    #[test]
    fn odd_block_sizes_do_not_crash() {
        for len in [0, 1, 91, 511, 513, 1000, 8192] {
            assert_eq!(Table::parse(&vec![0xff; len], LAST), None);
        }
    }
}
