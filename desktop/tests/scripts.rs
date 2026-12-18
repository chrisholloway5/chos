//! Plays the scripts on the processor, to see that every word they look for appears.
//! The GPU plays the same ones in `tools/check-desktop.sh`.

mod common;

use chos_desktop::apps;
use chos_desktop::event::{Event, Kind};
use common::Desk;
use common::script::{self, Command};

fn play(name: &str) {
    let path = format!("{}/scripts/{name}.txt", env!("CARGO_MANIFEST_DIR"));
    let mut d = Desk::new(1600, 900);
    // The card reports this at the start.
    d.send(Event::new(Kind::CardMemory, 24_000, 3_000, 0));
    let (mut checks, mut ms) = (0, 0);
    // The same clock as on the GPU, because what a game deals depends on it too.
    let mut wait = |d: &mut Desk, by| {
        ms += by;
        d.send(script::tick(ms));
    };
    for command in script::read(&std::fs::read_to_string(path).unwrap()).unwrap() {
        match command {
            Command::Event(event) => d.send(event),
            Command::Wait(by) => wait(&mut d, by),
            Command::Words(hand, words) => {
                let place = script::find(d.look_at(), &words).unwrap();
                script::mouse(hand, place).into_iter().for_each(|event| d.send(event));
            }
            Command::See(words) => {
                let list = d.look_at();
                let all = script::read_out(list);
                assert!(script::sees(list, &words), "{words:?} is not on the screen: {all}");
            }
            Command::Not(words) => assert!(!d.sees(&words), "{words:?} is on the screen"),
            Command::Finish => {
                while apps::is_busy(&d) {
                    wait(&mut d, 8);
                }
            }
            Command::Time(_) => {}
            Command::End => assert_eq!(d.quit, 1),
            Command::Shot(_) => drop(d.look_at()),
        }
        checks += 1;
    }
    assert!(checks > 50);
}

#[test]
fn the_tour_works() {
    play("tour");
}

#[test]
fn a_file_goes_through_every_app() {
    play("apps");
}

#[test]
fn the_firewall_works() {
    play("security");
}

#[test]
fn the_programs_about_the_pc_work() {
    play("system");
}

#[test]
fn the_dark_tour_works() {
    play("dark");
}

#[test]
fn the_rarer_sights_appear() {
    play("look");
}

#[test]
fn large_texts_and_folders_work() {
    play("heavy");
}

#[test]
fn the_limits_work() {
    play("limits");
}

#[test]
fn what_programs_share_works() {
    play("shared");
}

#[test]
fn photos_works() {
    play("photos");
}

#[test]
fn screenshot_works() {
    play("screenshot");
}

#[test]
fn characters_works() {
    play("characters");
}

#[test]
fn keyboard_works() {
    play("keyboard");
}

#[test]
fn magnifier_works() {
    play("magnifier");
}

#[test]
fn paint_works() {
    play("paint");
}

#[test]
fn mine_finder_works() {
    play("mines");
}

#[test]
fn the_run_box_works() {
    play("run");
}

#[test]
fn patience_works() {
    play("patience");
}

#[test]
fn the_clock_works() {
    play("clock");
}

#[test]
fn sticky_notes_work() {
    play("notes");
}

#[test]
fn the_calendar_works() {
    play("calendar");
}

#[test]
fn zip_files_work() {
    play("zip");
}

#[test]
fn the_system_tools_work() {
    play("services");
}

#[test]
fn programs_work_together() {
    play("together");
}

#[test]
fn the_details_are_right() {
    play("details");
}

#[test]
fn no_script_is_forgotten() {
    let folder = format!("{}/scripts", env!("CARGO_MANIFEST_DIR"));
    for file in std::fs::read_dir(folder).unwrap() {
        let name = file.unwrap().path().file_stem().unwrap().to_str().unwrap().to_string();
        assert!(include_str!("scripts.rs").contains(&format!("play(\"{name}\")")), "{name}");
    }
}
