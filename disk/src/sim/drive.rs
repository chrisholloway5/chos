//! A pretend drive that does everything a bad day can bring. It carries out requests in any
//! order, and keeps what was written in a cache until a flush. A crash loses some of that,
//! keeps some, and leaves some half written.

use std::collections::HashMap;
use std::rc::Rc;

use super::Random;
use crate::block::{Block, WORDS};
use crate::cache::{Act, Kind, Request};
use crate::disk::Disk;

/// Words of a sector. A drive writes at least this much at once, but not always more.
const SECTOR: usize = 128;

/// How often things go wrong, in 10,000 requests.
#[derive(Clone, Copy, Default, Debug)]
pub struct Faults {
    pub read_fails: u32,
    pub write_fails: u32,
    pub flush_fails: u32,
    /// One bit is different when it is read, but not the next time.
    pub read_flips: u32,
    /// One bit is different from what was written.
    pub write_flips: u32,
    /// It says that it has written, but the old data stays.
    pub lost_writes: u32,
    /// It writes to another place.
    pub astray: u32,
}

impl Faults {
    pub const NONE: Faults = Faults {
        read_fails: 0,
        write_fails: 0,
        flush_fails: 0,
        read_flips: 0,
        write_flips: 0,
        lost_writes: 0,
        astray: 0,
    };
}

struct Waiting {
    request: Request,
    /// What the block held when it was asked to be written.
    data: Option<Rc<Block>>,
    /// For a flush: how many writes were done before it was asked for.
    done: usize,
}

pub struct Drive {
    pub blocks: u64,
    /// What survives a crash.
    pub safe: HashMap<u64, Rc<Block>>,
    /// What can be read now.
    pub now: HashMap<u64, Rc<Block>>,
    /// Blocks that a crash has left half written, with what it left there.
    torn: HashMap<u64, Rc<Block>>,
    /// Blocks that cannot be read any more.
    pub dead: Vec<u64>,
    /// Written since the last flush, in order.
    cache: Vec<(u64, Rc<Block>)>,
    waiting: Vec<Waiting>,
    pub random: Random,
    pub faults: Faults,
    pub writes: u64,
    pub reads: u64,
    pub flushes: u64,
    /// So many requests are carried out in one turn at most. 0: all of them, in order.
    pub pace: u32,
    /// For planting mistakes: 1 if flushing does nothing.
    pub ignores_flush: u32,
}

fn same_block(a: &Block, b: &Block) -> bool {
    a.words == b.words
}

impl Clone for Drive {
    /// A copy of the drive as it is now, with requests that were not answered yet.
    fn clone(&self) -> Self {
        let mut waiting = Vec::new();
        for one in &self.waiting {
            waiting.push(Waiting { request: one.request, data: one.data.clone(), done: one.done });
        }
        Drive {
            blocks: self.blocks,
            safe: self.safe.clone(),
            now: self.now.clone(),
            torn: self.torn.clone(),
            dead: self.dead.clone(),
            cache: self.cache.clone(),
            waiting,
            random: self.random.clone(),
            ..*self
        }
    }
}

impl Drive {
    pub fn new(blocks: u64, seed: u64) -> Self {
        Drive {
            blocks,
            safe: HashMap::new(),
            now: HashMap::new(),
            torn: HashMap::new(),
            dead: Vec::new(),
            cache: Vec::new(),
            waiting: Vec::new(),
            random: Random::new(seed),
            faults: Faults::NONE,
            writes: 0,
            reads: 0,
            flushes: 0,
            pace: 0,
            ignores_flush: 0,
        }
    }

    pub fn take<const F: usize>(&mut self, request: Request, disk: &Disk<F>) {
        assert!(request.block < self.blocks, "a request outside the drive");
        let kind = disk.frames[request.frame as usize].kind;
        if request.act == Act::Write && matches!(kind, Kind::Node | Kind::Data | Kind::Page) {
            let fixed = disk.shape.fixed;
            let ours = fixed..disk.shape.blocks - fixed;
            assert!(ours.contains(&request.block), "{kind:?} over the head or the space map");
        }
        let data = (request.act == Act::Write)
            .then(|| Rc::new(Block { words: disk.block(request.frame).words }));
        self.waiting.push(Waiting { request, data, done: self.cache.len() });
    }

    /// Carries out some of the requests.
    pub fn work<const F: usize>(
        &mut self,
        disk: &mut Disk<F>,
        each: &mut impl FnMut(&Drive, &Disk<F>),
    ) {
        let most = if self.pace == 0 { usize::MAX } else { self.pace as usize };
        for _ in 0..most {
            if self.waiting.is_empty() {
                return;
            }
            let next = if self.pace == 0 {
                0
            } else {
                self.random.below(self.waiting.len() as u64) as usize
            };
            let one = self.waiting.remove(next);
            let ok = self.carry_out(&one, disk);
            disk.finished(one.request.tag, ok);
            each(self, disk);
        }
    }

    fn flipped(&mut self, block: &Block) -> Rc<Block> {
        let mut words = block.words;
        let bit = self.random.below(32 * WORDS as u64) as usize;
        words[bit / 32] ^= 1 << (bit % 32);
        Rc::new(Block { words })
    }

    fn carry_out<const F: usize>(&mut self, one: &Waiting, disk: &mut Disk<F>) -> u32 {
        let Request { act, frame, block, .. } = one.request;
        match act {
            Act::Read => {
                self.reads += 1;
                if self.dead.contains(&block) || self.random.happens(self.faults.read_fails) {
                    return 0;
                }
                let mut data = self.now.get(&block).cloned().unwrap_or(Rc::new(Block::empty()));
                if self.random.happens(self.faults.read_flips) {
                    data = self.flipped(&data);
                }
                disk.block_mut(frame).words = data.words;
            }
            Act::Write => {
                self.writes += 1;
                if self.random.happens(self.faults.write_fails) {
                    return 0;
                }
                let mut data = one.data.clone().expect("data");
                assert!(
                    same_block(&data, disk.block(frame)),
                    "block {block} changed while it was being written"
                );
                if self.random.happens(self.faults.lost_writes) {
                    return 1;
                }
                if self.random.happens(self.faults.write_flips) {
                    data = self.flipped(&data);
                }
                let mut block = block;
                if self.random.happens(self.faults.astray) {
                    block = self.random.below(self.blocks);
                }
                self.now.insert(block, data.clone());
                self.cache.push((block, data));
            }
            Act::Flush => {
                self.flushes += 1;
                if self.random.happens(self.faults.flush_fails) {
                    return 0;
                }
                if self.ignores_flush == 0 {
                    // Only what was done before the flush was asked for is promised.
                    for (block, data) in self.cache.drain(..one.done) {
                        self.safe.insert(block, data);
                    }
                }
                for other in &mut self.waiting {
                    other.done = other.done.saturating_sub(one.done);
                }
            }
        }
        1
    }

    /// The power goes. Nothing of what was not flushed is certain.
    pub fn crash(&mut self) {
        let mut unsure = std::mem::take(&mut self.cache);
        for one in std::mem::take(&mut self.waiting) {
            if let Some(data) = one.data {
                unsure.push((one.request.block, data));
            }
        }
        // Some crashes lose nearly everything, and some nearly nothing.
        let kept = [5_000, 500, 9_500][self.random.below(3) as usize];
        for (block, data) in unsure {
            if self.random.happens(kept) {
                self.safe.insert(block, data);
            } else if self.random.happens(2_000) {
                // Only some of its sectors were written.
                let mut words = self.safe.get(&block).map_or([0; WORDS], |old| old.words);
                let sectors = self.random.number();
                for (i, word) in words.iter_mut().enumerate() {
                    if sectors >> (i / SECTOR) & 1 != 0 {
                        *word = data.words[i];
                    }
                }
                let data = Rc::new(Block { words });
                self.torn.insert(block, data.clone());
                self.safe.insert(block, data);
            }
        }
        self.now = self.safe.clone();
    }

    /// Whether a crash has left this block half written. A later write that gets lost brings
    /// it back, so the content is remembered, and not only the place.
    pub fn is_torn(&self, block: u64) -> bool {
        match (self.torn.get(&block), self.now.get(&block)) {
            (Some(torn), Some(now)) => Rc::ptr_eq(torn, now),
            _ => false,
        }
    }

    /// The program that used it was stopped, and the drive kept running. All that was written
    /// can be read, but nothing of it is certain before the next flush.
    pub fn restart(&mut self) {
        for one in std::mem::take(&mut self.waiting) {
            if let Some(data) = one.data
                && self.random.below(2) == 0
            {
                self.now.insert(one.request.block, data.clone());
                self.cache.push((one.request.block, data));
            }
        }
    }

    /// Switching off in a proper way, or asking what would be left without new writes.
    pub fn settle(&mut self) {
        self.waiting.clear();
        for (block, data) in std::mem::take(&mut self.cache) {
            self.safe.insert(block, data);
        }
        self.now = self.safe.clone();
    }

    /// Changes what is on the drive behind the back of the file system.
    pub fn plant(&mut self, block: u64, change: impl FnOnce(&mut Block)) {
        let mut data = Block { words: self.now.get(&block).map_or([0; WORDS], |old| old.words) };
        change(&mut data);
        let data = Rc::new(data);
        self.safe.insert(block, data.clone());
        self.now.insert(block, data);
    }
}
