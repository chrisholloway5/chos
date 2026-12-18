//! The test itself: polls the driver, prints what it says, and does what the
//! script asks.

use crate::machine::{Controller, WINDOW_LEN, exit, hear, now_us, say};
use chos_usb::{Event, Frame, Id, STICK_BUFFER, Status, Usb};
use core::ptr::addr_of_mut;

const EXIT_OK: u8 = 0x10;
const EXIT_FAILED: u8 = 0x20;
/// The script gives up long before this.
const LIMIT_US: u64 = 60_000_000;

/// Too big for the stack.
static mut USB: Usb<Controller> = Usb::new(Controller, WINDOW_LEN);

/// Reading or writing a stretch of a stick, piece by piece.
#[derive(Clone, Copy)]
struct Copying {
    id: Id,
    write: bool,
    next: u64,
    end: u64,
    /// Blocks in the piece that is under way.
    piece: u32,
    sum: u64,
}

#[derive(Clone, Copy)]
struct Tone {
    id: Id,
    left: u64,
    /// The last two values of the wave.
    wave: [f64; 2],
    /// Frames made but not yet taken.
    ready: [Frame; 256],
    from: usize,
    to: usize,
}

struct Test {
    ids: [Option<Id>; 256],
    copying: Option<Copying>,
    tone: Option<Tone>,
    line: [u8; 128],
    len: usize,
}

pub fn run() -> ! {
    // SAFETY: there is one processor and one thread, and this runs once.
    let usb = unsafe { &mut *addr_of_mut!(USB) };
    let mut test = Test { ids: [None; 256], copying: None, tone: None, line: [0; 128], len: 0 };
    let mut before = Status::Starting;
    let start = now_us();
    let mut slowest = 0;
    say!("chos usb: started");
    loop {
        let poll_start = now_us();
        let status = usb.poll();
        slowest = slowest.max(now_us() - poll_start);
        if status != before {
            say!("status {status:?}");
            before = status;
        }
        while let Some(event) = usb.next_event() {
            test.event(usb, event);
        }
        test.play(usb);
        while let Some(letter) = hear() {
            if letter != b'\n' {
                if test.len < test.line.len() {
                    test.line[test.len] = letter;
                    test.len += 1;
                }
                continue;
            }
            let line = test.line;
            let text = core::str::from_utf8(&line[..test.len]).unwrap_or("");
            test.len = 0;
            if text == "quit" {
                say!("slowest poll {slowest} us");
                let worked = status == Status::Running;
                exit(if worked && switch_off(usb) { EXIT_OK } else { EXIT_FAILED });
            }
            test.command(usb, text);
        }
        if now_us() - start > LIMIT_US {
            say!("nobody told us to stop");
            exit(EXIT_FAILED);
        }
    }
}

/// The controller must let go of our memory, and of every device.
fn switch_off(usb: &mut Usb<Controller>) -> bool {
    usb.shut_down();
    let start = now_us();
    while !usb.memory_is_free() && now_us() - start < 1_000_000 {
        usb.poll();
        while usb.next_event().is_some() {}
    }
    let off = usb.memory_is_free() && usb.poll() == Status::Stopped;
    say!("switched off: {off}");
    off
}

/// A simple sum over all bytes (FNV-1a) that the script works out as well.
fn add_to_sum(sum: u64, word: u32) -> u64 {
    word.to_le_bytes()
        .iter()
        .fold(sum, |sum, &byte| (sum ^ byte as u64).wrapping_mul(0x100_0000_01b3))
}

/// What we write on a stick: every word is different.
fn pattern(block: u64, word: u32) -> u32 {
    (block as u32).wrapping_mul(0x9e37_79b1) ^ word.wrapping_mul(0x85eb_ca77) ^ 0x5a5a_5a5a
}

impl Test {
    fn event(&mut self, usb: &mut Usb<Controller>, event: Event) {
        match event {
            Event::Connected { id, kinds, vendor, product } => {
                self.ids[id.number() as usize & 255] = Some(id);
                say!("connected {} kinds={kinds} {vendor:04x}:{product:04x}", id.number());
            }
            Event::Disconnected { id } => say!("disconnected {}", id.number()),
            Event::GaveUp { port, route, why } => say!("gave-up {port} {route:x} {why:?}"),
            Event::Restarting { why } => say!("restarting {why:?}"),
            Event::Key { id, key, press } => say!("key {} {key:02x} {}", id.number(), press as u8),
            Event::Media { id, button, press } => {
                say!("media {} {button:x} {}", id.number(), press as u8)
            }
            Event::Move { id, x, y } => say!("move {} {x} {y}", id.number()),
            Event::Place { id, x, y } => say!("place {} {x} {y}", id.number()),
            Event::Scroll { id, up, right } => say!("scroll {} {up} {right}", id.number()),
            Event::Button { id, button, press } => {
                say!("button {} {button} {}", id.number(), press as u8)
            }
            Event::StickReady { id } => {
                if let Some(s) = usb.stick(id) {
                    let serial = core::str::from_utf8(&s.serial[..s.serial_len]).unwrap_or("?");
                    say!("stick {} {} {} {serial}", id.number(), s.blocks, s.block_len);
                }
            }
            Event::StickDone { id } => self.stick_done(usb, id),
            Event::StickFailed { id, why } => {
                self.copying = None;
                say!("stick-failed {} {why:?}", id.number());
            }
            Event::SpeakerStarted { id } => say!("playing {}", id.number()),
            Event::SpeakerStopped { id } => {
                let (gaps, lost) = usb.speaker(id).map_or((0, 0), |s| (s.gaps, s.lost));
                say!("silent {} gaps={gaps} lost={lost}", id.number());
            }
        }
    }

    fn stick_done(&mut self, usb: &mut Usb<Controller>, id: Id) {
        let Some(mut c) = self.copying else {
            say!("done {}", id.number());
            return;
        };
        if !c.write {
            let words = c.piece * usb.stick(id).map_or(0, |s| s.block_len) / 4;
            for word in 0..words {
                c.sum = add_to_sum(c.sum, usb.stick_get(id, word).unwrap_or(0));
            }
        }
        c.next += c.piece as u64;
        self.copying = Some(c);
        if c.next < c.end {
            self.next_piece(usb);
        } else {
            self.copying = None;
            say!("copied {} {:016x}", id.number(), c.sum);
        }
    }

    fn next_piece(&mut self, usb: &mut Usb<Controller>) {
        let Some(c) = &mut self.copying else { return };
        let Some(stick) = usb.stick(c.id) else { return };
        c.piece = (c.end - c.next).min((STICK_BUFFER / stick.block_len) as u64) as u32;
        let words = stick.block_len / 4;
        let asked = if c.write {
            for i in 0..c.piece * words {
                let _ = usb.stick_put(c.id, i, pattern(c.next + (i / words) as u64, i % words));
            }
            usb.stick_write(c.id, c.next, c.piece)
        } else {
            usb.stick_read(c.id, c.next, c.piece)
        };
        if let Err(why) = asked {
            say!("refused {} {why:?}", c.id.number());
            self.copying = None;
        }
    }

    /// Offers the speaker a wave of 1,000 Hz until enough has been played.
    fn play(&mut self, usb: &mut Usb<Controller>) {
        let Some(tone) = &mut self.tone else { return };
        loop {
            if tone.from == tone.to {
                tone.from = 0;
                tone.to = tone.left.min(256) as usize;
                tone.left -= tone.to as u64;
                for frame in &mut tone.ready[..tone.to] {
                    // Each value of a sine wave follows from the two before it:
                    // twice the cosine of the step, for 1/48 of a turn.
                    let [older, old] = tone.wave;
                    tone.wave = [old, 1.982_889_722_747_621 * old - older];
                    *frame = [old as i16, -(old as i16) / 2];
                }
                if tone.to == 0 {
                    let _ = usb.speaker_stop(tone.id);
                    self.tone = None;
                    return;
                }
            }
            match usb.speaker_write(tone.id, &tone.ready[tone.from..tone.to]) {
                Ok(0) | Err(_) => return,
                Ok(count) => tone.from += count,
            }
        }
    }

    fn command(&mut self, usb: &mut Usb<Controller>, text: &str) {
        let mut words = text.split(' ');
        let name = words.next().unwrap_or("");
        let first = words.next().unwrap_or("");
        if name == "lights" {
            usb.set_lights(first.parse().unwrap_or(0));
            say!("ok");
            return;
        }
        let id: usize = first.parse().unwrap_or(0);
        let Some(id) = self.ids[id & 255] else {
            say!("refused: no such device");
            return;
        };
        if name == "unlock" {
            let serial = words.next().unwrap_or("");
            let mut number = || words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
            match usb.stick_unlock(id, serial.as_bytes(), number(), number()) {
                Ok(()) => say!("ok"),
                Err(why) => say!("refused {} {why:?}", id.number()),
            }
            return;
        }
        let mut number = || words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
        let (a, b): (u64, u64) = (number(), number());
        let result = match name {
            "read" | "write" => {
                let write = name == "write";
                let sum = 0xcbf2_9ce4_8422_2325;
                self.copying = Some(Copying { id, write, next: a, end: a + b, piece: 0, sum });
                self.next_piece(usb);
                return;
            }
            "flush" => usb.stick_flush(id),
            "play" => {
                // 1,000 Hz at 48,000 frames a second: the first value is a sine too.
                let wave = [0.0, 12_000.0 * 0.130_526_192_220_051_6];
                let (ready, from, to) = ([[0; 2]; 256], 0, 0);
                self.tone = Some(Tone { id, left: a * 48, wave, ready, from, to });
                if let Some(s) = usb.speaker(id) {
                    say!("speaker {} {} {} {}", id.number(), s.rate, s.channels, s.bits);
                }
                usb.speaker_start(id, b as u32)
            }
            _ => {
                say!("unknown command");
                return;
            }
        };
        if let Err(why) = result {
            say!("refused {} {why:?}", id.number());
        }
    }
}
