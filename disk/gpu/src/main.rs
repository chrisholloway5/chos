//! Runs the file system on the real GPU. The drive is a plain file or memory, never a real
//! drive.
//!
//! chos-disk-gpu same TURNS SEED   the same work on the GPU and on the processor
//! chos-disk-gpu bad TURNS FOLDER  the same with drives that were made to do harm
//! chos-disk-gpu write FILE GOAL   writes versions of files until it is killed
//! chos-disk-gpu check FILE LEAST  checks what is left, and that LEAST versions are there
//! chos-disk-gpu speed FILE        small files a second, and large reads and writes
//! chos-disk-gpu processor FILE    the small files without the GPU, to compare

mod card;
mod helper;
mod kernels;
mod player;
mod same;
mod work;

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["same", turns, seed] => same::run(turns.parse()?, seed.parse()?),
        ["bad", turns, folder] => same::bad(turns.parse()?, folder.as_ref()),
        ["write", file, goal] => work::write(file.as_ref(), goal.parse()?),
        ["check", file, least] => work::check(file.as_ref(), least.parse()?),
        ["speed", file] => work::speed(file.as_ref()),
        ["processor", file] => work::processor(file.as_ref()),
        _ => Err("use: chos-disk-gpu same, bad, write, check, speed or processor".into()),
    }
}
