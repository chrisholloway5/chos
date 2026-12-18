//! Disasters in several groups at once: mail between them comes late, in any order and
//! in pieces, and programs end while others use what they gave them.
//!
//! The model keeps one list of every handle there ever was, what it was copied from,
//! and the moment it was cancelled. It knows nothing of groups, boards or mail. So if
//! the kernels agree with it, spreading over groups changes nothing that a program
//! could notice, above all not the moment at which a cancelled handle stops working.

use std::alloc::{Layout, alloc_zeroed, handle_alloc_error};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use chos_abi::call::{Call, Status};
use chos_abi::capability::{Issuer, Rights};
use chos_abi::message::Message;
use chos_abi::ring::sealed::Sealed;

use super::{Chance, audit, empty_pool, fresh};
use crate::group::LENT;
use crate::table::{Kind, LIVE};
use crate::{
    Board, CHANNEL_DEPTH, CHANNELS, Kernel, Limits, MAILS, MOST_REPLIES, Outcome, PAGE_BYTES,
    PAGE_WORDS, PROGRAMS, Piece, Post, Run, WAITS, World,
};

macro_rules! check {
    ($right:expr, $($why:tt)+) => { if !$right { return Err(format!($($why)+)); } };
}

/// Pages in each group's part of the pool.
const PAGES: usize = 24;
/// Programs in each group. Few, so that they meet each other often.
const CROWD: usize = 4;
const NEVER: u64 = u64::MAX;

/// A group, a program in it, and how many had that number before.
type Who = (usize, usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thing {
    Memory(usize),
    Task,
    /// A channel and which end: 0 for whoever opened it.
    End(usize, usize),
    Program(usize, usize),
}

impl Thing {
    fn kind(self) -> Kind {
        match self {
            Thing::Memory(_) => Kind::Memory,
            Thing::Task => Kind::Task,
            Thing::End(..) => Kind::Channel,
            Thing::Program(..) => Kind::Program,
        }
    }
}

/// One handle, from the moment it was asked for.
#[derive(Clone, Debug)]
struct Node {
    owner: Who,
    parent: Option<usize>,
    thing: Thing,
    rights: Rights,
    start: u64,
    length: u64,
    /// The number its program knows it by, once it does.
    raw: Option<u64>,
    dead_at: u64,
    /// Whoever asked for it was told no.
    refused: bool,
}

/// A request without an answer yet.
#[derive(Clone, Debug)]
struct Open {
    request: Message,
    call: Call,
    at: u64,
    /// The handle it uses. `None` with a handle in the request means a made-up one.
    node: Option<usize>,
    /// The handle to the program that gets a copy.
    target: Option<usize>,
    /// The handles it makes, if all goes well.
    makes: Vec<usize>,
}

struct Channel {
    /// The first handle to the other end.
    far: usize,
    /// The group and the place there where it was seen.
    place: Option<(usize, usize)>,
}

/// A message in a channel. Its first word is its number.
#[derive(Debug)]
struct Sent {
    node: usize,
    by: Who,
    came_at: Option<u64>,
    left_at: Option<u64>,
    read: bool,
}

#[derive(Default)]
struct Side {
    running: bool,
    /// When each program that had this number ended.
    ended_at: Vec<u64>,
    open: HashMap<u64, Open>,
    knows: Vec<usize>,
    last_id: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GroupTally {
    pub steps: u64,
    pub requests: u64,
    pub ok: u64,
    /// Refused because something was cancelled.
    pub stale: u64,
    pub letters: u64,
    /// Handles that came from another group.
    pub crossed: u64,
    pub accesses: u64,
    pub ends: u64,
}

impl GroupTally {
    pub fn add(&mut self, other: &GroupTally) {
        self.steps += other.steps;
        self.requests += other.requests;
        self.ok += other.ok;
        self.stale += other.stale;
        self.letters += other.letters;
        self.crossed += other.crossed;
        self.accesses += other.accesses;
        self.ends += other.ends;
    }
}

struct Group<'a> {
    kernel: &'a mut Kernel,
    run: Run<'a>,
    now: u64,
    /// Words that this group may still be using.
    uses: Vec<Range<usize>>,
    piece: Option<(Piece, Range<usize>)>,
    /// What was in every channel after the last step.
    channels: Vec<[Vec<u64>; 2]>,
}

struct Sim<'a> {
    chance: Chance,
    boards: &'a [Board],
    outgoing: &'a [Post],
    incoming: &'a [Post],
    /// For every pair of groups, how many letters were seen, and which are on their way.
    wires: Vec<(u64, Vec<u64>)>,
    pool: Vec<AtomicU64>,
    groups: Vec<Group<'a>>,
    sides: Vec<[Side; PROGRAMS]>,
    nodes: Vec<Node>,
    /// Where each piece of memory is, once known.
    places: Vec<Option<Range<usize>>>,
    channels: Vec<Channel>,
    /// Handles for somebody else, by their label.
    gifts: HashMap<u64, usize>,
    /// Introductions, which are for whoever has the number when they arrive.
    for_anyone: HashSet<u64>,
    sent: Vec<Sent>,
    /// Messages whose sender was told that they were sent.
    promised: Vec<u64>,
    newest: HashMap<(usize, usize, Who), u64>,
    random: HashSet<u64>,
    labels: u64,
    time: u64,
    tally: GroupTally,
}

/// Memory for many of something that may start as zeros.
fn zeros<T>(count: usize) -> Box<[T]> {
    let layout = Layout::array::<T>(count).expect("a sane size");
    // SAFETY: only used for types made of numbers, where zeros are valid, and the memory
    // comes from the allocator that `Box` gives it back to.
    unsafe {
        let memory = alloc_zeroed(layout).cast::<T>();
        if memory.is_null() {
            handle_alloc_error(layout);
        }
        Box::from_raw(std::ptr::slice_from_raw_parts_mut(memory, count))
    }
}

/// Memory for many groups that have not been started.
pub struct Groups {
    pub kernels: Box<[Kernel]>,
    pub boards: Box<[Board]>,
    pub posts: Box<[Post]>,
}

/// The same, all zeros.
pub fn empty_groups(groups: usize) -> Groups {
    Groups { kernels: zeros(groups), boards: zeros(groups), posts: zeros(groups * groups) }
}

/// One whole run with two to four groups. Everything follows from the seed.
pub fn run_groups(seed: u64, steps: u64) -> Result<GroupTally, String> {
    let mut chance = Chance::new(!seed);
    let groups = 2 + chance.below(3) as usize;
    let Groups { mut kernels, boards, posts: outgoing } = empty_groups(groups);
    let incoming = zeros::<Post>(groups * groups);
    let world = World { boards: &boards, outgoing: &outgoing, incoming: &incoming };
    let all = kernels.iter_mut().enumerate().map(|(group, kernel)| {
        kernel.start_group(group, Issuer { machine: 0, boot: 1 }, PAGES, 0);
        let run = kernel.begin_in(world, &fresh(&mut chance));
        let channels = vec![Default::default(); CHANNELS];
        Group { kernel, run, now: 0, uses: vec![], piece: None, channels }
    });
    let all = all.collect();
    let mut sim = Sim {
        chance,
        boards: &boards,
        outgoing: &outgoing,
        incoming: &incoming,
        wires: vec![(0, vec![]); groups * groups],
        pool: empty_pool(PAGES * groups),
        groups: all,
        sides: (0..groups).map(|_| Default::default()).collect(),
        nodes: vec![],
        places: vec![],
        channels: vec![],
        gifts: HashMap::new(),
        for_anyone: HashSet::new(),
        sent: vec![],
        promised: vec![],
        newest: HashMap::new(),
        random: HashSet::new(),
        labels: 0,
        time: 0,
        tally: GroupTally { steps, ..GroupTally::default() },
    };
    match sim.all_steps(steps) {
        Ok(()) => Ok(sim.tally),
        Err(why) => Err(format!("seed {seed}, {groups} groups, time {}: {why}", sim.time)),
    }
}

impl Sim<'_> {
    fn all_steps(&mut self, steps: u64) -> Result<(), String> {
        for _ in 0..CROWD * self.groups.len() {
            self.start_program()?;
        }
        for step in 0..steps {
            self.step()?;
            if step % 64 == 0 {
                self.look_at_tables()?;
            }
        }
        self.finish()
    }

    // The model.

    fn who(&self, group: usize, program: usize) -> Who {
        (group, program, self.sides[group][program].ended_at.len())
    }

    /// Was this handle good at that moment? The only rule there is.
    fn was_alive(&self, node: usize, at: u64) -> bool {
        let mut next = Some(node);
        while let Some(node) = next {
            let found = &self.nodes[node];
            let (group, program, before) = found.owner;
            let ended = self.sides[group][program].ended_at.get(before);
            if found.dead_at <= at || ended.is_some_and(|&ended| ended <= at) {
                return false;
            }
            next = found.parent;
        }
        true
    }

    fn is_alive(&self, node: usize) -> bool {
        self.was_alive(node, self.time)
    }

    /// A channel is closed for whoever opened it once the other end was given up.
    fn other_end_is_closed(&self, node: usize) -> bool {
        match self.nodes[node].thing {
            Thing::End(channel, 0) => !self.is_alive(self.channels[channel].far),
            _ => false,
        }
    }

    fn add(&mut self, owner: Who, parent: Option<usize>, thing: Thing, rights: Rights) -> usize {
        let (start, length) = match parent {
            Some(parent) => (self.nodes[parent].start, self.nodes[parent].length),
            None => (0, 0),
        };
        let (raw, dead_at, refused) = (None, NEVER, false);
        let node = Node { owner, parent, thing, rights, start, length, raw, dead_at, refused };
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// What a call needs of the handle it uses.
    fn needs(call: Call) -> Rights {
        match call {
            Call::HandleShare => Rights::SHARE,
            Call::HandleRevoke | Call::PageFree => Rights::REVOKE,
            Call::ChannelSend | Call::ChannelOpen | Call::TaskEnd => Rights::WRITE,
            Call::ChannelReceive | Call::Wait => Rights::READ,
            Call::TaskStart => Rights::RUN,
            _ => Rights::NONE,
        }
    }

    // Steps.

    fn step(&mut self) -> Result<(), String> {
        let group = self.chance.below(self.groups.len() as u64) as usize;
        self.time += 1;
        match self.chance.below(200) {
            0..40 => self.look_after(group)?,
            40..76 => self.deliver(),
            76..140 => self.ask(group)?,
            140..164 => self.poll(group)?,
            164..172 => {
                let units = 1 + self.chance.below(8) as u32;
                let found = &mut self.groups[group];
                found.kernel.clean_in(&found.run, units);
            }
            172..178 => self.zero(group)?,
            178..184 => self.piece(group)?,
            184..192 => self.access(group)?,
            192..196 => self.introduce(group)?,
            196 => {
                if let Some(program) = self.some_program(group) {
                    self.end_program(group, program);
                }
            }
            _ => self.start_program()?,
        }
        self.look_at_channels(group)
    }

    /// The start of a new turn of one group. From here on, it uses nothing any more that
    /// it looked up before.
    fn look_after(&mut self, group: usize) -> Result<(), String> {
        self.stop_using(group);
        let found = &mut self.groups[group];
        found.now += self.chance.below(40);
        found.kernel.set_clock(found.now);
        found.kernel.look_after(&found.run);
        self.collect_letters()
    }

    fn stop_using(&mut self, group: usize) {
        for used in self.groups[group].uses.drain(..) {
            self.pool[used.start].store(7, Ordering::Relaxed); // The very last moment.
        }
    }

    /// Finds new letters. They are on their way now.
    fn collect_letters(&mut self) -> Result<(), String> {
        for (pair, (seen, wire)) in self.wires.iter_mut().enumerate() {
            let sent = self.outgoing[pair].sent.load(Ordering::Relaxed);
            let taken = self.incoming[pair].taken.load(Ordering::Relaxed);
            check!(sent - taken <= MAILS as u64, "a letter was written over another one");
            self.tally.letters += sent - *seen;
            wire.extend(*seen..sent);
            *seen = sent;
        }
        Ok(())
    }

    /// Any letter arrives, or only some of its words.
    fn deliver(&mut self) {
        let groups = self.groups.len();
        let pair = self.chance.below((groups * groups) as u64) as usize;
        let wire = &mut self.wires[pair].1;
        if wire.is_empty() {
            return;
        }
        let which = self.chance.below(wire.len() as u64) as usize;
        let slot = wire[which] as usize % MAILS;
        let torn = self.chance.percent(20);
        let (from, to) = (&self.outgoing[pair].slots[slot], &self.incoming[pair].slots[slot]);
        for (to, from) in to.iter().zip(from) {
            if !torn || self.chance.percent(50) {
                to.store(from.load(Ordering::Relaxed), Ordering::Relaxed);
            }
        }
        if !torn {
            wire.swap_remove(which);
        }
        // Whoever hears the bell finds everything that was written before it rang.
        self.boards[pair % groups].bells[0].fetch_or(1 << (pair / groups), Ordering::Relaxed);
    }

    /// One of the programs that are running.
    fn some_program(&mut self, group: usize) -> Option<usize> {
        let sides = &self.sides[group];
        let running: Vec<_> = (0..PROGRAMS).filter(|&program| sides[program].running).collect();
        self.chance.pick(&running).copied()
    }

    fn start_program(&mut self) -> Result<(), String> {
        let group = self.chance.below(self.groups.len() as u64) as usize;
        if self.sides[group].iter().filter(|side| side.running).count() >= CROWD {
            return Ok(());
        }
        let limits = Limits {
            handles: 12,
            pages: 8,
            tasks: 3,
            channels: 3,
            waits: 1 + self.chance.below(WAITS as u64) as u32,
            priority: self.chance.below(4) as u32,
            time_us: 50_000,
        };
        let found = &mut self.groups[group];
        let Some(program) = found.kernel.start_program(&limits) else { return Ok(()) };
        found.kernel.announce_programs(&found.run);
        let side = &mut self.sides[group][program];
        check!(!side.running, "program {program} of group {group} was started twice");
        let ended_at = std::mem::take(&mut side.ended_at);
        *side = Side { running: true, ended_at, ..Side::default() };
        let rights = Rights::WRITE.or(Rights::SHARE).or(Rights::REVOKE);
        let who = self.who(group, program);
        let itself = self.add(who, None, Thing::Program(group, program), rights);
        // Its first notice has no label.
        self.gifts.insert(Self::own_label(who), itself);
        Ok(())
    }

    fn own_label(who: Who) -> u64 {
        1 << 63 | (who.0 * PROGRAMS + who.1) as u64
    }

    fn new_label(&mut self) -> u64 {
        self.labels += 1;
        self.labels
    }

    fn end_program(&mut self, group: usize, program: usize) {
        let found = &mut self.groups[group];
        found.kernel.end_program_in(&found.run, program);
        let side = &mut self.sides[group][program];
        side.running = false;
        side.ended_at.push(self.time);
        side.open.clear();
        self.tally.ends += 1;
    }

    /// The loader, or a service it trusts, introduces two programs.
    fn introduce(&mut self, group: usize) -> Result<(), String> {
        let Some(about) = self.some_program(group) else { return Ok(()) };
        let to_group = self.chance.below(self.groups.len() as u64) as usize;
        let Some(to) = self.some_program(to_group) else { return Ok(()) };
        let itself = self.gifts[&Self::own_label((group, about, 0))];
        let label = self.new_label();
        let found = &mut self.groups[group];
        let done = if to_group == group {
            found.kernel.introduce(about, to, label).is_ok()
        } else {
            let to = to_group * PROGRAMS + to;
            found.kernel.introduce_away(&found.run, about, to, label)
        };
        if done {
            check!(self.is_alive(itself), "a program that hides was introduced");
            let (owner, rights) = (self.who(to_group, to), self.nodes[itself].rights);
            let node = self.add(owner, Some(itself), Thing::Program(group, about), rights);
            self.gifts.insert(label, node);
            self.for_anyone.insert(label);
        }
        self.collect_letters()
    }

    // Requests.

    /// Some handle this program knows, dead or alive, of this kind if one is given.
    fn some_node(&mut self, who: Who, kind: Option<Kind>) -> Option<usize> {
        let fits = |&&node: &&usize| kind.is_none_or(|kind| self.nodes[node].thing.kind() == kind);
        let knows = &self.sides[who.0][who.1].knows;
        // The newest, since nearly all others have been cancelled.
        let found: Vec<usize> = knows.iter().rev().filter(fits).take(10).copied().collect();
        self.chance.pick(&found).copied()
    }

    /// The same rights, or only some of them.
    fn some_rights(&mut self, of: Rights) -> Rights {
        let some = if self.chance.percent(60) { u32::MAX } else { self.chance.any() as u32 };
        Rights::from_bits(of.bits() & some).expect("fewer rights")
    }

    /// One program asks for something.
    fn ask(&mut self, group: usize) -> Result<(), String> {
        let Some(program) = self.some_program(group) else { return Ok(()) };
        let who = self.who(group, program);
        if self.sides[group][program].open.len() > 6 {
            return Ok(());
        }
        let (call, kind) = match self.chance.below(120) {
            0..6 => (Call::PageAlloc, None),
            6..10 => (Call::PageFree, Some(Kind::Memory)),
            10..34 => (Call::HandleShare, None),
            34..42 => (Call::HandleNarrow, None),
            42..48 => (Call::HandleRevoke, None),
            48..52 => (Call::HandleClose, None),
            52..56 => (Call::TaskStart, Some(Kind::Memory)),
            56..59 => (Call::TaskEnd, Some(Kind::Task)),
            59..62 => (Call::Wait, Some(Kind::Task)),
            62..65 => (Call::Wait, Some(Kind::Channel)),
            65..72 => (Call::ChannelOpen, Some(Kind::Program)),
            72..88 => (Call::ChannelSend, Some(Kind::Channel)),
            88..99 => (Call::ChannelReceive, Some(Kind::Channel)),
            99..117 => (Call::ChannelReceive, None),
            117 => (Call::Random, None),
            _ => (Call::Nop, None),
        };
        let side = &mut self.sides[group][program];
        side.last_id += 1;
        let mut request = Message::new(side.last_id, call as u32, [0; 3]);
        request.time_limit_us = 1 + self.chance.below(400);
        let (at, makes) = (self.time, vec![]);
        let mut open = Open { request, call, at, node: None, target: None, makes };
        let inbox = call == Call::ChannelReceive && kind.is_none();
        if !inbox && !matches!(call, Call::PageAlloc | Call::Random | Call::Nop) {
            let Some(node) = self.some_node(who, kind) else { return Ok(()) };
            open.node = Some(node);
            open.request.handle = self.nodes[node].raw.expect("the program knows it");
        }
        if !self.fill_in(who, &mut open) {
            return Ok(());
        }
        if open.request.handle != 0 && self.chance.percent(2) {
            open.request.handle += 1000 << 32; // A guess.
            open.node = None;
        }
        self.tally.requests += 1;
        let letter = [Sealed { stamp: 0, message: open.request }];
        self.sides[group][program].open.insert(open.request.id, open);
        self.answer(group, program, 0, &letter)
    }

    /// Looks at the requests of a program that wait for something.
    fn poll(&mut self, group: usize) -> Result<(), String> {
        let Some(program) = self.some_program(group) else { return Ok(()) };
        let polls = 1 + self.chance.below(WAITS as u64) as u32;
        self.answer(group, program, polls, &[])
    }

    fn answer(
        &mut self,
        group: usize,
        program: usize,
        polls: u32,
        letters: &[Sealed],
    ) -> Result<(), String> {
        let found = &mut self.groups[group];
        let mut replies = [Sealed::EMPTY; MOST_REPLIES];
        let done = found.kernel.answer(&mut found.run, program, polls, letters, &mut replies);
        for reply in &replies[..done.replies as usize] {
            self.hear(self.who(group, program), &reply.message)?;
        }
        self.collect_letters()
    }

    /// Chooses the arguments, and writes down what will be made. Returns false if there
    /// is nothing to ask.
    fn fill_in(&mut self, who: Who, open: &mut Open) -> bool {
        let label = self.new_label();
        let ends = Rights::READ.or(Rights::WRITE).or(Rights::SHARE).or(Rights::REVOKE);
        // Only looked at if there is a handle.
        let node = open.node.unwrap_or(0);
        let used = self.nodes[node].clone();
        match open.call {
            Call::PageAlloc => {
                let pages = 1 + self.chance.below(3);
                open.request.args[0] = pages;
                self.places.push(None);
                let memory = Thing::Memory(self.places.len() - 1);
                let made = self.add(who, None, memory, ends.or(Rights::RUN));
                self.nodes[made].length = pages * PAGE_BYTES;
                open.makes.push(made);
            }
            Call::HandleShare => {
                let Some(target) = self.some_node(who, Some(Kind::Program)) else { return false };
                let Thing::Program(group, program) = self.nodes[target].thing else { return false };
                open.target = Some(target);
                let rights = self.some_rights(used.rights);
                let to = self.nodes[target].raw.expect("the program knows it");
                open.request.args = [to, rights.bits() as u64, label];
                let gift = self.add(self.who(group, program), Some(node), used.thing, rights);
                self.gifts.insert(label, gift);
                open.makes.push(gift);
            }
            Call::HandleNarrow => {
                let rights = self.some_rights(used.rights);
                let offset = self.chance.below(used.length / 2 + 1);
                let length = self.chance.below(used.length - offset + 1);
                open.request.args = [offset, length, rights.bits() as u64];
                let copy = self.add(who, Some(node), used.thing, rights);
                self.nodes[copy].start += offset;
                self.nodes[copy].length = length;
                open.makes.push(copy);
            }
            Call::TaskStart => {
                if used.length == 0 {
                    return false;
                }
                // The task carries the number of the handle it was started with.
                open.request.args = [self.chance.below(used.length), node as u64, 1];
                open.makes.push(self.add(who, None, Thing::Task, ends));
            }
            Call::TaskEnd => open.request.args[0] = self.chance.below(1000),
            Call::ChannelOpen => {
                let Thing::Program(group, program) = used.thing else { return false };
                open.request.args[0] = label;
                let channel = self.channels.len();
                let near = self.add(who, None, Thing::End(channel, 0), ends);
                let far = Thing::End(channel, 1);
                let far = self.add(self.who(group, program), Some(near), far, ends);
                self.channels.push(Channel { far, place: None });
                self.gifts.insert(label, far);
                open.makes = vec![near, far];
            }
            Call::ChannelSend => {
                let tag = self.sent.len() as u64;
                open.request.args = [tag, !tag, tag ^ 0xff];
                self.sent.push(Sent { node, by: who, came_at: None, left_at: None, read: false });
            }
            Call::Nop => open.request.args = [self.chance.any(), 1, 2],
            _ => {}
        }
        true
    }

    /// A program gets an answer. Is it one that the model allows?
    fn hear(&mut self, who: Who, reply: &Message) -> Result<(), String> {
        let side = &mut self.sides[who.0][who.1];
        let Some(open) = side.open.remove(&reply.id) else {
            return Err(format!("{who:?} got an answer twice, or to nothing: {reply:?}"));
        };
        let status = Status::from_u32(reply.code).ok_or("a strange answer")?;
        if status != Status::Ok {
            self.tally.stale += (status == Status::StaleHandle) as u64;
            return self.check_refusal(who, &open, status);
        }
        self.tally.ok += 1;
        check!(open.node.is_some() || open.request.handle == 0, "a made-up handle works: {open:?}");
        for node in [open.node, open.target].into_iter().flatten() {
            check!(self.was_alive(node, open.at), "a cancelled handle works: {open:?}");
        }
        let needs = Self::needs(open.call);
        let allowed = open.node.is_none_or(|node| self.nodes[node].rights.includes(needs));
        check!(allowed, "{who:?} had no right to do this: {open:?}");
        match open.call {
            Call::HandleRevoke | Call::HandleClose | Call::PageFree => {
                self.time += 1; // From now on.
                self.nodes[open.node.expect("checked above")].dead_at = self.time;
            }
            Call::PageAlloc => {
                self.got_memory(who, open.makes[0], reply)?;
                self.now_knows(who, open.makes[0], reply);
            }
            Call::HandleNarrow | Call::TaskStart | Call::ChannelOpen => {
                self.now_knows(who, open.makes[0], reply);
            }
            Call::ChannelReceive if open.request.handle == 0 => self.got_gift(who, reply)?,
            Call::ChannelReceive => {
                self.got_message(open.node.expect("checked above"), open.at, reply)?;
            }
            Call::ChannelSend => self.promised.push(open.request.args[0]),
            Call::Random => {
                for number in reply.args {
                    check!(self.random.insert(number), "a random number came twice");
                }
            }
            Call::Nop => check!(reply.args == open.request.args, "a wrong answer: {reply:?}"),
            _ => {}
        }
        Ok(())
    }

    fn now_knows(&mut self, who: Who, node: usize, reply: &Message) {
        self.nodes[node].raw = Some(reply.handle);
        self.sides[who.0][who.1].knows.push(node);
    }

    /// Was there a reason to say no?
    fn check_refusal(&mut self, who: Who, open: &Open, status: Status) -> Result<(), String> {
        for &node in &open.makes {
            let node = &mut self.nodes[node];
            check!(node.raw.is_none(), "{who:?} was refused, and it was done: {open:?}");
            node.refused = true;
            node.dead_at = self.time;
        }
        let made_up = open.request.handle != 0 && open.node.is_none();
        let nodes = || [open.node, open.target].into_iter().flatten();
        let itself = Thing::Program(who.0, who.1);
        let allowed = match status {
            Status::StaleHandle | Status::BadHandle => {
                made_up
                    || nodes().any(|node| !self.is_alive(node) || self.other_end_is_closed(node))
            }
            Status::NotAllowed => {
                let lacks = |node: Option<usize>, needs| {
                    node.is_some_and(|node| !self.nodes[node].rights.includes(needs))
                };
                let copy = open.node.is_some_and(|node| self.nodes[node].parent.is_some());
                lacks(open.node, Self::needs(open.call))
                    || lacks(open.target, Rights::WRITE)
                    || copy && open.call == Call::PageFree
            }
            Status::BadArgument => nodes().any(|node| self.nodes[node].thing == itself),
            Status::NoSpace | Status::TimedOut => true,
            _ => false,
        };
        check!(allowed, "{who:?} was refused for no reason, {status:?}: {open:?}");
        Ok(())
    }

    /// New memory must be zero, and nobody else may be using it.
    fn got_memory(&mut self, who: Who, node: usize, reply: &Message) -> Result<(), String> {
        let Thing::Memory(which) = self.nodes[node].thing else { unreachable!() };
        let length = self.nodes[node].length;
        let kernel = &self.groups[who.0].kernel;
        let place = kernel.check_access(who.1, reply.handle, 0, length, Rights::READ);
        let first = place.map_err(|status| format!("new memory: {status:?}"))? as usize / 8;
        let words = first..first + length as usize / 8;
        let ours = who.0 * PAGES * PAGE_WORDS..(who.0 + 1) * PAGES * PAGE_WORDS;
        check!(ours.start <= words.start && words.end <= ours.end, "memory of another group");
        let is_zero = |word: &AtomicU64| word.load(Ordering::Relaxed) == 0;
        check!(self.pool[words.clone()].iter().all(is_zero), "new memory is not zero");
        self.nobody_uses(&words, "given to another program")?;
        self.places[which] = Some(words);
        Ok(())
    }

    /// Memory must be left alone as long as anyone may be using it.
    fn nobody_uses(&self, words: &Range<usize>, what: &str) -> Result<(), String> {
        for (group, found) in self.groups.iter().enumerate() {
            for used in found.uses.iter().chain(found.piece.iter().map(|piece| &piece.1)) {
                let apart = used.end <= words.start || words.end <= used.start;
                check!(apart, "memory was {what} while group {group} was using it");
            }
        }
        Ok(())
    }

    /// A notice: a handle that somebody gave to this program.
    fn got_gift(&mut self, who: Who, reply: &Message) -> Result<(), String> {
        let [label, giver, kind] = reply.args;
        let key = if label == 0 { Self::own_label(who) } else { label };
        let Some(&node) = self.gifts.get(&key) else {
            return Err(format!("{who:?} got a gift nobody gave: {reply:?}"));
        };
        if self.for_anyone.contains(&label) {
            check!(self.nodes[node].owner.0 == who.0, "an introduction went astray");
            self.nodes[node].owner = who;
        }
        let found = &self.nodes[node];
        check!(found.owner == who, "{who:?} got a gift for {:?}", found.owner);
        check!(!found.refused, "{who:?} got a gift that was refused: {reply:?}");
        check!(found.raw.is_none(), "{who:?} got a gift twice: {reply:?}");
        check!(kind == found.thing.kind() as u64, "a gift of the wrong kind: {reply:?}");
        if let Some(parent) = found.parent {
            let from = self.nodes[parent].owner;
            let number = (from.0 * PROGRAMS + from.1) as u64;
            check!(giver == number, "a gift from {from:?} seems to come from {giver}");
            self.tally.crossed += (from.0 != who.0) as u64;
        }
        self.now_knows(who, node, reply);
        Ok(())
    }

    fn got_message(&mut self, node: usize, asked_at: u64, reply: &Message) -> Result<(), String> {
        let now = self.time;
        let [tag, inverse, _] = reply.args;
        let Some(sent) = self.sent.get_mut(tag as usize) else {
            return Err(format!("a message nobody sent: {reply:?}"));
        };
        check!(inverse == !tag, "a message has changed: {reply:?}");
        check!(!sent.read, "a message was read twice: {reply:?}");
        sent.read = true;
        // If it came and went in the same step, nobody has seen it in the channel. Then
        // we only know that it was read after it was asked for, when all was well.
        sent.came_at.get_or_insert(now);
        let left_at = *sent.left_at.get_or_insert(asked_at);
        let ends = (self.nodes[sent.node].thing, self.nodes[node].thing);
        let fits = matches!(ends, (Thing::End(a, from), Thing::End(b, to)) if a == b && from != to);
        check!(fits, "somebody else's message: {reply:?}");
        check!(self.was_alive(node, left_at), "a message was read with a cancelled handle");
        Ok(())
    }

    // Looking inside.

    /// Compares what is in the channels of one group with what was there before. This is
    /// how we know when a request from another group was really done.
    fn look_at_channels(&mut self, group: usize) -> Result<(), String> {
        let now = self.time;
        for slot in 0..CHANNELS * 2 {
            let (slot, side) = (slot / 2, slot % 2);
            let found = &self.groups[group].kernel.channels[slot];
            let (first, count) = (found.first[side] as usize, found.count[side] as usize);
            let all = found.words[side];
            let tag = |i: usize| all[(first + i) % CHANNEL_DEPTH][0];
            let tags: Vec<u64> = (0..count).map(tag).collect();
            let before = std::mem::take(&mut self.groups[group].channels[slot][side]);
            let gone = before.iter().position(|tag| tags.contains(tag)).unwrap_or(before.len());
            for &tag in &before[..gone] {
                self.sent[tag as usize].left_at.get_or_insert(now);
            }
            let stayed = &before[gone..];
            check!(tags.starts_with(stayed), "messages changed places in a channel");
            // Some came and went in this one step. Their words are still there.
            let quick: Vec<u64> = (count..CHANNEL_DEPTH)
                .map(|i| all[(first + i) % CHANNEL_DEPTH])
                .filter(|words| words[1] == !words[0])
                .map(|words| words[0])
                .filter(|&tag| self.sent.get(tag as usize).is_none_or(|s| s.came_at.is_none()))
                .collect();
            for &tag in &quick {
                self.message_came((group, slot, side), tag)?;
                self.sent[tag as usize].left_at = Some(now);
            }
            for &tag in &tags[stayed.len()..] {
                self.message_came((group, slot, side), tag)?;
            }
            self.groups[group].channels[slot][side] = tags;
        }
        for tag in self.promised.drain(..) {
            check!(self.sent[tag as usize].came_at.is_some(), "message {tag} was never sent");
        }
        Ok(())
    }

    /// A new message is in the channel at this place. Was it right to put it there?
    fn message_came(
        &mut self,
        (group, slot, side): (usize, usize, usize),
        tag: u64,
    ) -> Result<(), String> {
        let Some(sent) = self.sent.get_mut(tag as usize) else {
            return Err(format!("a message nobody sent is in a channel: {tag}"));
        };
        check!(sent.came_at.is_none(), "a message was sent twice");
        sent.came_at = Some(self.time);
        let (node, by) = (sent.node, sent.by);
        let Thing::End(channel, end) = self.nodes[node].thing else { unreachable!() };
        check!(end == side, "a message went the wrong way");
        let place = *self.channels[channel].place.get_or_insert((group, slot));
        check!(place == (group, slot), "a message went into another channel");
        check!(self.is_alive(node), "{by:?} sent something with a cancelled handle");
        check!(!self.other_end_is_closed(node), "a message went into a closed channel");
        let newest = self.newest.insert((channel, end, by), tag);
        check!(newest < Some(tag), "a later message overtook an earlier one");
        Ok(())
    }

    /// Does each board say the truth about its rows, and do the tables fit together?
    fn look_at_tables(&self) -> Result<(), String> {
        for (group, found) in self.groups.iter().enumerate() {
            let held = audit::count(found.kernel)?;
            check!(held.gifts == found.kernel.gifts, "group {group} miscounts its gifts");
            for program in 0..PROGRAMS {
                let owner = &found.kernel.programs[program];
                check!(held.own[program] == owner.own_rows, "group {group} miscounts handles");
                check!(held.pages[program] == owner.pages_held, "group {group} miscounts pages");
            }
            for (row, posted) in self.boards[group].rows.iter().enumerate() {
                let here = &found.kernel.rows[row];
                let lent = here.state == LIVE && here.lent == LENT;
                let right = if lent { here.cap.generation as u64 } else { 0 };
                let alive = posted.alive.load(Ordering::Relaxed);
                check!(alive == right, "group {group}, row {row}: the board says {alive}");
            }
        }
        Ok(())
    }

    // Memory.

    /// The cleaners of one group zero some memory. That is the last thing in a turn, so
    /// this group itself uses none any more. The others may.
    fn zero(&mut self, group: usize) -> Result<(), String> {
        self.stop_using(group);
        let most = 1 + self.chance.below(3 * PAGE_WORDS as u64) as usize;
        let Some((first, words)) = self.groups[group].kernel.dirty(most) else { return Ok(()) };
        self.nobody_uses(&(first..first + words), "zeroed")?;
        for word in &self.pool[first..first + words] {
            word.store(0, Ordering::Relaxed);
        }
        self.groups[group].kernel.zeroed(words);
        Ok(())
    }

    /// A service uses memory for a program, until the end of its group's turn.
    fn access(&mut self, group: usize) -> Result<(), String> {
        let Some(program) = self.some_program(group) else { return Ok(()) };
        let who = self.who(group, program);
        let Some(node) = self.some_node(who, Some(Kind::Memory)) else { return Ok(()) };
        let found = self.nodes[node].clone();
        let (offset, length) = (self.chance.below(found.length + 16), 1 + self.chance.below(64));
        let wanted = if self.chance.percent(50) { Rights::READ } else { Rights::WRITE };
        let good =
            self.is_alive(node) && offset + length <= found.length && found.rights.includes(wanted);
        let raw = found.raw.expect("the program knows it");
        let here = &mut self.groups[group];
        let got = here.kernel.check_access_in(&here.run, program, raw, offset, length, wanted);
        self.tally.accesses += 1;
        let Thing::Memory(which) = found.thing else { unreachable!() };
        match got {
            Ok(byte) => {
                check!(good, "{who:?} reached memory with a cancelled or wrong handle");
                let place = self.places[which].clone().expect("somebody got it");
                let right = place.start as u64 * 8 + found.start + offset;
                check!(byte == right, "{who:?} reached {byte} instead of {right}");
                let words = byte as usize / 8..(byte + length).div_ceil(8) as usize;
                self.pool[words.start].store(9, Ordering::Relaxed);
                self.groups[group].uses.push(words);
            }
            Err(status) => check!(!good, "{who:?} was kept from its memory: {status:?}"),
        }
        Ok(())
    }

    /// Starts or ends a piece of a task. Its code may be in another group's memory.
    fn piece(&mut self, group: usize) -> Result<(), String> {
        let found = &mut self.groups[group];
        if let Some((piece, _)) = found.piece.take() {
            let outcome = match self.chance.below(4) {
                0 => Outcome::Done(piece.argument),
                _ => Outcome::More,
            };
            found.kernel.piece_done(self.chance.below(30), &outcome);
            return Ok(());
        }
        let Some(piece) = found.kernel.next_piece_in(&found.run) else { return Ok(()) };
        let node = piece.argument as usize;
        check!(self.is_alive(node), "a task runs on cancelled memory");
        let Thing::Memory(which) = self.nodes[node].thing else { unreachable!() };
        let place = self.places[which].clone().expect("somebody got it");
        let word = piece.code as usize / 8;
        check!(place.contains(&word), "a task runs at the wrong place");
        self.groups[group].piece = Some((piece, word..word + 1));
        Ok(())
    }

    // The end.

    /// Lets everything arrive, then ends all programs. Nothing may be left over.
    fn finish(&mut self) -> Result<(), String> {
        for _ in 0..300 {
            self.calm_turn()?;
        }
        for (group, sides) in self.sides.iter().enumerate() {
            for (program, side) in sides.iter().enumerate() {
                let open = side.open.values().next();
                check!(open.is_none(), "{group}, {program}: never answered: {open:?}");
            }
        }
        for group in 0..self.groups.len() {
            for program in 0..PROGRAMS {
                if self.sides[group][program].running {
                    self.end_program(group, program);
                }
            }
        }
        for _ in 0..300 {
            self.calm_turn()?;
        }
        self.look_at_tables()?;
        for (group, found) in self.groups.iter().enumerate() {
            let free = (0..PROGRAMS).all(|program| found.kernel.is_free(program));
            check!(free && found.kernel.is_clean(), "group {group} was not cleaned up");
            check!(found.kernel.away_first == 0, "group {group} kept a copy from elsewhere");
        }
        let is_zero = |word: &AtomicU64| word.load(Ordering::Relaxed) == 0;
        check!(self.pool.iter().all(is_zero), "free memory is not zero");
        let answered = |post: &Post| post.open.load(Ordering::Relaxed) == 0;
        check!(self.outgoing.iter().all(answered), "a question was never answered");
        Ok(())
    }

    /// One turn of every group in which nothing goes wrong.
    fn calm_turn(&mut self) -> Result<(), String> {
        for group in 0..self.groups.len() {
            self.time += 1;
            if self.groups[group].piece.is_some() {
                self.piece(group)?;
            }
            self.look_after(group)?;
            for _ in 0..self.wires.len() * 4 {
                self.deliver();
            }
            self.look_at_channels(group)?;
            for program in 0..PROGRAMS {
                if self.sides[group][program].running {
                    self.answer(group, program, WAITS as u32, &[])?;
                }
            }
            self.look_at_channels(group)?;
            for _ in 0..4 {
                self.zero(group)?;
            }
            let found = &mut self.groups[group];
            found.kernel.clean_in(&found.run, 64);
        }
        Ok(())
    }
}
