//! One small test for each promise about kernels that work as a group. The simulator
//! tries the combinations, with mail that is late or out of order.

use std::sync::atomic::Ordering;

use chos_abi::call::{Call, Status};
use chos_abi::capability::{Issuer, Rights};
use chos_abi::message::Message;
use chos_abi::ring::sealed::Sealed;

use crate::sim::{Chance, Groups, check_tables, empty_groups, fresh, run_groups};
use crate::{GIFTS, GUESTS, Kernel, Limits, Outcome, PAGE_WORDS, PROGRAMS, Post, Run, World};

const LIMITS: Limits = Limits {
    handles: 100,
    pages: 64,
    tasks: 4,
    channels: 4,
    waits: 4,
    priority: 1,
    time_us: 100_000,
};
const ALL: u64 = 31;

/// Groups with one program each, number 0. Nothing happens in a group by itself.
struct Town {
    kernels: Box<[Kernel]>,
    runs: Vec<Run<'static>>,
    last_id: u64,
}

type Answer = Result<(u64, [u64; 3]), Status>;

impl Town {
    fn new(groups: usize) -> Self {
        let Groups { mut kernels, boards, posts } = empty_groups(groups);
        let posts: &'static [Post] = Box::leak(posts);
        let world = World { boards: Box::leak(boards), outgoing: posts, incoming: posts };
        let mut chance = Chance::new(1);
        let mut runs = vec![];
        for (group, kernel) in kernels.iter_mut().enumerate() {
            kernel.start_group(group, Issuer { machine: 0, boot: 1 }, 16, 0);
            runs.push(kernel.begin_in(world, &fresh(&mut chance)));
        }
        let mut town = Town { kernels, runs, last_id: 0 };
        for group in 0..groups {
            assert_eq!(town.begin(group), 0);
        }
        town
    }

    fn begin(&mut self, group: usize) -> usize {
        self.begin_with(group, &LIMITS)
    }

    fn begin_with(&mut self, group: usize, limits: &Limits) -> usize {
        let program = self.kernels[group].start_program(limits).unwrap();
        self.gift(group, program); // The handle to itself.
        program
    }

    /// One turn of one group, with all the clean-up it can do.
    fn turn(&mut self, group: usize) {
        let (kernel, run) = (&mut self.kernels[group], &self.runs[group]);
        kernel.look_after(run);
        kernel.clean_in(run, 1000);
        while let Some((_, words)) = kernel.dirty(usize::MAX) {
            kernel.zeroed(words);
        }
        check_tables(kernel).unwrap();
    }

    fn turns(&mut self, count: usize) {
        for _ in 0..count {
            for group in 0..self.kernels.len() {
                self.turn(group);
            }
        }
    }

    fn ask(&mut self, group: usize, program: usize, request: &Message) -> Option<Message> {
        let mut reply = Message::new(0, 0, [0; 3]);
        let run = &mut self.runs[group];
        self.kernels[group].submit(run, program, request, &mut reply).then_some(reply)
    }

    /// Asks, and lets the others work until there is an answer.
    fn call_of(
        &mut self,
        (group, program): (usize, usize),
        call: Call,
        handle: u64,
        args: [u64; 3],
    ) -> Answer {
        self.last_id += 1;
        let mut request = Message::new(self.last_id, call as u32, args);
        request.handle = handle;
        let mut reply = self.ask(group, program, &request);
        for _ in 0..10 {
            if reply.is_none() {
                self.turns(1);
                let mut replies = [Sealed::EMPTY];
                let (kernel, run) = (&mut self.kernels[group], &mut self.runs[group]);
                if kernel.answer(run, program, 4, &[], &mut replies).replies == 1 {
                    reply = Some(replies[0].message);
                }
            }
        }
        let reply = reply.expect("an answer by now");
        assert_eq!(reply.id, request.id);
        match Status::from_u32(reply.code).unwrap() {
            Status::Ok => Ok((reply.handle, reply.args)),
            status => Err(status),
        }
    }

    fn call(&mut self, group: usize, call: Call, handle: u64, args: [u64; 3]) -> Answer {
        self.call_of((group, 0), call, handle, args)
    }

    fn gift(&mut self, group: usize, program: usize) -> u64 {
        self.call_of((group, program), Call::ChannelReceive, 0, [0; 3]).unwrap().0
    }

    /// Gives program 0 of group `to` a handle to a program of group `about`.
    fn introduce(&mut self, about: (usize, usize), to: usize) -> u64 {
        let (kernel, run) = (&mut self.kernels[about.0], &self.runs[about.0]);
        assert!(kernel.introduce_away(run, about.1, to * PROGRAMS, 7));
        self.turns(2);
        self.gift(to, 0)
    }

    fn memory(&mut self, group: usize) -> u64 {
        self.call(group, Call::PageAlloc, 0, [1, 0, 0]).unwrap().0
    }

    fn reads(&mut self, group: usize, handle: u64) -> Result<u64, Status> {
        let run = &self.runs[group];
        self.kernels[group].check_access_in(run, 0, handle, 0, 8, Rights::READ)
    }
}

#[test]
fn cancelling_works_in_every_group_before_anyone_has_a_turn() {
    let mut town = Town::new(3);
    let to_one = town.introduce((1, 0), 0);
    let to_two = town.introduce((2, 0), 1);
    let memory = town.memory(0);
    let part = town.call(0, Call::HandleNarrow, memory, [8, 64, ALL]).unwrap().0;
    town.call(0, Call::HandleShare, part, [to_one, ALL, 5]).unwrap();
    let first = town.gift(1, 0);
    town.call(1, Call::HandleShare, first, [to_two, 1, 6]).unwrap();
    let second = town.gift(2, 0);
    assert_eq!(town.reads(1, first), town.reads(0, part));
    assert_eq!(town.reads(2, second), town.reads(0, part));

    town.call(0, Call::HandleRevoke, part, [0; 3]).unwrap();
    assert_eq!(town.reads(1, first), Err(Status::StaleHandle));
    assert_eq!(town.reads(2, second), Err(Status::StaleHandle));
    assert!(town.reads(0, memory).is_ok());
    town.turns(10);
    assert_eq!(town.reads(2, second), Err(Status::StaleHandle));
}

#[test]
fn a_group_in_the_middle_can_cancel_its_own_copies() {
    let mut town = Town::new(3);
    let to_one = town.introduce((1, 0), 0);
    let to_two = town.introduce((2, 0), 1);
    let memory = town.memory(0);
    town.call(0, Call::HandleShare, memory, [to_one, ALL, 5]).unwrap();
    let first = town.gift(1, 0);
    town.call(1, Call::HandleShare, first, [to_two, ALL, 6]).unwrap();
    let second = town.gift(2, 0);
    town.call(1, Call::HandleClose, first, [0; 3]).unwrap();
    assert_eq!(town.reads(2, second), Err(Status::StaleHandle));
    assert!(town.reads(0, memory).is_ok());
}

#[test]
fn memory_waits_until_every_group_has_moved_on() {
    let mut town = Town::new(3);
    let to_one = town.introduce((1, 0), 0);
    let memory = town.memory(0);
    town.call(0, Call::HandleShare, memory, [to_one, ALL, 5]).unwrap();
    let theirs = town.gift(1, 0);
    assert!(town.reads(1, theirs).is_ok()); // Group 1 may be using it from here on.
    town.call(0, Call::HandleRevoke, memory, [0; 3]).unwrap();
    for _ in 0..20 {
        town.turn(0);
        town.turn(2);
        assert!(!town.kernels[0].is_clean(), "zeroed while group 1 may be using it");
    }
    town.turn(1);
    town.turn(0);
    assert!(town.kernels[0].is_clean());

    // Memory that never left its group does not wait for anybody.
    let memory = town.memory(0);
    town.call(0, Call::HandleRevoke, memory, [0; 3]).unwrap();
    town.turn(0);
    assert!(town.kernels[0].is_clean());
}

#[test]
fn memory_waits_for_a_piece_that_runs_in_another_group() {
    let mut town = Town::new(2);
    let to_one = town.introduce((1, 0), 0);
    let memory = town.memory(0);
    town.call(0, Call::HandleShare, memory, [to_one, ALL, 5]).unwrap();
    let theirs = town.gift(1, 0);
    town.call(1, Call::TaskStart, theirs, [0, 0, 1]).unwrap();
    assert!(town.kernels[1].next_piece_in(&town.runs[1]).is_some());
    town.call(0, Call::HandleRevoke, memory, [0; 3]).unwrap();
    town.turns(20);
    assert!(!town.kernels[0].is_clean(), "zeroed while a piece may be using it");
    town.kernels[1].piece_done(10, &Outcome::More);
    assert!(town.kernels[1].next_piece_in(&town.runs[1]).is_none());
    town.turns(3);
    assert!(town.kernels[0].is_clean());
}

#[test]
fn channels_work_between_groups_and_close_for_both() {
    let mut town = Town::new(2);
    let to_one = town.introduce((1, 0), 0);
    let near = town.call(0, Call::ChannelOpen, to_one, [3, 0, 0]).unwrap().0;
    let far = town.gift(1, 0);
    for round in 0..20 {
        town.call(0, Call::ChannelSend, near, [round, 1, 2]).unwrap();
        town.call(0, Call::ChannelSend, near, [round, 3, 4]).unwrap();
        assert_eq!(town.call(1, Call::ChannelReceive, far, [0; 3]).unwrap().1, [round, 1, 2]);
        assert_eq!(town.call(1, Call::ChannelReceive, far, [0; 3]).unwrap().1, [round, 3, 4]);
        town.call(1, Call::ChannelSend, far, [round, 5, 6]).unwrap();
        assert_eq!(town.call(0, Call::ChannelReceive, near, [0; 3]).unwrap().1, [round, 5, 6]);
    }
    town.call(1, Call::HandleClose, far, [0; 3]).unwrap();
    let closed = town.call(0, Call::ChannelSend, near, [0; 3]);
    assert_eq!(closed, Err(Status::StaleHandle));
}

#[test]
fn what_a_program_gave_away_ends_with_it_in_every_group() {
    let mut town = Town::new(2);
    let to_one = town.introduce((1, 0), 0);
    let memory = town.memory(0);
    town.call(0, Call::HandleShare, memory, [to_one, ALL, 5]).unwrap();
    let theirs = town.gift(1, 0);
    let (kernel, run) = (&mut town.kernels[0], &town.runs[0]);
    kernel.end_program_in(run, 0);
    assert_eq!(town.reads(1, theirs), Err(Status::StaleHandle));
    // Also when a new program has the same number and the same place for its memory.
    town.turns(10);
    assert!(town.kernels[0].is_clean());
    assert_eq!(town.begin(0), 0);
    town.turns(1);
    town.memory(0);
    assert_eq!(town.reads(1, theirs), Err(Status::StaleHandle));
}

#[test]
fn programs_of_other_groups_cannot_fill_a_table() {
    let mut town = Town::new(2);
    let to_one = town.introduce((1, 0), 0);
    let memory = town.memory(0);
    for _ in 0..GIFTS {
        town.call(0, Call::HandleShare, memory, [to_one, 1, 5]).unwrap();
    }
    let share = [to_one, 1, 5];
    assert_eq!(town.call(0, Call::HandleShare, memory, share), Err(Status::NoSpace));
    // Only so many programs can have gifts there at one time.
    for program in 1..=GUESTS {
        assert_eq!(town.begin(0), program);
        let (kernel, run) = (&mut town.kernels[0], &town.runs[0]);
        assert!(kernel.introduce_away(run, program, PROGRAMS, 8));
        town.turns(3);
    }
    let held: u32 = town.kernels[1].programs[0].rows_held;
    assert_eq!(held as usize, 1 + GIFTS + GUESTS - 1);
    // Cancelling makes room again.
    town.call(0, Call::HandleRevoke, memory, [0; 3]).unwrap();
    town.turns(20);
    let memory = town.memory(0);
    town.call(0, Call::HandleShare, memory, share).unwrap();
}

#[test]
fn a_request_to_another_group_gives_up_when_its_time_is_over() {
    let mut town = Town::new(2);
    let to_one = town.introduce((1, 0), 0);
    town.call(0, Call::ChannelOpen, to_one, [3, 0, 0]).unwrap();
    let far = town.gift(1, 0);
    let mut request = Message::new(1000, Call::ChannelReceive as u32, [0; 3]);
    request.handle = far;
    request.time_limit_us = 50;
    assert_eq!(town.ask(1, 0, &request), None);
    let mut replies = [Sealed::EMPTY];
    for now in 0..20 {
        town.kernels[1].set_clock(now * 10);
        town.turns(1);
        let (kernel, run) = (&mut town.kernels[1], &mut town.runs[1]);
        if kernel.answer(run, 0, 4, &[], &mut replies).replies == 1 {
            assert_eq!(replies[0].message.code, Status::TimedOut as u32);
            assert!(now >= 5);
            return;
        }
    }
    panic!("no answer");
}

#[test]
fn a_letter_is_taken_whole_or_not_at_all() {
    let mut town = Town::new(2);
    let (kernel, run) = (&mut town.kernels[0], &town.runs[0]);
    assert!(kernel.introduce_away(run, 0, PROGRAMS, 7));
    let slot = &run.world.incoming[1].slots[0];
    // The words of the letter, its number and the sum at the end.
    for word in slot[..13].iter().chain(&slot[14..]) {
        // As if this one had not arrived yet.
        let real = word.swap(99, Ordering::Relaxed);
        assert_eq!(town.kernels[1].take_mail(&town.runs[1]), 0);
        word.store(real, Ordering::Relaxed);
        run.world.boards[1].bells[0].store(1, Ordering::Relaxed);
    }
    assert_eq!(town.kernels[1].take_mail(&town.runs[1]), 1);
    assert_eq!(town.kernels[1].take_mail(&town.runs[1]), 0);
}

/// Programs of group 0 that all ask group 1 for things. Some wait as often as they may
/// for what never comes, and are always served first. Returns how many rounds the last
/// one needed for each of its messages. Group 1 has a turn every `slow` rounds. The
/// program `stuck.0` has no room for replies from round `stuck.1` on.
fn rounds_for_the_last(
    greedy: usize,
    slow: u64,
    time_limit_us: u64,
    stuck: (usize, u64),
) -> Vec<u64> {
    let mut town = Town::new(2);
    let limits = Limits { waits: 8, tasks: 0, channels: 0, ..LIMITS };
    let mut ends = vec![];
    for _ in 0..=greedy {
        let program = town.begin_with(0, &limits);
        let (kernel, run) = (&mut town.kernels[0], &town.runs[0]);
        assert!(kernel.introduce_away(run, program, PROGRAMS, 9));
        town.turns(2);
        let friend = town.gift(1, 0);
        town.call(1, Call::ChannelOpen, friend, [1, 0, 0]).unwrap();
        ends.push((program, town.gift(0, program)));
    }
    let honest = ends.last().unwrap().0;
    let (mut needed, mut since, mut open) = (vec![], 0, false);
    for round in 0..500 {
        town.kernels[0].set_clock(round * 50);
        town.turn(0);
        if round % slow == 0 {
            town.turn(1);
        }
        for (i, &(program, far)) in ends.iter().enumerate() {
            if i == stuck.0 && round >= stuck.1 {
                continue; // Nobody looks at its requests.
            }
            let mut replies = [Sealed::EMPTY; 8];
            let (kernel, run) = (&mut town.kernels[0], &mut town.runs[0]);
            let done = kernel.answer(run, program, 8, &[], &mut replies);
            if program == honest && done.replies > 0 {
                assert_eq!(replies[0].message.code, Status::Ok as u32);
                needed.push(round - since);
                (since, open) = (round, false);
                // Make room in the channel again.
                for channel in &mut town.kernels[1].channels {
                    channel.count = [0; 2];
                }
            }
            let (call, args, most) = match program == honest {
                true => (Call::ChannelSend, [round, 1, 2], !open as u32),
                false => (Call::Wait, [0; 3], 8 - town.kernels[0].waiting(program)),
            };
            for _ in 0..most {
                town.last_id += 1;
                let mut request = Message::new(town.last_id, call as u32, args);
                request.handle = far;
                request.time_limit_us = if program == honest { 0 } else { time_limit_us };
                assert_eq!(town.ask(0, program, &request), None);
                open |= program == honest;
            }
        }
    }
    needed
}

#[test]
fn one_program_cannot_keep_the_others_from_asking_another_group() {
    let mut held_up = 0;
    for greedy in [1, 2, 3] {
        for slow in [1, 2, 3, 7] {
            for time_limit_us in [0, 60] {
                for stuck in (0..22).map(|i| (i % greedy, 40 + i as u64)) {
                    let needed = rounds_for_the_last(greedy, slow, time_limit_us, stuck);
                    let worst = needed.iter().max().copied().unwrap_or(u64::MAX);
                    let what = (greedy, slow, time_limit_us, stuck);
                    assert!(worst < 60, "{what:?}: {} messages, {worst} rounds", needed.len());
                    assert!(needed.iter().sum::<u64>() > 440, "{what:?}: then it waits for ever");
                    held_up = held_up.max(worst);
                }
            }
        }
    }
    // Some of them did get stuck just when they were next, for 20 rounds.
    assert!(held_up > 30, "{held_up}");
}

#[test]
fn a_task_wakes_up_when_a_channel_to_another_group_closes() {
    let mut town = Town::new(2);
    let to_one = town.introduce((1, 0), 0);
    let near = town.call(0, Call::ChannelOpen, to_one, [3, 0, 0]).unwrap().0;
    let far = town.gift(1, 0);
    let code = town.memory(0);
    town.call(0, Call::TaskStart, code, [0, 0, 1]).unwrap();
    assert!(town.kernels[0].next_piece_in(&town.runs[0]).is_some());
    town.kernels[0].piece_done(5, &Outcome::Wait { handle: near, time_limit_us: 0 });
    for _ in 0..5 {
        town.turns(1);
        assert!(town.kernels[0].next_piece_in(&town.runs[0]).is_none());
    }
    town.call(1, Call::HandleClose, far, [0; 3]).unwrap();
    town.turns(1);
    assert!(town.kernels[0].next_piece_in(&town.runs[0]).is_some(), "it sleeps for ever");
}

#[test]
fn a_group_that_stopped_holds_up_only_what_it_may_be_using() {
    let mut town = Town::new(2);
    let to_one = town.introduce((1, 0), 0);
    let lent = town.memory(0);
    town.call(0, Call::HandleShare, lent, [to_one, ALL, 5]).unwrap();
    let (leaves, stays) = (town.begin(0), town.begin(0));
    town.call_of((0, stays), Call::PageAlloc, 0, [8, 0, 0]).unwrap();
    // From here on, group 1 has no more turns. First what was lent is given up, and then
    // two programs end that have lent nothing.
    town.kernels[0].end_program_in(&town.runs[0], 0);
    for _ in 0..5 {
        town.turn(0);
    }
    for program in [leaves, stays] {
        town.kernels[0].end_program_in(&town.runs[0], program);
    }
    for _ in 0..5 {
        town.turn(0);
    }
    assert!(!town.kernels[0].is_free(0) && !town.kernels[0].is_clean());
    assert!(town.kernels[0].is_free(leaves), "its number is not free");
    assert!(town.kernels[0].is_free(stays), "its memory is not free");
    town.turns(3);
    assert!(town.kernels[0].is_free(0) && town.kernels[0].is_clean());
}

#[test]
fn every_group_has_its_own_part_of_the_memory() {
    let mut town = Town::new(3);
    for group in 0..3 {
        let memory = town.memory(group);
        let place = town.reads(group, memory).unwrap() as usize / 8 / PAGE_WORDS;
        assert_eq!(place / 16, group);
    }
}

#[test]
fn groups_that_start_together_get_different_random_numbers() {
    let mut town = Town::new(2);
    let same = fresh(&mut Chance::new(5));
    for (kernel, run) in town.kernels.iter_mut().zip(&mut town.runs) {
        kernel.key = [0; 8];
        *run = kernel.begin_in(run.world, &same);
    }
    let first = town.call(0, Call::Random, 0, [0; 3]).unwrap().1;
    let second = town.call(1, Call::Random, 0, [0; 3]).unwrap().1;
    assert!(first.iter().all(|number| !second.contains(number)));
}

#[test]
fn short_simulated_disasters_with_several_groups() {
    for seed in 0..20 {
        run_groups(seed, 3000).unwrap();
    }
}
