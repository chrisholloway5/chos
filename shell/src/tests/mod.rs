//! Tests for the whole crate. The random ones always use the same seeds.

mod bulk;
mod commands;
mod console;
mod files;
mod pack;
mod random;
mod reuse;
mod text;

use crate::files::{FILE, Files, Id, Who};
use crate::request::{ANSWERED, ASKED};
use crate::shell::{State, World};
use crate::system::{System, TELL_ASKED, TELL_READY, Task};
use crate::terminal::Terminal;
use crate::text::Text;

pub const ROOT: Who = Who { user: 0, group: 0 };
pub const ME: Who = Who { user: 1000, group: 1000 };
pub const FRIEND: Who = Who { user: 1001, group: 1000 };
pub const STRANGER: Who = Who { user: 1002, group: 1002 };

/// Zeroed memory on the heap, the way the desktop provides it.
pub fn zeroed<T>() -> Box<T> {
    // SAFETY: only used for our big structures, where all zero bytes is valid.
    unsafe { Box::<T>::new_zeroed().assume_init() }
}

/// 18 December 2026, 05:10:52 UTC.
pub const NOW: u64 = 1_797_570_652;

/// A small random number generator (splitmix64), so a failure can be repeated.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }

    pub fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
        from[self.below(from.len())]
    }
}

/// Runs `test` on many threads, each with its own seed.
pub fn in_parallel(threads: u64, test: impl Fn(u64) + Sync) {
    std::thread::scope(|scope| {
        for seed in 0..threads {
            let test = &test;
            scope.spawn(move || test(seed));
        }
    });
}

/// A PC with one command line window.
pub struct Pc {
    pub files: Box<Files>,
    pub system: Box<System>,
    pub terminal: Box<Terminal>,
    /// How much work each step may do.
    pub work: u32,
    /// The most that a step went over that.
    pub worst: u32,
    /// What is on the screen, if there is one.
    pub screen: Option<&'static str>,
    /// True if there is a desktop that answers commands such as `firewall`.
    pub desktop: bool,
}

impl Pc {
    pub fn new() -> Pc {
        let mut files: Box<Files> = zeroed();
        files.start(NOW);
        files.add_home(ME, b"me").unwrap();
        let mut system: Box<System> = zeroed();
        system.now = NOW;
        system.memory_total_kib = 1000;
        system.memory_used_kib = 250;
        system.machine.set(b"nvptx64");
        let mut terminal: Box<Terminal> = zeroed();
        terminal.start(&files, ME, b"me", 100, 30);
        let mut pc =
            Pc { files, system, terminal, work: 64, worst: 0, screen: None, desktop: false };
        pc.add_task(1, 0, b"desktop", 1);
        pc.add_task(7, 1000, b"notepad", 0);
        pc.add_task(8, 1001, b"paint", 0);
        pc
    }

    fn add_task(&mut self, id: u32, user: u32, name: &[u8], protected: u32) {
        let mut text = Text::new();
        text.set(name);
        let at = self.system.task_count as usize;
        self.system.tasks[at] = Task { id, user, name: text, memory_kib: 2048, protected, ask: 0 };
        self.system.task_count += 1;
    }

    /// Runs a command line to the end and returns what it wrote.
    pub fn run(&mut self, line: &str) -> String {
        let terminal = &mut *self.terminal;
        terminal.console.clear();
        let mut world = World {
            files: &mut self.files,
            system: &mut self.system,
            console: &mut terminal.console,
        };
        terminal.shell.run(line.as_bytes(), &mut world);
        for _ in 0..20_000_000 {
            let state = terminal.shell.step(&mut world, self.work);
            self.worst = self.worst.max(terminal.shell.spent.saturating_sub(self.work));
            if state != State::Busy {
                return terminal.console.text();
            }
            if let Some(screen) = self.screen
                && world.system.tell == TELL_ASKED
            {
                world.system.told.set(screen.as_bytes());
                world.system.tell = TELL_READY;
            }
            let request = &mut world.system.request;
            if self.desktop && request.state == ASKED {
                // It says what it was asked, and does not like the word "no".
                request.answer.set(request.line.bytes());
                request.answer.push(b'\n');
                request.code = request.line.bytes().ends_with(b" no") as u32;
                request.state = ANSWERED;
            }
        }
        panic!("this never ends: {line}");
    }

    /// Runs a command line that should work and say nothing.
    #[track_caller]
    pub fn quiet(&mut self, line: &str) {
        self.shows(line, "");
    }

    /// Runs a command line that should work.
    #[track_caller]
    pub fn shows(&mut self, line: &str, expected: &str) {
        let text = self.run(line);
        assert_eq!(text, expected, "{line}");
        assert_eq!(self.status(), 0, "{line}");
    }

    /// Runs a command line that should fail with a message that contains `expected`.
    #[track_caller]
    pub fn fails(&mut self, line: &str, expected: &str) {
        let text = self.run(line);
        assert!(text.contains(expected), "{line}\n{text}");
        assert_ne!(self.status(), 0, "{line}");
    }

    pub fn status(&self) -> u32 {
        self.terminal.shell.status()
    }

    /// Writes a file directly, without the command line.
    pub fn put(&mut self, path: &str, contents: &[u8]) {
        let place = self.files.locate(ROOT, Id::TOP, path.as_bytes()).unwrap();
        let id = if place.found.exists() {
            self.files.cut_to(ROOT, place.found, 0).unwrap();
            place.found
        } else {
            let name = place.name(path.as_bytes());
            let id = self.files.create(ROOT, place.folder, name, FILE).unwrap();
            self.files.set_owner(ROOT, id, ME).unwrap();
            id
        };
        self.files.write(ROOT, id, 0, contents).unwrap();
    }

    pub fn contents(&self, path: &str) -> Vec<u8> {
        contents(&self.files, self.files.find(ROOT, Id::TOP, path.as_bytes()).unwrap())
    }

    pub fn exists(&self, path: &str) -> bool {
        self.files.find(ROOT, Id::TOP, path.as_bytes()).is_ok()
    }
}

pub fn contents(files: &Files, id: Id) -> Vec<u8> {
    let mut all = vec![0; files.info(id).unwrap().size as usize];
    let length = files.read(ROOT, id, 0, &mut all).unwrap();
    assert_eq!(length, all.len());
    all
}
