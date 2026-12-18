//! The programs that use the file system in these tests. They only do what follows from
//! the answers they get, so they do the same on the GPU and on the processor.

use chos_disk::{Disk, Error, FILE, FOLDER, Id, PIECES, Piece, State, Who};

/// Blocks of memory for the file system: 64 MB.
pub const FRAMES: usize = 16384;
pub type Files = Disk<FRAMES>;

pub const ADMIN: Who = Who { user: 0, group: 0 };
const ANNA: Who = Who { user: 1, group: 1 };

/// What a player does.
pub mod kind {
    /// Everything there is, in a random order.
    pub const MIXED: u32 = 1;
    /// Writes a set of files again and again, each time with a new version.
    pub const VERSIONS: u32 = 2;
    /// Checks what `VERSIONS` has left.
    pub const CHECK: u32 = 3;
    /// Many small files.
    pub const SMALL: u32 = 4;
    /// One large file, in order.
    pub const WRITE: u32 = 5;
    pub const READ: u32 = 6;
}

/// Files that `VERSIONS` writes in turn.
pub const SLOTS: u64 = 300;
const SCRATCH: usize = 8192;
/// Bytes of a large file in one call.
pub const CHUNK: usize = 60 * 4096;
/// Calls for a large file in one turn.
const CHUNKS: usize = 16;
/// How many are asked for before they are needed.
const AHEAD: u64 = 64;

/// A part of a frame for many threads to fill or to check. `at` is its place in the file.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Job {
    pub piece: Piece,
    pub at: u64,
}

#[repr(C)]
pub struct Player {
    pub kind: u32,
    pub stage: u32,
    pub seed: u64,
    pub done: u64,
    pub goal: u64,
    /// The first answer that should not happen, and the stage in which it came.
    pub error: u32,
    pub error_at: u32,
    /// A sum over all answers, where the order matters.
    pub sum: u64,
    /// The versions that `CHECK` found: all below `least` are there, and none above `most`.
    pub least: u64,
    pub most: u64,
    /// After this many of [`Disk::changes`], `done` operations were complete.
    pub changes: u64,
    /// The part of a large file that was asked for last.
    pub ahead: u64,
    pub folder: Id,
    pub file: Id,
    pub ids: [Id; 32],
    pub job_count: u32,
    /// 1 if the drive may be damaged, so that any error is an answer like others.
    pub rough: u32,
    pub jobs: [Job; CHUNKS * PIECES],
    pieces: [Piece; PIECES],
    scratch: [u8; SCRATCH],
}

pub fn mix(a: u64) -> u64 {
    let mixed = (a ^ (a >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ (mixed >> 31)
}

/// The word at each place of a large file.
pub fn pattern(word: u64) -> u32 {
    (mix(word.wrapping_mul(0x9e37_79b9_7f4a_7c15)) >> 16) as u32
}

/// The size of a version of a small file: most are a few KB, as in real life.
fn size_of_version(version: u64) -> usize {
    let random = mix(version ^ 0x1234) as usize;
    if random.is_multiple_of(4) { 8 + random / 4 % 900 } else { 8 + random / 4 % (SCRATCH - 8) }
}

fn byte_of_version(version: u64, at: usize) -> u8 {
    if at < 8 {
        (version >> (8 * at)) as u8
    } else {
        (version as usize * 31 + at * 7 + (at >> 8) * 13) as u8
    }
}

/// Writes "name 123" and says how long it is.
fn numbered(out: &mut [u8; 32], name: &[u8], number: u64) -> usize {
    let mut len = chos_disk::copy(out, name);
    let (mut left, mut digits) = (number, 1);
    while left > 9 {
        (left, digits) = (left / 10, digits + 1);
    }
    let mut i = digits;
    left = number;
    while i > 0 {
        i -= 1;
        out[len + i] = b'0' + (left % 10) as u8;
        left /= 10;
    }
    len += digits;
    len
}

impl Player {
    /// The next thing to do. Runs until it has to wait, but not for too long.
    pub fn act(&mut self, disk: &mut Files, most: u32) {
        self.job_count = 0;
        if disk.state() != State::Ready || self.error != 0 {
            return;
        }
        if self.kind == kind::READ && self.stage > 0 {
            self.read_ahead(disk);
        }
        let mut count = 0;
        while count < most && !self.is_done() {
            let before = self.done;
            let result = match self.kind {
                kind::MIXED => self.mixed(disk),
                kind::VERSIONS => self.version(disk),
                kind::CHECK => self.check(disk),
                kind::SMALL => self.small(disk),
                kind::WRITE => self.large_write(disk),
                kind::READ => self.large_read(disk),
                _ => return,
            };
            match result {
                Ok(()) => {}
                Err(Error::Later) => return,
                Err(error) => {
                    (self.error, self.error_at) = (error as u32, self.stage);
                    return;
                }
            }
            if self.done != before {
                self.changes = disk.changes();
            }
            count += 1;
        }
    }

    pub fn is_done(&self) -> bool {
        self.done >= self.goal
    }

    /// The answer is part of the sum. Errors are fine here, except for a few.
    fn note(&mut self, result: Result<(), Error>) -> Result<(), Error> {
        let code = match result {
            Ok(()) => 0,
            Err(Error::Later) => return Err(Error::Later),
            Err(error @ (Error::Damaged | Error::Stopped)) if self.rough == 0 => return Err(error),
            Err(error) => error as u64,
        };
        self.sum = mix(self.sum.rotate_left(9) ^ code);
        Ok(())
    }

    /// One random operation. The random numbers follow from how many there were, so a call
    /// that has to wait is repeated in exactly the same way.
    fn mixed(&mut self, disk: &mut Files) -> Result<(), Error> {
        let random = mix(self.seed ^ self.done.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let part = |from: u32, below: u64| (random >> from) % below;
        let slot = part(8, 32) as usize;
        let other = part(16, 32) as usize;
        let who = if part(24, 4) == 0 { ANNA } else { ADMIN };
        let its = self.ids[slot];
        let folder = if part(26, 3) == 0 { Id::TOP } else { self.ids[other] };
        let mut name = [0; 32];
        let len = numbered(&mut name, b"Name ", part(32, 40));
        let name = &name[..len];
        match part(40, 100) {
            0..=19 => {
                let what = if part(30, 3) == 0 { FOLDER } else { FILE };
                let made = disk.create(who, folder, name, what);
                if let Ok(id) = made {
                    self.ids[slot] = id;
                }
                self.note(made.map(|_| ()))?;
            }
            20..=49 => {
                let size = match disk.info(its) {
                    Ok(info) => info.size,
                    Err(Error::Later) => return Err(Error::Later),
                    Err(_) => 0,
                };
                let at = if part(50, 2) == 0 { size } else { part(44, size + 1) };
                let count = 1 + part(20, SCRATCH as u64 - 1) as usize;
                for i in 0..count {
                    self.scratch[i] = byte_of_version(random, i);
                }
                let result = disk.write(who, its, at, &self.scratch[..count]);
                self.note(result)?;
            }
            50..=64 => {
                let result = disk.read(who, its, part(50, 20_000), &mut self.scratch);
                if let Ok(count) = result {
                    for i in 0..count {
                        self.sum = self.sum.rotate_left(5) ^ self.scratch[i] as u64;
                    }
                }
                self.note(result.map(|_| ()))?;
            }
            65..=69 => {
                let result = disk.cut_to(who, its, part(50, 3000));
                self.note(result)?;
            }
            70..=76 => {
                let result = disk.move_to(who, its, folder, name, part(52, 2) == 0);
                self.note(result)?;
            }
            77..=80 => {
                let result = disk.copy_tree(who, its, folder, name);
                self.note(result.map(|_| ()))?;
            }
            81..=85 => {
                let result = disk.recycle(who, its);
                self.note(result)?;
            }
            86..=88 => {
                let result = disk.restore(who, its);
                self.note(result)?;
            }
            89..=94 => {
                let result = disk.remove_tree(who, its);
                self.note(result)?;
            }
            95 => {
                let result = disk.snapshot(ADMIN, b"a snapshot");
                self.note(result.map(|_| ()))?;
            }
            96 => {
                let result = match disk.next_snapshot(0) {
                    Ok(Some(old)) => disk.delete_snapshot(ADMIN, old.number),
                    Ok(None) => Ok(()),
                    Err(error) => Err(error),
                };
                self.note(result)?;
            }
            97 => {
                let result = disk.save();
                self.note(result)?;
            }
            _ => {
                let first = disk.first(who, folder);
                if let Ok(id) = first {
                    self.ids[slot] = if id.exists() { id } else { self.ids[slot] };
                }
                self.note(first.map(|_| ()))?;
            }
        }
        self.done += 1;
        Ok(())
    }

    /// Writes one version under another name, and then puts it in the place of the old one.
    /// So the old one is there until the new one is complete.
    fn version(&mut self, disk: &mut Files) -> Result<(), Error> {
        let version = self.done;
        match self.stage {
            0 => {
                // Left from a run that was killed.
                match disk.find(ADMIN, Id::TOP, b"/new") {
                    Ok(id) => disk.remove(ADMIN, id)?,
                    Err(Error::NotFound) => {}
                    Err(error) => return Err(error),
                }
                self.stage = 1;
            }
            1 => {
                self.file = disk.create(ADMIN, Id::TOP, b"new", FILE)?;
                self.stage = 2;
            }
            2 => {
                let size = size_of_version(version);
                for i in 0..size {
                    self.scratch[i] = byte_of_version(version, i);
                }
                disk.write(ADMIN, self.file, 0, &self.scratch[..size])?;
                self.stage = 3;
            }
            _ => {
                let mut name = [0; 32];
                let len = numbered(&mut name, b"slot ", version % SLOTS);
                disk.move_to(ADMIN, self.file, Id::TOP, &name[..len], true)?;
                (self.stage, self.done) = (1, self.done + 1);
            }
        }
        Ok(())
    }

    /// Reads one slot, and checks every byte. At the end, the versions must be those of one
    /// moment: no file may be older than its place in the order allows.
    fn check(&mut self, disk: &mut Files) -> Result<(), Error> {
        let slot = self.done;
        let mut name = [0; 32];
        let len = numbered(&mut name, b"/slot ", slot);
        let file = match disk.find(ADMIN, Id::TOP, &name[..len]) {
            Ok(id) => id,
            Err(Error::NotFound) => {
                // Never written, so the run had not come further than this.
                self.most = if self.most < slot { self.most } else { slot };
                self.done += 1;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let count = disk.read(ADMIN, file, 0, &mut self.scratch)?;
        let mut version = 0;
        for i in 0..8 {
            version |= (self.scratch[i] as u64) << (8 * i);
        }
        let mut good = count == size_of_version(version) && version % SLOTS == slot;
        for i in 0..count {
            good &= self.scratch[i] == byte_of_version(version, i);
        }
        if !good {
            return Err(Error::Damaged);
        }
        // This one is there, and the next one for this slot is not.
        self.least = if self.least > version + 1 { self.least } else { version + 1 };
        let next = version + SLOTS;
        self.most = if self.most < next { self.most } else { next };
        self.done += 1;
        Ok(())
    }

    /// Small files in folders of 256, written once.
    fn small(&mut self, disk: &mut Files) -> Result<(), Error> {
        let mut name = [0; 32];
        match self.stage {
            0 => {
                let len = numbered(&mut name, b"folder ", self.seed * 10_000 + self.done / 256);
                self.folder = disk.create(ADMIN, Id::TOP, &name[..len], FOLDER)?;
                self.stage = 1;
            }
            1 => {
                let len = numbered(&mut name, b"file ", self.done);
                self.file = disk.create(ADMIN, self.folder, &name[..len], FILE)?;
                self.stage = 2;
            }
            _ => {
                let count = self.seed as usize;
                for i in 0..count {
                    self.scratch[i] = byte_of_version(self.done, i);
                }
                disk.write(ADMIN, self.file, 0, &self.scratch[..count])?;
                self.done += 1;
                self.stage = self.done.is_multiple_of(256) as u32 ^ 1;
            }
        }
        Ok(())
    }

    /// `done` and `goal` are calls of [`CHUNK`] bytes.
    fn large_write(&mut self, disk: &mut Files) -> Result<(), Error> {
        if self.stage == 0 {
            self.file = disk.create(ADMIN, Id::TOP, b"large", FILE)?;
            self.stage = 1;
            return Ok(());
        }
        if self.job_count as usize + PIECES > self.jobs.len() {
            return Err(Error::Later);
        }
        let at = self.done * CHUNK as u64;
        let used = disk.plan_write(ADMIN, self.file, at, CHUNK, &mut self.pieces)?;
        self.list_jobs(at, used);
        Ok(())
    }

    /// Asks for the next parts early, so that the drive always has something to do.
    fn read_ahead(&mut self, disk: &mut Files) {
        let mut at = if self.ahead > self.done { self.ahead } else { self.done };
        let mut missed = 0;
        for _ in 0..CHUNKS {
            if at >= self.done + AHEAD || at >= self.goal {
                break;
            }
            // Also the ones after one that was missed, so that more is on its way at once.
            missed |= disk.read_ahead(self.file, at * CHUNK as u64, CHUNK).is_err() as u32;
            at += 1;
            if missed == 0 {
                self.ahead = at;
            }
        }
    }

    fn large_read(&mut self, disk: &mut Files) -> Result<(), Error> {
        if self.stage == 0 {
            self.file = disk.find(ADMIN, Id::TOP, b"/large")?;
            self.stage = 1;
            return Ok(());
        }
        if self.job_count as usize + PIECES > self.jobs.len() {
            return Err(Error::Later);
        }
        let at = self.done * CHUNK as u64;
        let used = disk.plan_read(ADMIN, self.file, at, CHUNK, &mut self.pieces)?;
        self.list_jobs(at, used);
        Ok(())
    }

    fn list_jobs(&mut self, mut at: u64, used: usize) {
        for i in 0..used {
            let piece = self.pieces[i];
            self.jobs[self.job_count as usize] = Job { piece, at };
            self.job_count += 1;
            at += piece.count as u64;
        }
        self.done += 1;
    }
}
