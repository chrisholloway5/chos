//! The tests. The setting `opt/chos/test` says which one to run.

use crate::machine::{self, Device, say};
use chos_bus::Bus;
use chos_sound::hda::{self, DELAY_MAX, Fault, Hda, State, Use};
use chos_sound::mixer::{FULL, MixError, Mixer, VoiceId, volume_from_percent};
use chos_sound::{BLOCK, Frame, SILENCE};
use core::ptr::addr_of_mut;

const EXIT_OK: u8 = 0x10;
const RATE: u32 = 48_000;
const SECOND: u32 = RATE / BLOCK as u32;

type TestMixer = Mixer<8, 4096>;

pub fn run() -> ! {
    let mut name = [0; 32];
    let name = machine::setting("opt/chos/test", &mut name);
    say!("test: {name}");
    let device = Device::find(hda::MEMORY_SIZE);
    machine::leave_firmware();
    let Some(device) = device else {
        assert_eq!(name, "no-device", "no sound device");
        finish("there is no sound device, and nothing was touched")
    };

    static mut MIXER: TestMixer = Mixer::new();
    static mut HDA: Hda = Hda::new();
    // SAFETY: this runs once, and there is only one thread.
    let (mixer, hda) = unsafe { (&mut *addr_of_mut!(MIXER), &mut *addr_of_mut!(HDA)) };
    assert_eq!(mixer.start(RATE), Ok(()));
    hda.start();
    hda.set_delay(DELAY_MAX); // the PC that runs the virtual one may be busy
    let mut pc = Pc { device, mixer, hda, blocks: 0 };

    match name {
        "tones" => tones(&mut pc),
        "volume" => volume(&mut pc),
        "record" => record(&mut pc),
        "recover" => recover(&mut pc),
        "no-codec" => no_codec(&mut pc),
        _ => panic!("unknown test"),
    }
    finish("everything on this side went well")
}

fn finish(what: &str) -> ! {
    say!("PASSED: {what}");
    machine::stop(EXIT_OK)
}

struct Pc {
    device: Device,
    mixer: &'static mut TestMixer,
    hda: &'static mut Hda,
    /// Blocks played since the start.
    blocks: u32,
}

impl Pc {
    fn wait_until_ready(&mut self) {
        let start = self.device.now_us();
        loop {
            match self.hda.poll(&mut self.device) {
                State::Ready => break,
                State::Starting => {}
                other => panic!("the driver says {other:?}"),
            }
            assert!(self.device.now_us() - start < 2_000_000, "not ready in time");
        }
        let took = self.device.now_us() - start;
        let (hda, output) = (&self.hda, self.hda.output());
        say!(
            "ready after {took} us: output {output:?}, own volume {}, can record {}",
            hda.has_volume(),
            hda.can_record()
        );
        assert_ne!(output, Use::Nothing);
    }

    /// Plays one block of everything. The programs send their sound first.
    fn step(&mut self, programs: &mut [Program]) {
        for program in programs {
            program.send(self.mixer);
        }
        let start = self.device.now_us();
        loop {
            assert_eq!(self.hda.poll(&mut self.device), State::Ready);
            if self.hda.play_room() >= BLOCK as u32 {
                break;
            }
            assert!(self.device.now_us() - start < 1_000_000, "it stopped asking for sound");
        }
        let mut block = SILENCE;
        self.mixer.mix(&mut block);
        assert_eq!(self.hda.play(&mut self.device, &block), BLOCK as u32);
        self.blocks += 1;
    }

    fn play_for(&mut self, blocks: u32, programs: &mut [Program]) {
        for _ in 0..blocks {
            self.step(programs);
        }
    }

    /// Lets the device play everything that is still waiting.
    fn wait_for_end(&mut self) {
        self.play_for(DELAY_MAX.div_ceil(BLOCK as u32) + 20, &mut []);
    }

    fn pause(&mut self, us: u64) {
        let start = self.device.now_us();
        while self.device.now_us() - start < us {}
    }
}

/// A pretend program that plays one tone on the left and one on the right.
struct Program {
    voice: VoiceId,
    tones: [Tone; 2],
    waiting: [Frame; 256],
    /// It has stopped sending, as a program that is stuck would.
    stuck: bool,
    done: bool,
}

impl Program {
    fn start(mixer: &mut TestMixer, rate: u32, hertz: [f64; 2], height: f64) -> Program {
        let voice = mixer.open(rate).expect("a place in the mixer");
        let tones = hertz.map(|hertz| Tone::new(hertz, rate, height));
        Program { voice, tones, waiting: [[0; 2]; 256], stuck: false, done: false }
    }

    /// Keeps the mixer full, as long as there is room.
    fn send(&mut self, mixer: &mut TestMixer) {
        while !self.stuck && !self.done {
            let room = mixer.room(self.voice).expect("still open") as usize;
            if room < self.waiting.len() {
                return;
            }
            for frame in &mut self.waiting {
                *frame = [self.tones[0].next(), self.tones[1].next()];
            }
            let sent = mixer.write(self.voice, &self.waiting).expect("still open");
            assert_eq!(sent as usize, self.waiting.len());
        }
    }
}

/// A sine wave, made by turning a point round a circle.
struct Tone {
    point: [f64; 2],
    turn: [f64; 2],
}

impl Tone {
    fn new(hertz: f64, rate: u32, height: f64) -> Tone {
        let angle = 2.0 * core::f64::consts::PI * hertz / rate as f64;
        // Sine and cosine as a sum, because there is no maths library here.
        let (mut sin, mut cos, mut term) = (0.0, 0.0, 1.0);
        for k in 0..20 {
            match k % 4 {
                0 => cos += term,
                1 => sin += term,
                2 => cos -= term,
                _ => sin -= term,
            }
            term *= angle / (k + 1) as f64;
        }
        Tone { point: [height, 0.0], turn: [cos, sin] }
    }

    fn next(&mut self) -> i16 {
        let ([x, y], [cos, sin]) = (self.point, self.turn);
        self.point = [x * cos - y * sin, x * sin + y * cos];
        (if y < 0.0 { y - 0.5 } else { y + 0.5 }) as i16
    }
}

/// Seven programs at once. One is too slow for a while, one is closed half way.
fn tones(pc: &mut Pc) {
    pc.wait_until_ready();
    let mixer = &mut *pc.mixer;
    let mut programs = [
        Program::start(mixer, 48_000, [1000.0, 1000.0], 4000.0),
        Program::start(mixer, 44_100, [440.0, 5000.0], 4000.0),
        Program::start(mixer, 22_050, [2500.0, 2500.0], 4000.0),
        Program::start(mixer, 96_000, [9000.0, 9000.0], 4000.0),
        Program::start(mixer, 8_000, [300.0, 300.0], 4000.0),
        Program::start(mixer, 192_000, [7000.0, 0.0], 4000.0),
        Program::start(mixer, 11_025, [700.0, 700.0], 4000.0),
    ];
    let half = volume_from_percent(50);
    assert_eq!(half, FULL / 8);
    mixer.set_volume(programs[2].voice, half * 4).expect("open");
    let (slow, closed) = (6, 0);

    pc.play_for(2 * SECOND, &mut programs);
    assert_eq!(pc.hda.ran_out(), 0, "this PC was too busy for the test");

    // Long enough to use up everything it has sent, then it goes on.
    programs[slow].stuck = true;
    pc.play_for(SECOND / 2, &mut programs);
    assert_eq!(pc.mixer.late(programs[slow].voice), Ok(1));
    programs[slow].stuck = false;
    pc.play_for(SECOND / 4, &mut programs);

    pc.mixer.close(programs[closed].voice).expect("open");
    programs[closed].done = true;
    pc.play_for(SECOND / 4, &mut programs);
    assert_eq!(pc.mixer.room(programs[closed].voice), Err(MixError::NotOpen));

    for program in &mut programs {
        if !program.done {
            pc.mixer.finish(program.voice).expect("open");
            program.done = true;
        }
    }
    pc.play_for(SECOND, &mut []);
    for program in &programs {
        assert_eq!(pc.mixer.room(program.voice), Err(MixError::NotOpen));
    }
    assert_eq!(pc.hda.ran_out(), 0, "this PC was too busy for the test");
    pc.wait_for_end();
}

/// Volume and mute in the sound chip, then a kernel that is far too late.
fn volume(pc: &mut Pc) {
    pc.wait_until_ready();
    assert!(pc.hda.has_volume());
    let mut program = [Program::start(pc.mixer, 48_000, [1000.0, 1000.0], 8000.0)];
    for (percent, muted) in [(100, false), (50, false), (50, true), (100, false)] {
        pc.hda.set_volume(percent, muted);
        pc.play_for(SECOND * 2 / 3, &mut program);
    }
    assert_eq!(pc.hda.ran_out(), 0, "this PC was too busy for the test");
    // For half a second nobody looks after the sound.
    pc.pause(500_000);
    pc.play_for(SECOND * 2 / 3, &mut program);
    assert_eq!(pc.hda.ran_out(), 1);
    pc.mixer.close(program[0].voice).expect("open");
    pc.wait_for_end();
}

/// Records for a while, switches the microphone off, then plays what it heard.
fn record(pc: &mut Pc) {
    const FRAMES: usize = 100_000 / BLOCK * BLOCK;
    static mut HEARD: [Frame; FRAMES] = [[0; 2]; FRAMES];
    // SAFETY: this runs once, and there is only one thread.
    let heard = unsafe { &mut *addr_of_mut!(HEARD) };

    pc.wait_until_ready();
    assert!(pc.hda.can_record());
    pc.play_for(SECOND / 4, &mut []);
    assert_eq!(pc.hda.recorded(), 0, "it must not record before it is asked to");
    pc.hda.set_recording(true);
    let start = pc.device.now_us();
    for part in heard.as_chunks_mut::<BLOCK>().0 {
        while pc.hda.recorded() < BLOCK as u32 {
            assert_eq!(pc.hda.poll(&mut pc.device), State::Ready);
            assert!(pc.device.now_us() - start < 5_000_000, "recording takes too long");
        }
        let mut block = SILENCE;
        assert_eq!(pc.hda.record(&mut pc.device, &mut block), BLOCK as u32);
        *part = block;
    }
    assert_eq!(pc.hda.lost(), 0);
    say!("recorded {FRAMES} frames from {:?}", pc.hda.input());
    pc.hda.set_recording(false);
    pc.play_for(SECOND / 4, &mut []);
    assert_eq!(pc.hda.recorded(), 0, "it must stop recording");

    let voice = pc.mixer.open(RATE).expect("a place in the mixer");
    let mut rest = &heard[..];
    while !rest.is_empty() {
        let sent = pc.mixer.write(voice, rest).expect("open");
        rest = &rest[sent as usize..];
        pc.step(&mut []);
    }
    pc.mixer.finish(voice).expect("open");
    pc.wait_for_end();
}

/// Something resets the device behind the driver's back, twice. Then it goes.
fn recover(pc: &mut Pc) {
    pc.wait_until_ready();
    let mut program = [Program::start(pc.mixer, 48_000, [1000.0, 1000.0], 8000.0)];
    pc.play_for(SECOND / 2, &mut program);
    for _ in 0..2 {
        pc.device.write32(0, 0x08, 0).expect("the device is there");
        let start = pc.device.now_us();
        while pc.hda.poll(&mut pc.device) == State::Ready {
            assert!(pc.device.now_us() - start < 1_000_000, "it did not notice");
        }
        let noticed = pc.device.now_us() - start;
        say!("noticed the reset after {noticed} us");
        pc.wait_until_ready();
        pc.play_for(SECOND / 2, &mut program);
    }
    pc.wait_for_end();
    pc.device.gone = true;
    assert_eq!(pc.hda.poll(&mut pc.device), State::Failed(Fault::Gone));
    assert_eq!(pc.hda.play(&mut pc.device, &SILENCE), 0);
}

/// A controller with nothing connected to it.
fn no_codec(pc: &mut Pc) {
    let start = pc.device.now_us();
    let state = loop {
        match pc.hda.poll(&mut pc.device) {
            State::Starting => {}
            state => break state,
        }
        assert!(pc.device.now_us() - start < 2_000_000, "still trying");
    };
    say!("gave up after {} us: {state:?}", pc.device.now_us() - start);
    assert_eq!(state, State::Failed(Fault::NoCodec));
}
