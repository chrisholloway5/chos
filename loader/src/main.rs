//! The boot loader. It copies the OS image from an approved NVMe drive, through
//! ordinary memory, into video memory, and checks it at every step.
//!
//! It stops there for now. Starting the OS on the card comes in Phase 5. See
//! `docs/boot.md`.
#![no_std]
#![no_main]

extern crate alloc;

mod console;
mod drive;
mod firmware;
mod pci;

use alloc::vec::Vec;
use chos_abi::image::HEADER_LEN;
use chos_loader::approved;
use chos_loader::signature::PublicKey;
use chos_loader::stop::{KeyName, Stop};
use chos_loader::trust::{MAX_KEYS, Trusted};
use console::say;
use firmware::memory;
use pci::VideoMemory;
use sha2::{Digest, Sha256};
use uefi::prelude::*;
use uefi::proto::media::file::{File, FileAttribute, FileMode};

const EXIT_OK: u8 = 0x10;
const EXIT_PANIC: u8 = 0x11;
/// A bigger approved list than this is a mistake.
const MAX_LIST_LEN: usize = 4096;
// `KEYS` and `LOWEST_VERSION`, put there by `build.rs`.
include!(concat!(env!("OUT_DIR"), "/trusted.rs"));
const _: () = assert!(KEYS.len() <= MAX_KEYS);
/// How much of video memory is read back at a time.
const STEP: usize = 1 << 20;

#[entry]
fn main() -> Status {
    say!("started, {} keys built in, lowest allowed OS version {LOWEST_VERSION}", KEYS.len());
    match load() {
        Ok(()) => {
            say!("done. Starting the OS on the card is not built yet");
            console::stop(EXIT_OK)
        }
        Err(reason) => {
            say!("stopped: {reason}");
            say!("nothing was started, and no other drive was tried");
            console::stop(reason.code())
        }
    }
}

fn load() -> Result<(), Stop> {
    let rules = approved::parse(read_list().ok_or(Stop::NoList)?)?;
    pci::wake_nvme_drives();
    let mut drives = drive::find_all();
    for drive in &drives {
        say!("found drive: {drive}");
    }
    let names: Vec<_> = drives.iter().map(|drive| drive.identity.clone()).collect();
    let (index, wanted) = approved::choose(&rules, &names)?;
    let drive = &mut drives[index];
    let partition = drive.partition(wanted)?;
    say!("using partition {wanted} on {drive}");

    let room = partition.blocks.checked_mul(drive.block_len as u64);
    let room = room.filter(|&room| room > HEADER_LEN as u64).ok_or(Stop::NotAnImage)?;
    let header = memory(HEADER_LEN)?;
    drive.read(partition.first, header)?;
    let header = header.first_chunk().ok_or(Stop::NotAnImage)?;
    let header = Trusted { keys: &KEYS, lowest_version: LOWEST_VERSION }.check(header, room)?;
    say!("OS version {}, both signatures are correct", header.os_version);
    say!("signed with key {}", KeyName(header.key_name));

    let mut card = VideoMemory::find()?;
    if header.length > card.len {
        return Err(Stop::VideoMemoryTooSmall);
    }

    // The header is signed, so its hash can be trusted to judge the contents. It
    // was also checked that this many bytes lie inside the partition, and the
    // partition is a whole number of blocks, so rounding up stays inside too.
    let len = header.length as usize;
    let image = memory(len.next_multiple_of(drive.block_len))?;
    drive.read(partition.first + (HEADER_LEN / drive.block_len) as u64, image)?;
    let image = &image[..len];
    if Sha256::digest(image)[..] != header.sha256 {
        return Err(Stop::DamagedImage);
    }
    say!("read {len} bytes into memory, hash is correct");

    card.write(0, image)?;
    if hash_video_memory(&mut card, len)? != header.sha256 {
        return Err(Stop::VideoMemoryMismatch);
    }
    say!("copied {len} bytes into video memory, hash is correct");
    Ok(())
}

/// Reads the approved list from the partition the loader itself started from.
fn read_list() -> Option<&'static [u8]> {
    let mut files = boot::get_image_file_system(boot::image_handle()).ok()?;
    let name = cstr16!("EFI\\chos\\approved.txt");
    let file = files.open_volume().ok()?.open(name, FileMode::Read, FileAttribute::empty()).ok()?;
    let text = memory(MAX_LIST_LEN + 1).ok()?;
    let len = file.into_regular_file()?.read(text).ok()?;
    (len <= MAX_LIST_LEN).then(|| &text[..len])
}

fn hash_video_memory(card: &mut VideoMemory, len: usize) -> Result<[u8; 32], Stop> {
    let buffer = memory(STEP.min(len))?;
    let mut hash = Sha256::new();
    for at in (0..len).step_by(STEP) {
        let part = &mut buffer[..STEP.min(len - at)];
        card.read(at as u64, part)?;
        hash.update(part);
    }
    Ok(hash.finalize().into())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    say!("stopped by a bug in the loader: {info}");
    console::stop(EXIT_PANIC)
}
