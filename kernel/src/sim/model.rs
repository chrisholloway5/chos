//! The rules of the kernel, written a second time in the simplest way possible.
//!
//! The model knows what every answer must be. It leaves only a few things to the
//! kernel, and checks those: which new handle number, which free pages, which notice
//! first, and which ready task first.

use std::collections::{HashMap, HashSet, VecDeque};

use chos_abi::call::{Call, Status};
use chos_abi::message::Message;

use crate::{
    CHANNEL_DEPTH, GIFTS, GUESTS, Kernel, LEAST_US, Limits, MAX_DEPTH, MAX_PAGES, PAGE_BYTES,
    PERIOD_US, PROGRAMS, ROWS, STOPPED, Served,
};

const READ: u64 = 1;
const WRITE: u64 = 2;
const RUN: u64 = 4;
const SHARE: u64 = 8;
const REVOKE: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    Memory(usize),
    Task(usize),
    /// Which channel, and which end: 0 near, 1 far.
    Channel(usize, usize),
    Program(usize),
}

/// One handle that was given out.
pub struct Entry {
    pub owner: usize,
    /// Unknown for a gift until its owner hears about it.
    pub raw: Option<u64>,
    pub giver: Option<usize>,
    pub parent: Option<usize>,
    children: Vec<usize>,
    pub thing: Thing,
    pub start: u64,
    pub length: u64,
    pub rights: u64,
    pub label: u64,
    pub depth: u32,
    pub alive: bool,
}

pub struct Memory {
    pub pages: u64,
    /// The first page, known once the kernel has chosen.
    pub page: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    Running,
    Waiting { handle: u64, deadline: u64 },
    Ended(u64),
}

pub struct Task {
    pub owner: usize,
    pub state: State,
    /// Told to end while a piece was running.
    pub stop: Option<u64>,
    pub used: u64,
    pub level: u64,
    pub argument: u64,
    pub code: usize,
    pub offset: u64,
    /// Where the kernel keeps it, once known.
    pub slot: Option<usize>,
    pub alive: bool,
    /// How much of the longest wait it has had, of 2^32 parts, and how often it was passed over
    /// while it should have woken up.
    pub passed_over: u64,
    pub late: u32,
}

pub struct Channel {
    pub opener: usize,
    pub far: usize,
    pub queues: [VecDeque<[u64; 3]>; 2],
    pub slot: Option<usize>,
    pub alive: bool,
}

/// A cancelled row in the kernel that has not been cleaned up yet.
pub struct Dying {
    pub row: usize,
    pub generation: u32,
    /// The check that first saw it, and the first that saw it or anything it was
    /// copied from.
    pub since: u64,
    pub oldest: u64,
}

struct Waiting {
    request: Message,
    deadline: u64,
    thing: Option<Thing>,
}

pub struct Program {
    pub limits: Limits,
    /// The last 64 requests and their answers.
    past: VecDeque<(Message, Option<Message>)>,
    waits: Vec<Waiting>,
    /// Where the next look at them begins, if it is not at all of them.
    pub itself: usize,
    pub log: Vec<(u64, [u64; 3])>,
    /// Time used in this period, plus what is still owed.
    pub used: u64,
}

impl Program {
    pub fn waiting(&self) -> usize {
        self.waits.len()
    }
}

/// What is taken in the kernel's tables, including what still has to be cleaned up.
/// Refreshed after every clean-up, so that "no space" can be predicted exactly.
#[derive(Default)]
pub struct Held {
    pub own: [u32; PROGRAMS],
    pub gifts: [[u32; PROGRAMS]; PROGRAMS + GUESTS],
    pub rows_left: [u32; PROGRAMS],
    pub pages: [u32; PROGRAMS],
    pub tasks: [u32; PROGRAMS],
    pub channels: [u32; PROGRAMS],
    pub page_taken: Vec<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    No(Status),
    /// A handle that was never issued: it must be refused, with either word for it.
    MadeUp,
    Later,
}

use Stop::{Later, MadeUp, No};

impl From<Status> for Stop {
    fn from(status: Status) -> Self {
        No(status)
    }
}

type Reply = Result<[u64; 3], Stop>;

pub struct Model {
    pub clock: u64,
    last_now: u64,
    pub period: u64,
    pub programs: Vec<Option<Program>>,
    pub entries: Vec<Entry>,
    /// Every handle number ever given out, by program number.
    pub issued: HashMap<(usize, u64), usize>,
    pub memories: Vec<Memory>,
    pub tasks: Vec<Task>,
    pub channels: Vec<Channel>,
    pub held: Held,
    /// The handle that the reply must contain.
    fresh: Option<usize>,
    /// Gifts whose handle number still has to be looked up.
    pub unplaced: Vec<usize>,
    /// Gifts each program has not heard of. One that was cancelled stays until the
    /// kernel has cleaned it up, because it may still be announced.
    pub unheard: Vec<Vec<usize>>,
    pub running: Option<usize>,
    /// Pages handed out just now.
    pub new_pages: Vec<usize>,
    pub dying: Vec<Dying>,
    pub audits: u64,
    /// Has this run heard from enough sources to make random numbers?
    pub seeded: bool,
    /// Every random number ever handed out, also by copies of the kernel.
    pub drawn: HashSet<u64>,
}

fn unused(args: &[u64]) -> Result<(), Status> {
    if args.iter().all(|&arg| arg == 0) { Ok(()) } else { Err(Status::BadArgument) }
}

impl Model {
    pub fn new(pages: usize, now: u64) -> Self {
        Model {
            clock: 0,
            last_now: now,
            period: 0,
            programs: (0..PROGRAMS).map(|_| None).collect(),
            entries: Vec::new(),
            issued: HashMap::new(),
            memories: Vec::new(),
            tasks: Vec::new(),
            channels: Vec::new(),
            held: Held {
                page_taken: vec![false; pages],
                rows_left: [ROWS as u32; PROGRAMS],
                ..Held::default()
            },
            fresh: None,
            unplaced: Vec::new(),
            unheard: vec![Vec::new(); PROGRAMS],
            running: None,
            new_pages: Vec::new(),
            dying: Vec::new(),
            audits: 0,
            seeded: false,
            drawn: HashSet::new(),
        }
    }

    pub fn set_clock(&mut self, now: u64) {
        if now > self.last_now {
            self.clock += (now - self.last_now).min(1_000_000);
        }
        self.last_now = now;
        while self.clock >= (self.period + 1) * PERIOD_US {
            self.period += 1;
            for program in self.programs.iter_mut().flatten() {
                program.used = program.used.saturating_sub(program.limits.time_us);
            }
        }
    }

    fn program(&mut self, program: usize) -> &mut Program {
        self.programs[program].as_mut().expect("a running program")
    }

    // Programs.

    pub fn start(&mut self, number: usize, limits: &Limits) {
        self.programs[number] = Some(Program {
            limits: *limits,
            past: VecDeque::new(),
            waits: Vec::new(),
            itself: self.entries.len(),
            log: Vec::new(),
            used: 0,
        });
        let itself = Thing::Program(number);
        self.add(number, Some(number), None, itself, (0, 0, WRITE | SHARE | REVOKE), 0);
        self.fresh = None;
    }

    pub fn introduce(&mut self, about: usize, to: usize, label: u64) -> Result<(), Status> {
        let parent = self.programs[about].as_ref().expect("running").itself;
        if !self.entries[parent].alive {
            return Err(Status::StaleHandle);
        }
        if self.held.gifts[about][to] >= GIFTS as u32 || self.held.rows_left[to] == 0 {
            return Err(Status::NoSpace);
        }
        let rights = WRITE | SHARE | REVOKE;
        self.add(to, Some(about), Some(parent), Thing::Program(about), (0, 0, rights), label);
        self.fresh = None;
        Ok(())
    }

    pub fn end(&mut self, number: usize) {
        self.programs[number] = None;
        self.unheard[number].clear();
        for entry in 0..self.entries.len() {
            if self.entries[entry].owner == number {
                self.kill(entry);
            }
        }
    }

    // Handles.

    fn add(
        &mut self,
        owner: usize,
        giver: Option<usize>,
        parent: Option<usize>,
        thing: Thing,
        (start, length, rights): (u64, u64, u64),
        label: u64,
    ) -> usize {
        let new = self.entries.len();
        let depth = parent.map_or(0, |parent| self.entries[parent].depth + 1);
        if let Some(parent) = parent {
            self.entries[parent].children.push(new);
        }
        self.entries.push(Entry {
            owner,
            raw: None,
            giver,
            parent,
            children: Vec::new(),
            thing,
            start,
            length,
            rights,
            label,
            depth,
            alive: true,
        });
        match giver {
            Some(giver) => {
                self.held.gifts[giver][owner] += 1;
                self.unplaced.push(new);
                self.unheard[owner].push(new);
            }
            None => self.held.own[owner] += 1,
        }
        self.held.rows_left[owner] -= 1;
        self.fresh = Some(new);
        new
    }

    fn room(&self, program: usize) -> Result<(), Status> {
        let limit = self.programs[program].as_ref().expect("running").limits.handles;
        if self.held.own[program] < limit && self.held.rows_left[program] > 0 {
            Ok(())
        } else {
            Err(Status::NoSpace)
        }
    }

    /// Cancels the handle that was named, and every copy made from it.
    fn revoke(&mut self, entry: usize) {
        self.unheard[self.entries[entry].owner].retain(|&unheard| unheard != entry);
        self.kill(entry);
    }

    fn kill(&mut self, entry: usize) {
        if !self.entries[entry].alive {
            return;
        }
        self.entries[entry].alive = false;
        for child in std::mem::take(&mut self.entries[entry].children) {
            self.kill(child);
        }
        if self.entries[entry].parent.is_none() {
            match self.entries[entry].thing {
                Thing::Memory(_) | Thing::Program(_) => {}
                Thing::Task(task) => self.tasks[task].alive = false,
                Thing::Channel(channel, _) => self.channels[channel].alive = false,
            }
        }
    }

    fn find(&self, program: usize, raw: u64) -> Result<usize, Stop> {
        match self.issued.get(&(program, raw)) {
            Some(&entry) if self.entries[entry].alive => Ok(entry),
            Some(_) => Err(No(Status::StaleHandle)),
            None => Err(MadeUp),
        }
    }

    fn need(&self, entry: usize, rights: u64) -> Result<(), Status> {
        if self.entries[entry].rights & rights == rights { Ok(()) } else { Err(Status::NotAllowed) }
    }

    /// What `check_access` must say. `None` stands for either kind of refusal.
    pub fn access(
        &self,
        program: usize,
        raw: u64,
        offset: u64,
        length: u64,
        rights: u64,
    ) -> Option<Result<u64, Status>> {
        let entry = match self.find(program, raw) {
            Ok(entry) => entry,
            Err(No(status)) => return Some(Err(status)),
            Err(_) => return None,
        };
        let found = &self.entries[entry];
        let Thing::Memory(memory) = found.thing else { return Some(Err(Status::BadArgument)) };
        if found.rights & rights != rights {
            return Some(Err(Status::NotAllowed));
        }
        if offset as u128 + length as u128 > found.length as u128 {
            return Some(Err(Status::OutOfRange));
        }
        let page = self.memories[memory].page.expect("placed") as u64;
        Some(Ok(page * PAGE_BYTES + found.start + offset))
    }

    // Requests.

    /// Follows one `serve`: looks at waiting requests, up to `polls` of them, then `taken`
    /// new ones. `actual` holds the kernel's replies.
    pub fn serve(
        &mut self,
        kernel: &Kernel,
        program: usize,
        (polls, served): (u32, &Served),
        taken: &[Message],
        actual: &mut VecDeque<Message>,
    ) -> Result<(), String> {
        // All of them from the front, or whichever the kernel chose. Then the audit makes
        // sure that it knows about the others that are ready.
        let all = polls as usize >= self.program(program).waits.len();
        let mut kept = 0;
        for _ in 0..if all { served.polled } else { served.answered } {
            if !all {
                let id = actual.front().ok_or("an answer is missing")?.id;
                let waits = &self.program(program).waits;
                let which = waits.iter().position(|wait| wait.request.id == id);
                kept = which.ok_or(format!("an answer to nothing that waits: {id}"))?;
            }
            let wait = &self.program(program).waits[kept];
            let (request, deadline) = (wait.request, wait.deadline);
            let mut reply = self.perform(program, &request, kept, actual);
            if reply == Err(Later) && self.clock >= deadline {
                reply = Err(No(Status::TimedOut));
            }
            if reply == Err(Later) {
                if !all {
                    return Err(format!("{request:?} was answered too early"));
                }
                kept += 1;
                continue;
            }
            self.program(program).waits.remove(kept);
            self.settle(kernel, program, &request, reply, actual)?;
        }
        for request in taken {
            self.take(kernel, program, request, actual)?;
        }
        match actual.front() {
            Some(extra) => Err(format!("a reply nobody expected: {extra:?}")),
            None => Ok(()),
        }
    }

    fn take(
        &mut self,
        kernel: &Kernel,
        program: usize,
        request: &Message,
        actual: &mut VecDeque<Message>,
    ) -> Result<(), String> {
        let past = &self.programs[program].as_ref().expect("running").past;
        if past.back().is_some_and(|newest| request.id <= newest.0.id) {
            let empty = Message::new(request.id, 0, [0; 3]);
            let waits = &self.programs[program].as_ref().expect("running").waits;
            let waiting = waits.iter().find(|wait| wait.request.id == request.id);
            let expected = match past.iter().find(|past| past.0.id == request.id) {
                None => match waiting {
                    Some(wait) if wait.request == *request => return Ok(()),
                    Some(_) => Message { code: Status::BadArgument as u32, ..empty },
                    None => Message { code: Status::Forgotten as u32, ..empty },
                },
                Some(past) if past.0 != *request => {
                    Message { code: Status::BadArgument as u32, ..empty }
                }
                Some((_, None)) => return Ok(()), // Still waiting: no answer yet.
                Some((_, Some(answer))) => *answer,
            };
            return match actual.pop_front() {
                Some(reply) if reply == expected => Ok(()),
                other => Err(format!("retry {request:?}: expected {expected:?}, got {other:?}")),
            };
        }
        self.program(program).past.push_back((*request, None));
        if self.program(program).past.len() > 64 {
            self.program(program).past.pop_front();
        }
        let before = self.program(program).waits.len();
        let mut reply = self.perform(program, request, before, actual);
        if reply == Err(Later) {
            if before < self.program(program).limits.waits as usize {
                let deadline = match request.time_limit_us {
                    0 => u64::MAX,
                    limit => self.clock.saturating_add(limit),
                };
                let thing = self.find(program, request.handle).ok();
                let thing = thing.map(|entry| self.entries[entry].thing);
                let wait = Waiting { request: *request, deadline, thing };
                self.program(program).waits.push(wait);
                return Ok(());
            }
            reply = Err(No(Status::NoSpace));
        }
        self.settle(kernel, program, request, reply, actual)
    }

    /// Compares an answer with the kernel's, and remembers it.
    fn settle(
        &mut self,
        kernel: &Kernel,
        program: usize,
        request: &Message,
        expected: Reply,
        actual: &mut VecDeque<Message>,
    ) -> Result<(), String> {
        let complain = |why: &str, got: &dyn std::fmt::Debug| {
            Err(format!(
                "program {program}, {request:?}: {why}; expected {expected:?}, got {got:?}"
            ))
        };
        let Some(reply) = actual.pop_front() else { return complain("no reply", &()) };
        let fresh = self.fresh.take();
        let (codes, args) = match expected {
            Ok(args) => ([Status::Ok; 2], args),
            Err(No(status)) => ([status; 2], [0; 3]),
            Err(MadeUp) => ([Status::BadHandle, Status::StaleHandle], [0; 3]),
            Err(Later) => unreachable!("handled by the caller"),
        };
        let code_fits = codes.iter().any(|&code| code as u32 == reply.code);
        let rest_fits = reply.id == request.id
            && reply.args == args
            && reply.flags == 0
            && reply.time_limit_us == 0;
        if !code_fits || !rest_fits {
            return complain("wrong answer", &reply);
        }
        match fresh {
            Some(entry) => {
                if (reply.handle as u32) as usize >= ROWS || reply.handle >> 32 == 0 {
                    return complain("an impossible handle", &reply);
                }
                // A gift is known already, from looking in the kernel's table.
                let known = self.issued.insert((program, reply.handle), entry);
                if known.is_some_and(|known| known != entry) {
                    return complain("a handle that was used before", &reply);
                }
                self.entries[entry].raw = Some(reply.handle);
                if let Err(why) = self.place(program, entry, kernel.place_of(program, reply.handle))
                {
                    return complain(&why, &reply);
                }
            }
            None if reply.handle != 0 => return complain("an unexpected handle", &reply),
            None => {}
        }
        let past = &mut self.program(program).past;
        if let Some(slot) = past.iter_mut().find(|past| past.0.id == request.id) {
            slot.1 = Some(reply);
        }
        Ok(())
    }

    /// Takes in where the kernel has put something new.
    fn place(&mut self, program: usize, entry: usize, place: usize) -> Result<(), String> {
        match self.entries[entry].thing {
            Thing::Memory(memory) if self.memories[memory].page.is_none() => {
                let pages = self.memories[memory].pages.next_power_of_two() as usize;
                self.memories[memory].page = Some(place);
                for page in place..place + pages {
                    match self.held.page_taken.get_mut(page) {
                        Some(taken) if !*taken => {
                            *taken = true;
                            self.new_pages.push(page);
                        }
                        _ => return Err(format!("page {page} is not free, for {program}")),
                    }
                }
            }
            Thing::Task(task) => self.tasks[task].slot = Some(place),
            Thing::Channel(channel, _) => self.channels[channel].slot = Some(place / 2),
            _ => {}
        }
        Ok(())
    }

    /// Is an earlier request of this kind waiting for the same thing?
    fn queued(&self, program: usize, before: usize, code: u32, thing: Option<Thing>) -> bool {
        let waits = &self.programs[program].as_ref().expect("running").waits;
        waits[..before].iter().any(|wait| wait.request.code == code && wait.thing == thing)
    }

    fn perform(
        &mut self,
        program: usize,
        request: &Message,
        before: usize,
        actual: &VecDeque<Message>,
    ) -> Reply {
        self.fresh = None;
        let args = request.args;
        let raw = request.handle;
        let nothing = Ok([0; 3]);
        if request.flags != 0 {
            return Err(No(Status::BadArgument));
        }
        match Call::from_u32(request.code).ok_or(Status::Unsupported)? {
            Call::Nop => Ok(args),
            Call::PageAlloc => {
                unused(&[raw, args[1], args[2]])?;
                if args[0] == 0 {
                    return Err(No(Status::BadArgument));
                }
                if args[0] > MAX_PAGES as u64 {
                    return Err(No(Status::NoSpace));
                }
                self.room(program)?;
                let block = args[0].next_power_of_two() as u32;
                let limit = self.program(program).limits.pages;
                if self.held.pages[program] + block > limit || !self.has_block(block as usize) {
                    return Err(No(Status::NoSpace));
                }
                self.held.pages[program] += block;
                let memory = Thing::Memory(self.memories.len());
                self.memories.push(Memory { pages: args[0], page: None });
                let bytes = args[0] * PAGE_BYTES;
                self.add(program, None, None, memory, (0, bytes, 31), 0);
                Ok([bytes, 0, 0])
            }
            Call::PageFree => {
                let entry = self.find(program, raw)?;
                if !matches!(self.entries[entry].thing, Thing::Memory(_)) {
                    return Err(No(Status::BadArgument));
                }
                self.need(entry, REVOKE)?;
                if self.entries[entry].parent.is_some() {
                    return Err(No(Status::NotAllowed));
                }
                unused(&args)?;
                self.revoke(entry);
                nothing
            }
            Call::HandleShare => {
                let entry = self.find(program, raw)?;
                self.need(entry, SHARE)?;
                let target = self.find(program, args[0])?;
                let Thing::Program(to) = self.entries[target].thing else {
                    return Err(No(Status::BadArgument));
                };
                self.need(target, WRITE)?;
                if to == program || args[1] > 31 {
                    return Err(No(Status::BadArgument));
                }
                self.need(entry, args[1])?;
                let Entry { thing, start, length, depth, .. } = self.entries[entry];
                if depth == MAX_DEPTH
                    || self.held.gifts[program][to] >= GIFTS as u32
                    || self.held.rows_left[to] == 0
                {
                    return Err(No(Status::NoSpace));
                }
                self.add(to, Some(program), Some(entry), thing, (start, length, args[1]), args[2]);
                self.fresh = None;
                nothing
            }
            Call::HandleNarrow => {
                let entry = self.find(program, raw)?;
                if args[2] > 31 {
                    return Err(No(Status::BadArgument));
                }
                self.need(entry, args[2])?;
                let Entry { thing, start, length, depth, .. } = self.entries[entry];
                if args[0] as u128 + args[1] as u128 > length as u128 {
                    return Err(No(Status::OutOfRange));
                }
                self.room(program)?;
                if depth == MAX_DEPTH {
                    return Err(No(Status::NoSpace));
                }
                let range = (start + args[0], args[1], args[2]);
                self.add(program, None, Some(entry), thing, range, 0);
                nothing
            }
            Call::HandleRevoke => {
                let entry = self.find(program, raw)?;
                self.need(entry, REVOKE)?;
                unused(&args)?;
                self.revoke(entry);
                nothing
            }
            Call::HandleClose => {
                let entry = self.find(program, raw)?;
                unused(&args)?;
                self.revoke(entry);
                nothing
            }
            Call::Random => {
                unused(&[raw, args[0], args[1], args[2]])?;
                if !self.seeded {
                    return Err(Later);
                }
                // Any numbers will do, as long as they are new.
                let told = actual.front().map_or([0; 3], |reply| reply.args);
                let new = told.iter().all(|&number| self.drawn.insert(number));
                if new { Ok(told) } else { Ok([0; 3]) }
            }
            Call::TaskStart => {
                let entry = self.find(program, raw)?;
                if !matches!(self.entries[entry].thing, Thing::Memory(_)) {
                    return Err(No(Status::BadArgument));
                }
                self.need(entry, RUN)?;
                if args[2] > 3 {
                    return Err(No(Status::BadArgument));
                }
                if args[0] >= self.entries[entry].length {
                    return Err(No(Status::OutOfRange));
                }
                self.room(program)?;
                if self.held.tasks[program] >= self.program(program).limits.tasks {
                    return Err(No(Status::NoSpace));
                }
                self.held.tasks[program] += 1;
                let task = Thing::Task(self.tasks.len());
                self.tasks.push(Task {
                    owner: program,
                    state: State::Ready,
                    stop: None,
                    used: 0,
                    level: args[2],
                    argument: args[1],
                    code: entry,
                    offset: args[0],
                    slot: None,
                    alive: true,
                    passed_over: 0,
                    late: 0,
                });
                self.add(program, None, None, task, (0, 0, READ | WRITE | SHARE | REVOKE), 0);
                nothing
            }
            Call::TaskEnd => {
                let entry = self.find(program, raw)?;
                let Thing::Task(task) = self.entries[entry].thing else {
                    return Err(No(Status::BadArgument));
                };
                self.need(entry, WRITE)?;
                unused(&args[1..])?;
                let task = &mut self.tasks[task];
                match task.state {
                    State::Running => task.stop = task.stop.or(Some(args[0])),
                    State::Ended(_) => {}
                    _ => task.state = State::Ended(args[0]),
                }
                nothing
            }
            Call::Wait => {
                if raw == 0 {
                    unused(&args)?;
                    return if self.unheard[program].is_empty() { Err(Later) } else { nothing };
                }
                let entry = self.find(program, raw)?;
                let thing = self.entries[entry].thing;
                if !matches!(thing, Thing::Task(_) | Thing::Channel(..)) {
                    return Err(No(Status::BadArgument));
                }
                self.need(entry, READ)?;
                unused(&args)?;
                match thing {
                    Thing::Task(task) => match self.tasks[task].state {
                        State::Ended(code) => Ok([code, self.tasks[task].used, 0]),
                        _ => Err(Later),
                    },
                    Thing::Channel(channel, side) if self.can_receive(channel, side)? => nothing,
                    _ => Err(Later),
                }
            }
            Call::ChannelOpen => {
                let entry = self.find(program, raw)?;
                let Thing::Program(to) = self.entries[entry].thing else {
                    return Err(No(Status::BadArgument));
                };
                self.need(entry, WRITE)?;
                unused(&args[1..])?;
                if to == program {
                    return Err(No(Status::BadArgument));
                }
                if self.held.channels[program] >= self.program(program).limits.channels
                    || self.held.gifts[program][to] >= GIFTS as u32
                    || self.held.rows_left[to] == 0
                {
                    return Err(No(Status::NoSpace));
                }
                self.room(program)?;
                self.held.channels[program] += 1;
                let channel = self.channels.len();
                let rights = (0, 0, READ | WRITE | SHARE | REVOKE);
                let near = self.add(program, None, None, Thing::Channel(channel, 0), rights, 0);
                let far = Thing::Channel(channel, 1);
                let far = self.add(to, Some(program), Some(near), far, rights, args[0]);
                self.fresh = Some(near);
                self.channels.push(Channel {
                    opener: program,
                    far,
                    queues: [VecDeque::new(), VecDeque::new()],
                    slot: None,
                    alive: true,
                });
                nothing
            }
            Call::ChannelSend => {
                let entry = self.find(program, raw)?;
                let thing = self.entries[entry].thing;
                let Thing::Channel(channel, side) = thing else {
                    return Err(No(Status::BadArgument));
                };
                self.need(entry, WRITE)?;
                if self.queued(program, before, request.code, Some(thing)) {
                    return Err(Later);
                }
                if side == 0 && !self.entries[self.channels[channel].far].alive {
                    return Err(No(Status::StaleHandle));
                }
                let queue = &mut self.channels[channel].queues[side];
                if queue.len() == CHANNEL_DEPTH {
                    return Err(Later);
                }
                queue.push_back(args);
                nothing
            }
            Call::ChannelReceive if raw == 0 => {
                unused(&args)?;
                let unheard = &self.unheard[program];
                if unheard.is_empty() || self.queued(program, before, request.code, None) {
                    return Err(Later);
                }
                // The kernel may choose which notice, so see which one it chose.
                let told = actual.front().map_or(0, |reply| reply.handle);
                let chosen = unheard.iter().position(|&it| self.entries[it].raw == Some(told));
                let entry = self.unheard[program].swap_remove(chosen.unwrap_or(0));
                self.fresh = Some(entry);
                let Entry { label, giver, thing, .. } = self.entries[entry];
                let kind = match thing {
                    Thing::Memory(_) => 1,
                    Thing::Task(_) => 2,
                    Thing::Channel(..) => 3,
                    Thing::Program(_) => 4,
                };
                Ok([label, giver.expect("a giver") as u64, kind])
            }
            Call::ChannelReceive => {
                let entry = self.find(program, raw)?;
                let thing = self.entries[entry].thing;
                let Thing::Channel(channel, side) = thing else {
                    return Err(No(Status::BadArgument));
                };
                self.need(entry, READ)?;
                unused(&args)?;
                if self.queued(program, before, request.code, Some(thing))
                    || !self.can_receive(channel, side)?
                {
                    return Err(Later);
                }
                Ok(self.channels[channel].queues[1 - side].pop_front().expect("a message"))
            }
            Call::ClockRead => {
                unused(&[raw, args[0], args[1], args[2]])?;
                Ok([self.clock, 0, 0])
            }
            Call::Log => {
                unused(&[raw])?;
                let time = self.clock;
                self.program(program).log.push((time, args));
                nothing
            }
        }
    }

    fn can_receive(&self, channel: usize, side: usize) -> Result<bool, Status> {
        let found = &self.channels[channel];
        if !found.queues[1 - side].is_empty() {
            return Ok(true);
        }
        if side == 0 && !self.entries[found.far].alive {
            return Err(Status::StaleHandle);
        }
        Ok(false)
    }

    /// Is a block of this many pages free, at a place where it may start?
    fn has_block(&self, pages: usize) -> bool {
        self.held.page_taken.chunks_exact(pages).any(|block| block.iter().all(|&taken| !taken))
    }

    /// Would reading this channel (or the inbox) not have to wait?
    pub fn would_wake(&self, program: usize, raw: u64) -> bool {
        if raw == 0 {
            return !self.unheard[program].is_empty();
        }
        let Ok(entry) = self.find(program, raw) else { return true };
        match self.entries[entry].thing {
            Thing::Channel(channel, side) if self.entries[entry].rights & READ != 0 => {
                self.can_receive(channel, side) != Ok(false)
            }
            _ => true,
        }
    }

    /// Tasks stop when the memory with their code is taken away.
    pub fn code_is_gone(&self, task: usize) -> bool {
        !self.entries[self.tasks[task].code].alive
    }

    /// Ready, with its code still there, and in a program with time left.
    pub fn can_run(&self, task: usize) -> bool {
        let found = &self.tasks[task];
        found.alive
            && found.state == State::Ready
            && !self.code_is_gone(task)
            && self.programs[found.owner]
                .as_ref()
                .is_some_and(|owner| owner.used < owner.limits.time_us)
    }

    /// A piece was run. Even the shortest is charged.
    pub fn charge(&mut self, program: usize, used: u64) -> u64 {
        let charge = if used < LEAST_US { LEAST_US } else { used };
        if let Some(owner) = &mut self.programs[program] {
            owner.used += charge;
        }
        charge
    }

    pub fn stopped(&mut self, task: usize) {
        self.tasks[task].state = State::Ended(STOPPED);
    }
}
