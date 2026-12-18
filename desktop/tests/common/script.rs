//! Plays a written list of things a person might do, for tests and pictures. The
//! tests on the processor and the program for the GPU both use this file.
//!
//! One command on each line. Everything after `#` and a space is ignored.
//!
//! ```text
//! screen 1600 900     make the screen this large
//! wait 600            let this many milliseconds pass
//! finish              let time pass until no command is running any more
//! time a large copy   from here on, measure the events under this name
//! measure 4000 900 2  say that a picture took this long: in all, for the events, and
//!                     for the colouring, in millionths of a second
//! move 100 200        move the pointer
//! down / up           press or release the left button
//! click 100 200       all three; also: right, double
//! click New folder    the same, where these words are on the screen. `move` too
//! wheel -2            turn the wheel by notches; below zero is away from you
//! wheel 1 30          the same, 30 times
//! key Enter           press and release a key. `key Ctrl+Shift+Z` works too, and
//!                     `key Right 5` does it five times
//! hold Alt            press a key; `release Alt` lets go of it
//! type hello          type text
//! enter hello         type text, then press Enter
//! open Terminal       open an app with the start menu
//! see milk            the picture must have this text somewhere
//! not milk            it must not
//! shot name           save a picture
//! seed 7              choose which cards and mines come next
//! machine card-busy 350      a number about the PC outside, see `machine.rs`
//! processor Some Name 9      the name of its processor
//! captured            the picture of the screen that was asked for is ready
//! end                 the desktop must have shut down by now
//! ```

use std::error::Error;

use chos_desktop::event::{Event, Kind, key};
use chos_desktop::font::{ASCII, EXTRA};
use chos_desktop::list::{Form, List};
use chos_desktop::machine;

/// The clock in scripts: 09:41:00 on 18 December 2026, one hour ahead of UTC.
const SCRIPT_SECONDS: i32 = (20_805 * 24 * 60 + 8 * 60 + 41) * 60;
const SCRIPT_ZONE: i32 = 60;

/// Time passing in a script, `ms` after its start.
pub fn tick(ms: u32) -> Event {
    Event::new(Kind::Tick, ms, SCRIPT_SECONDS + (ms / 1000) as i32, SCRIPT_ZONE)
}

/// What to do with the mouse once the place is known.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    Move,
    Click,
    Double,
    Right,
}

pub enum Command {
    Event(Event),
    Wait(u32),
    /// Use the mouse where the words are. See [`find`] and [`mouse`].
    Words(Hand, String),
    See(String),
    Not(String),
    Finish,
    Time(String),
    End,
    Shot(String),
}

/// Every piece of text in a picture, and where it is.
fn texts(list: &List) -> impl Iterator<Item = (String, (i32, i32))> {
    list.shapes[..list.count as usize]
        .iter()
        .filter(|s| matches!(s.form, Form::Text | Form::Mono))
        .map(|shape| {
            let codes = &list.codes[shape.first as usize..][..shape.count as usize];
            let letter = |&code: &u8| match code as usize {
                code if code < ASCII => (b' ' + code as u8) as char,
                code => EXTRA[code - ASCII],
            };
            let [left, top, right, bottom] = shape.area.map(|v| v as i32);
            let words = codes.iter().map(letter).collect();
            (words, ((left + right) / 2, (top + bottom) / 2))
        })
}

/// The middle of every text that says exactly this, from back to front.
pub fn all(list: &List, words: &str) -> Vec<(i32, i32)> {
    texts(list).filter(|(text, _)| text.trim() == words).map(|(_, place)| place).collect()
}

/// The middle of the frontmost text that says exactly this.
pub fn find(list: &List, words: &str) -> Result<(i32, i32), Box<dyn Error>> {
    Ok(*all(list, words).last().ok_or_else(|| format!("{words:?} is not on the screen"))?)
}

/// Everything the picture says, to find out what went wrong.
pub fn read_out(list: &List) -> String {
    texts(list).map(|(text, _)| text).collect::<Vec<_>>().join(" | ")
}

pub fn sees(list: &List, words: &str) -> bool {
    texts(list).any(|(text, _)| text.contains(words))
}

/// Uses the mouse like a person. After this, some time should pass, so that the next
/// click is not a double one.
pub fn mouse(hand: Hand, (x, y): (i32, i32)) -> Vec<Event> {
    let mut events = vec![Event::new(Kind::Move, 0, x, y)];
    let (times, button) = match hand {
        Hand::Move => (0, 0),
        Hand::Click => (1, 0),
        Hand::Double => (2, 0),
        Hand::Right => (1, 1),
    };
    for _ in 0..times {
        events.push(Event::new(Kind::Down, button, x, y));
        events.push(Event::new(Kind::Up, button, x, y));
    }
    events
}

fn key_code(name: &str) -> Result<u32, Box<dyn Error>> {
    Ok(match name {
        "Escape" => key::ESCAPE,
        "Enter" => key::ENTER,
        "Tab" => key::TAB,
        "Backspace" => key::BACKSPACE,
        "Delete" => key::DELETE,
        "Left" => key::LEFT,
        "Right" => key::RIGHT,
        "Up" => key::UP,
        "Down" => key::DOWN,
        "Home" => key::HOME,
        "End" => key::END,
        "PageUp" => key::PAGE_UP,
        "PageDown" => key::PAGE_DOWN,
        "F2" => key::F2,
        "F4" => key::F4,
        "F6" => key::F6,
        "F10" => key::F10,
        "Menu" => key::MENU,
        "Space" => b' ' as u32,
        "Print" => key::PRINT,
        "Ctrl" => key::CTRL,
        "Shift" => key::SHIFT,
        "Alt" => key::ALT,
        "Super" => key::SUPER,
        one if one.len() == 1 => one.as_bytes()[0].to_ascii_uppercase() as u32,
        _ => return Err(format!("unknown key {name}").into()),
    })
}

/// Exactly `N` numbers with spaces between them.
fn numbers<const N: usize>(text: &str) -> Option<[i32; N]> {
    let found: Result<Vec<i32>, _> = text.split_whitespace().map(str::parse).collect();
    found.ok()?.try_into().ok()
}

pub fn read(text: &str) -> Result<Vec<Command>, Box<dyn Error>> {
    let mut commands = Vec::new();
    // The pointer stays where it was when a command does not say where to go.
    let mut at = [0, 0];
    for (number, line) in text.lines().enumerate() {
        let line = line.split(" # ").next().unwrap_or("").trim();
        if line.starts_with('#') {
            continue;
        }
        let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
        let wrong = || format!("line {} of the script makes no sense: {line}", number + 1);
        let mut event =
            |kind, code, x, y| commands.push(Command::Event(Event::new(kind, code, x, y)));
        let hand = match name {
            "move" => Some(Hand::Move),
            "click" => Some(Hand::Click),
            "double" => Some(Hand::Double),
            "right" => Some(Hand::Right),
            _ => None,
        };
        if let Some(hand) = hand {
            if let Some([x, y]) = numbers(rest) {
                at = [x, y];
                commands.extend(mouse(hand, (x, y)).into_iter().map(Command::Event));
            } else if !rest.is_empty() {
                commands.push(Command::Words(hand, rest.into()));
            } else {
                return Err(wrong().into());
            }
            if hand != Hand::Move {
                // Long enough that the next click is not a double one.
                commands.push(Command::Wait(600));
            }
            continue;
        }
        let [x, y] = at;
        match name {
            "" => {}
            "screen" => {
                let [w, h] = numbers(rest).ok_or_else(wrong)?;
                event(Kind::Screen, 0, w, h);
            }
            "down" => event(Kind::Down, 0, x, y),
            "up" => event(Kind::Up, 0, x, y),
            "wheel" => {
                let once = numbers(rest).map(|[turns]| [turns, 1]);
                let [turns, times] = once.or_else(|| numbers(rest)).ok_or_else(wrong)?;
                (0..times).for_each(|_| event(Kind::Wheel, 0, 0, turns * 120));
            }
            "key" => {
                let (keys, times) = match rest.split_once(' ') {
                    Some((keys, times)) => (keys, times.parse().map_err(|_| wrong())?),
                    None => (rest, 1),
                };
                let keys: Result<Vec<u32>, _> = keys.split('+').map(key_code).collect();
                let keys = keys?;
                for _ in 0..times {
                    keys.iter().for_each(|&k| event(Kind::KeyDown, k, 0, 0));
                    keys.iter().rev().for_each(|&k| event(Kind::KeyUp, k, 0, 0));
                }
            }
            "hold" => event(Kind::KeyDown, key_code(rest)?, 0, 0),
            "release" => event(Kind::KeyUp, key_code(rest)?, 0, 0),
            "type" | "enter" | "open" => {
                if name == "open" {
                    event(Kind::KeyDown, key::SUPER, 0, 0);
                    event(Kind::KeyUp, key::SUPER, 0, 0);
                }
                rest.chars().for_each(|c| event(Kind::Char, c as u32, 0, 0));
                if name != "type" {
                    event(Kind::KeyDown, key::ENTER, 0, 0);
                    event(Kind::KeyUp, key::ENTER, 0, 0);
                }
            }
            "measure" => {
                let [all, step, colour] = numbers(rest).ok_or_else(wrong)?;
                event(Kind::Frame, all as u32, step, colour);
            }
            "seed" => {
                let [seed] = numbers(rest).ok_or_else(wrong)?;
                event(Kind::Seed, seed as u32, 0, 0);
            }
            "machine" => {
                let (what, value) = rest.split_once(' ').ok_or_else(wrong)?;
                let what = machine::NAMES.iter().position(|n| *n == what).ok_or_else(wrong)?;
                let value = value.parse().unwrap_or(machine::UNKNOWN);
                commands.push(Command::Event(machine::number_event(what as u32, value)));
            }
            "processor" => {
                let piece = |i| machine::text_event(machine::PROCESSOR_NAME, rest.as_bytes(), i);
                commands.extend((0..).map_while(piece).map(Command::Event));
            }
            "captured" => event(Kind::Captured, 0, 0, 0),
            "see" => commands.push(Command::See(rest.into())),
            "not" => commands.push(Command::Not(rest.into())),
            "finish" => commands.push(Command::Finish),
            "time" => commands.push(Command::Time(rest.into())),
            "end" => commands.push(Command::End),
            "wait" => {
                let [ms] = numbers(rest).ok_or_else(wrong)?;
                // In small steps, because commands in a terminal go on at each one.
                for start in (0..ms as u32).step_by(20) {
                    commands.push(Command::Wait((ms as u32 - start).min(20)));
                }
            }
            "shot" => commands.push(Command::Shot(rest.into())),
            _ => return Err(wrong().into()),
        }
    }
    Ok(commands)
}
