//! Where a new program goes, and how its queues begin.
//!
//! A program stays in its group until it ends. Its handles, channels, tasks and memory are
//! in that group's tables, and others hold numbers that say which group to ask. To move
//! it, all of those would have to change at the same moment, also in programs that
//! only got a copy of a copy. So the place is chosen well once, by load.

use chos_abi::ring::{Ring, SLOTS};

use crate::kernel::{Kernel, Port};
use crate::program::NONE;
use crate::random::Run;
use crate::{CHANNELS, Limits, TASKS};

/// What a program counts for while nobody knows how busy it will be: as much as if it
/// asked for something 50,000 times a second.
const UNKNOWN: u64 = 5000;
/// Only if there is no other place: its group has less free memory than it may use.
const CROWDED: u64 = 1 << 40;

impl Kernel {
    /// How busy this group is, or `None` if there is no room for such a program.
    pub fn load_for(&self, limits: &Limits) -> Option<u64> {
        let (mut tasks, mut channels, mut pages) = (limits.tasks, limits.channels, 0);
        let mut has_number = false;
        for program in &self.programs {
            if program.state == NONE {
                has_number = true;
            } else {
                tasks += program.limits.tasks;
                channels += program.limits.channels;
                pages += program.pages_held;
            }
        }
        if !has_number || tasks as usize > TASKS || channels as usize > CHANNELS {
            return None;
        }
        let free = self.pages.count.saturating_sub(pages);
        let crowded = if free < limits.pages { CROWDED } else { 0 };
        let known = self.work_before.max(self.work);
        Some(known + self.running_programs.count_ones() as u64 * UNKNOWN + crowded)
    }

    /// Something that took the kernel about this long, in us.
    pub(crate) fn worked(&mut self, us: u64) {
        self.work += us;
    }

    /// The name of a program of this group: its number among all programs and, above that,
    /// how many have had that number. So nobody can mistake a later one for it.
    pub fn name_of(&self, program: usize) -> u64 {
        (self.programs[program].starts as u64) << 32 | self.number_of(program) as u64
    }

    /// Empties both queues of a program that has just started, and gives them a new key.
    /// Nobody else may use them until this is done. Returns false if there is not enough
    /// randomness for a key yet.
    pub fn open(&mut self, run: &mut Run, program: usize, port: &Port) -> bool {
        let Some([key, ..]) = self.draw(run) else { return false };
        for ring in [&port.requests, &port.replies] {
            clear(ring, key);
        }
        self.programs[program].key = key;
        true
    }

    /// The key of a program's queues.
    pub fn key_of(&self, program: usize) -> u64 {
        self.programs[program].key
    }
}

fn clear(ring: &Ring, key: u64) {
    use core::sync::atomic::Ordering::Relaxed;
    ring.taken_word().store(0, Relaxed);
    for position in 0..SLOTS as u64 {
        for word in ring.slot_words(position) {
            word.store(0, Relaxed);
        }
    }
    ring.key_word().store(key, Relaxed);
}

/// Which of these groups should get a new program: the least busy that has room. Only
/// while none of them has a turn.
pub fn find_place<'a>(groups: impl Iterator<Item = &'a Kernel>, limits: &Limits) -> Option<usize> {
    let mut best = None;
    let mut least = u64::MAX;
    for (group, kernel) in groups.enumerate() {
        if let Some(load) = kernel.load_for(limits)
            && load < least
        {
            least = load;
            best = Some(group);
        }
    }
    best
}
