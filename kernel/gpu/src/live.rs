//! Pretend programs on the processor that talk to the kernel on the GPU.
//!
//! For the test, the processor has a kernel of its own. The GPU writes down which
//! program it served when, and the processor does the same with the same requests. All
//! replies must then be equal, and at the end every byte of the two kernels.

use std::collections::{HashSet, VecDeque};
use std::error::Error;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chos_abi::call::{Call, Status};
use chos_abi::message::Message;
use chos_abi::ring::SendError;
use chos_abi::ring::sealed::{Receiver, Sealed, Sender};
use chos_kernel::sim::{Chance, Client, bytes, check_tables, empty_kernel, free_words, set_taken};
use chos_kernel::{CLEAN_UNITS, Kernel, Limits, MOST_REPLIES, PROGRAMS, ROWS, Run};

use crate::card::Card;
use crate::kernels::{BEGAN, ENDED, FOR_EVER, GRAIN, MORE, RUN_NS, Shared, outcome, set_up};

#[derive(Clone, Copy)]
pub enum Work {
    Same(Call),
    Mixed,
}

struct Side {
    client: Client,
    sender: Sender<'static>,
    receiver: Receiver<'static>,
    next_id: u64,
    /// Made, but there was no room in the queue.
    held_up: Option<Message>,
    /// In the order they were sent, for the processor's own kernel.
    sent: VecDeque<Message>,
    /// Replies that have not been compared yet.
    real: VecDeque<Message>,
    expected: VecDeque<Message>,
    /// Handles this program cancelled, and has had the answer.
    cancelled: HashSet<u64>,
    /// Requests that must be refused: made-up handles and expired ones.
    made_up: HashSet<u64>,
    expired: HashSet<u64>,
    /// The kernel has ended this program.
    ended: bool,
}

struct Twin {
    kernel: Box<Kernel>,
    /// `None` until the GPU has begun.
    run: Option<Run<'static>>,
}

/// Call numbers so far.
const CALLS: usize = Call::ALL.len();

pub struct Live {
    pub card: Card,
    shared: &'static Shared,
    sides: Vec<Side>,
    chance: Chance,
    twin: Option<Twin>,
    events: u64,
    compared: u64,
    refused: [u64; 2],
    replies: [u64; 10],
    /// Requests that were done, by call number.
    done: [u64; CALLS],
    zeroed: usize,
}

impl Live {
    pub fn new(mut card: Card, limits: &Limits, programs: u32, seed: u64, twin: bool) -> Self {
        let shared = card.shared();
        let mut chance = Chance::new(seed);
        card.write_events(twin);
        let sides = (0..programs as usize)
            .map(|program| Side {
                client: Client::new(&mut chance, program as u64 + 1, if twin { 10 } else { 0 }),
                sender: Sender::new(&shared.ports[program].requests, 0),
                receiver: Receiver::new(&shared.ports[program].replies, 0),
                next_id: 1 << 40,
                held_up: None,
                sent: VecDeque::new(),
                real: VecDeque::new(),
                expected: VecDeque::new(),
                cancelled: HashSet::new(),
                made_up: HashSet::new(),
                expired: HashSet::new(),
                ended: false,
            })
            .collect();
        let twin = twin.then(|| {
            let mut twin = Twin { kernel: empty_kernel(), run: None };
            set_up(&mut twin.kernel, 1024, 0, limits, programs);
            twin
        });
        Live {
            card,
            shared,
            sides,
            chance,
            twin,
            events: 0,
            compared: 0,
            refused: [0; 2],
            replies: [0; 10],
            done: [0; CALLS],
            zeroed: 0,
        }
    }

    /// Sends one more request for this program, if there is room.
    fn send(&mut self, program: usize, work: Work) -> Result<bool, Box<dyn Error>> {
        let side = &mut self.sides[program];
        let message = match (side.held_up.take(), work) {
            (Some(message), _) => message,
            (None, Work::Same(call)) => {
                side.next_id += 1;
                let args = [self.chance.any(), self.chance.any(), self.chance.any()];
                let message = Message::new(side.next_id, call as u32, args);
                side.client.open.push(message);
                message
            }
            (None, Work::Mixed) if self.twin.is_some() && self.chance.percent(2) => {
                side.client.hostile = 100;
                let old = side.client.retry(&mut self.chance);
                side.client.hostile = 10;
                let Some(old) = old else { return Ok(false) };
                old
            }
            (None, Work::Mixed) => {
                let mut message = side.client.request(&mut self.chance);
                // Nothing here ends and restarts programs, so nobody may wait for ever.
                let limit = message.time_limit_us.clamp(1, 100);
                let open = side.client.open.last_mut().expect("the new request");
                open.time_limit_us = limit;
                message.time_limit_us = limit;
                let handle = message.handle;
                if handle as u32 as usize >= ROWS || handle >> 32 > 1 << 24 {
                    side.made_up.insert(message.id);
                } else if side.cancelled.contains(&handle) {
                    side.expired.insert(message.id);
                }
                message
            }
        };
        match side.sender.send(&message) {
            Ok(()) => {
                if self.twin.is_some() {
                    side.sent.push_back(message);
                }
                Ok(true)
            }
            Err(SendError::Full) => {
                side.held_up = Some(message);
                Ok(false)
            }
            Err(SendError::Corrupt) => Err("the GPU broke a queue".into()),
        }
    }

    /// Takes the next reply for this program.
    fn receive(&mut self, program: usize) -> Result<bool, Box<dyn Error>> {
        let side = &mut self.sides[program];
        let Some(reply) = side.receiver.receive() else { return Ok(false) };
        self.replies[reply.code as usize % 10] += 1;
        let request = side.client.open.iter().find(|open| open.id == reply.id).copied();
        if let Some(request) = request {
            let call = Call::from_u32(request.code);
            let ok = reply.code == Status::Ok as u32;
            if ok {
                self.done[request.code as usize] += 1;
            }
            if ok && matches!(call, Some(Call::HandleRevoke | Call::PageFree)) {
                side.cancelled.insert(request.handle);
            }
            // `Nop` does not use its handle.
            for (kind, ids) in [&mut side.made_up, &mut side.expired].into_iter().enumerate() {
                if ids.remove(&reply.id) && call != Some(Call::Nop) {
                    if ok {
                        return Err(format!("{request:?} was not refused").into());
                    }
                    self.refused[kind] += 1;
                }
            }
            if matches!(call, Some(Call::Nop)) && ok && reply.args != request.args {
                return Err(format!("{request:?} got {reply:?}").into());
            }
        }
        side.client.learn(&reply);
        if self.twin.is_some() {
            side.real.push_back(reply);
        }
        Ok(true)
    }

    /// Repeats what the GPU did, and compares the replies.
    fn compare(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(twin) = &mut self.twin else { return Ok(()) };
        while let Some([now_us, served, used_us, able]) = self.shared.event(self.events) {
            self.events += 1;
            if served == BEGAN {
                let fresh = self.card.given.pop_front().ok_or("a run that was never started")?;
                twin.run = Some(twin.kernel.begin(&fresh));
                continue;
            }
            let run = twin.run.as_mut().ok_or("a turn before the first run")?;
            let ended = served & ENDED != 0;
            let program = (served as u16 & !(ENDED as u16)) as usize;
            let polled = (served >> 16) as u16 as u32;
            let taken = ((served & !MORE) >> 32) as u16 as u32;
            let zeroed = (served >> 49) as usize * GRAIN;
            if zeroed > 0 {
                twin.kernel.zeroed(zeroed);
                self.zeroed += zeroed;
            }
            twin.kernel.set_clock(now_us);
            let next = twin.kernel.next_to_serve_of(able as u32);
            if next != program {
                return Err(format!("the GPU served {program}, not {next}").into());
            }
            if program < PROGRAMS {
                let side = &mut self.sides[program];
                let mut requests = Vec::new();
                for _ in 0..taken {
                    let next = side.sent.pop_front();
                    let message = next.ok_or("the GPU took a request never sent")?;
                    requests.push(Sealed { stamp: 0, message });
                }
                let mut replies = [Sealed::EMPTY; MOST_REPLIES];
                let done = twin.kernel.answer(run, program, polled, &requests, &mut replies);
                if done.polled != polled {
                    return Err(format!("{done:?}, but the GPU looked at {polled}").into());
                }
                let replies = replies[..done.replies as usize].iter();
                side.expected.extend(replies.map(|reply| reply.message));
                if ended {
                    twin.kernel.end_program(program);
                    side.ended = true;
                }
            }
            if served & MORE != 0 {
                continue;
            }
            twin.kernel.clean(&[], CLEAN_UNITS);
            let ran = served >> 48 & 1 != 0;
            match twin.kernel.next_piece() {
                Some(piece) if ran => {
                    twin.kernel.piece_done(used_us, &outcome(piece.argument, used_us));
                }
                None if !ran => {}
                other => return Err(format!("{other:?}, but on the GPU {ran}").into()),
            }
        }
        self.shared.read.store(self.events, Ordering::Release);
        for (program, side) in self.sides.iter_mut().enumerate() {
            while let (Some(real), Some(expected)) = (side.real.front(), side.expected.front()) {
                if real != expected {
                    let why = format!("program {program}: {real:?}, expected {expected:?}");
                    return Err(why.into());
                }
                side.real.pop_front();
                side.expected.pop_front();
                self.compared += 1;
            }
        }
        Ok(())
    }

    /// All programs at once, each with up to `window` requests open, until `count`
    /// replies have come back. Returns how many there were.
    pub fn run(&mut self, work: Work, count: u64, window: usize) -> Result<u64, Box<dyn Error>> {
        let mut done = 0;
        let mut progress = Instant::now();
        while done < count {
            let before = done;
            for program in 0..self.sides.len() {
                if self.sides[program].ended {
                    continue;
                }
                while self.receive(program)? {
                    done += 1;
                }
                while self.sides[program].client.open.len() < window {
                    if !self.send(program, work)? {
                        break;
                    }
                }
            }
            self.compare()?;
            self.card.keep_running()?;
            if done > before {
                progress = Instant::now();
            } else if progress.elapsed() > Duration::from_secs(5) {
                return Err(format!("no reply for 5 seconds after {done}").into());
            }
        }
        // Let everything that is still open finish.
        while self.sides.iter().any(|side| !side.client.open.is_empty() || side.held_up.is_some()) {
            for program in 0..self.sides.len() {
                if self.sides[program].held_up.is_some() {
                    self.send(program, work)?;
                }
                while self.receive(program)? {
                    done += 1;
                }
            }
            self.compare()?;
            self.card.keep_running()?;
            if progress.elapsed() > Duration::from_secs(8) {
                let open: Vec<_> = self.sides.iter().flat_map(|side| &side.client.open).collect();
                return Err(format!("never answered: {open:?}").into());
            }
        }
        Ok(done)
    }

    /// The last program writes nonsense into its queue while it has work open. The GPU
    /// must end it, and clean up after it, while the others go on.
    pub fn break_last_queue(&mut self) -> Result<(), Box<dyn Error>> {
        let program = self.sides.len() - 1;
        for _ in 0..40 {
            self.send(program, Work::Mixed)?;
        }
        let start = Instant::now();
        while !self.sides[program].ended {
            set_taken(&self.shared.ports[program], u64::MAX);
            self.send(program, Work::Same(Call::Nop))?;
            self.compare()?;
            self.card.keep_running()?;
            if start.elapsed() > Duration::from_secs(5) {
                return Err("the GPU does not notice a broken queue".into());
            }
        }
        // What it was told before its end must be right as well.
        while self.receive(program)? {}
        self.compare()?;
        let side = &mut self.sides[program];
        side.client.open.clear();
        side.sent.clear();
        side.held_up = None;
        Ok(())
    }

    /// Starts a task whose pieces do nothing, and that never ends.
    pub fn start_empty_task(&mut self) -> Result<(), Box<dyn Error>> {
        let mut handle = 0;
        for (call, args) in [(Call::PageAlloc, [1, 0, 0]), (Call::TaskStart, [0, FOR_EVER, 0])] {
            let side = &mut self.sides[0];
            side.next_id += 1;
            let request = Message { handle, ..Message::new(side.next_id, call as u32, args) };
            side.sender.send(&request).map_err(|error| format!("{error:?}"))?;
            let start = Instant::now();
            let reply = loop {
                self.card.keep_running()?;
                if let Some(reply) = self.sides[0].receiver.receive() {
                    break reply;
                }
                if start.elapsed() > Duration::from_secs(5) {
                    return Err("no reply for 5 seconds".into());
                }
            };
            if reply.code != Status::Ok as u32 {
                return Err(format!("{request:?} got {reply:?}").into());
            }
            handle = reply.handle;
        }
        Ok(())
    }

    /// All programs but the first wait for as many things as they may, which never come.
    /// The kernel then looks at all of these requests again and again.
    pub fn wait_in_vain(&mut self, waits: u32) -> Result<(), Box<dyn Error>> {
        // First comes the notice about itself, and one from each other program.
        let notices = self.sides.len() as u32;
        for side in &mut self.sides[1..] {
            for _ in 0..notices + waits {
                side.next_id += 1;
                let request = Message::new(side.next_id, Call::ChannelReceive as u32, [0; 3]);
                side.sender.send(&request).map_err(|error| format!("{error:?}"))?;
            }
        }
        let start = Instant::now();
        for program in 1..self.sides.len() {
            for _ in 0..notices {
                let reply = loop {
                    self.card.keep_running()?;
                    if let Some(reply) = self.sides[program].receiver.receive() {
                        break reply;
                    }
                    if start.elapsed() > Duration::from_secs(5) {
                        return Err("no reply for 5 seconds".into());
                    }
                };
                if reply.code != Status::Ok as u32 {
                    return Err(format!("a notice was refused: {reply:?}").into());
                }
            }
        }
        Ok(())
    }

    /// How long one turn takes when nobody asks for anything, in ns.
    pub fn idle_turn(&mut self) -> Result<u64, Box<dyn Error>> {
        let before = self.shared.steps.load(Ordering::Acquire);
        let runs = self.card.launched;
        while self.card.launched < runs + 4 {
            self.card.keep_running()?;
        }
        let steps = self.shared.steps.load(Ordering::Acquire) - before;
        // `runs` was the last run of something else, or none.
        Ok(3 * RUN_NS / steps.max(1))
    }

    /// The first program sends one request at a time. Returns how long each took, apart
    /// from those that had to wait for something.
    pub fn one_at_a_time(
        &mut self,
        work: Work,
        count: u64,
    ) -> Result<Vec<Duration>, Box<dyn Error>> {
        let mut times = Vec::with_capacity(count as usize);
        while (times.len() as u64) < count {
            self.card.keep_running()?;
            let start = Instant::now();
            if !self.send(0, work)? {
                return Err("no room for a single request".into());
            }
            let request = *self.sides[0].client.open.last().expect("the request");
            let call = Call::from_u32(request.code);
            let waits = matches!(call, Some(Call::Wait | Call::ChannelReceive | Call::ChannelSend));
            while !self.receive(0)? {
                self.card.keep_running()?;
                if start.elapsed() > Duration::from_secs(5) {
                    return Err("no reply for 5 seconds".into());
                }
                std::hint::spin_loop();
            }
            if !waits {
                times.push(start.elapsed());
            }
        }
        Ok(times)
    }

    /// Stops the GPU and checks that nothing is left over on either side.
    pub fn finish(&mut self) -> Result<(), Box<dyn Error>> {
        self.card.stop()?;
        self.compare()?;
        for (program, side) in self.sides.iter_mut().enumerate() {
            if side.receiver.receive().is_some() {
                return Err(format!("program {program} got a reply it did not ask for").into());
            }
            if !(side.sent.is_empty() && side.real.is_empty() && side.expected.is_empty()) {
                return Err(format!("program {program}: requests or replies were lost").into());
            }
        }
        if let Some(twin) = &self.twin {
            let written = self.shared.written.load(Ordering::Acquire);
            if written != self.events {
                return Err(format!("{written} events, but {} were read", self.events).into());
            }
            check_tables(&twin.kernel)?;
            for (program, _) in self.sides.iter().enumerate().filter(|(_, side)| side.ended) {
                if !twin.kernel.is_free(program) {
                    return Err(format!("program {program} was not cleaned up").into());
                }
                println!("program {program} broke its queue, was ended and left nothing behind");
            }
            let (real, expected) = (self.card.kernel_bytes()?, bytes(&twin.kernel));
            if let Some(at) = real.iter().zip(expected).position(|(a, b)| a != b) {
                return Err(format!("the two kernels differ at byte {at}").into());
            }
            // The tasks wrote in their memory, so what came back must have been zeroed.
            let (pool, mut free) = (self.card.pool_words()?, 0);
            for word in free_words(&twin.kernel) {
                free += 1;
                if pool[word] != 0 {
                    return Err(format!("word {word} is free but not zero").into());
                }
            }
            let used = pool.iter().filter(|&&word| word != 0).count();
            println!(
                "{} replies equal to the processor's, {} turns, {} runs of the GPU, {} bytes of \
                 state equal at the end",
                self.compared,
                self.events,
                self.card.launched,
                real.len()
            );
            println!(
                "      refused, as they must be: {} made-up handles and {} expired ones",
                self.refused[0], self.refused[1]
            );
            println!(
                "      {} MB of memory was zeroed, all {free} free words are zero, {used} others \
                 are not",
                self.zeroed >> 17
            );
            println!("      replies by status, from Ok to Forgotten: {:?}", self.replies);
            println!("      done, by call, from Nop to Random: {:?}", self.done);
        }
        Ok(())
    }
}
