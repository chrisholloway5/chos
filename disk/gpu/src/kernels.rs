//! The half that runs on the GPU. One thread decides, and many hash, copy and fill. Every
//! start ends well within 100 ms, because Windows resets a GPU that looks stuck for two
//! seconds.

use chos_disk::{
    Act, BLOCK_BYTES, Block, OUTBOX, PARTS, Request, State, WORDS, hash_join, hash_part,
};
use chos_disk::{Part, Sum};
use cuda_device::debug::globaltimer;
use cuda_device::{cuda_module, kernel, thread};

use crate::player::{Files, Player, pattern};

/// What the GPU tells the helper, and what it hears from it. It is in the PC's memory.
#[repr(C)]
pub struct Mail {
    /// Seconds since 1970, UTC.
    pub now: u64,
    /// Answers to requests of the last turn: which, and 1 if it worked.
    pub answer_count: u32,
    /// What the player may do in one turn.
    pub most: u32,
    pub answers: [[u32; 2]; OUTBOX],
    pub requests: [Request; OUTBOX],
    pub request_count: u32,
    /// Blocks to hash now, and pieces to fill or to check.
    pub hash_count: u32,
    pub job_count: u32,
    pub state: u32,
    pub trouble: u32,
    pub player_error: u32,
    pub player_stage: u32,
    /// 1 when the file system was closed properly.
    pub closed: u32,
    pub done: u64,
    /// So many operations of the player are safe from a power cut.
    pub safe: u64,
    pub changes: u64,
    pub safe_changes: u64,
    pub sum: u64,
    pub wrong: u64,
    /// For knowing which operations are safe: after `marks[i][0]` changes, `marks[i][1]`
    /// operations were complete.
    pub marks: [[u64; 2]; 64],
    pub mark: u32,
    /// 1 to close and 2 to save when the player is done. 3 to save now.
    pub wish: u32,
    /// How long the last `decide` ran on the GPU, and the longest one, in nanoseconds.
    pub took: u64,
    pub longest: u64,
}

impl Mail {
    /// What the one thread that decides does in a turn. `answers` are in video memory,
    /// because reading from the PC's memory one by one takes long.
    pub fn turn(&mut self, disk: &mut Files, player: &mut Player, answers: &[[u32; 2]; OUTBOX]) {
        disk.now = self.now;
        for &[tag, ok] in answers.iter().take(self.answer_count as usize) {
            disk.finished(tag, ok);
        }
        disk.turn();
        let mut count = 0;
        while count < OUTBOX {
            let Some(request) = disk.take_request() else { break };
            self.requests[count] = request;
            count += 1;
        }
        (self.request_count, self.hash_count) = (count as u32, disk.jobs() as u32);
        player.act(disk, self.most);
        if self.wish == 1 && player.is_done() && player.error == 0 && disk.close().is_ok() {
            self.closed = 1;
        }
        if (self.wish == 2 && player.is_done()) || self.wish == 3 {
            let _ = disk.save();
        }
        self.job_count = player.job_count;
        self.report(disk, player);
    }

    fn report(&mut self, disk: &mut Files, player: &Player) {
        self.state = disk.state() as u32;
        self.trouble = disk.trouble().map_or(0, |error| error as u32);
        (self.player_error, self.player_stage) = (player.error, player.error_at);
        (self.done, self.sum) = (player.done, player.sum);
        (self.changes, self.safe_changes) = (disk.changes(), disk.safe_changes());
        // Remember now and then how far it was, to know later what is safe.
        let last = self.marks[(self.mark as usize + 63) % 64];
        if player.done != last[1] {
            self.marks[self.mark as usize % 64] = [player.changes, player.done];
            self.mark = (self.mark + 1) % 64;
        }
        for mark in &self.marks {
            if mark[0] <= self.safe_changes && mark[1] > self.safe {
                self.safe = mark[1];
            }
        }
        if disk.state() == State::Closed {
            self.safe = player.done;
        }
    }
}

/// The contents of the frames.
fn blocks(disk: *mut Files) -> *mut Block {
    disk.wrapping_byte_add(Files::BLOCKS_AT).cast()
}

#[cuda_module]
pub mod gpu {
    use super::*;

    /// Makes a new file system, or opens the one that is on the drive. `words` are random.
    ///
    /// # Safety
    /// All pointers are valid, and nobody else uses them at the same time.
    #[kernel]
    pub unsafe fn start(
        disk: *mut Files,
        mail: *mut Mail,
        blocks: u64,
        words: *const [u32; 4],
        make: u32,
    ) {
        // SAFETY: the caller promises it.
        let (disk, mail, words) = unsafe { (&mut *disk, &mut *mail, *words) };
        let result = if make != 0 {
            disk.format(blocks, words, mail.now)
        } else {
            disk.open(blocks, words[0], mail.now, 0)
        };
        mail.trouble = result.err().map_or(0, |error| error as u32);
        mail.state = disk.state() as u32;
    }

    /// One turn, by one thread.
    ///
    /// # Safety
    /// All pointers are valid, and nobody else uses them at the same time.
    #[kernel]
    pub unsafe fn decide(
        disk: *mut Files,
        player: *mut Player,
        mail: *mut Mail,
        answers: *const [[u32; 2]; OUTBOX],
    ) {
        // SAFETY: the caller promises it.
        let (disk, player, mail) = unsafe { (&mut *disk, &mut *player, &mut *mail) };
        let start = globaltimer();
        // SAFETY: as above.
        mail.turn(disk, player, unsafe { &*answers });
        mail.took = globaltimer().wrapping_sub(start);
        if mail.took > mail.longest {
            mail.longest = mail.took;
        }
    }

    /// Hashes the blocks that `decide` has listed. Four threads share one block, and the
    /// first of them puts the parts together.
    ///
    /// # Safety
    /// All pointers are valid, and nobody else uses them at the same time.
    #[kernel]
    pub unsafe fn hash(disk: *mut Files, count: u32) {
        let index = thread::index_1d().get();
        let (job, part) = (index / PARTS, index % PARTS);
        if job < count as usize {
            // SAFETY: the caller promises that the pointer is valid. Each thread writes only
            // its own part, and reads blocks that nobody changes now.
            unsafe {
                let frame = disk.byte_add(Files::FRAMES_AT).cast::<u32>().add(job).read();
                let block = blocks(disk).add(frame as usize);
                let parts = disk.byte_add(Files::PARTS_AT).cast::<Part>();
                parts.add(index).write(hash_part(&*block, part));
            }
        }
        thread::sync_threads();
        if job < count as usize && part == 0 {
            // SAFETY: as above. The parts are complete, because all threads of a group have
            // waited for each other.
            unsafe {
                let parts = disk.byte_add(Files::PARTS_AT).cast::<[Part; PARTS]>().add(job);
                let sums = disk.byte_add(Files::SUMS_AT).cast::<Sum>();
                sums.add(job).write(hash_join(&*parts));
            }
        }
    }

    /// Copies blocks between video memory and the PC's memory: to be written (1), or after
    /// they were read (0). Each thread copies some words of one block. The answers come along
    /// with what was read.
    ///
    /// # Safety
    /// All pointers are valid, and nobody else uses them at the same time.
    #[kernel]
    pub unsafe fn carry(
        disk: *mut Files,
        mail: *const Mail,
        data: *mut Block,
        answers: *mut [u32; 2],
        count: u32,
        out: u32,
    ) {
        const SHARE: usize = WORDS / 2 / 64;
        let index = thread::index_1d().get();
        let (at, lane) = (index / 64, index % 64);
        if at >= count as usize {
            return;
        }
        // SAFETY: the caller promises it. Every thread has its own words.
        unsafe {
            let request = (&raw const (*mail).requests).cast::<Request>().add(at).read();
            if out == 0 && lane == 0 {
                let answer = (&raw const (*mail).answers).cast::<[u32; 2]>().add(at).read();
                answers.add(at).write(answer);
            }
            let near = blocks(disk).add(request.frame as usize).cast::<u64>();
            let far = data.add(at).cast::<u64>();
            let (from, to, wanted) =
                if out != 0 { (near, far, Act::Write) } else { (far, near, Act::Read) };
            if request.act == wanted {
                for i in 0..SHARE {
                    let word = lane + 64 * i;
                    to.add(word).write(from.add(word).read());
                }
            }
        }
    }

    /// Fills the pieces of a large file that `decide` has listed, or checks them (0) and
    /// counts the words that are wrong.
    ///
    /// # Safety
    /// All pointers are valid, and nobody else uses them at the same time.
    #[kernel]
    pub unsafe fn bulk(
        disk: *mut Files,
        player: *const Player,
        wrong: *mut u32,
        count: u32,
        fill: u32,
    ) {
        let index = thread::index_1d().get();
        let (at, lane) = (index / 64, index % 64);
        if at >= count as usize {
            return;
        }
        // SAFETY: the caller promises it. Every thread has its own words.
        unsafe {
            let job = (&raw const (*player).jobs).cast::<crate::player::Job>().add(at).read();
            let words = blocks(disk).add(job.piece.frame as usize).cast::<u32>();
            // Large files are written in whole blocks here.
            let mut bad = 0;
            for i in 0..BLOCK_BYTES / 4 / 64 {
                let word = lane + 64 * i;
                let expected = pattern(job.at / 4 + word as u64);
                if fill != 0 {
                    words.add(word).write(expected);
                } else {
                    bad += (words.add(word).read() != expected) as u32;
                }
            }
            if fill == 0 {
                *wrong.add(index) = bad;
            }
        }
    }
}
