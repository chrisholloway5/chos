//! The blocks that are in memory, and the queue of reads and writes.
//!
//! Everything is read into a frame, hashed, and compared with the checksum that the level
//! above holds. Only then can anyone see it. If it is wrong, the second copy is tried, and
//! a good one repairs the bad one.

use crate::disk::{Disk, State};
use crate::error::Error;
use crate::hash::{Sum, same};

pub(crate) const NONE: u32 = u32::MAX;
/// How often the same copy is read or written before it counts as failed.
const TRIES: u32 = 2;

/// What a frame holds, and what its two key numbers mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Kind {
    Empty = 0,
    /// A node: its first address.
    Node,
    /// A block of a file, as it is on the drive: its address.
    Data,
    /// A block of a file that is not saved yet: file, and number in the file.
    Page,
    /// A block of the space map: level, number.
    Map,
    /// The same, as it was at the last save.
    OldMap,
    /// A place for a head.
    Head,
    /// One copy of a block, for checking the drive: its address, and the save.
    Probe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Phase {
    Empty = 0,
    Reading,
    /// Read, and waiting to be hashed.
    Checking,
    Clean,
    /// No copy is good.
    Bad,
    /// Good, while the bad copy is written again.
    Mending,
    /// Changed since the last save.
    Dirty,
    /// About to be written, and waiting to be hashed. Must not change any more.
    Sealing,
    Writing,
}

/// The lists that a frame can be in, one at a time.
pub(crate) mod list {
    pub const NONE: u32 = 0;
    pub const FREE: u32 = 1;
    pub const READ: u32 = 2;
    pub const WRITE: u32 = 3;
    pub const HASH: u32 = 4;
    pub const PAGES: u32 = 5;
    /// Clean frames. Those that were not used for long come first.
    pub const AGED: u32 = 6;
    /// Changed blocks of the space map, by level.
    pub const MAP: u32 = 8;
    /// Changed nodes, by tree and level.
    pub const NODES: u32 = 16;
    pub const COUNT: usize = 16 + 8 * 3;
}

/// What is known about one block of memory. Things that are used together lie together,
/// because the GPU reads 32 bytes at a time.
#[derive(Clone, Copy)]
#[repr(C, align(128))]
pub(crate) struct Frame {
    pub a: u64,
    pub b: u64,
    pub kind: Kind,
    /// The next frame in the same bucket.
    pub chain: u32,
    pub phase: Phase,
    /// The last step that used it, and what that was when it went into its list.
    pub used_at: u32,

    pub seen_at: u32,
    pub list: u32,
    pub next: u32,
    pub prev: u32,
    /// Copies that must be written, one bit each, and those that the drive is busy with.
    pub todo: u32,
    pub busy: u32,
    /// The copy that is being read, and those that were wrong.
    pub copy: u32,
    pub wrong: u32,

    pub addr: [u64; 2],
    /// What the checksum must be, or what it is.
    pub check: Sum,

    pub birth: u64,
    pub level: u32,
    /// Which tree a changed node belongs to.
    pub tree: u32,
    pub tries: u32,
    /// Bits of the space map: how many are free.
    pub free: u32,
    /// The save during which it was asked for, or its lowest bits.
    pub asked_in: u32,
}

impl Frame {
    pub const EMPTY: Frame = Frame {
        a: 0,
        b: 0,
        addr: [0; 2],
        birth: 0,
        kind: Kind::Empty,
        phase: Phase::Empty,
        check: [0; 4],
        level: 0,
        tree: 0,
        list: list::NONE,
        next: NONE,
        prev: NONE,
        chain: NONE,
        used_at: 0,
        seen_at: 0,
        todo: 0,
        busy: 0,
        copy: 0,
        wrong: 0,
        tries: 0,
        free: 0,
        asked_in: 0,
    };

    pub(crate) fn can_go(&self, step: u32, epoch: u64, saving: bool) -> bool {
        // A page is not on the drive yet as far as the tree knows.
        let done = matches!(self.phase, Phase::Clean | Phase::Bad) && self.kind != Kind::Page;
        // While saving, the levels above still need the checksums of new nodes.
        let needed = saving && self.kind == Kind::Node && self.birth == epoch;
        done && self.busy == 0 && self.list == list::AGED && self.used_at != step && !needed
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct List {
    pub first: u32,
    pub last: u32,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Act {
    Read = 0,
    Write = 1,
    /// Everything that was written before must survive a power cut from now on.
    Flush = 2,
}

/// Something for the drive to do. Requests may be carried out in any order.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Request {
    pub act: Act,
    /// Which frame to read into or write from: see [`Disk::block`].
    pub frame: u32,
    pub block: u64,
    /// Give this back to [`Disk::finished`].
    pub tag: u32,
    pub spare: u32,
}

impl Request {
    pub const NONE: Request = Request { act: Act::Read, frame: 0, block: 0, tag: 0, spare: 0 };
}

const FLUSH_TAG: u32 = u32::MAX;
const SECOND: u32 = 1 << 31;
/// How many requests may wait to be taken.
pub const OUTBOX: usize = 1024;

impl<const F: usize> Disk<F> {
    // ---- Lists ----

    /// Puts a frame at the end of a list, and takes it out of the one that it was in.
    pub(crate) fn push(&mut self, list: u32, frame: u32) {
        self.unlist(frame);
        let last = self.lists[list as usize].last;
        let this = &mut self.frames[frame as usize];
        (this.list, this.next, this.prev) = (list, NONE, last);
        if last == NONE {
            self.lists[list as usize].first = frame;
        } else {
            self.frames[last as usize].next = frame;
        }
        self.lists[list as usize].last = frame;
        self.lists[list as usize].count += 1;
    }

    /// Takes a frame out of the list that it is in, if any.
    pub(crate) fn unlist(&mut self, frame: u32) {
        let Frame { list, next, prev, .. } = self.frames[frame as usize];
        if list == list::NONE {
            return;
        }
        if prev == NONE {
            self.lists[list as usize].first = next;
        } else {
            self.frames[prev as usize].next = next;
        }
        if next == NONE {
            self.lists[list as usize].last = prev;
        } else {
            self.frames[next as usize].prev = prev;
        }
        self.lists[list as usize].count -= 1;
        self.frames[frame as usize].list = list::NONE;
    }

    pub(crate) fn pop(&mut self, list: u32) -> u32 {
        let first = self.lists[list as usize].first;
        if first != NONE {
            self.unlist(first);
        }
        first
    }

    pub(crate) fn listed(&self, list: u32) -> u32 {
        self.lists[list as usize].count
    }

    // ---- Finding frames ----

    fn bucket(kind: Kind, a: u64, b: u64) -> usize {
        // Neighbours on the drive or in a file get neighbouring buckets, because memory that
        // lies together is read together.
        const NEAR: u64 = 64;
        let (far_a, far_b) = (a / NEAR, b / NEAR);
        let mixed = (far_a ^ ((kind as u64) << 56)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mixed = (mixed ^ far_b).wrapping_mul(0xff51_afd7_ed55_8ccd);
        ((mixed >> 32) as usize + ((a + b) % NEAR) as usize) % (4 * F)
    }

    pub(crate) fn lookup(&self, kind: Kind, a: u64, b: u64) -> u32 {
        let bucket = Self::bucket(kind, a, b);
        let mut at = self.buckets[bucket / 4][bucket % 4];
        while at != NONE {
            let frame = &self.frames[at as usize];
            if frame.a == a && frame.b == b && frame.kind == kind {
                return at;
            }
            at = frame.chain;
        }
        NONE
    }

    pub(crate) fn set_key(&mut self, frame: u32, kind: Kind, a: u64, b: u64) {
        self.drop_key(frame);
        let bucket = Self::bucket(kind, a, b);
        let this = &mut self.frames[frame as usize];
        (this.kind, this.a, this.b) = (kind, a, b);
        this.chain = self.buckets[bucket / 4][bucket % 4];
        self.buckets[bucket / 4][bucket % 4] = frame;
    }

    fn drop_key(&mut self, frame: u32) {
        let Frame { kind, a, b, chain, .. } = self.frames[frame as usize];
        if kind == Kind::Empty {
            return;
        }
        let bucket = Self::bucket(kind, a, b);
        let mut at = self.buckets[bucket / 4][bucket % 4];
        if at == frame {
            self.buckets[bucket / 4][bucket % 4] = chain;
        } else {
            while self.frames[at as usize].chain != frame {
                at = self.frames[at as usize].chain;
            }
            self.frames[at as usize].chain = chain;
        }
        self.frames[frame as usize].kind = Kind::Empty;
    }

    /// Forgets what is in a frame. Nobody may be reading or writing it.
    pub(crate) fn let_go(&mut self, frame: u32) {
        self.unlist(frame);
        self.drop_key(frame);
        self.frames[frame as usize] = Frame::EMPTY;
        self.push(list::FREE, frame);
    }

    /// Nothing is going on with this frame any more, so it can be forgotten some time.
    pub(crate) fn at_rest(&mut self, frame: u32) {
        let this = &mut self.frames[frame as usize];
        // It gets a second round in the list. What was read ahead would be forgotten before
        // anyone has used it otherwise.
        this.seen_at = this.used_at.wrapping_sub(1);
        self.push(list::AGED, frame);
    }

    /// An empty frame, in no list. Forgets something that was not used for long.
    pub(crate) fn grab(&mut self) -> Result<u32, Error> {
        if self.listed(list::FREE) == 0 {
            self.forget_old()?;
        }
        let frame = self.pop(list::FREE);
        self.frames[frame as usize].used_at = self.step;
        Ok(frame)
    }

    /// Forgets the first in the list that was not used since it was put there. The others
    /// go to the end.
    fn forget_old(&mut self) -> Result<(), Error> {
        let saving = self.is_saving();
        for _ in 0..2 * self.listed(list::AGED) {
            let frame = self.lists[list::AGED as usize].first;
            let this = &self.frames[frame as usize];
            if this.seen_at == this.used_at && this.can_go(self.step, self.epoch, saving) {
                self.let_go(frame);
                return Ok(());
            }
            self.frames[frame as usize].seen_at = self.frames[frame as usize].used_at;
            self.push(list::AGED, frame);
        }
        // Saving makes frames clean, so that they can be used again.
        self.want_save = 1;
        Err(Error::Later)
    }

    /// Makes sure that nothing in memory belongs to an address that is given out again.
    /// Says 1 if the drive is still busy with it, so that it cannot be used yet.
    pub(crate) fn forget_address(&mut self, addr: u64) -> u32 {
        for kind in [Kind::Node, Kind::Data] {
            let frame = self.lookup(kind, addr, 0);
            if frame != NONE {
                let this = &self.frames[frame as usize];
                if this.busy != 0 || !matches!(this.phase, Phase::Clean | Phase::Bad) {
                    return 1;
                }
                self.let_go(frame);
            }
        }
        0
    }

    // ---- Reading ----

    /// Starts to read a block. `addr` has a 0 for a copy that does not exist.
    pub(crate) fn read_in(
        &mut self,
        kind: Kind,
        (a, b): (u64, u64),
        addr: [u64; 2],
        check: Sum,
        level: u32,
    ) -> Result<u32, Error> {
        let frame = self.grab()?;
        self.set_key(frame, kind, a, b);
        let this = &mut self.frames[frame as usize];
        (this.addr, this.check, this.level) = (addr, check, level);
        this.asked_in = self.epoch as u32;
        this.phase = Phase::Reading;
        self.push(list::READ, frame);
        Ok(frame)
    }

    /// `Ok` if the contents of a frame can be used now.
    pub(crate) fn ready(&mut self, frame: u32) -> Result<(), Error> {
        let this = &mut self.frames[frame as usize];
        this.used_at = self.step;
        match this.phase {
            Phase::Clean | Phase::Dirty | Phase::Sealing | Phase::Writing => Ok(()),
            Phase::Bad => Err(Error::Damaged),
            Phase::Empty | Phase::Reading | Phase::Checking | Phase::Mending => Err(Error::Later),
        }
    }

    /// The hash of something that was read is known.
    pub(crate) fn checked(&mut self, frame: u32, sum: &Sum) {
        let i = frame as usize;
        let good = same(sum, &self.frames[i].check) && self.makes_sense(frame);
        if !good {
            self.frames[i].wrong |= 1 << self.frames[i].copy;
            self.try_again(frame);
            return;
        }
        let this = &mut self.frames[i];
        this.phase = Phase::Clean;
        let wrong = this.wrong & !(1 << this.copy);
        // The block may belong to something else after a save. So this has to begin and
        // end between two saves, and saving waits for it.
        let in_time = this.asked_in == self.epoch as u32 && !self.is_saving();
        if wrong != 0 && in_time && self.state == State::Ready && self.read_only == 0 {
            let this = &mut self.frames[i];
            this.todo = wrong;
            this.phase = Phase::Mending;
            this.tries = 0;
            self.mended += 1;
            self.unwritten += 1;
            self.push(list::WRITE, frame);
        } else {
            self.at_rest(frame);
        }
    }

    /// Reads the other copy, or the same one once more.
    fn try_again(&mut self, frame: u32) {
        let this = &mut self.frames[frame as usize];
        this.tries += 1;
        let copies = if this.addr[1] != 0 { 2 } else { 1 };
        if this.tries >= TRIES * copies {
            this.phase = Phase::Bad;
            self.damaged += (this.kind != Kind::Probe) as u32;
            self.at_rest(frame);
            return;
        }
        if copies == 2 {
            this.copy ^= 1;
        }
        this.phase = Phase::Reading;
        self.push(list::READ, frame);
    }

    // ---- Writing ----

    /// Writes a frame to its places. Its contents must not change until that is done.
    pub(crate) fn write_out(&mut self, frame: u32) {
        let this = &mut self.frames[frame as usize];
        this.phase = Phase::Writing;
        this.todo = if this.addr[1] != 0 { 3 } else { 1 };
        this.tries = 0;
        self.unwritten += 1;
        self.push(list::WRITE, frame);
    }

    fn written(&mut self, frame: u32) {
        let this = &mut self.frames[frame as usize];
        if this.phase == Phase::Writing || this.phase == Phase::Mending {
            this.phase = Phase::Clean;
            self.unwritten -= 1;
            if self.frames[frame as usize].kind != Kind::Page {
                self.at_rest(frame);
            }
        }
    }

    // ---- The queue ----

    /// Moves what has to be read and written into the queue, as far as there is room.
    pub(crate) fn fill_outbox(&mut self) {
        if self.want_flush == 1 && self.room_in_outbox() > 0 {
            self.want_flush = 2;
            self.send(Request { act: Act::Flush, tag: FLUSH_TAG, ..Request::NONE });
        }
        while self.room_in_outbox() > 0 && self.listed(list::READ) > 0 {
            let frame = self.pop(list::READ);
            let this = &mut self.frames[frame as usize];
            let copy = this.copy;
            this.busy = 1 << copy;
            let block = this.addr[copy as usize];
            self.send(Request { act: Act::Read, frame, block, tag: tag(frame, copy), spare: 0 });
        }
        while self.room_in_outbox() > 1 && self.listed(list::WRITE) > 0 {
            let frame = self.pop(list::WRITE);
            for copy in 0..2 {
                let this = &mut self.frames[frame as usize];
                if this.todo >> copy & 1 != 0 {
                    this.todo &= !(1 << copy);
                    this.busy |= 1 << copy;
                    let block = this.addr[copy as usize];
                    let tag = tag(frame, copy);
                    self.send(Request { act: Act::Write, frame, block, tag, spare: 0 });
                }
            }
        }
    }

    fn room_in_outbox(&self) -> u32 {
        OUTBOX as u32 - self.made.wrapping_sub(self.taken)
    }

    fn send(&mut self, request: Request) {
        self.outbox[self.made as usize % OUTBOX] = request;
        self.made = self.made.wrapping_add(1);
    }

    /// The next thing for the drive to do, or nothing at the moment. When it is done, call
    /// [`Disk::finished`].
    pub fn take_request(&mut self) -> Option<Request> {
        if self.made == self.taken {
            return None;
        }
        let request = self.outbox[self.taken as usize % OUTBOX];
        self.taken = self.taken.wrapping_add(1);
        Some(request)
    }

    /// The drive has answered a request: `ok` is 1, or 0 if it failed. Answers may come in
    /// any order.
    pub fn finished(&mut self, tag: u32, ok: u32) {
        if tag == FLUSH_TAG {
            if self.want_flush == 2 {
                self.want_flush = 0;
                if ok == 0 {
                    // A drive may have dropped what it could not save, and say that all
                    // is well the next time. So this save can no longer be completed.
                    self.stop();
                }
            }
            return;
        }
        let (frame, copy) = (tag & !SECOND, tag >> 31);
        if frame as usize >= F || self.frames[frame as usize].busy >> copy & 1 == 0 {
            return;
        }
        let this = &mut self.frames[frame as usize];
        this.busy &= !(1 << copy);
        if this.phase == Phase::Reading {
            if ok == 0 {
                this.wrong |= 1 << copy;
                // Or it could look like a place that was never used.
                self.blocks[frame as usize].words[0] = !0;
                self.try_again(frame);
                return;
            }
            this.phase = Phase::Checking;
            if this.kind == Kind::Head || this.level == crate::scrub::HEAD {
                self.take_sum(frame);
            }
            self.push(list::HASH, frame);
            return;
        }
        if ok == 0 {
            this.tries += 1;
            if this.tries > 2 * TRIES {
                if this.phase == Phase::Mending {
                    // The good copy is still there.
                    self.written(frame);
                } else {
                    self.stop();
                }
                return;
            }
            this.todo |= 1 << copy;
            if this.list == list::NONE {
                self.push(list::WRITE, frame);
            }
            return;
        }
        if this.busy == 0 && this.todo == 0 {
            self.written(frame);
        }
    }
}

fn tag(frame: u32, copy: u32) -> u32 {
    frame | copy << 31
}
