//! The window on Linux that stands in for a screen, a mouse and a keyboard.

use std::cell::RefCell;
use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chos_desktop::event::{Event, Kind, key};
use chos_desktop::state::{SCREEN_MAX, SCREEN_MIN};
use minifb::{InputCallback, Key, MouseButton, MouseMode, Window, WindowOptions};

use crate::card::{Card, Times};
use crate::clicks::{Count, Listener};
use crate::meter;

/// Collects everything from the keyboard in the order it happened. Asking the window
/// which keys are down would lose that order, and quick presses altogether.
struct Keyboard(Rc<RefCell<Vec<Event>>>);

impl InputCallback for Keyboard {
    fn add_char(&mut self, c: u32) {
        self.0.borrow_mut().push(Event::new(Kind::Char, c, 0, 0));
    }

    fn set_key_state(&mut self, key: Key, down: bool) {
        let kind = if down { Kind::KeyDown } else { Kind::KeyUp };
        if let Some(code) = key_code(key) {
            self.0.borrow_mut().push(Event::new(kind, code, 0, 0));
        }
    }
}

fn key_code(k: Key) -> Option<u32> {
    // `minifb` numbers its keys in this order: digits, letters, then F1 onwards.
    let number = k as u32;
    let (digits, letters, function) = (Key::Key0 as u32, Key::A as u32, Key::F1 as u32);
    if number <= Key::Key9 as u32 {
        return Some(b'0' as u32 + number - digits);
    }
    if (letters..=Key::Z as u32).contains(&number) {
        return Some(b'A' as u32 + number - letters);
    }
    if (function..=Key::F12 as u32).contains(&number) {
        return Some(key::F1 + number - function);
    }
    Some(match k {
        Key::Escape => key::ESCAPE,
        Key::Enter | Key::NumPadEnter => key::ENTER,
        Key::Tab => key::TAB,
        Key::Backspace => key::BACKSPACE,
        Key::Delete => key::DELETE,
        Key::Left => key::LEFT,
        Key::Right => key::RIGHT,
        Key::Up => key::UP,
        Key::Down => key::DOWN,
        Key::Home => key::HOME,
        Key::End => key::END,
        Key::PageUp => key::PAGE_UP,
        Key::PageDown => key::PAGE_DOWN,
        Key::LeftCtrl | Key::RightCtrl => key::CTRL,
        Key::LeftShift | Key::RightShift => key::SHIFT,
        // The right one types extra characters on many keyboards.
        Key::LeftAlt => key::ALT,
        Key::LeftSuper | Key::RightSuper => key::SUPER,
        Key::Space => b' ' as u32,
        Key::Backquote => b'`' as u32,
        // These are only needed together with the Windows key.
        Key::Equal => b'=' as u32,
        Key::Minus | Key::NumPadMinus => b'-' as u32,
        Key::NumPadPlus => b'+' as u32,
        _ => return None,
    })
}

/// Seconds since 1970, or zero if that is not known.
fn seconds() -> i32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |now| now.as_secs() as u32 as i32)
}

/// Random numbers from Linux. Without them, games still work, but their cards depend on the
/// clock only.
fn seed() -> Event {
    let mut bytes = [0; 8];
    if let Err(error) = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)) {
        eprintln!("There are no random numbers for games: {error}");
    }
    let [code, x] = [0, 4].map(|at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()));
    Event::new(Kind::Seed, code, x as i32, 0)
}

/// How many minutes the local clock is ahead of UTC, or zero if that is not known.
fn time_zone() -> i32 {
    let output = std::process::Command::new("date").arg("+%z").output();
    let zone = output.ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
    // Such as +0100: hours and minutes ahead of UTC.
    let Ok(zone) = zone.trim().parse::<i32>() else { return 0 };
    zone / 100 * 60 + zone % 100
}

fn fit((w, h): (usize, usize)) -> (i32, i32) {
    let one = |v: usize, i: usize| (v as i32).clamp(SCREEN_MIN[i], SCREEN_MAX[i]);
    (one(w, 0), one(h, 1))
}

pub fn run(width: usize, height: usize) -> Result<(), Box<dyn Error>> {
    let mut size = fit((width, height));
    let mut card = Card::start(size.0, size.1)?;
    let options = WindowOptions { resize: true, ..WindowOptions::default() };
    let mut window =
        Window::new("chos desktop (test window)", size.0 as usize, size.1 as usize, options)?;
    // The desktop draws its own pointer, and this loop keeps its own pace.
    window.set_cursor_visibility(false);
    window.set_target_fps(0);
    let typed = Rc::new(RefCell::new(Vec::new()));
    window.set_input_callback(Box::new(Keyboard(typed.clone())));
    println!("The desktop is running on {}.", card.name);

    let start = Instant::now();
    let (mut place, mut buttons, mut was_active) = ((-1, -1), [false; 2], true);
    let (mut zone, mut zone_read, mut memory_read) = (time_zone(), start, start);
    card.send(&card.memory())?;
    card.send(&seed())?;
    let meter = meter::start(card.place.clone());
    let mut drawing = None;
    let (mut listener, mut counts) = (Listener::start(), [Count::default(), Count::default()]);
    while window.is_open() {
        let frame_start = Instant::now();
        // Reading the time zone starts a small program, so do it rarely.
        if zone_read.elapsed() > Duration::from_secs(60) {
            (zone, zone_read) = (time_zone(), Instant::now());
        }
        if memory_read.elapsed() > Duration::from_secs(1) {
            memory_read = Instant::now();
            card.send(&card.memory())?;
        }
        for event in meter.try_iter() {
            card.send(&event)?;
        }
        // Task Manager shows how long the last picture took.
        if let Some(event) = drawing.take() {
            card.send(&event)?;
        }
        card.send(&Event::new(Kind::Tick, start.elapsed().as_millis() as u32, seconds(), zone))?;

        let now = fit(window.get_size());
        if now != size {
            size = now;
            card.send(&Event::new(Kind::Screen, 0, size.0, size.1))?;
        }
        let active = window.is_active();
        if was_active && !active {
            card.send(&Event::new(Kind::Away, 0, 0, 0))?;
        }
        was_active = active;

        if let Some((x, y)) = window.get_mouse_pos(MouseMode::Pass) {
            let now = (x as i32, y as i32);
            if now != place {
                place = now;
                card.send(&Event::new(Kind::Move, 0, place.0, place.1))?;
            }
        }
        // Only what happens on our window is for us.
        let ours = active && window.get_mouse_pos(MouseMode::Discard).is_some();
        if let Some(listener) = &mut listener {
            listener.listen(|button, down| {
                if ours {
                    counts[button].hear(down);
                }
            });
        }
        for (i, button) in [MouseButton::Left, MouseButton::Right].into_iter().enumerate() {
            let down = window.get_mouse_down(button);
            if down != buttons[i] {
                buttons[i] = down;
                let kind = if down { Kind::Down } else { Kind::Up };
                card.send(&Event::new(kind, i as u32, place.0, place.1))?;
                if down {
                    counts[i].tell();
                }
            }
            for _ in 0..counts[i].lost() {
                for kind in [Kind::Down, Kind::Up] {
                    card.send(&Event::new(kind, i as u32, place.0, place.1))?;
                }
            }
        }
        if let Some((_, turn)) = window.get_scroll_wheel() {
            // One for each notch since the last time. Above zero means away from the owner.
            card.send(&Event::new(Kind::Wheel, 0, 0, (turn * -120.0) as i32))?;
        }
        for event in typed.borrow_mut().drain(..) {
            card.send(&event)?;
        }

        let (mut times, drawing_start) = (Times::default(), Instant::now());
        let (note, drawn) = card.frame(&mut times)?;
        if note.quit != 0 {
            break;
        }
        if drawn {
            let [all, step, colour] = [drawing_start.elapsed(), times.step, times.colour]
                .map(|time| time.as_micros() as i32);
            drawing = Some(Event::new(Kind::Frame, all as u32, step, colour));
            let (w, h) = (note.width as usize, note.height as usize);
            window.update_with_buffer(card.picture(&note), w, h)?;
            if note.capture != 0 {
                card.send(&Event::new(Kind::Captured, 0, 0, 0))?;
            }
        } else {
            window.update();
        }
        if note.busy != 0 {
            continue; // A command is waiting for time to pass.
        }
        // About 120 times a second is plenty, and leaves the processor alone.
        std::thread::sleep(Duration::from_millis(8).saturating_sub(frame_start.elapsed()));
    }
    Ok(())
}
