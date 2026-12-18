//! Two programs in every group that deal with those of the neighbours, to test many
//! groups at once. The same code runs on the processor and on the GPU.
//!
//! In each round, the first one opens a channel to the second one of the next group,
//! gives it some memory, takes that back, and then tells it so. From that moment on, the
//! other must be refused. Every answer is checked on the spot. In the last round, the
//! first one is ended instead, and then everything it gave away must be refused.

use chos_abi::call::{Call, Status};
use chos_abi::capability::Rights;
use chos_abi::message::Message;
use chos_abi::ring::sealed::Sealed;
use chos_kernel::{Kernel, PROGRAMS, Run, WAITS};

use crate::kernels::Line;

/// Their numbers in each group. The programs before them do other things.
pub const FIRST: usize = 8;
pub const SECOND: usize = 9;

/// What the gifts are, in their labels.
const FRIEND: u64 = 1;
const CHANNEL: u64 = 2;
const MEMORY: u64 = 3;

/// All zeros is a traveller that has not left yet.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Traveller {
    step: u64,
    /// The last request has no answer yet.
    waiting: u64,
    last_id: u64,
    friend: u64,
    channel: u64,
    memory: u64,
    pub rounds: u64,
    /// Answers that came, and how many of them were wrong.
    pub answers: u64,
    pub wrong: u64,
    /// Times that the neighbour had no room yet.
    pub again: u64,
}

impl Traveller {
    /// What the first one of a pair asks for in each step.
    fn first_asks(&self) -> Message {
        let ask = |call: Call, handle, args| Message {
            handle,
            ..Message::new(self.last_id + 1, call as u32, args)
        };
        let rights = Rights::READ.or(Rights::WRITE).bits() as u64;
        match self.step {
            0 => ask(Call::ChannelReceive, 0, [0; 3]),
            1 => ask(Call::PageAlloc, 0, [1, 0, 0]),
            2 => ask(Call::ChannelOpen, self.friend, [CHANNEL, 0, 0]),
            3 => ask(Call::HandleShare, self.memory, [self.friend, rights, MEMORY]),
            4 => ask(Call::ChannelSend, self.channel, [self.rounds, 1, 0]),
            5 | 8 => ask(Call::ChannelReceive, self.channel, [0; 3]),
            6 => ask(Call::HandleRevoke, self.memory, [0; 3]),
            7 => ask(Call::ChannelSend, self.channel, [self.rounds, 3, 0]),
            _ => ask(Call::HandleClose, self.channel, [0; 3]),
        }
    }

    /// Returns whether the answer is right.
    fn first_hears(&mut self, reply: &Message) -> bool {
        let [round, what, status] = reply.args;
        let right = match self.step {
            0 => {
                if round == 0 {
                    return true; // The handle to itself, which every program gets.
                }
                self.friend = reply.handle;
                round == FRIEND
            }
            1 => {
                self.memory = reply.handle;
                true
            }
            2 => {
                self.channel = reply.handle;
                true
            }
            5 => round == self.rounds && what == 2 && status == Status::Ok as u64,
            8 => round == self.rounds && what == 4 && status == Status::StaleHandle as u64,
            _ => true,
        };
        self.step += 1;
        if self.step == 10 {
            self.step = 1;
            self.rounds += 1;
        }
        right
    }

    fn second_asks(&self) -> Message {
        // For the messages 2 and 4, whether the memory could be used is in `friend`.
        let answer = [self.rounds, self.step, self.friend];
        let (call, handle, args) = match self.step {
            0 => (Call::ChannelReceive, 0, [0; 3]),
            1 | 3 => (Call::ChannelReceive, self.channel, [0; 3]),
            _ => (Call::ChannelSend, self.channel, answer),
        };
        Message { handle, ..Message::new(self.last_id + 1, call as u32, args) }
    }

    fn second_hears(&mut self, kernel: &mut Kernel, run: &Run, reply: &Message) -> bool {
        let [round, what, _] = reply.args;
        if self.step == 0 {
            match round {
                CHANNEL => self.channel = reply.handle,
                MEMORY => self.memory = reply.handle,
                _ => return round == 0,
            }
            if self.channel != 0 && self.memory != 0 {
                self.step = 1;
            }
            return true;
        }
        let mut right = true;
        if self.step % 2 == 1 {
            right = round == self.rounds && what == self.step;
            let place = kernel.check_access_in(run, SECOND, self.memory, 0, 8, Rights::WRITE);
            self.friend = match place {
                Ok(_) => Status::Ok as u64,
                Err(status) => status as u64,
            };
        }
        self.step += 1;
        if self.step == 5 {
            (self.step, self.channel, self.memory) = (0, 0, 0);
            self.rounds += 1;
        }
        right
    }

    /// Asks for the next thing, or looks whether the answer has come.
    fn travel(&mut self, kernel: &mut Kernel, run: &mut Run, program: usize, last: bool) {
        if last && program == FIRST && self.step == 6 {
            kernel.end_program_in(run, FIRST);
            self.rounds += 1;
            return;
        }
        let request = if program == FIRST { self.first_asks() } else { self.second_asks() };
        let letter = [Sealed { stamp: 0, message: request }];
        let letters = if self.waiting != 0 { &letter[..0] } else { &letter[..] };
        let mut replies = [Sealed::EMPTY; 1];
        let done = kernel.answer(run, program, WAITS as u32, letters, &mut replies);
        self.waiting = (done.replies == 0) as u64;
        if done.replies == 0 {
            return;
        }
        let reply = &replies[0].message;
        self.last_id += 1;
        self.answers += 1;
        if last && program == SECOND && self.step == 3 {
            // The channel went with the program that opened it, and so did the memory.
            let place = kernel.check_access_in(run, SECOND, self.memory, 0, 8, Rights::WRITE);
            let right = reply.code == Status::StaleHandle as u32;
            self.wrong += !(right && place == Err(Status::StaleHandle)) as u64;
            self.rounds += 1;
            return;
        }
        if reply.code == Status::NoSpace as u32 && (self.step == 2 || self.step == 3) {
            // The neighbour still has cancelled things of the last rounds in its table.
            self.again += 1;
            return;
        }
        let right = reply.id == self.last_id
            && reply.code == Status::Ok as u32
            && if program == FIRST {
                self.first_hears(reply)
            } else {
                self.second_hears(kernel, run, reply)
            };
        self.wrong += !right as u64;
    }
}

/// Introduces our second traveller to the first one of the group before us. Must be
/// tried again if it returns false.
pub fn introduce(kernel: &mut Kernel, run: &Run, group: usize, groups: usize) -> bool {
    if groups == 1 {
        return kernel.introduce(SECOND, FIRST, FRIEND).is_ok();
    }
    let before = if group == 0 { groups - 1 } else { group - 1 };
    // It is the first program that ever had this number.
    let name = 1 << 32 | (before * PROGRAMS + FIRST) as u64;
    kernel.introduce_away(run, SECOND, name, FRIEND)
}

/// One turn of a group: the mail, one request of the list, both travellers, and all the
/// clean-up there is, so that the answers to the list do not depend on the others.
pub fn turn(
    kernel: &mut Kernel,
    run: &mut Run,
    line: Option<(&Line, &mut Message)>,
    travellers: &mut [Traveller; 2],
    rounds: u64,
) {
    if let Some((line, reply)) = line {
        kernel.set_clock(line.now_us);
        kernel.look_after(run);
        if !kernel.submit(run, line.program as usize, &line.request, reply) {
            *reply = Message::new(line.request.id, u32::MAX, [0; 3]);
        }
    } else {
        kernel.look_after(run);
    }
    let [first, second] = travellers;
    if first.rounds < rounds {
        first.travel(kernel, run, FIRST, first.rounds + 1 == rounds);
    }
    if second.rounds < rounds {
        second.travel(kernel, run, SECOND, second.rounds + 1 == rounds);
    }
    tidy(kernel, run);
}

/// All the clean-up there is. The zeroing counts as done by others.
pub fn tidy(kernel: &mut Kernel, run: &Run) {
    kernel.clean_in(run, 10_000);
    while let Some((_, words)) = kernel.dirty(usize::MAX) {
        kernel.zeroed(words);
    }
}
