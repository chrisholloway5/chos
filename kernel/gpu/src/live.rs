//! Pretend programs on the processor that talk to the kernels on the GPU.
//!
//! For the test, the processor has kernels of its own. The GPU writes down which
//! program it served when, and the processor does the same with the same requests. All
//! replies must then be equal, and at the end every byte of all kernels.

use std::collections::{HashSet, VecDeque};
use std::error::Error;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chos_abi::call::{Call, Status};
use chos_abi::capability::Issuer;
use chos_abi::message::Message;
use chos_abi::ring::SendError;
use chos_abi::ring::sealed::{Receiver, Sealed, Sender};
use chos_kernel::sim::{
    Chance, Client, Groups, bytes, check_tables, empty_groups, free_words, set_taken,
};
use chos_kernel::{CLEAN_UNITS, Limits, MOST_REPLIES, PROGRAMS, Port, ROWS, Run, World};

use crate::card::{Card, Setup};
use crate::layout::{ASKS_MORE, BEGAN, ENDED, EVENTS, GRAIN, MORE, RUN_NS, RunEnd};
use crate::orders::{END, INTRODUCE, Order, START, carry_out, group_of, program_of};
use crate::serve::{FOR_EVER, outcome};

#[derive(Clone, Copy)]
pub enum Work {
    Same(Call),
    Mixed,
}

struct Side {
    /// Its name, and its place among all programs.
    name: u64,
    port: &'static Port,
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

/// The processor's own kernels.
struct Twin {
    groups: Groups,
    /// `None` until the GPU has begun, and after it has stopped.
    runs: Vec<Option<Run<'static>>>,
    /// How many runs and events of each group were repeated.
    begun: Vec<usize>,
    events: Vec<u64>,
    world: World<'static>,
    /// Keeps the queues of the real programs out of this.
    nowhere: Box<Port>,
}

impl Twin {
    fn new(setup: Setup) -> Self {
        let mut groups = empty_groups(setup.groups);
        for (group, kernel) in groups.kernels.iter_mut().enumerate() {
            kernel.start_group(group, Issuer { machine: 0, boot: 1 }, setup.pages, 0);
        }
        // Only a test does this, so it may keep the memory for good.
        let posts = &*Box::leak(std::mem::take(&mut groups.posts));
        let boards = &*Box::leak(std::mem::take(&mut groups.boards));
        Twin {
            groups,
            runs: (0..setup.groups).map(|_| None).collect(),
            begun: vec![0; setup.groups],
            events: vec![0; setup.groups],
            world: World { boards, outgoing: posts, incoming: posts },
            nowhere: Box::default(),
        }
    }

    fn all_leave(&mut self) {
        for (kernel, run) in self.groups.kernels.iter_mut().zip(&mut self.runs) {
            if let Some(run) = run.take() {
                kernel.leave(&run);
            }
        }
    }
}

/// Call numbers so far.
const CALLS: usize = Call::ALL.len();

pub struct Live {
    pub card: Card,
    ends: &'static [RunEnd],
    sides: Vec<Side>,
    chance: Chance,
    twin: Option<Twin>,
    compared: u64,
    refused: [u64; 2],
    replies: [u64; 10],
    /// Requests that were done, by call number.
    done: [u64; CALLS],
    zeroed: usize,
}

impl Live {
    /// `card.setup.events` says whether the processor repeats everything.
    pub fn new(card: Card, seed: u64) -> Self {
        Live {
            ends: card.ends(),
            sides: vec![],
            chance: Chance::new(seed),
            twin: card.setup.events.then(|| Twin::new(card.setup)),
            card,
            compared: 0,
            refused: [0; 2],
            replies: [0; 10],
            done: [0; CALLS],
            zeroed: 0,
        }
    }

    /// Lets the GPU carry out orders, and the processor's own kernels as well. Both must
    /// choose the same places and the same names.
    pub fn command(&mut self, orders: &mut [Order]) -> Result<(), Box<dyn Error>> {
        self.stop()?;
        let given = self.card.command(orders)?;
        let Some(twin) = &mut self.twin else { return Ok(()) };
        twin.all_leave();
        let mut orders = orders.iter();
        for (fresh, count) in given {
            for (i, order) in orders.by_ref().take(count).enumerate() {
                let mut again = *order;
                let mut fresh = fresh;
                fresh.number = fresh.number.wrapping_add(i as u64);
                let nowhere = &raw const *twin.nowhere;
                carry_out(&mut twin.groups.kernels, twin.world, &fresh, &mut again, |_, _| nowhere);
                if again.answer != order.answer {
                    return Err(format!("the GPU: {order:?}, the processor: {again:?}").into());
                }
            }
        }
        Ok(())
    }

    /// Starts programs on the PC. The GPU says where.
    pub fn add(&mut self, limits: &Limits, programs: usize) -> Result<(), Box<dyn Error>> {
        let start = Order { limits: *limits, ..Order::new(START, 1, 0) };
        let mut orders = vec![start; programs];
        self.command(&mut orders)?;
        let hostile = if self.twin.is_some() { 10 } else { 0 };
        for order in orders {
            let name = order.answer.checked_sub(1).ok_or("no room for another program")?;
            let port = &self.card.ports()[name as u32 as usize];
            let label = self.sides.len() as u64 + 1;
            self.sides.push(Side {
                name,
                port,
                client: Client::new(&mut self.chance, label, hostile),
                sender: Sender::new(&port.requests, 0),
                receiver: Receiver::new(&port.replies, 0),
                next_id: 1 << 40,
                held_up: None,
                sent: VecDeque::new(),
                real: VecDeque::new(),
                expected: VecDeque::new(),
                cancelled: HashSet::new(),
                made_up: HashSet::new(),
                expired: HashSet::new(),
                ended: false,
            });
        }
        Ok(())
    }

    /// Introduces programs of the same group to each other, or all of them.
    pub fn introduce(&mut self, all: bool) -> Result<(), Box<dyn Error>> {
        let mut orders = vec![];
        let names = || self.sides.iter().filter(|side| !side.ended).map(|side| side.name);
        for about in names() {
            for to in names() {
                if about != to && (all || group_of(about) == group_of(to)) {
                    orders.push(Order::new(INTRODUCE, about, to));
                }
            }
        }
        self.command(&mut orders)?;
        match orders.iter().find(|order| order.answer == 0) {
            Some(order) => Err(format!("not done: {order:?}").into()),
            None => Ok(()),
        }
    }

    /// How many programs each group has.
    pub fn spread(&self) -> Vec<usize> {
        let mut spread = vec![0; self.card.setup.groups];
        for side in &self.sides {
            spread[group_of(side.name)] += 1;
        }
        spread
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
        for group in 0..self.card.setup.groups {
            self.repeat(group)?;
        }
        for side in &mut self.sides {
            while let (Some(real), Some(expected)) = (side.real.front(), side.expected.front()) {
                if real != expected {
                    let why = format!("{:x}: {real:?}, expected {expected:?}", side.name);
                    return Err(why.into());
                }
                side.real.pop_front();
                side.expected.pop_front();
                self.compared += 1;
            }
        }
        Ok(())
    }

    fn repeat(&mut self, group: usize) -> Result<(), Box<dyn Error>> {
        let Some(twin) = &mut self.twin else { return Ok(()) };
        let events = self.card.events(group);
        let kernel = &mut twin.groups.kernels[group];
        loop {
            let position = twin.events[group];
            let Some([now_us, served, used_us, asked]) =
                events[position as usize % EVENTS].read(position)
            else {
                break;
            };
            twin.events[group] += 1;
            if served == BEGAN {
                if let Some(run) = twin.runs[group].take() {
                    kernel.leave(&run);
                }
                let fresh = self.card.given.get(twin.begun[group]);
                twin.begun[group] += 1;
                let fresh = fresh.ok_or("a run that was never started")?;
                twin.runs[group] = Some(kernel.begin_in(twin.world, fresh));
                continue;
            }
            let run = twin.runs[group].as_mut().ok_or("a turn before the first run")?;
            let ended = served & ENDED != 0;
            let program = (served & (ASKS_MORE - 1)) as usize;
            let polled = (served >> 16) as u16 as u32;
            let taken = ((served & !MORE) >> 32) as u16 as u32;
            let zeroed = (served >> 49) as usize * GRAIN;
            if zeroed > 0 {
                kernel.zeroed(zeroed);
                self.zeroed += zeroed;
            }
            kernel.set_clock(now_us);
            let next = kernel.next_to_serve_of(asked as u32);
            if next != program {
                return Err(format!("group {group} served {program}, not {next}").into());
            }
            if program < PROGRAMS {
                if taken > 1 && kernel.running() > 1 {
                    return Err(format!("{taken} requests in one turn, while others wait").into());
                }
                let name = kernel.name_of(program);
                let side = self.sides.iter_mut().find(|side| side.name == name);
                let side = side.ok_or("the GPU served a program that nobody started")?;
                let mut requests = Vec::new();
                for _ in 0..taken {
                    let next = side.sent.pop_front();
                    let message = next.ok_or("the GPU took a request never sent")?;
                    requests.push(Sealed { stamp: 0, message });
                }
                let mut replies = [Sealed::EMPTY; MOST_REPLIES];
                let done = kernel.answer(run, program, polled, &requests, &mut replies);
                if done.polled != polled {
                    return Err(format!("{done:?}, but the GPU looked at {polled}").into());
                }
                let replies = replies[..done.replies as usize].iter();
                side.expected.extend(replies.map(|reply| reply.message));
                kernel.served(program, served & ASKS_MORE != 0);
                if ended {
                    kernel.end_program_in(run, program);
                    side.ended = true;
                }
            }
            if served & MORE != 0 {
                continue;
            }
            kernel.clean_in(run, CLEAN_UNITS);
            let ran = served >> 48 & 1 != 0;
            match kernel.next_piece_in(run) {
                Some(piece) if ran => {
                    kernel.piece_done(used_us, &outcome(piece.argument, used_us));
                }
                None if !ran => {}
                other => return Err(format!("{other:?}, but on the GPU {ran}").into()),
            }
        }
        self.ends[group].read.store(twin.events[group], Ordering::Release);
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
            set_taken(self.sides[program].port, u64::MAX);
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

    /// One request and its reply, and how long that took.
    pub fn ask(
        &mut self,
        program: usize,
        call: Call,
        handle: u64,
        args: [u64; 3],
    ) -> Result<(Message, Duration), Box<dyn Error>> {
        let side = &mut self.sides[program];
        side.next_id += 1;
        let request = Message { handle, ..Message::new(side.next_id, call as u32, args) };
        let start = Instant::now();
        side.sender.send(&request).map_err(|error| format!("{error:?}"))?;
        loop {
            if let Some(reply) = self.sides[program].receiver.receive() {
                if reply.id != request.id {
                    return Err(format!("{request:?} got {reply:?}").into());
                }
                return Ok((reply, start.elapsed()));
            }
            self.card.keep_running()?;
            if start.elapsed() > Duration::from_secs(5) {
                return Err(format!("no reply for 5 seconds: {request:?}").into());
            }
        }
    }

    /// Sends one request and does not wait for the reply. Returns its id.
    pub fn post(
        &mut self,
        program: usize,
        call: Call,
        handle: u64,
        args: [u64; 3],
    ) -> Result<u64, Box<dyn Error>> {
        let side = &mut self.sides[program];
        side.next_id += 1;
        let request = Message { handle, ..Message::new(side.next_id, call as u32, args) };
        side.sender.send(&request).map_err(|error| format!("{error:?}"))?;
        Ok(request.id)
    }

    /// The next reply to whatever this program has posted, if it is there.
    pub fn next_reply(&mut self, program: usize) -> Result<Option<Message>, Box<dyn Error>> {
        self.card.keep_running()?;
        Ok(self.sides[program].receiver.receive())
    }

    pub fn name(&self, program: usize) -> u64 {
        self.sides[program].name
    }

    /// Starts a task that never ends, and whose pieces take up to 7 us each.
    pub fn start_task(&mut self, program: usize, piece_us: u64) -> Result<(), Box<dyn Error>> {
        let mut handle = 0;
        let number = FOR_EVER + piece_us;
        for (call, args) in [(Call::PageAlloc, [1, 0, 0]), (Call::TaskStart, [0, number, 0])] {
            let (reply, _) = self.ask(program, call, handle, args)?;
            if reply.code != Status::Ok as u32 {
                return Err(format!("{call:?} got {reply:?}").into());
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

    /// How long one turn of the first group takes when nobody asks for anything, in ns.
    pub fn idle_turn(&mut self) -> Result<u64, Box<dyn Error>> {
        self.stop()?;
        let steps = |live: &Live| live.ends[0].steps.load(Ordering::Acquire);
        let before = steps(self);
        self.card.run(3)?;
        Ok(3 * RUN_NS / (steps(self) - before).max(1))
    }

    /// The first program sends one request at a time. Returns how long each took, apart
    /// from those that had to wait for something, and from those outside the time when the
    /// programs on the GPU work: see `Card::neighbours_work`.
    pub fn one_at_a_time(
        &mut self,
        work: Work,
        count: u64,
    ) -> Result<Vec<Duration>, Box<dyn Error>> {
        let mut times = Vec::with_capacity(count as usize);
        while (times.len() as u64) < count {
            self.card.keep_running()?;
            let counts = self.card.neighbours_work();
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
            let took = start.elapsed();
            if !waits && counts && self.card.neighbours_work() {
                times.push(took);
            }
        }
        Ok(times)
    }

    /// Stops the GPU, so that nothing changes until it runs again.
    pub fn stop(&mut self) -> Result<(), Box<dyn Error>> {
        self.card.stop()?;
        for program in 0..self.sides.len() {
            while self.twin.is_some() && self.receive(program)? {}
        }
        self.compare()
    }

    /// Ends all programs. Nothing of them may stay behind.
    pub fn end_all(&mut self) -> Result<(), Box<dyn Error>> {
        let running = self.sides.iter().filter(|side| !side.ended);
        let end = |side: &Side| Order::new(END, side.name, 0);
        let mut orders: Vec<_> = running.map(end).collect();
        self.command(&mut orders)?;
        if orders.iter().any(|order| order.answer == 0) {
            return Err(format!("not all have ended: {orders:?}").into());
        }
        for side in &mut self.sides {
            side.ended = true;
        }
        self.card.run(2)?;
        self.compare()
    }

    /// Stops the GPU and checks that nothing is left over on either side.
    pub fn finish(&mut self) -> Result<(), Box<dyn Error>> {
        self.stop()?;
        for side in &mut self.sides {
            if side.receiver.receive().is_some() {
                return Err(format!("{:x} got a reply it did not ask for", side.name).into());
            }
            if !(side.sent.is_empty() && side.real.is_empty() && side.expected.is_empty()) {
                return Err(format!("{:x}: requests or replies were lost", side.name).into());
            }
        }
        let Some(twin) = &mut self.twin else { return Ok(()) };
        twin.all_leave();
        for (end, &read) in self.ends.iter().zip(&twin.events) {
            let written = end.written.load(Ordering::Acquire);
            if written != read {
                return Err(format!("{written} events, but {read} were read").into());
            }
        }
        for side in self.sides.iter().filter(|side| side.ended) {
            let (kernel, program) =
                (&twin.groups.kernels[group_of(side.name)], program_of(side.name));
            // A later program may already have the same place.
            if kernel.name_of(program) == side.name && !kernel.is_free(program) {
                return Err(format!("{:x} was not cleaned up", side.name).into());
            }
        }
        let real = self.card.kernel_bytes()?;
        let mut start = 0;
        for (group, kernel) in twin.groups.kernels.iter().enumerate() {
            check_tables(kernel)?;
            let expected = bytes(kernel);
            let real = &real[start..start + expected.len()];
            if let Some(at) = real.iter().zip(&expected).position(|(a, b)| a != b) {
                return Err(format!("the two kernels of group {group} differ at byte {at}").into());
            }
            start += expected.len();
        }
        // The tasks wrote in their memory, so what came back must have been zeroed.
        let (pool, mut free) = (self.card.pool_words()?, 0);
        let words = pool.len() / twin.groups.kernels.len();
        for (group, kernel) in twin.groups.kernels.iter().enumerate() {
            for word in free_words(kernel) {
                free += 1;
                if pool[group * words + word] != 0 {
                    return Err(format!("group {group}: word {word} is free but not zero").into());
                }
            }
        }
        let used = pool.iter().filter(|&&word| word != 0).count();
        println!(
            "{} replies equal to the processor's, {} turns, {} runs of the GPU, {} bytes of state \
             equal at the end",
            self.compared,
            twin.events.iter().sum::<u64>(),
            self.card.launched,
            real.len()
        );
        println!(
            "      refused, as they must be: {} made-up handles and {} expired ones",
            self.refused[0], self.refused[1]
        );
        println!(
            "      {} MB of memory was zeroed, all {free} free words are zero, {used} others are not",
            self.zeroed >> 17
        );
        println!("      replies by status, from Ok to Forgotten: {:?}", self.replies);
        println!("      done, by call, from Nop to Random: {:?}", self.done);
        Ok(())
    }
}
