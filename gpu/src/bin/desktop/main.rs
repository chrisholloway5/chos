//! Runs the chos desktop on the GPU and shows it in a window.
//!
//! This is a test program for building the desktop before chos can start the PC by
//! itself. The processor's half only passes on input and shows the picture.
//!
//! - `desktop` opens the window. `desktop 1920 1080` chooses its size.
//! - `desktop play <script> <folder>` plays a script and saves its pictures.
//! - `desktop test <scripts>` checks the GPU against the same code on the
//!   processor. Without scripts, it does that with random events and the largest pictures,
//!   and measures how long a frame takes.
//! - `desktop warm-up` only translates the program for this card, so that it opens quickly.

mod card;
mod clicks;
mod kernels;
mod meter;
#[path = "../../../../desktop/tests/common/screen.rs"]
mod screen;
/// The tests on the processor play the same scripts, so this is kept with them.
#[path = "../../../../desktop/tests/common/script.rs"]
mod script;
mod test;
mod translate;
mod window;

use std::error::Error;
use std::path::Path;

use card::{Card, Times};
use chos_desktop::event::Kind;
use script::{Command, tick};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => window::run(1600, 900),
        ["play", script, folder] => play(Path::new(script), Path::new(folder)),
        ["test"] => test::stress(),
        ["test", scripts @ ..] => test::scripts(scripts),
        ["warm-up"] => {
            if let Err(error) = translate::prepare() {
                // It still works, but the first start takes minutes.
                eprintln!("The graphics driver must translate the program: {error}");
            }
            Card::start(640, 480)?.step().map(|_| ())
        }
        [width, height] => window::run(width.parse()?, height.parse()?),
        _ => Err("give a width and height, or: play <script> <folder>, or: test [scripts]".into()),
    }
}

fn play(script: &Path, folder: &Path) -> Result<(), Box<dyn Error>> {
    let mut card = Card::start(1600, 900)?;
    card.send(&card.memory())?;
    // Pictures show what was really measured, unless the script has numbers of its own.
    for event in meter::once(&card.place) {
        card.send(&event)?;
    }
    let mut ms = 0;
    for command in script::read(&std::fs::read_to_string(script)?)? {
        match command {
            Command::Event(event) => {
                if event.kind == Kind::Captured {
                    // That is about the picture that was made last.
                    card.frame(&mut Times::default())?;
                }
                card.send(&event)?;
            }
            Command::Wait(time) => {
                ms += time;
                card.send(&tick(ms))?;
            }
            Command::Words(hand, words) => {
                card.frame(&mut Times::default())?;
                for event in script::mouse(hand, script::find(&*card.list()?, &words)?) {
                    card.send(&event)?;
                }
            }
            Command::Finish => {
                while card.step()?.busy != 0 {
                    ms += 8;
                    card.send(&tick(ms))?;
                }
            }
            // Only the tests check what is on the screen.
            Command::See(_) | Command::Not(_) | Command::Time(_) | Command::End => {}
            Command::Shot(name) => {
                let (note, _) = card.frame(&mut Times::default())?;
                let path = folder.join(name).with_extension("png");
                save(&path, card.picture(&note), note.width, note.height)?;
                println!("{}", path.display());
            }
        }
    }
    Ok(())
}

fn save(path: &Path, picture: &[u32], width: u32, height: u32) -> Result<(), Box<dyn Error>> {
    let mut encoder = png::Encoder::new(std::fs::File::create(path)?, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = picture.iter().flat_map(|c| [16, 8, 0].map(|s| (c >> s) as u8)).collect();
    encoder.write_header()?.write_image_data(&bytes)?;
    Ok(())
}
