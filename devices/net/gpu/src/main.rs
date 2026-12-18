//! Runs the network on the real GPU and checks it against the processor. Frames only
//! ever move in memory here: no network card and no real network is involved.
//!
//! chos-net-gpu life FOLDER   repeats what a unit test of chos-net has written down
//! chos-net-gpu crowd LANES   a server for many visitors, with one thread for each lane

mod crowd;
mod kernels;
mod life;
mod replay;
mod server;

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["life", folder] => life::run(folder),
        ["crowd", lanes] => crowd::run(lanes.parse()?),
        _ => Err("use: chos-net-gpu life FOLDER, or crowd LANES".into()),
    }
}
