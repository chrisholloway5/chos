//! The helper: it carries out what the file system asks of the drive, and decides nothing.
//! The drive is a plain file.

use std::collections::HashMap;
use std::error::Error;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;

use chos_disk::{Act, BLOCK_BYTES, Block, Request};

/// Linux: do not keep the data in the PC's memory.
const O_DIRECT: i32 = 0o40000;
/// Threads that read and write at the same time.
const HANDS: usize = 8;

pub struct Drive {
    file: File,
    pub blocks: u64,
    /// For tests: keeps writes back until a flush, and writes only some of them earlier. So
    /// killing the program loses what was not flushed, as a power cut does.
    lossy: Option<HashMap<u64, Vec<u8>>>,
    random: u64,
    pub requests: u64,
    pub flushes: u64,
}

pub fn bytes(block: &Block) -> &[u8] {
    block.bytes()
}

impl Drive {
    pub fn open(
        path: &Path,
        blocks: u64,
        direct: bool,
        lossy: bool,
    ) -> Result<Self, Box<dyn Error>> {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        if direct {
            options.custom_flags(O_DIRECT);
        }
        let file = options.open(path)?;
        if file.metadata()?.len() == 0 {
            file.set_len(blocks * BLOCK_BYTES as u64)?;
        }
        let blocks = file.metadata()?.len() / BLOCK_BYTES as u64;
        let lossy = lossy.then(HashMap::new);
        Ok(Drive {
            file,
            blocks,
            lossy,
            random: std::process::id() as u64,
            requests: 0,
            flushes: 0,
        })
    }

    /// Carries out all requests. The data of each is in the block with the same number.
    pub fn work(&mut self, requests: &[Request], data: &mut [Block]) -> Result<(), Box<dyn Error>> {
        self.requests += requests.len() as u64;
        if requests.iter().any(|request| request.block >= self.blocks) {
            return Err("a request outside the drive".into());
        }
        if self.lossy.is_some() {
            return self.work_lossy(requests, data);
        }
        // Reads and writes first: a flush is only asked for when nothing else is on its way,
        // but there is no need to rely on that.
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for (i, request) in requests.iter().enumerate() {
            if request.act == Act::Flush {
                continue;
            }
            match runs.last_mut() {
                // Blocks that follow each other go in one piece.
                Some((first, count))
                    if *first + *count == i
                        && *count < 64
                        && requests[*first].act == request.act
                        && requests[*first].block + *count as u64 == request.block =>
                {
                    *count += 1;
                }
                _ => runs.push((i, 1)),
            }
        }
        let mut parts: Vec<(Request, &mut [Block])> = Vec::new();
        let (mut rest, mut at) = (data, 0);
        for (first, count) in runs {
            let (_, after) = rest.split_at_mut(first - at);
            let (part, after) = after.split_at_mut(count);
            parts.push((requests[first], part));
            (rest, at) = (after, first + count);
        }
        let file = &self.file;
        let each = parts.len().div_ceil(HANDS).max(1);
        std::thread::scope(|scope| {
            let mut hands = Vec::new();
            for share in parts.chunks_mut(each) {
                hands.push(scope.spawn(move || -> std::io::Result<()> {
                    for (request, part) in share {
                        carry_out(file, request, part)?;
                    }
                    Ok(())
                }));
            }
            for hand in hands {
                hand.join().expect("a thread of the helper")?;
            }
            std::io::Result::Ok(())
        })?;
        if requests.iter().any(|request| request.act == Act::Flush) {
            self.file.sync_data()?;
            self.flushes += 1;
        }
        Ok(())
    }

    fn work_lossy(
        &mut self,
        requests: &[Request],
        data: &mut [Block],
    ) -> Result<(), Box<dyn Error>> {
        let cache = self.lossy.as_mut().expect("a lossy drive");
        for (request, block) in requests.iter().zip(data) {
            let at = request.block * BLOCK_BYTES as u64;
            match request.act {
                Act::Write => {
                    self.random = crate::player::mix(self.random.wrapping_add(0x9e37_79b9));
                    cache.insert(request.block, bytes(block).to_vec());
                    if self.random.is_multiple_of(4) {
                        // Some are on the drive early, and some of those only in part.
                        let end = if self.random.is_multiple_of(32) { 512 } else { BLOCK_BYTES };
                        self.file.write_all_at(&bytes(block)[..end], at)?;
                    }
                }
                Act::Read => match cache.get(&request.block) {
                    Some(old) => {
                        chos_disk::copy(block.bytes_mut(), old);
                    }
                    None => self.file.read_exact_at(block.bytes_mut(), at)?,
                },
                Act::Flush => {}
            }
        }
        if requests.iter().any(|request| request.act == Act::Flush) {
            for (block, old) in cache.drain() {
                self.file.write_all_at(&old, block * BLOCK_BYTES as u64)?;
            }
            self.flushes += 1;
        }
        Ok(())
    }
}

fn carry_out(file: &File, request: &Request, part: &mut [Block]) -> std::io::Result<()> {
    let at = request.block * BLOCK_BYTES as u64;
    let size = std::mem::size_of_val(part);
    // SAFETY: blocks are plain numbers without gaps, and this is the only user.
    let all = unsafe { std::slice::from_raw_parts_mut(part.as_mut_ptr().cast::<u8>(), size) };
    match request.act {
        Act::Read => file.read_exact_at(all, at),
        Act::Write => file.write_all_at(all, at),
        Act::Flush => Ok(()),
    }
}
