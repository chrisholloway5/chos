//! The file system on the GPU with a plain file as its drive.

use std::error::Error;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use chos_disk::{Act, Block, OUTBOX, State};

use crate::card::{Card, now};
use crate::helper::Drive;
use crate::kernels::Mail;
use crate::player::{CHUNK, Files, Player, kind};
use crate::same::zeroed;

const READY: u32 = State::Ready as u32;

fn random() -> Result<[u32; 4], Box<dyn Error>> {
    let mut bytes = [0; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let mut words = [0; 4];
    for (word, four) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
        *word = u32::from_le_bytes(*four);
    }
    Ok(words)
}

/// A file system on the GPU, and the helper with its drive.
struct Machine {
    card: Card,
    drive: Drive,
    what: u32,
}

impl Machine {
    /// Opens what is on the drive, or makes a new file system if it is new.
    fn start(drive: Drive, make: bool) -> Result<Self, Box<dyn Error>> {
        let mut card = Card::new()?;
        card.start(drive.blocks, random()?, make)?;
        Ok(Machine { card, drive, what: 0 })
    }

    fn turn(&mut self, most: u32) -> Result<(), Box<dyn Error>> {
        {
            let mail = self.card.mail();
            (mail.now, mail.most) = (now(), most);
            mail.answer_count = mail.request_count;
            for i in 0..mail.request_count as usize {
                mail.answers[i] = [mail.requests[i].tag, 1];
            }
        }
        self.card.turn(self.what)?;
        let (mail, data) = self.card.mail_and_data();
        let count = mail.request_count as usize;
        self.drive.work(&mail.requests[..count], data)?;
        if mail.trouble != 0 || mail.player_error != 0 {
            return Err(format!(
                "state {}, trouble {}, the player has error {} in stage {} after {}",
                mail.state, mail.trouble, mail.player_error, mail.player_stage, mail.done
            )
            .into());
        }
        Ok(())
    }

    fn play(&mut self, what: u32, seed: u64, goal: u64) -> Result<(), Box<dyn Error>> {
        let mut player = zeroed::<Player>();
        (player.kind, player.seed, player.goal, player.most) = (what, seed, goal, u64::MAX);
        self.what = what;
        self.card.play(&player)
    }

    /// Closes the file system, when the player is done.
    fn close(&mut self) -> Result<(), Box<dyn Error>> {
        self.card.mail().wish = 1;
        for _ in 0..100_000 {
            self.turn(8)?;
            if self.card.mail().closed != 0 {
                return Ok(());
            }
        }
        Err("it does not close".into())
    }
}

/// Writes versions until `goal`, and says on every line how many are safe. It is meant to be
/// killed.
pub fn write(path: &Path, goal: u64) -> Result<(), Box<dyn Error>> {
    let new = !path.exists();
    let drive = Drive::open(path, 8192, false, true)?;
    let mut machine = Machine::start(drive, new)?;
    // Go on with the version after the last one, which is in a file beside the drive.
    let first = std::fs::read_to_string(path.with_extension("next"))
        .map_or(Ok(0), |text| text.trim().parse::<u64>())?;
    let mut player = zeroed::<Player>();
    (player.kind, player.goal, player.done) = (kind::VERSIONS, goal, first);
    machine.card.play(&player)?;
    let mut said = first;
    while machine.card.mail().done < goal {
        machine.card.mail().wish = if machine.card.turns % 8 == 0 { 3 } else { 0 };
        machine.turn(8)?;
        let safe = machine.card.mail().safe;
        if safe > said {
            said = safe;
            println!("{safe}");
            std::io::stdout().flush()?;
        }
    }
    machine.close()?;
    println!("{goal}");
    Ok(())
}

/// Checks every file, and prints which version comes next.
pub fn check(path: &Path, least: u64) -> Result<(), Box<dyn Error>> {
    let drive = Drive::open(path, 0, false, false)?;
    let mut machine = Machine::start(drive, false)?;
    let mut player = zeroed::<Player>();
    (player.kind, player.goal, player.most) = (kind::CHECK, crate::player::SLOTS, u64::MAX);
    machine.card.play(&player)?;
    while machine.card.mail().done < player.goal {
        machine.turn(16)?;
    }
    let found = machine.card.player()?;
    machine.close()?;
    let (at_least, at_most) = (found.least, found.most);
    if at_least > at_most {
        return Err(
            format!("the files are from different moments: {at_least} and {at_most}").into()
        );
    }
    if at_least < least {
        return Err(format!("{least} versions were promised, but only {at_least} are there").into());
    }
    println!("{at_least}");
    Ok(())
}

/// The same small files with the same code on one thread of the processor, to compare.
pub fn processor(path: &Path) -> Result<(), Box<dyn Error>> {
    for size in [500, 4000] {
        let _ = std::fs::remove_file(path);
        let mut drive = Drive::open(path, 1 << 21, false, false)?;
        let (mut disk, mut mail) = (zeroed::<Files>(), zeroed::<Mail>());
        let mut data: Vec<Block> = (0..OUTBOX).map(|_| Block::empty()).collect();
        disk.format(drive.blocks, random()?, now()).map_err(|error| format!("{error:?}"))?;
        let mut player = zeroed::<Player>();
        (player.kind, player.seed, player.goal) = (kind::SMALL, size, 20_000);
        let start = Instant::now();
        while mail.safe < player.goal {
            let requests = &mail.requests[..mail.request_count as usize];
            for (block, request) in data.iter().zip(requests) {
                if request.act == Act::Read {
                    disk.block_mut(request.frame).words = block.words;
                }
            }
            (mail.now, mail.most, mail.answer_count) = (now(), 400, mail.request_count);
            let answers = std::array::from_fn(|i| [mail.requests[i].tag, 1]);
            mail.wish = if mail.done == player.goal { 2 } else { 0 };
            mail.turn(&mut disk, &mut player, &answers);
            for job in 0..mail.hash_count as usize {
                disk.do_job(job);
            }
            let requests = &mail.requests[..mail.request_count as usize];
            for (block, request) in data.iter_mut().zip(requests) {
                if request.act == Act::Write {
                    block.words = disk.block(request.frame).words;
                }
            }
            drive.work(requests, &mut data)?;
            if mail.trouble != 0 || mail.player_error != 0 {
                return Err(format!("error {} {}", mail.trouble, mail.player_error).into());
            }
        }
        println!(
            "one thread of the processor: {:.0} files of {size} bytes a second",
            player.goal as f64 / start.elapsed().as_secs_f64()
        );
    }
    std::fs::remove_file(path)?;
    Ok(())
}

fn rate(bytes: u64, time: Duration) -> f64 {
    bytes as f64 / time.as_secs_f64() / 1e9
}

pub fn speed(path: &Path) -> Result<(), Box<dyn Error>> {
    const GB: u64 = 1 << 30;
    for direct in [false, true] {
        let _ = std::fs::remove_file(path);
        let drive = Drive::open(path, 8 * GB / 4096, direct, false)?;
        let how = if direct { "past the PC's memory" } else { "through the PC's memory" };
        let mut machine = Machine::start(drive, true)?;
        while machine.card.mail().state != READY {
            machine.turn(0)?;
        }
        for size in [500, 4000] {
            let files = 20_000;
            machine.play(kind::SMALL, size, files)?;
            let (start, turns) = (Instant::now(), machine.card.turns);
            let decided = machine.card.deciding;
            while machine.card.mail().safe < files {
                machine.turn(400)?;
                if machine.card.mail().done == files {
                    machine.card.mail().wish = 2;
                }
            }
            let time = start.elapsed();
            println!(
                "{how}: {:.0} files of {size} bytes a second, all of them safe at the end \
                 ({} turns, {:.0} % of the time deciding)",
                files as f64 / time.as_secs_f64(),
                machine.card.turns - turns,
                (machine.card.deciding - decided).as_secs_f64() / time.as_secs_f64() * 100.0,
            );
        }
        let chunks = 2 * GB / CHUNK as u64;
        machine.play(kind::WRITE, 0, chunks)?;
        let start = Instant::now();
        while machine.card.mail().safe < chunks {
            machine.turn(16)?;
            if machine.card.mail().done == chunks {
                machine.card.mail().wish = 2;
            }
        }
        let wrote = rate(chunks * CHUNK as u64, start.elapsed());
        machine.close()?;
        // Open it again, so that nothing is in video memory.
        let drive = Drive::open(path, 0, direct, false)?;
        let mut machine = Machine::start(drive, false)?;
        while machine.card.mail().state != READY {
            machine.turn(0)?;
        }
        machine.play(kind::READ, 0, chunks)?;
        let start = Instant::now();
        while machine.card.mail().done < chunks {
            machine.turn(16)?;
        }
        let read = rate(chunks * CHUNK as u64, start.elapsed());
        if machine.card.mail().wrong != 0 {
            return Err("the large file came back wrong".into());
        }
        println!(
            "{how}: 2 GB in one file, written at {wrote:.1} GB/s and read at {read:.1} GB/s. The \
             longest turn took {:.1} ms, and in it one thread decided for {:.1} ms at most",
            machine.card.longest.as_secs_f64() * 1e3,
            machine.card.mail().longest as f64 / 1e6
        );
    }
    std::fs::remove_file(path)?;
    Ok(())
}
