//! One small test for each promise the kernel makes. The simulator tries the
//! combinations.

use std::sync::atomic::{AtomicU64, Ordering};

use chos_abi::call::{Call, Status};
use chos_abi::capability::{Issuer, Rights};
use chos_abi::message::Message;
use chos_abi::ring::SLOTS;
use chos_abi::ring::sealed::{Receiver, Sealed, Sender};

use crate::random::block;
use crate::sim::{
    Chance, OwnKernel, bytes, check_tables, copy_kernel, empty_kernel, empty_pool, fresh, run,
};
use crate::table::{Kind, object};
use crate::{
    Fresh, GIFTS, LEAST_US, Limits, MAX_DEPTH, Outcome, PAGE_BYTES, PAGE_WORDS, PERIOD_US, Port,
    Run, SOURCES, STOPPED,
};

const LIMITS: Limits = Limits {
    handles: 100,
    pages: 64,
    tasks: 8,
    channels: 4,
    waits: 4,
    priority: 1,
    time_us: PERIOD_US,
};
const ALL: u64 = 31;

/// A kernel with two programs, 0 and 1, that know each other.
struct Os {
    kernel: OwnKernel,
    run: Run<'static>,
    pool: Vec<AtomicU64>,
    now: u64,
    last_id: u64,
}

type Answer = Result<(u64, [u64; 3]), Status>;

impl Os {
    fn new(pages: usize) -> Self {
        let mut kernel = empty_kernel();
        kernel.start(Issuer { machine: 0, boot: 1 }, pages, 0);
        let run = kernel.begin(&fresh(&mut Chance::new(1)));
        let mut os = Os { kernel, run, pool: empty_pool(pages), now: 0, last_id: 0 };
        assert_eq!((os.begin(&LIMITS), os.begin(&LIMITS)), (0, 1));
        os.kernel.introduce(0, 1, 70).unwrap();
        os.kernel.introduce(1, 0, 71).unwrap();
        os
    }

    fn begin(&mut self, limits: &Limits) -> usize {
        let program = self.kernel.start_program(limits).unwrap();
        self.call(program, Call::ChannelReceive, 0, [0; 3]).unwrap(); // The handle to itself.
        program
    }

    fn send(&mut self, program: usize, request: &Message) -> Option<Message> {
        let mut reply = Message::new(0, 0, [0; 3]);
        self.kernel.submit(&mut self.run, program, request, &mut reply).then_some(reply)
    }

    fn call(&mut self, program: usize, call: Call, handle: u64, args: [u64; 3]) -> Answer {
        self.last_id += 1;
        let mut request = Message::new(self.last_id, call as u32, args);
        request.handle = handle;
        let reply = self.send(program, &request).expect("an answer now");
        assert_eq!(reply.id, request.id);
        match Status::from_u32(reply.code).unwrap() {
            Status::Ok => Ok((reply.handle, reply.args)),
            status => Err(status),
        }
    }

    fn memory(&mut self, program: usize, pages: u64) -> u64 {
        self.call(program, Call::PageAlloc, 0, [pages, 0, 0]).unwrap().0
    }

    /// The next handle someone gave to this program.
    fn gift(&mut self, program: usize) -> u64 {
        self.call(program, Call::ChannelReceive, 0, [0; 3]).unwrap().0
    }

    fn reads(&self, program: usize, handle: u64) -> Result<u64, Status> {
        self.kernel.check_access(program, handle, 0, 8, Rights::READ)
    }

    fn clean(&mut self) {
        while !self.kernel.is_clean() {
            self.kernel.clean(&self.pool, 1);
        }
        check_tables(&self.kernel).unwrap();
    }

    /// Lets the scheduler run `count` pieces of 10 us that never finish. Says how many
    /// each task slot had.
    fn run_pieces(&mut self, count: usize) -> [usize; 64] {
        let mut had = [0; 64];
        for _ in 0..count {
            if let Some(piece) = self.kernel.next_piece() {
                had[piece.task as usize] += 1;
                self.kernel.piece_done(10, &Outcome::More);
            }
        }
        had
    }
}

#[test]
fn cancelling_stops_every_copy_at_once_in_every_program() {
    let mut os = Os::new(16);
    let (one, zero) = (os.gift(0), os.gift(1));
    let memory = os.memory(0, 1);
    let part = os.call(0, Call::HandleNarrow, memory, [8, 64, ALL]).unwrap().0;
    os.call(0, Call::HandleShare, part, [one, ALL, 5]).unwrap();
    let theirs = os.gift(1);
    // And back again, so that the chain crosses programs twice.
    os.call(1, Call::HandleShare, theirs, [zero, 1, 6]).unwrap();
    let back = os.gift(0);
    assert_eq!(os.reads(1, theirs), os.reads(0, back));
    assert_eq!(os.reads(0, part).unwrap(), os.reads(0, memory).unwrap() + 8);

    os.call(0, Call::HandleRevoke, part, [0; 3]).unwrap();
    // No clean-up has been done yet.
    assert_eq!(os.reads(0, part), Err(Status::StaleHandle));
    assert_eq!(os.reads(1, theirs), Err(Status::StaleHandle));
    assert_eq!(os.reads(0, back), Err(Status::StaleHandle));
    assert!(os.reads(0, memory).is_ok());
    os.clean();
    assert_eq!(os.reads(1, theirs), Err(Status::StaleHandle));
}

#[test]
fn a_copy_is_never_stronger_and_chains_have_an_end() {
    let mut os = Os::new(16);
    let memory = os.memory(0, 1);
    let mut copy = os.call(0, Call::HandleNarrow, memory, [0, 100, 1 | 8]).unwrap().0;
    let refused = |answer: Answer| answer.unwrap_err();
    assert_eq!(refused(os.call(0, Call::HandleNarrow, copy, [0, 100, 2])), Status::NotAllowed);
    assert_eq!(refused(os.call(0, Call::HandleNarrow, copy, [1, 100, 1])), Status::OutOfRange);
    assert_eq!(refused(os.call(0, Call::HandleRevoke, copy, [0; 3])), Status::NotAllowed);
    for _ in 1..MAX_DEPTH {
        copy = os.call(0, Call::HandleNarrow, copy, [0, 100, 1 | 8]).unwrap().0;
    }
    assert_eq!(refused(os.call(0, Call::HandleNarrow, copy, [0, 100, 1])), Status::NoSpace);
    let one = os.gift(0);
    assert_eq!(refused(os.call(0, Call::HandleShare, copy, [one, 1, 0])), Status::NoSpace);
}

#[test]
fn one_program_cannot_fill_the_table_of_another() {
    let mut os = Os::new(16);
    let one = os.gift(0);
    let memory = os.memory(0, 1);
    for _ in 1..GIFTS {
        os.call(0, Call::HandleShare, memory, [one, 1, 0]).unwrap();
    }
    let full = os.call(0, Call::HandleShare, memory, [one, 1, 0]);
    assert_eq!(full, Err(Status::NoSpace)); // The introduction was one as well.
    os.memory(1, 1);
}

#[test]
fn a_row_retires_when_its_numbers_run_out() {
    let mut os = Os::new(16);
    let first = os.memory(0, 1);
    os.call(0, Call::PageFree, first, [0; 3]).unwrap();
    os.clean();
    let row = first as u32 as usize;
    os.kernel.rows[row].cap.generation = u32::MAX - 1;
    let last = os.memory(0, 1);
    assert_eq!((last as u32 as usize, last >> 32), (row, u32::MAX as u64 - 1));
    os.call(0, Call::PageFree, last, [0; 3]).unwrap();
    os.clean();
    assert_ne!(os.memory(0, 1) as u32 as usize, row);
    assert_eq!(os.reads(0, last), Err(Status::StaleHandle));
    // Not even a lucky guess at the number that was never given out.
    assert!(os.reads(0, (u32::MAX as u64) << 32 | row as u64).is_err());
}

#[test]
fn memory_is_zeroed_before_anyone_gets_it_again() {
    let mut os = Os::new(1);
    let memory = os.memory(0, 1);
    let at = os.reads(0, memory).unwrap() as usize / 8;
    os.pool[at + PAGE_WORDS - 1].store(42, Ordering::Relaxed);
    os.call(0, Call::PageFree, memory, [0; 3]).unwrap();
    assert_eq!(os.call(0, Call::PageFree, memory, [0; 3]), Err(Status::StaleHandle));
    // Not zeroed yet, so not free yet.
    assert_eq!(os.call(1, Call::PageAlloc, 0, [1, 0, 0]), Err(Status::NoSpace));
    os.clean();
    os.memory(1, 1);
    assert!(os.pool.iter().all(|word| word.load(Ordering::Relaxed) == 0));
}

#[test]
fn memory_runs_out_cleanly_and_joins_up_again() {
    let mut os = Os::new(21);
    let mut handles: Vec<_> = (0..21).map(|_| os.memory(0, 1)).collect();
    assert_eq!(os.call(0, Call::PageAlloc, 0, [1, 0, 0]), Err(Status::NoSpace));
    let mut pages: Vec<_> = handles.iter().map(|&raw| os.reads(0, raw).unwrap()).collect();
    pages.sort();
    pages.dedup();
    assert_eq!(pages.len(), 21);
    assert!(pages.iter().all(|page| page % PAGE_BYTES == 0 && *page < 21 * PAGE_BYTES));
    for memory in handles.drain(..) {
        os.call(0, Call::PageFree, memory, [0; 3]).unwrap();
    }
    os.clean();
    assert_eq!(os.kernel.pages.sizes, 0b10101); // 16 + 4 + 1, as at the start.
    let large = os.memory(0, 13);
    let end = os.kernel.check_access(0, large, 13 * PAGE_BYTES - 1, 1, Rights::READ);
    assert!(end.is_ok());
    let past = os.kernel.check_access(0, large, 13 * PAGE_BYTES, 1, Rights::READ);
    assert_eq!(past, Err(Status::OutOfRange));
}

#[test]
fn a_program_can_not_get_more_than_its_limits() {
    let mut os = Os::new(64);
    let small = os.begin(&Limits { handles: 2, pages: 3, tasks: 1, channels: 0, ..LIMITS });
    assert_eq!(os.call(small, Call::PageAlloc, 0, [3, 0, 0]), Err(Status::NoSpace)); // Takes 4.
    let code = os.memory(small, 2);
    let start = |os: &mut Os| os.call(small, Call::TaskStart, code, [0; 3]);
    start(&mut os).unwrap();
    assert_eq!(start(&mut os), Err(Status::NoSpace));
    assert_eq!(os.call(small, Call::PageAlloc, 0, [1, 0, 0]), Err(Status::NoSpace));
    let too_many = Limits { tasks: 64, ..LIMITS };
    assert_eq!(os.kernel.start_program(&too_many), None);
}

#[test]
fn the_same_id_never_does_the_work_twice() {
    let mut os = Os::new(64);
    let request = Message::new(1000, Call::PageAlloc as u32, [1, 0, 0]);
    let first = os.send(0, &request).unwrap();
    assert_eq!(os.send(0, &request), Some(first));
    assert_eq!(os.kernel.programs[0].pages_held, 1);
    let changed = Message { args: [2, 0, 0], ..request };
    assert_eq!(os.send(0, &changed).unwrap().code, Status::BadArgument as u32);
    assert_eq!(os.send(0, &request), Some(first)); // The true answer is still there.
    let skipped = Message { id: 999, ..request };
    assert_eq!(os.send(0, &skipped).unwrap().code, Status::Forgotten as u32);
    for id in 1001..1064 {
        os.send(0, &Message::new(id, Call::Nop as u32, [0; 3])).unwrap();
    }
    assert_eq!(os.send(0, &request), Some(first)); // Number 64 from the end.
    os.send(0, &Message::new(1064, Call::Nop as u32, [0; 3])).unwrap();
    assert_eq!(os.send(0, &request).unwrap().code, Status::Forgotten as u32);
    assert_eq!(os.kernel.programs[0].pages_held, 1);
}

#[test]
fn a_request_that_waits_for_long_is_not_forgotten() {
    let mut os = Os::new(16);
    let waiting = Message::new(1000, Call::ChannelReceive as u32, [0; 3]);
    os.gift(0);
    assert_eq!(os.send(0, &waiting), None);
    for id in 1001..1101 {
        os.send(0, &Message::new(id, Call::Nop as u32, [0; 3])).unwrap();
    }
    // It must not be told "forgotten" first and get the real answer after that.
    assert_eq!(os.send(0, &waiting), None);
    let changed = Message { time_limit_us: 1, ..waiting };
    assert_eq!(os.send(0, &changed).unwrap().code, Status::BadArgument as u32);
    assert_eq!(os.kernel.programs[0].waiting, 1);
}

#[test]
fn nonsense_is_refused() {
    let mut os = Os::new(16);
    let mut send = |code, flags, args| {
        os.last_id += 1;
        let request = Message { flags, ..Message::new(os.last_id, code, args) };
        let last_id = os.last_id;
        let reply = os.send(0, &request).unwrap();
        assert_eq!(reply.id, last_id);
        Status::from_u32(reply.code).unwrap()
    };
    assert_eq!(send(Call::Nop as u32, 1, [0; 3]), Status::BadArgument);
    assert_eq!(send(Call::ALL.len() as u32, 0, [0; 3]), Status::Unsupported);
    assert_eq!(send(Call::PageAlloc as u32, 0, [0; 3]), Status::BadArgument);
    assert_eq!(send(Call::PageAlloc as u32, 0, [1, 1, 0]), Status::BadArgument);
    assert_eq!(send(Call::PageAlloc as u32, 0, [u64::MAX, 0, 0]), Status::NoSpace);
    assert_eq!(send(Call::PageFree as u32, 0, [0; 3]), Status::BadHandle);
}

#[test]
fn channels_carry_messages_in_order_and_close_for_both() {
    let mut os = Os::new(16);
    let one = os.gift(0);
    os.gift(1);
    let near = os.call(0, Call::ChannelOpen, one, [9, 0, 0]).unwrap().0;
    let (far, [label, giver, _]) = os.call(1, Call::ChannelReceive, 0, [0; 3]).unwrap();
    assert_eq!((label, giver), (9, 0));
    for i in 0..8 {
        os.call(0, Call::ChannelSend, near, [i, 0, 0]).unwrap();
    }
    // Full, so this one waits, and gets its time limit.
    let mut late = Message::new(5000, Call::ChannelSend as u32, [8, 0, 0]);
    (late.handle, late.time_limit_us) = (near, 50);
    assert_eq!(os.send(0, &late), None);
    assert_eq!(os.send(0, &late), None); // Asking again does not make it wait twice.
    assert_eq!(os.kernel.programs[0].waiting, 1);
    let mut reply = late;
    assert!(!os.kernel.poll(&mut os.run, 0, 0, &mut reply));
    for i in 0..8 {
        assert_eq!(os.call(1, Call::ChannelReceive, far, [0; 3]).unwrap().1, [i, 0, 0]);
    }
    assert!(os.kernel.poll(&mut os.run, 0, 0, &mut reply));
    assert_eq!((reply.id, reply.code), (5000, Status::Ok as u32));
    assert_eq!(os.call(1, Call::ChannelReceive, far, [0; 3]).unwrap().1, [8, 0, 0]);

    let mut wait = Message::new(6000, Call::ChannelReceive as u32, [0; 3]);
    (wait.handle, wait.time_limit_us) = (far, 50);
    assert_eq!(os.send(1, &wait), None);
    os.kernel.set_clock(49);
    assert!(!os.kernel.poll(&mut os.run, 1, 0, &mut reply));
    os.kernel.set_clock(50);
    assert!(os.kernel.poll(&mut os.run, 1, 0, &mut reply));
    assert_eq!(reply.code, Status::TimedOut as u32);

    os.last_id = 7000;
    os.call(0, Call::HandleRevoke, near, [0; 3]).unwrap();
    assert_eq!(os.call(1, Call::ChannelSend, far, [0; 3]), Err(Status::StaleHandle));
}

#[test]
fn a_waiting_send_is_not_overtaken() {
    let mut os = Os::new(16);
    let (one, zero) = (os.gift(0), os.gift(1));
    let near = os.call(0, Call::ChannelOpen, one, [0; 3]).unwrap().0;
    let far = os.gift(1);
    // With both ends in one program, room can appear between two of its requests.
    os.call(1, Call::HandleShare, far, [zero, 1, 0]).unwrap();
    let far = os.gift(0);
    for i in 0..8 {
        os.call(0, Call::ChannelSend, near, [i, 0, 0]).unwrap();
    }
    for i in 8..10 {
        os.last_id += 1;
        let send = Message::new(os.last_id, Call::ChannelSend as u32, [i, 0, 0]);
        assert_eq!(os.send(0, &Message { handle: near, ..send }), None);
        os.call(0, Call::ChannelReceive, far, [0; 3]).unwrap();
    }
    let mut reply = Message::new(0, 0, [0; 3]);
    assert!(
        os.kernel.poll(&mut os.run, 0, 0, &mut reply)
            && os.kernel.poll(&mut os.run, 0, 0, &mut reply)
    );
    for i in 2..10 {
        assert_eq!(os.call(0, Call::ChannelReceive, far, [0; 3]).unwrap().1, [i, 0, 0]);
    }
}

#[test]
fn time_is_shared_by_priority_and_nobody_starves() {
    let mut os = Os::new(16);
    let code = os.memory(0, 1);
    // Four tasks, one of each priority.
    for priority in 0..4 {
        os.call(0, Call::TaskStart, code, [0, 0, priority]).unwrap();
    }
    let had = os.run_pieces(1500);
    assert_eq!(had[..4], [100, 200, 400, 800]);
    // Many tasks in another program do not take time away from this one.
    let code = os.memory(1, 1);
    for _ in 0..8 {
        os.call(1, Call::TaskStart, code, [0, 0, 3]).unwrap();
    }
    let had = os.run_pieces(1600);
    let first: usize = had[..4].iter().sum();
    assert!((795..=805).contains(&first), "{first}");
    assert!(had[4..12].iter().all(|&pieces| (95..=105).contains(&pieces)), "{had:?}");
}

#[test]
fn a_program_that_used_its_time_pauses_until_the_next_period() {
    let mut os = Os::new(16);
    let program = os.begin(&Limits { time_us: 100, ..LIMITS });
    let code = os.memory(program, 1);
    os.call(program, Call::TaskStart, code, [0; 3]).unwrap();
    assert_eq!(os.run_pieces(50)[0], 10);
    os.kernel.set_clock(PERIOD_US);
    assert!(os.kernel.next_piece().is_some());
    os.kernel.piece_done(250, &Outcome::More); // Far too long: this must be paid back.
    os.kernel.set_clock(2 * PERIOD_US);
    assert_eq!(os.kernel.next_piece(), None);
    os.kernel.set_clock(3 * PERIOD_US);
    assert!(os.kernel.next_piece().is_some());
}

#[test]
fn a_task_stops_when_its_code_is_taken_away() {
    let mut os = Os::new(16);
    let code = os.memory(0, 1);
    let task = os.call(0, Call::TaskStart, code, [16, 7, 0]).unwrap().0;
    let piece = os.kernel.next_piece().unwrap();
    assert_eq!((piece.code, piece.argument), (os.reads(0, code).unwrap() + 16, 7));
    os.call(0, Call::PageFree, code, [0; 3]).unwrap();
    assert_eq!(os.kernel.dirty(8), None); // The piece may still use its memory.
    os.kernel.piece_done(5, &Outcome::More);
    assert_eq!(os.kernel.next_piece(), None);
    let (_, [exit_code, used, _]) = os.call(0, Call::Wait, task, [0; 3]).unwrap();
    assert_eq!((exit_code, used), (STOPPED, 5));
}

#[test]
fn ending_a_program_takes_back_everything() {
    let mut os = Os::new(16);
    let one = os.gift(0);
    let memory = os.memory(0, 16);
    os.call(0, Call::TaskStart, memory, [0; 3]).unwrap();
    os.call(0, Call::ChannelOpen, one, [0; 3]).unwrap();
    os.call(0, Call::HandleShare, memory, [one, ALL, 0]).unwrap();
    let held: Vec<_> = (0..3).map(|_| os.gift(1)).collect();
    os.kernel.end_program(0);
    for raw in held {
        assert_eq!(os.kernel.lookup(1, raw), Err(Status::StaleHandle));
    }
    assert_eq!(os.kernel.next_piece(), None);
    assert!(!os.kernel.is_free(0)); // Its number is not used again too early.
    os.clean();
    assert!(os.kernel.is_free(0));
    os.memory(1, 16);
}

#[test]
fn a_program_can_take_back_the_handle_to_itself() {
    let mut os = Os::new(16);
    let itself = 1 << 32; // Row 0, generation 1.
    let one = os.gift(0);
    os.call(1, Call::HandleRevoke, itself, [0; 3]).unwrap();
    assert_eq!(os.call(0, Call::ChannelOpen, one, [0; 3]), Err(Status::StaleHandle));
    assert_eq!(os.kernel.introduce(1, 0, 0), Err(Status::StaleHandle));
    os.clean();
    os.memory(1, 1); // Uses row 0 again.
    assert_eq!(os.kernel.introduce(1, 0, 0), Err(Status::StaleHandle));
}

#[test]
fn a_stopped_kernel_carries_on_from_its_bytes() {
    let port = Port::default();
    let mut os = Os::new(16);
    let mut sender = Sender::new(&port.requests, 0);
    let mut answers = Vec::new();
    for id in 1..=20 {
        sender.send(&Message::new(100 + id, Call::ClockRead as u32, [0; 3])).unwrap();
    }
    let mut replies = Receiver::new(&port.replies, 0);
    while answers.len() < 20 {
        let mut copy = empty_kernel();
        copy_kernel(&os.kernel, &mut copy);
        assert!(bytes(&copy) == bytes(&os.kernel));
        os.kernel = copy;
        os.now += 5;
        os.kernel.set_clock(os.now);
        let mut ends = os.kernel.ends(&port, 0);
        os.kernel.serve(&mut os.run, &mut ends, 0, 4, 3);
        answers.extend(std::iter::from_fn(|| replies.receive()));
    }
    let expected: Vec<_> = (0..20).map(|i| (101 + i, 5 * (1 + i / 3))).collect();
    let found: Vec<_> = answers.iter().map(|reply| (reply.id, reply.args[0])).collect();
    assert_eq!(found, expected);
}

#[test]
fn the_log_keeps_the_newest_lines() {
    let mut os = Os::new(16);
    for i in 0..20 {
        os.call(0, Call::Log, 0, [i, 0, 0]).unwrap();
    }
    assert_eq!(os.kernel.log_line(0, 0), Some((0, [19, 0, 0])));
    assert_eq!(os.kernel.log_line(0, 15), Some((0, [4, 0, 0])));
    assert_eq!(os.kernel.log_line(0, 16), None);
    assert_eq!(os.kernel.log_line(1, 0), None);
}

/// A program that talks to the kernel through its queues and keeps a whole batch on the
/// way, so that it gets as much done as it can.
struct Attacker<'a> {
    sender: Sender<'a>,
    receiver: Receiver<'a>,
    last_id: u64,
    /// The memory it got in an honest way.
    memory: u64,
    /// Its tasks from last time.
    tasks: Vec<u64>,
}

impl<'a> Attacker<'a> {
    fn new(os: &mut Os, program: usize, port: &'a Port) -> Self {
        let memory = os.memory(program, 1);
        let sender = Sender::new(&port.requests, 0);
        let receiver = Receiver::new(&port.replies, 0);
        Attacker { sender, receiver, last_id: os.last_id, memory, tasks: Vec::new() }
    }

    fn ask(&mut self, call: Call, handle: u64, args: [u64; 3]) {
        self.last_id += 1;
        let request = Message { handle, ..Message::new(self.last_id, call as u32, args) };
        self.sender.send(&request).unwrap();
    }

    /// Makes `count` things from a copy of its memory and cancels that copy. The last
    /// request of every turn is for the copy to use next time.
    fn turn(&mut self, call: Call, count: usize) {
        for task in std::mem::take(&mut self.tasks) {
            self.ask(Call::HandleRevoke, task, [0; 3]);
        }
        let mut made: Vec<_> =
            std::iter::from_fn(|| self.receiver.receive()).map(|reply| reply.handle).collect();
        if let Some(copy) = made.pop().filter(|&copy| copy != 0) {
            for _ in 0..count {
                let args = if call == Call::TaskStart { [0, 0, 3] } else { [0, 8, ALL] };
                self.ask(call, copy, args);
            }
            self.ask(Call::HandleRevoke, copy, [0; 3]);
        }
        if call == Call::TaskStart {
            self.tasks = made.into_iter().filter(|&task| task != 0).collect();
        }
        self.ask(Call::HandleNarrow, self.memory, [0, 8, ALL]);
    }
}

#[test]
fn cancelling_without_end_does_not_keep_others_waiting() {
    let mut os = Os::new(64);
    let attackers = [1, os.begin(&Limits { handles: 128, ..LIMITS })];
    let ports: [Port; 3] = Default::default();
    let mut ends: Vec<_> = (0..3).map(|i| os.kernel.ends(&ports[i], i)).collect();
    let mut hostile = attackers.map(|program| Attacker::new(&mut os, program, &ports[program]));
    // The victim gives everything back in one batch, just before the attack.
    let memories: Vec<_> = (0..8).map(|_| os.memory(0, 1)).collect();
    for memory in memories {
        os.call(0, Call::PageFree, memory, [0; 3]).unwrap();
    }
    let mut turns = 0;
    while os.kernel.programs[0].pages_held > 0 {
        turns += 1;
        assert!(turns < 5000, "the victim never gets its memory back");
        let program = os.kernel.step(&mut os.run, &mut ends, &os.pool, turns).program as usize;
        if program > 0 {
            hostile[program - 1].turn(Call::HandleNarrow, 6);
        }
    }
}

#[test]
fn only_those_that_something_happened_for_are_looked_at() {
    let mut os = Os::new(16);
    let limits = Limits { waits: 8, ..LIMITS };
    let program = os.begin(&limits);
    // Seven that wait for something that never comes, and the last for a moment only.
    for id in 1000..1008 {
        let mut request = Message::new(id, Call::Wait as u32, [0; 3]);
        request.time_limit_us = if id == 1007 { 10 } else { 0 };
        assert_eq!(os.send(program, &request), None);
    }
    os.kernel.set_clock(10);
    let mut replies = [Sealed::EMPTY; 2];
    assert_eq!(os.kernel.due(program), 1 << 7);
    let done = os.kernel.answer(&mut os.run, program, 2, &[], &mut replies);
    assert_eq!((done.polled, done.answered, done.replies), (1, 1, 1));
    assert_eq!(replies[0].message.id, 1007);
    let done = os.kernel.answer(&mut os.run, program, 2, &[], &mut replies);
    assert_eq!((done.polled, done.replies), (0, 0));
    assert!(os.kernel.is_idle(11) && !os.kernel.is_idle(5000), "a look now and then");
    // Once something comes, every one of them hears of it.
    os.kernel.introduce(0, program, 5).unwrap();
    let mut heard = 0;
    for _ in 0..4 {
        heard += os.kernel.answer(&mut os.run, program, 2, &[], &mut replies).replies;
    }
    assert_eq!((heard, os.kernel.waiting(program)), (7, 0));
}

#[test]
fn requests_that_are_due_again_and_again_do_not_hold_up_the_others() {
    let mut os = Os::new(16);
    let program = os.begin(&Limits { waits: 8, ..LIMITS });
    os.kernel.introduce(1, program, 5).unwrap();
    let one = os.gift(program);
    let near = os.call(program, Call::ChannelOpen, one, [0; 3]).unwrap().0;
    // Four that want to read, then one for the inbox.
    for id in 1000..1005 {
        let mut request = Message::new(id, Call::ChannelReceive as u32, [0; 3]);
        request.handle = if id < 1004 { near } else { 0 };
        assert_eq!(os.send(program, &request), None);
    }
    os.kernel.introduce(0, program, 5).unwrap();
    let mut replies = [Sealed::EMPTY; 1];
    for round in 0.. {
        assert!(round < 5, "the last one is not looked at");
        // Nothing to read, but somebody says so each time.
        os.kernel.tell(object(Kind::Channel, 0));
        let done = os.kernel.answer(&mut os.run, program, 1, &[], &mut replies);
        if done.replies == 1 {
            assert_eq!(replies[0].message.id, 1004);
            break;
        }
    }
}

#[test]
fn tasks_without_code_do_not_cost_others_their_turn() {
    let mut os = Os::new(16);
    let ports: [Port; 2] = Default::default();
    let mut ends: Vec<_> = (0..2).map(|i| os.kernel.ends(&ports[i], i)).collect();
    let code = os.memory(0, 1);
    os.call(0, Call::TaskStart, code, [0; 3]).unwrap();
    let mut hostile = Attacker::new(&mut os, 1, &ports[1]);
    for turn in 0..2000 {
        if os.kernel.step(&mut os.run, &mut ends, &os.pool, turn * 20).program == 1 {
            hostile.turn(Call::TaskStart, 3);
        }
        let piece = os.kernel.next_piece().expect("the honest task can always run");
        assert_eq!(piece.program, 0);
        os.kernel.piece_done(20, &Outcome::More);
    }
    assert!(os.kernel.programs[1].requests > 5000);
}

#[test]
fn a_program_does_not_get_back_the_turns_it_missed() {
    let mut os = Os::new(16);
    let brief = os.begin(&Limits { time_us: 1000, ..LIMITS });
    for program in [0, brief] {
        let code = os.memory(program, 1);
        for _ in 0..2 {
            os.call(program, Call::TaskStart, code, [0; 3]).unwrap();
        }
    }
    let had = os.run_pieces(1100);
    assert_eq!(had[..4], [500, 500, 50, 50]); // The second was paused for most of the time.
    os.kernel.set_clock(PERIOD_US);
    let had = os.run_pieces(100);
    assert!((49..=51).contains(&(had[0] + had[1])), "{:?}", &had[..4]);
}

#[test]
fn tiny_pieces_are_not_free() {
    let mut os = Os::new(16);
    let program = os.begin(&Limits { time_us: 100, ..LIMITS });
    let code = os.memory(program, 1);
    os.call(program, Call::TaskStart, code, [0; 3]).unwrap();
    let mut had = 0;
    while os.kernel.next_piece().is_some() {
        had += 1;
        os.kernel.piece_done(0, &Outcome::More);
    }
    assert_eq!(had, 100 / LEAST_US);
}

#[test]
fn an_ended_program_gets_nothing_more() {
    let mut os = Os::new(16);
    let memory = os.memory(0, 1);
    os.kernel.end_program(0);
    // Before any clean-up.
    assert_eq!(os.reads(0, memory), Err(Status::StaleHandle));
    let request = Message::new(1000, Call::PageAlloc as u32, [1, 0, 0]);
    assert_eq!(os.send(0, &request), None);
    os.clean();
    assert_eq!(os.send(0, &request), None);
    assert!(os.kernel.is_free(0));
}

#[test]
fn a_handle_can_be_dropped_without_any_right() {
    let mut os = Os::new(16);
    let (one, _) = (os.gift(0), os.gift(1));
    let memory = os.memory(0, 1);
    os.call(0, Call::HandleShare, memory, [one, 1 | 8, 5]).unwrap();
    let theirs = os.gift(1);
    let part = os.call(1, Call::HandleNarrow, theirs, [0, 8, 1]).unwrap().0;
    assert_eq!(os.call(1, Call::HandleRevoke, theirs, [0; 3]), Err(Status::NotAllowed));
    assert_eq!(os.call(1, Call::HandleClose, theirs, [1, 0, 0]), Err(Status::BadArgument));
    os.call(1, Call::HandleClose, theirs, [0; 3]).unwrap();
    // It is gone with its copies, and what it was made from is still there.
    assert_eq!(os.reads(1, theirs), Err(Status::StaleHandle));
    assert_eq!(os.reads(1, part), Err(Status::StaleHandle));
    assert!(os.reads(0, memory).is_ok());
    assert_eq!(os.call(1, Call::HandleClose, theirs, [0; 3]), Err(Status::StaleHandle));
    os.clean();
    assert_eq!(os.kernel.gifts[0][1], 1); // Only the introduction, so there is room again.
}

#[test]
fn chacha20_gives_the_published_blocks() {
    // RFC 8439, section 2.3.2.
    let key = [0, 4, 8, 12, 16, 20, 24, 28].map(|i: u32| 0x0302_0100 + i * 0x0101_0101);
    let expected = [
        0xe4e7_f110,
        0x1559_3bd1,
        0x1fdd_0f50,
        0xc471_20a3,
        0xc7f4_d1c7,
        0x0368_c033,
        0x9aaa_2204,
        0x4e6c_d4c3,
        0x4664_82d2,
        0x09aa_9f07,
        0x05d7_c214,
        0xa202_8bd9,
        0xd19c_12b5,
        0xb94e_16de,
        0xe883_d0cb,
        0x4e3c_50a2,
    ];
    assert_eq!(block(&key, 1, &[0x0900_0000, 0x4a00_0000, 0]), expected);
    // Appendix A.1, test vector 1: all zeros.
    let expected = [
        0xade0_b876,
        0x903d_f1a0,
        0xe56a_5d40,
        0x28bd_8653,
        0xb819_d2bd,
        0x1aed_8da0,
        0xccef_36a8,
        0xc70d_778b,
        0x7c59_41da,
        0x8d48_5751,
        0x3fe0_2477,
        0x374a_d8b8,
        0xf4b8_436a,
        0x1ca1_1815,
        0x69b6_87c3,
        0x8665_eeb2,
    ];
    assert_eq!(block(&[0; 8], 0, &[0; 3]), expected);
}

#[test]
fn every_use_of_the_random_key_replaces_it() {
    let mut os = Os::new(16);
    let before = os.kernel.key;
    let (_, numbers) = os.call(0, Call::Random, 0, [0; 3]).unwrap();
    // The first half of the block is the new key and the program gets some of the rest.
    // The run makes the nonce: its number, and one block for the start and each source.
    let number = fresh(&mut Chance::new(1)).number;
    let made = block(&before, 0, &[number as u32, (number >> 32) as u32, 4]);
    assert_eq!(os.kernel.key[..], made[..8]);
    let bytes: Vec<u8> = made[8..14].iter().flat_map(|word| word.to_le_bytes()).collect();
    let told: Vec<u8> = numbers.iter().flat_map(|word| word.to_le_bytes()).collect();
    assert_eq!(told, bytes);
}

#[test]
fn no_random_numbers_before_two_sources_have_spoken() {
    let mut os = Os::new(16);
    let mut chance = Chance::new(5);
    let silent = Fresh { seeds: [[0; 8]; 3], ..fresh(&mut chance) };
    // Also a kernel that had enough before must start again after every stop.
    os.run = os.kernel.begin(&silent);
    let mut ask = Message::new(1000, Call::Random as u32, [0; 3]);
    ask.time_limit_us = 50;
    let mut reply = ask;
    assert_eq!(os.send(0, &ask), None);
    let mut seed = || fresh(&mut chance).seeds[0];
    assert!(os.kernel.wants_seed(&os.run));
    assert!(!os.kernel.seed(&mut os.run, 0, &[0; 8])); // A broken source.
    assert!(!os.kernel.seed(&mut os.run, 1, &[u32::MAX; 8]));
    assert!(!os.kernel.seed(&mut os.run, SOURCES, &seed()));
    for _ in 0..3 {
        assert!(os.kernel.seed(&mut os.run, 0, &seed())); // The same one three times.
        assert!(!os.kernel.poll(&mut os.run, 0, 0, &mut reply));
    }
    assert!(os.kernel.seed(&mut os.run, 2, &seed()));
    assert!(os.kernel.poll(&mut os.run, 0, 0, &mut reply));
    assert_eq!((reply.id, reply.code), (1000, Status::Ok as u32));
    assert!(!os.kernel.wants_seed(&os.run));

    // Without them, the time limit ends it.
    os.run = os.kernel.begin(&silent);
    ask.id = 1001;
    assert_eq!(os.send(0, &ask), None);
    os.kernel.set_clock(50);
    assert!(os.kernel.poll(&mut os.run, 0, 0, &mut reply));
    assert_eq!((reply.code, reply.args), (Status::TimedOut as u32, [0; 3]));
}

#[test]
fn a_restored_kernel_does_not_repeat_its_random_numbers() {
    let mut os = Os::new(16);
    let mut saved = empty_kernel();
    copy_kernel(&os.kernel, &mut saved);
    let mut chance = Chance::new(9);
    let same = fresh(&mut chance);
    let mut seen = std::collections::HashSet::new();
    let mut draw = |os: &mut Os| {
        for _ in 0..100 {
            for number in os.call(0, Call::Random, 0, [0; 3]).unwrap().1 {
                assert!(seen.insert(number), "the same number twice");
            }
        }
    };
    draw(&mut os);
    // With everything new, with only a new number, and with only new randomness.
    let starts = [
        fresh(&mut chance),
        same,
        Fresh { number: same.number + 1, ..same },
        Fresh { seeds: fresh(&mut chance).seeds, ..same },
    ];
    for start in starts {
        copy_kernel(&saved, &mut os.kernel);
        os.run = os.kernel.begin(&start);
        draw(&mut os);
    }
    // Even if someone goes back to the copy and forgets to begin a new run.
    copy_kernel(&saved, &mut os.kernel);
    draw(&mut os);
}

#[test]
fn random_numbers_do_not_run_out() {
    let mut os = Os::new(16);
    let mut seen = std::collections::HashSet::new();
    // At a million a second, one program gets this far in little more than an hour.
    for made in [0, u32::MAX as u64 - 5] {
        os.run.made = made;
        for _ in 0..20 {
            for number in os.call(0, Call::Random, 0, [0; 3]).unwrap().1 {
                assert!(seen.insert(number), "the same number twice");
            }
        }
        assert!(os.kernel.seed(&mut os.run, 0, &fresh(&mut Chance::new(4)).seeds[0]));
    }
}

#[test]
fn new_randomness_is_wanted_now_and_then() {
    let mut os = Os::new(16);
    for second in 1..=60 {
        assert!(!os.kernel.wants_seed(&os.run));
        os.kernel.set_clock(second * 1_000_000);
    }
    assert!(os.kernel.wants_seed(&os.run));
    let before = os.kernel.key;
    let seed = fresh(&mut Chance::new(3)).seeds[0];
    assert!(os.kernel.seed(&mut os.run, 0, &seed));
    assert!(os.kernel.key != before && !os.kernel.wants_seed(&os.run));
}

#[test]
fn short_simulated_disasters() {
    for seed in 0..20 {
        run(seed, 3000).unwrap();
    }
}

#[test]
fn a_quiet_program_goes_before_the_busy_ones() {
    let mut os = Os::new(16);
    for _ in 0..6 {
        os.begin(&Limits { tasks: 0, channels: 0, ..LIMITS });
    }
    let (all, busy) = (0xff, 0xfe);
    let mut turns = [0; 8];
    let turn = |kernel: &mut crate::Kernel, asked: u32| {
        let next = kernel.next_to_serve_of(asked);
        kernel.served(next, next != 0);
        next
    };
    assert_eq!(turn(&mut os.kernel, all), 0);
    for _ in 0..700 {
        // Program 0 asks for one thing at a time, and the others never stop.
        turns[turn(&mut os.kernel, busy)] += 1;
        let next = turn(&mut os.kernel, all);
        if next != 0 {
            turns[next] += 1;
            assert_eq!(turn(&mut os.kernel, all), 0, "at most one goes before it");
        }
    }
    let (most, least) = (turns[1..].iter().max().unwrap(), turns[1..].iter().min().unwrap());
    assert!(turns[0] == 0 && *least > 0 && most - least <= 1, "{turns:?}");
    // If it never stops either, they all simply take turns.
    let mut turns = [0; 8];
    for _ in 0..800 {
        let next = os.kernel.next_to_serve_of(all);
        os.kernel.served(next, true);
        turns[next] += 1;
    }
    assert!(turns.iter().all(|&count| (99..=101).contains(&count)), "{turns:?}");
}

/// Quiet programs that ask again at once must not keep another quiet one waiting.
#[test]
fn quiet_programs_do_not_overtake_each_other() {
    let mut os = Os::new(16);
    for _ in 0..6 {
        os.begin(&Limits { tasks: 0, channels: 0, ..LIMITS });
    }
    for program in 0..8 {
        os.kernel.served(program, program == 0);
    }
    for round in 0..100 {
        // Programs 1 to 3 always ask for one more thing, and 0 for many.
        for _ in 0..round % 5 {
            let next = os.kernel.next_to_serve_of(0b0000_1111);
            os.kernel.served(next, next == 0);
        }
        // Now 7 asks as well.
        let mut turns = 1;
        while os.kernel.next_to_serve_of(0b1000_1111) != 7 {
            turns += 1;
        }
        // At most two that were there before, three newcomers, and two regular turns.
        assert!(turns <= 8, "it waited for {turns} turns");
        os.kernel.served(7, false);
    }
}

/// Quiet programs that always ask for one more thing must not keep a busy one waiting.
#[test]
fn a_busy_program_is_not_starved_by_quiet_ones() {
    let mut os = Os::new(16);
    for _ in 0..6 {
        os.begin(&Limits { tasks: 0, channels: 0, ..LIMITS });
    }
    let mut since = 0;
    for _ in 0..1000 {
        let next = os.kernel.next_to_serve_of(0b111);
        os.kernel.served(next, next == 0);
        since = if next == 0 { 0 } else { since + 1 };
        // Three regular turns, with three early ones before each.
        assert!(since <= 12, "it waited for {since} turns");
    }
}

/// The queue of a new program must hold nothing of the program that had it before, and
/// nobody else may know its key.
#[test]
fn a_new_program_gets_empty_queues_with_a_key_of_their_own() {
    let mut os = Os::new(16);
    let ports = [Port::default(), Port::default()];
    let letter = Message::new(1, Call::Nop as u32, [1, 2, 3]);
    let mut keys = vec![];
    for program in [0, 1, 0] {
        let port = &ports[program];
        assert!(os.kernel.open(&mut os.run, program, port));
        let key = os.kernel.key_of(program);
        assert_eq!(port.requests.key_word().load(Ordering::Relaxed), key);
        assert_eq!(port.replies.key_word().load(Ordering::Relaxed), key);
        assert!(key != 0 && !keys.contains(&key), "{keys:x?} and {key:x}");
        keys.push(key);
        for ring in [&port.requests, &port.replies] {
            assert_eq!(ring.taken_word().load(Ordering::Relaxed), 0);
            assert_eq!(Receiver::new(ring, 0).receive(), None);
            for position in 0..SLOTS as u64 {
                for word in ring.slot_words(position) {
                    assert_eq!(word.load(Ordering::Relaxed), 0);
                }
            }
            // This is what the next program must not find.
            for _ in 0..SLOTS {
                Sender::new(ring, 0).send(&letter).unwrap();
            }
            ring.taken_word().store(SLOTS as u64, Ordering::Relaxed);
        }
    }
    // Without enough randomness there is no key, so it cannot start yet.
    let mut run = os.kernel.begin(&Fresh { number: 9, seeds: [[0; 8]; SOURCES] });
    assert!(!os.kernel.open(&mut run, 0, &ports[0]));
}
