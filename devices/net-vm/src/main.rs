//! Tests the network in virtual PCs. `tools/check-net.sh` runs it.
//!
//! In the virtual PC (`vm.rs`), this drives the network card by itself, with nothing
//! of the firmware left running. Outside (`hub.rs`), it is the cable between two
//! virtual PCs, which loses, repeats, mixes up and damages frames, and the router
//! (`router.rs`).
#![cfg_attr(target_os = "uefi", no_std, no_main)]

mod transfer;

#[cfg(target_os = "uefi")]
mod pc;
#[cfg(target_os = "uefi")]
mod vm;

#[cfg(not(target_os = "uefi"))]
mod hub;
#[cfg(not(target_os = "uefi"))]
mod router;

#[cfg(not(target_os = "uefi"))]
fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let result = match words.first().map(String::as_str) {
        Some("hub") => hub::run(&words[1..]),
        Some("serve") => transfer::serve(&mut std::io::stdin().lock(), &mut std::io::stdout()),
        _ => Err(std::io::Error::other("use: hub FOLDER LOSE REPEAT DELAY DAMAGE SEED, or serve")),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
