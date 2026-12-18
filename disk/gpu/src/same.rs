//! The same work on the GPU and on the processor. Every request to the drive must be the
//! same, with the same bytes, and so must all answers.

use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

use chos_disk::{Act, BLOCK_BYTES, Block, OUTBOX, Request};

use crate::card::{Card, now};
use crate::kernels::Mail;
use crate::player::{Files, Player, kind};

const BLOCKS: u64 = 20_000;

/// Memory of zeros, which is valid for all the types here. They are too large for the stack.
pub fn zeroed<T>() -> Box<T> {
    // SAFETY: only used for types that are made of plain numbers.
    unsafe { Box::<T>::new_zeroed().assume_init() }
}

/// A drive in memory.
struct Memory(HashMap<u64, Box<[u32; 1024]>>);

impl Memory {
    fn work(&mut self, requests: &[Request], data: &mut [Block]) {
        for (request, block) in requests.iter().zip(data) {
            match request.act {
                Act::Write => drop(self.0.insert(request.block, Box::new(block.words))),
                Act::Read => {
                    block.words = self.0.get(&request.block).map_or([0; 1024], |old| **old)
                }
                Act::Flush => {}
            }
        }
    }
}

pub fn run(turns: u64, seed: u64) -> Result<(), Box<dyn Error>> {
    let mut card = Card::new()?;
    let mut drive = Memory(HashMap::new());
    let mut tally = Tally::default();
    both(&mut card, &mut drive, BLOCKS, turns, seed, true, &mut tally)?;
    tally.print(&mut card);
    Ok(())
}

/// The same with drives that were made to do harm, by `disk-sim bad-drives`. A file holds
/// the size of the drive, and then each block with its number.
pub fn bad(turns: u64, folder: &Path) -> Result<(), Box<dyn Error>> {
    let mut card = Card::new()?;
    let mut tally = Tally::default();
    let mut count = 0;
    for entry in std::fs::read_dir(folder)? {
        let file = std::fs::read(entry?.path())?;
        let (size, rest) = file.split_first_chunk::<8>().ok_or("a drive without a size")?;
        let mut drive = Memory(HashMap::new());
        for one in rest.as_chunks::<{ 8 + BLOCK_BYTES }>().0 {
            let (number, bytes) = one.split_first_chunk::<8>().ok_or("a block is cut off")?;
            let mut block = Box::new([0; 1024]);
            for (word, four) in block.iter_mut().zip(bytes.as_chunks::<4>().0) {
                *word = u32::from_le_bytes(*four);
            }
            drive.0.insert(u64::from_le_bytes(*number), block);
        }
        count += 1;
        both(&mut card, &mut drive, u64::from_le_bytes(*size), turns, count, false, &mut tally)?;
    }
    print!("{count} bad drives: ");
    tally.print(&mut card);
    Ok(())
}

#[derive(Default)]
struct Tally {
    operations: u64,
    turns: u64,
    writes: u64,
    reads: u64,
}

impl Tally {
    fn print(&self, card: &mut Card) {
        let Tally { operations, turns, writes, reads } = self;
        println!(
            "{operations} operations in {turns} turns, {writes} blocks written and {reads} read: \
             the GPU does the same as the processor, byte for byte. One thread decided for {:.1} \
             ms at most, and the longest turn took {:.1} ms",
            card.mail().longest as f64 / 1e6,
            card.longest.as_secs_f64() * 1e3
        );
    }
}

/// `make`: begins with a new file system. Otherwise the drive may be damaged.
fn both(
    card: &mut Card,
    drive: &mut Memory,
    blocks: u64,
    turns: u64,
    seed: u64,
    make: bool,
    tally: &mut Tally,
) -> Result<(), Box<dyn Error>> {
    let mut disk = zeroed::<Files>();
    let mut player = zeroed::<Player>();
    (player.kind, player.seed, player.goal) = (kind::MIXED, seed, u64::MAX);
    player.rough = !make as u32;
    let mut mail = zeroed::<Mail>();
    let mut data: Vec<Block> = (0..OUTBOX).map(|_| Block::empty()).collect();

    let random = [seed as u32, 2, 3, 4];
    card.start(blocks, random, make)?;
    card.play(&player)?;
    card.mail().request_count = 0;
    let begun = if make {
        disk.format(blocks, random, now())
    } else {
        disk.open(blocks, random[0], now(), 0)
    };
    begun.map_err(|error| format!("{error:?}"))?;
    for turn in 0..turns {
        if make && turn % 1000 == 999 {
            // As after a power cut: nothing is in memory, and what was not saved is gone.
            card.start(blocks, [turn as u32, 0, 0, 0], false)?;
            disk.open(blocks, turn as u32, now(), 0).map_err(|error| format!("{error:?}"))?;
            (mail.request_count, card.mail().request_count) = (0, 0);
        }
        for mail in [&mut *mail, card.mail()] {
            (mail.now, mail.most) = (1_700_000_000 + turn, 6);
            mail.answer_count = mail.request_count;
            for i in 0..mail.request_count as usize {
                mail.answers[i] = [mail.requests[i].tag, 1];
            }
        }
        // On the processor: the same steps, one after the other.
        for (block, request) in data.iter().zip(&mail.requests[..mail.request_count as usize]) {
            if request.act == Act::Read {
                disk.block_mut(request.frame).words = block.words;
            }
        }
        let answers = mail.answers;
        mail.turn(&mut disk, &mut player, &answers);
        for job in 0..mail.hash_count as usize {
            disk.do_job(job);
        }
        for (block, request) in data.iter_mut().zip(&mail.requests[..mail.request_count as usize]) {
            if request.act == Act::Write {
                block.words = disk.block(request.frame).words;
            }
        }
        card.turn(kind::MIXED)?;

        let (its, its_data) = card.mail_and_data();
        let wrong = |what: &str| -> Box<dyn Error> {
            format!("turn {turn}: the GPU and the processor disagree about {what}").into()
        };
        if its.request_count != mail.request_count || its.hash_count != mail.hash_count {
            return Err(wrong("how much there is to do"));
        }
        let count = mail.request_count as usize;
        for i in 0..count {
            let (a, b) = (its.requests[i], mail.requests[i]);
            if (a.act, a.frame, a.block, a.tag) != (b.act, b.frame, b.block, b.tag) {
                return Err(wrong("a request"));
            }
            if a.act == Act::Write && its_data[i].words != data[i].words {
                return Err(wrong("the bytes to write"));
            }
            tally.writes += (a.act == Act::Write) as u64;
            tally.reads += (a.act == Act::Read) as u64;
        }
        let answers = |mail: &Mail| {
            let Mail { state, trouble, player_error, done, sum, changes, safe_changes, .. } = *mail;
            ([state, trouble, player_error], [done, sum, changes, safe_changes])
        };
        if answers(its) != answers(&mail) {
            return Err(wrong("the answers"));
        }
        tally.turns += 1;
        if mail.player_error != 0 || mail.trouble != 0 {
            if !make {
                break; // It noticed, and has stopped.
            }
            return Err(format!("turn {turn}: error {} {}", mail.player_error, mail.trouble).into());
        }
        // One drive is enough, because both write the same.
        drive.work(&mail.requests[..count], &mut data);
        for i in 0..count {
            if mail.requests[i].act == Act::Read {
                its_data[i].words = data[i].words;
            }
        }
    }
    tally.operations += mail.done;
    Ok(())
}
