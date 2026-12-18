//! Checks that the GPU and the processor agree: after the same events they must
//! hold exactly the same state and show the same picture.

use std::alloc::{Layout, alloc_zeroed};
use std::error::Error;
use std::mem::offset_of;
use std::time::{Duration, Instant};

use chos_desktop::apps::ME;
use chos_desktop::event::{Event, Kind, key};
use chos_desktop::font::{self, Font};
use chos_desktop::layout::layout;
use chos_desktop::list::List;
use chos_desktop::pictures::{PICTURES, Store};
use chos_desktop::state::{NONE, State, WINDOWS};
use chos_desktop::storm::Storm;
use chos_shell::files::{BLOCK, BLOCKS, Id, READ};

use crate::card::{Card, Times};
use crate::clicks;
use crate::screen;
use crate::script::{self, Command};
use crate::tick;

/// How far a colour may be off, out of 255. The GPU rounds some sums differently.
const CLOSE_ENOUGH: i32 = 1;
/// No GPU run may take longer than this.
const LONGEST_MS: f64 = 100.0;

/// Memory too large for the stack, all zero bytes.
fn zeroed<T>() -> Box<T> {
    // SAFETY: only used for `State` and `List`, for which zero bytes are valid.
    unsafe { Box::from_raw(alloc_zeroed(Layout::new::<T>()).cast()) }
}

/// The GPU and a copy of the desktop on the processor, given the same events.
struct Pair {
    card: Card,
    state: Box<State>,
    list: Box<List>,
    ms: u32,
}

impl Pair {
    fn start(width: i32, height: i32) -> Result<Self, Box<dyn Error>> {
        let card = Card::start(width, height)?;
        let mut pair = Pair { state: zeroed(), list: zeroed(), ms: 0, card };
        pair.state.start(width, height, &Font::new(font::file()));
        for event in pair.card.facts() {
            screen::event(&mut pair.state, &mut pair.list, &event);
        }
        Ok(pair)
    }

    fn send(&mut self, event: &Event) -> Result<(), Box<dyn Error>> {
        let mut screen = Vec::new();
        if event.kind == Kind::Captured && self.state.pictures.wants_screen != 0 {
            // The picture of the screen must be there before it can be copied. Once the two
            // are known to match, both sides go on with the same one. A packed file would be
            // different in every byte if only one colour were.
            self.compare_picture()?;
            let (note, _) = self.card.frame(&mut Times::default())?;
            screen = self.card.picture(&note).to_vec();
        }
        self.card.send(event)?;
        screen::event_with(&mut self.state, event, &screen);
        Ok(())
    }

    fn compare_state(&mut self) -> Result<(), Box<dyn Error>> {
        let note = self.card.step()?;
        self.state.changed = 0;
        let theirs = self.card.state()?;
        let (a, b) = (theirs.bytes(), self.state.bytes());
        if let Some(at) = a.iter().zip(b).position(|(a, b)| a != b) {
            let apps = std::mem::offset_of!(State, apps);
            return Err(format!(
                "byte {at} of the state is {} on the GPU, not {}. The apps start at {apps}",
                a[at], b[at]
            )
            .into());
        }
        if note.refused != 0 || note.lost != 0 {
            return Err(format!("the GPU refused or lost something: {note:?}").into());
        }
        self.compare_contents()
    }

    /// The contents of the files and pictures that there are.
    fn compare_contents(&self) -> Result<(), Box<dyn Error>> {
        let mut used = vec![true; BLOCKS];
        let files = &self.state.apps.files;
        files.free_places(|place| used[place as usize] = false);
        let mut at = 0;
        while at < BLOCKS {
            // As many as there are in one piece, because each copy takes its time.
            let count = used[at..].iter().take_while(|&&used| used).count();
            if count > 0 {
                let ours = (at..at + count).flat_map(|place| files.contents(place as u16));
                self.compare_part("a file", State::CONTENTS + at * BLOCK, ours.copied().collect())?;
            }
            at += count + 1;
        }
        for number in 0..PICTURES {
            let ours = self.state.colours(number as u32);
            let at = offset_of!(State, pixels) + number * (size_of::<Store>() / PICTURES);
            let bytes = ours.iter().flat_map(|colour| colour.to_le_bytes()).collect();
            self.compare_part("a picture", at, bytes)?;
        }
        Ok(())
    }

    fn compare_part(&self, what: &str, at: usize, ours: Vec<u8>) -> Result<(), Box<dyn Error>> {
        let theirs = self.card.part(at, ours.len())?;
        match theirs.iter().zip(&ours).position(|(a, b)| a != b) {
            Some(i) => {
                let (a, b) = (theirs[i], ours[i]);
                Err(format!("byte {i} of {what} is {a} on the GPU, not {b}").into())
            }
            None => Ok(()),
        }
    }

    /// Returns the largest difference in any colour, and how many pixels differ.
    fn compare_picture(&mut self) -> Result<(i32, usize), Box<dyn Error>> {
        self.compare_state()?;
        let (note, _) = self.card.frame(&mut Times::default())?;
        layout(&self.state, &Font::new(font::file()), &mut self.list);
        let expected = screen::colour(&self.list, &self.state.pixels);
        let picture = self.card.picture(&note);
        if picture.len() != expected.len() {
            return Err(format!("the picture has the wrong size: {note:?}").into());
        }
        let (mut worst, mut count) = (0, 0);
        for (i, (a, b)) in picture.iter().zip(&expected).enumerate() {
            let part = |shift: u32| (a >> shift & 0xff) as i32 - (b >> shift & 0xff) as i32;
            let off = part(16).abs().max(part(8).abs()).max(part(0).abs());
            if off > CLOSE_ENOUGH {
                let (x, y) = (i as u32 % note.width, i as u32 / note.width);
                return Err(format!("pixel {x},{y} is {a:06x} instead of {b:06x}").into());
            }
            worst = worst.max(off);
            count += (off > 0) as usize;
        }
        Ok((worst, count))
    }
}

pub fn scripts(scripts: &[&str]) -> Result<(), Box<dyn Error>> {
    println!("\"time\" is the longest GPU run for what a script did in that part.");
    for script in scripts {
        play(script).map_err(|e| format!("{script}: {e}"))?;
    }
    Ok(())
}

/// Everything that needs no script.
pub fn stress() -> Result<(), Box<dyn Error>> {
    clicks::check()?;
    pictures()?;
    storm()?;
    events()?;
    speed()
}

/// Says how long the part of a script with this name took.
fn end_timing(pair: &mut Pair, name: &str) -> Result<(), Box<dyn Error>> {
    let slowest = std::mem::take(&mut pair.card.slowest).as_secs_f64() * 1e3;
    if !name.is_empty() {
        println!("  time {slowest:5.2} ms: {name}");
    }
    if slowest > LONGEST_MS {
        return Err(format!("one GPU run took {slowest:.0} ms").into());
    }
    Ok(())
}

/// Plays a script on both sides and compares the pictures. Words are looked for in
/// what the GPU shows, so they prove that the apps work there.
fn play(script: &str) -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::start(1600, 900)?;
    let (mut count, mut seen, mut worst, mut off, mut pixels) = (0, 0, 0, 0, 0);
    let mut timing = String::new();
    for command in script::read(&std::fs::read_to_string(script)?)? {
        match command {
            Command::Event(event) => {
                pair.send(&event)?;
                if !timing.is_empty() {
                    // One event for each start, as when someone types.
                    pair.card.step()?;
                }
            }
            Command::Wait(ms) => {
                pair.ms += ms;
                pair.send(&tick(pair.ms))?;
            }
            Command::Words(hand, words) => {
                pair.compare_state()?;
                let place = script::find(&*pair.card.list()?, &words)?;
                for event in script::mouse(hand, place) {
                    pair.send(&event)?;
                }
            }
            Command::See(ref words) | Command::Not(ref words) => {
                pair.compare_state()?;
                let wanted = matches!(command, Command::See(_));
                let list = pair.card.list()?;
                if script::sees(&list, words) != wanted {
                    let not = if wanted { "not " } else { "" };
                    let all = script::read_out(&list);
                    return Err(format!("{words:?} is {not}on the screen: {all}").into());
                }
                seen += 1;
            }
            Command::Finish => {
                while pair.card.step()?.busy != 0 {
                    pair.ms += 8;
                    pair.send(&tick(pair.ms))?;
                }
            }
            Command::Time(name) => {
                end_timing(&mut pair, &timing)?;
                timing = name;
            }
            Command::End => {
                pair.compare_state()?;
                if pair.card.state()?.quit == 0 {
                    return Err("the desktop did not shut down".into());
                }
            }
            Command::Shot(name) => {
                let (w, n) = pair.compare_picture().map_err(|e| format!("{name}: {e}"))?;
                worst = worst.max(w);
                off += n;
                count += 1;
                pixels += (pair.state.screen_w * pair.state.screen_h) as usize;
            }
        }
    }
    end_timing(&mut pair, &timing)?;
    if count == 0 {
        return Err("the script has no pictures to compare".into());
    }
    println!(
        "{script}: {seen} texts as expected on the GPU, and {count} pictures match the processor's.\n  \
         Largest difference {worst} of 255, in {:.3}% of pixels",
        off as f64 * 100.0 / pixels as f64
    );
    Ok(())
}

impl Pair {
    /// Does what a script says, as long as it only has events and words in it.
    fn act(&mut self, script: &str) -> Result<(), Box<dyn Error>> {
        for command in script::read(script)? {
            match command {
                Command::Event(event) => self.send(&event)?,
                Command::Wait(ms) => {
                    self.ms += ms;
                    self.send(&tick(self.ms))?;
                }
                Command::Words(hand, words) => {
                    self.compare_state()?;
                    for event in script::mouse(hand, script::find(&*self.card.list()?, &words)?) {
                        self.send(&event)?;
                    }
                }
                _ => return Err("this is for events only".into()),
            }
        }
        Ok(())
    }

    /// The longest run since the last time somebody asked, in milliseconds.
    fn slowest(&mut self, what: &str) -> Result<f64, Box<dyn Error>> {
        let ms = std::mem::take(&mut self.card.slowest).as_secs_f64() * 1e3;
        if ms > LONGEST_MS { Err(format!("{what} took {ms:.0} ms").into()) } else { Ok(ms) }
    }
}

/// Packs and unpacks the largest picture there is, in both ways.
fn pictures() -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::start(3840, 2160)?;
    pair.act("wait 1\nopen files\nopen settings\nright 3000 1700\nwait 100")?;
    pair.slowest("the start")?;
    pair.act("click Save a picture of the screen\ncaptured")?;
    let pack = pair.slowest("packing a picture")?;
    let hang = "key Super+D\nopen files\ndouble Pictures\nright Screen 1.png\n\
                click Use as wallpaper";
    pair.act(hang)?;
    pair.compare_state()?;
    let unpack = pair.slowest("unpacking a picture")?;

    // Damage the list of rows in the file. Then it has to be read like one from elsewhere.
    let files = &mut pair.state.apps.files;
    let mut places = [0u16; BLOCKS];
    let found = files.find(ME, Id::TOP, b"/Users/me/Pictures/Screen 1.png");
    found
        .and_then(|file| files.places(ME, file, READ, &mut places))
        .map_err(|e| format!("{e:?}"))?;
    let (place, at) = (places[0], 37);
    files.contents_mut(place)[at] ^= 0x20;
    let byte = files.contents(place)[at];
    pair.card.change(State::CONTENTS + place as usize * BLOCK + at, &[byte])?;
    pair.act("key Alt+F4")?;
    pair.slowest("closing Files")?;
    let start = Instant::now();
    pair.act(hang)?;
    let mut ticks = 0;
    while pair.card.step()?.busy != 0 {
        pair.ms += 8;
        pair.card.send(&tick(pair.ms))?;
        let state = &mut pair.state;
        screen::event_with(state, &tick(pair.ms), &[]);
        ticks += 1;
    }
    let seconds = start.elapsed().as_secs_f64();
    let slow = pair.slowest("reading a picture bit by bit")?;
    pair.compare_picture()?;
    println!(
        "pictures: the same files and colours at 3840x2160. The longest run took {pack:.1} ms for \
         packing one, {unpack:.1} ms for unpacking it, and {slow:.1} ms for each of {ticks} ticks \
         to read one from elsewhere, {seconds:.1} s in all"
    );
    Ok(())
}

/// Sends random input and checks now and then that both sides still agree.
fn storm() -> Result<(), Box<dyn Error>> {
    const EVENTS: u32 = 20_000;
    // More than the queue holds, so that it also fills up between checks.
    const CHECK_EVERY: u32 = 200;
    const PICTURE_EVERY: u32 = 2_000;
    let mut pair = Pair::start(1280, 800)?;
    let mut random = Storm::new(0x1234_5678);
    let start = Instant::now();
    for i in 1..=EVENTS {
        let event = random.event(&pair.state);
        pair.send(&event)?;
        let wrong = |e| format!("after {i} random events: {e}");
        if i % PICTURE_EVERY == 0 {
            pair.compare_picture().map_err(wrong)?;
        } else if i % CHECK_EVERY == 0 {
            pair.compare_state().map_err(wrong)?;
        }
    }
    // The worst case: the largest screen, every window open, and a full queue of
    // events each step.
    pair.send(&Event::new(Kind::Screen, 0, 3840, 2160))?;
    for _ in 0..WINDOWS {
        for code in [key::ESCAPE, key::SUPER] {
            pair.send(&Event::new(Kind::KeyDown, code, 0, 0))?;
            pair.send(&Event::new(Kind::KeyUp, code, 0, 0))?;
        }
        for letter in "about".chars() {
            pair.send(&Event::new(Kind::Char, letter as u32, 0, 0))?;
        }
        pair.send(&Event::new(Kind::KeyDown, key::ENTER, 0, 0))?;
    }
    if pair.state.count as usize != WINDOWS {
        return Err(format!("only {} windows are open", pair.state.count).into());
    }
    pair.compare_picture()?;
    let slowest = pair.card.slowest.as_secs_f64() * 1e3;
    if slowest > LONGEST_MS {
        return Err(
            format!("one GPU run took {slowest:.0} ms, which is too close to a reset").into()
        );
    }
    println!(
        "storm: {EVENTS} random events. The same state at {} checks, the same picture at {}, in {:.1} s",
        EVENTS / CHECK_EVERY,
        EVENTS / PICTURE_EVERY,
        start.elapsed().as_secs_f64()
    );
    println!(
        "  the longest GPU run took {slowest:.1} ms, with {WINDOWS} windows on 3840x2160 included"
    );
    Ok(())
}

/// Measures how long the GPU needs for one random event.
fn events() -> Result<(), Box<dyn Error>> {
    let mut pair = Pair::start(2560, 1440)?;
    let mut random = Storm::new(77);
    let mut all = Vec::new();
    for _ in 0..6_000 {
        let event = random.event(&pair.state);
        pair.send(&event)?;
        pair.card.step()?;
        all.push((pair.card.last, event));
    }
    pair.compare_state()?;
    all.sort_by_key(|one| one.0);
    let ms = |i: usize| all[i].0.as_secs_f64() * 1e3;
    let last = all.len() - 1;
    println!(
        "one event and its layout at 2560x1440, {} random ones: median {:.2} ms, 99% under {:.2} ms, \
         slowest {:.2} ms ({:?})",
        all.len(),
        ms(last / 2),
        ms(last * 99 / 100),
        ms(last),
        all[last].1.kind
    );

    Ok(())
}

/// Measures whole frames on a large screen while a window is dragged around.
fn speed() -> Result<(), Box<dyn Error>> {
    const FRAMES: usize = 300;
    const WARM_UP: usize = 20;
    let mut pair = Pair::start(2560, 1440)?;
    // One window of every app, with Files full of files in front.
    for app in ["about", "settings", "calculator", "task man", "editor", "terminal", "files"] {
        for command in script::read(&format!("open {app}"))? {
            if let Command::Event(event) = command {
                pair.send(&event)?;
            }
        }
    }
    pair.compare_state()?;
    if pair.state.count != 7 || pair.state.active == NONE {
        return Err("the speed test needs all apps open".into());
    }
    let title = pair.state.title(pair.state.active);
    let (x, y) = (title.x + title.w / 2, title.y + title.h / 2);
    pair.send(&Event::new(Kind::Down, 0, x, y))?;

    let mut all = Vec::new();
    for i in 0..FRAMES + WARM_UP {
        let mut times = Times::default();
        let start = Instant::now();
        let place = Event::new(Kind::Move, 0, x + (i as i32 * 37) % 600, y);
        pair.card.send(&place)?;
        let (_, drawn) = pair.card.frame(&mut times)?;
        let whole = start.elapsed();
        if !drawn {
            return Err("moving the pointer drew nothing".into());
        }
        if i >= WARM_UP {
            all.push((whole, times));
        }
    }
    let at = |share: f64, pick: fn(&(Duration, Times)) -> Duration| {
        let mut v: Vec<Duration> = all.iter().map(pick).collect();
        v.sort();
        v[((v.len() - 1) as f64 * share) as usize].as_secs_f64() * 1e3
    };
    println!(
        "speed at 2560x1440, {} windows: median {:.2} ms a frame, 99% under {:.2} ms, slowest {:.2} ms",
        pair.state.count,
        at(0.5, |f| f.0),
        at(0.99, |f| f.0),
        at(1.0, |f| f.0)
    );
    println!(
        "  of which events and layout {:.2} ms, colouring {:.2} ms, copying out {:.2} ms",
        at(0.5, |f| f.1.step),
        at(0.5, |f| f.1.colour),
        at(0.5, |f| f.1.copy)
    );
    // Other programs on the card slow most frames down, but hardly all of them. A build that
    // was not optimised needs 7 ms.
    if at(0.0, |f| f.0) > 4.0 {
        return Err("even the quickest frame took more than 4 ms".into());
    }
    Ok(())
}
