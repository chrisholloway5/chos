//! Tests with a pretend drive. All of this runs on the processor, and none of it is part of
//! the file system.

pub mod drive;
pub mod hostile;
pub mod inspect;
pub mod model;
pub mod run;
pub mod together;

use crate::disk::{Disk, State};
use crate::error::Error;
use drive::Drive;

/// Random numbers that are the same each time, so that every failure can be repeated.
#[derive(Clone)]
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d)
    }

    pub fn number(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    pub fn below(&mut self, end: u64) -> u64 {
        self.number() % end
    }

    /// True in so many of 10,000 cases.
    pub fn happens(&mut self, often: u32) -> bool {
        often > 0 && self.below(10_000) < often as u64
    }
}

/// Memory of zeros. It is for things that are too large for the stack.
#[allow(unsafe_code)]
pub fn zeroed<T>() -> Box<T> {
    let layout = std::alloc::Layout::new::<T>();
    // SAFETY: only for types made of plain numbers, for which zero is valid.
    unsafe { Box::from_raw(std::alloc::alloc_zeroed(layout).cast()) }
}

/// An empty `Disk`.
pub fn new_disk<const F: usize>() -> Box<Disk<F>> {
    zeroed()
}

/// From now on, nodes are split when they have so many words. The trees get deeper.
pub fn make_nodes_smaller(words: usize) {
    crate::node::SMALLER.store(words, std::sync::atomic::Ordering::Relaxed);
}

/// A file system with its drive.
pub struct Machine<const F: usize> {
    pub disk: Box<Disk<F>>,
    pub drive: Drive,
    /// The drive was made by someone who means harm.
    pub hostile: bool,
    /// So often in 10,000 turns, half of what is in memory is forgotten. It finds calls that
    /// begin to change something before all they need is there.
    pub forgetful: u32,
}

/// After so many turns without an answer, something hangs.
const PATIENCE: u32 = 200_000;

impl<const F: usize> Machine<F> {
    pub fn new(drive: Drive) -> Self {
        Machine { disk: new_disk(), drive, hostile: false, forgetful: 0 }
    }

    /// A drive with an empty file system that is ready.
    pub fn formatted(blocks: u64, seed: u64) -> Self {
        let mut machine = Machine::new(Drive::new(blocks, seed));
        let random = [seed as u32, 2, 3, 4];
        machine.disk.format(blocks, random, 1000).expect("format");
        machine.start();
        assert_eq!(machine.disk.state(), State::Ready, "format failed");
        machine
    }

    /// Turns until it is ready, or is not going to be.
    pub fn start(&mut self) {
        for _ in 0..PATIENCE {
            let ready = self.disk.state() == State::Ready && self.disk.safe_save() > 0;
            let busy = matches!(self.disk.state(), State::Opening | State::Formatting);
            if ready || (!busy && self.disk.state() != State::Ready) {
                return;
            }
            self.turn();
        }
        panic!("it never starts");
    }

    /// Opens what is on the drive with new memory.
    pub fn reopen(&mut self, read_only: u32) {
        let salt = self.drive.random.number() as u32;
        let now = self.disk.now;
        if self.disk.open(self.drive.blocks, salt, now, read_only).is_ok() {
            self.start();
        }
    }

    pub fn turn(&mut self) {
        self.turn_with(&mut |_, _| {});
    }

    /// One turn. Calls `each` after every request that the drive has carried out.
    pub fn turn_with(&mut self, each: &mut impl FnMut(&Drive, &Disk<F>)) {
        self.check_whole();
        if self.disk.state() == State::Ready && self.drive.random.happens(self.forgetful) {
            self.disk.forget_half(&mut self.drive.random);
        }
        self.disk.turn();
        self.check_whole();
        for job in 0..self.disk.jobs() {
            self.disk.do_job(job);
        }
        while let Some(request) = self.disk.take_request() {
            self.drive.take(request, &self.disk);
        }
        self.drive.work(&mut self.disk, each);
    }

    /// A change that stopped half way is a mistake in the program. The file system then stops,
    /// which is safe, but it must only ever happen because of what was on the drive.
    fn check_whole(&self) {
        let half = self.disk.changing != 0 && !self.hostile;
        assert!(!half, "a change stopped half way: {}", self.disk.describe());
    }

    /// Repeats a call until the answer is not `Later`.
    pub fn call<T>(
        &mut self,
        mut what: impl FnMut(&mut Disk<F>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.call_with(&mut what, &mut |_, _| {})
    }

    pub fn call_with<T>(
        &mut self,
        what: &mut impl FnMut(&mut Disk<F>) -> Result<T, Error>,
        each: &mut impl FnMut(&Drive, &Disk<F>),
    ) -> Result<T, Error> {
        for _ in 0..PATIENCE {
            match what(&mut self.disk) {
                Err(Error::Later) => self.turn_with(each),
                answer => return answer,
            }
        }
        panic!("the answer is always Later: {}", self.disk.describe());
    }

    pub fn save(&mut self) {
        self.call(|disk| disk.save()).expect("save");
    }

    pub fn close(&mut self) {
        self.call(|disk| disk.close()).expect("close");
    }
}

impl<const F: usize> Disk<F> {
    /// Forgets half of what could be forgotten at any time.
    pub fn forget_half(&mut self, random: &mut Random) {
        self.step = self.step.wrapping_add(1);
        let saving = self.is_saving();
        for frame in 0..F {
            let can_go = self.frames[frame].can_go(self.step, self.epoch, saving);
            if can_go && random.below(2) == 0 {
                self.let_go(frame as u32);
            }
        }
    }

    /// For messages about failed tests.
    pub fn describe(&self) -> String {
        format!(
            "{:?} {:?} epoch {} free {} held {} changed {} releases {} unwritten {} sealing {} \
             cleaning {} asked {:?} trouble {} pages {} drain {} changing {}",
            self.state,
            self.stage,
            self.epoch,
            self.head.free,
            self.held,
            self.changed,
            self.release_count,
            self.unwritten,
            self.sealing,
            self.cleaning,
            self.asked.what,
            self.trouble,
            self.listed(crate::cache::list::PAGES),
            self.drain,
            self.changing,
        )
    }
}
