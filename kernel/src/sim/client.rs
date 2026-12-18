//! A pretend program. It mixes sensible requests with mistakes and attacks.

use std::collections::VecDeque;

use chos_abi::call::{Call, Status};
use chos_abi::capability::Handle;
use chos_abi::message::Message;

use super::Chance;
use crate::PROGRAMS;

/// What the program believes a handle is for. Same numbers as in a notice.
const MEMORY: u64 = 1;
const TASK: u64 = 2;
const CHANNEL: u64 = 3;
const PROGRAM: u64 = 4;

/// A handle this program has, and what it believes about it.
#[derive(Clone, Copy)]
struct Known {
    raw: u64,
    kind: u64,
    rights: u64,
    length: u64,
    /// The program that gave it, or `OWN`.
    from: u64,
}

const OWN: u64 = u64::MAX;

/// The rights a new handle of each kind has.
const ALL: [u64; 5] = [0, 31, 27, 27, 26];

pub struct Client {
    next_id: u64,
    /// Sent and not answered yet.
    pub open: Vec<Message>,
    /// Older ones, for pointless or hostile retries.
    old: VecDeque<Message>,
    handles: Vec<Known>,
    /// Being cancelled. Back in use if that is refused.
    letting_go: Vec<Known>,
    /// The last answer was that there is no space.
    short: bool,
    /// Handles that stopped working, or belonged to someone else.
    dead: Vec<u64>,
    /// Makes mistakes and attacks this many times in a hundred.
    pub hostile: u64,
    /// Keeps many tasks running, and rarely stops one.
    pub busy: bool,
    /// Sends far more than anyone reads, so that channels fill up.
    floods: bool,
    /// Makes copies of copies of copies, up to the limit.
    digs: bool,
    /// Every gift gets its own label, so it can be recognised.
    label: u64,
}

fn cancels(code: u32) -> bool {
    let call = Call::from_u32(code);
    matches!(call, Some(Call::PageFree | Call::HandleRevoke | Call::HandleClose))
}

impl Client {
    /// `label` must be different for every client.
    pub fn new(chance: &mut Chance, label: u64, hostile: u64) -> Self {
        Client {
            next_id: chance.below(3),
            open: Vec::new(),
            old: VecDeque::new(),
            handles: Vec::new(),
            letting_go: Vec::new(),
            short: false,
            dead: Vec::new(),
            hostile,
            busy: false,
            floods: chance.percent(25),
            digs: chance.percent(25),
            label: label << 32,
        }
    }

    fn handle(&self, chance: &mut Chance, kind: u64) -> u64 {
        if chance.percent(self.hostile) {
            return match chance.below(6) {
                0 => chance.any(),
                1 => Handle { index: chance.below(300) as u32, generation: 1 }.to_u64(),
                2 | 3 => chance.pick(&self.dead).copied().unwrap_or(u64::MAX),
                4 => {
                    // A neighbour of a real one.
                    let raw = chance.pick(&self.handles).map_or(1 << 32, |known| known.raw);
                    let mut handle = Handle::from_u64(raw);
                    if chance.percent(50) {
                        handle.generation = handle.generation.wrapping_add(1);
                    } else {
                        handle.index ^= 1;
                    }
                    handle.to_u64()
                }
                _ => chance.pick(&self.handles).map_or(0, |known| known.raw),
            };
        }
        let fitting = || self.handles.iter().filter(|known| known.kind == kind);
        if self.digs && kind != PROGRAM && chance.percent(80) {
            return fitting().next_back().map_or(0, |known| known.raw); // Its newest.
        }
        let count = fitting().count() as u64;
        fitting().nth(chance.below(count.max(1)) as usize).map_or(0, |known| known.raw)
    }

    /// A handle of this kind that it may cancel. Old ones first: they free the most.
    fn to_cancel(&self, chance: &mut Chance, kind: u64) -> u64 {
        if chance.percent(self.hostile) {
            let raw = self.handle(chance, kind);
            let known = self.handles.iter().find(|known| known.raw == raw);
            // Without its handles to other programs it can do little that is of interest.
            if known.is_none_or(|known| known.kind != PROGRAM) || chance.below(5000) == 0 {
                return raw;
            }
        }
        let fits = |known: &&Known| known.kind == kind && known.rights & 16 != 0;
        let mut fitting = self.handles.iter().filter(fits);
        let found = if kind == PROGRAM {
            fitting.skip(PROGRAMS).last() // The first ones are how it knows the others.
        } else {
            fitting.next()
        };
        found.map_or(0, |known| known.raw)
    }

    /// Something it can do without. Best a thing it has no right to cancel.
    fn to_close(&self, chance: &mut Chance, kind: u64) -> u64 {
        let weak = |known: &&Known| known.kind == kind && known.rights & 16 == 0;
        match self.handles.iter().find(weak) {
            Some(known) if !chance.percent(self.hostile) => known.raw,
            _ => self.to_cancel(chance, kind),
        }
    }

    fn rights(&self, raw: u64) -> u64 {
        self.handles.iter().find(|known| known.raw == raw).map_or(31, |known| known.rights)
    }

    fn length(&self, raw: u64) -> u64 {
        let found = self.handles.iter().find(|known| known.raw == raw);
        found.map_or(crate::PAGE_BYTES, |known| known.length)
    }

    /// Makes up a new request and remembers that it is open.
    pub fn request(&mut self, chance: &mut Chance) -> Message {
        self.next_id += if chance.percent(5) { 1 + chance.below(100) } else { 1 };
        let mut message = Message::new(self.next_id, 0, [0; 3]);
        let page = crate::PAGE_BYTES;
        let mut call = *chance
            .pick(&[
                Call::Nop,
                Call::PageAlloc,
                Call::PageAlloc,
                Call::PageFree,
                Call::HandleShare,
                Call::HandleShare,
                Call::HandleShare,
                Call::HandleNarrow,
                Call::HandleNarrow,
                Call::HandleNarrow,
                Call::HandleRevoke,
                Call::HandleClose,
                Call::Random,
                Call::TaskStart,
                Call::TaskStart,
                Call::TaskEnd,
                Call::Wait,
                Call::ChannelOpen,
                Call::ChannelSend,
                Call::ChannelSend,
                Call::ChannelSend,
                Call::ChannelReceive,
                Call::ChannelReceive,
                Call::ChannelReceive,
                Call::ClockRead,
                Call::Log,
            ])
            .unwrap();
        if std::mem::take(&mut self.short) && chance.percent(80) {
            call = Call::HandleRevoke; // Make some room.
        }
        if (self.floods || self.digs) && chance.percent(30) {
            call = if self.floods { Call::ChannelSend } else { Call::HandleNarrow };
        }
        let stops =
            matches!(call, Call::HandleRevoke | Call::HandleClose | Call::PageFree | Call::TaskEnd);
        if self.busy && (stops || chance.percent(50)) && !chance.percent(5) {
            let has_memory = self.handles.iter().any(|known| known.kind == MEMORY);
            call = if has_memory { Call::TaskStart } else { Call::PageAlloc };
        }
        message.code = call as u32;
        let most_wait = if chance.percent(10) { 5000 } else { 300 };
        match call {
            Call::Nop | Call::Log => message.args = [chance.any(), chance.any(), chance.any()],
            Call::PageAlloc => message.args[0] = 1 + chance.below(5),
            Call::PageFree => message.handle = self.handle(chance, MEMORY),
            Call::HandleShare => {
                let kind = *chance.pick(&[MEMORY, MEMORY, CHANNEL, TASK, PROGRAM]).unwrap();
                message.handle = self.handle(chance, kind);
                self.label += 1;
                let rights = if chance.percent(self.hostile) {
                    chance.below(40)
                } else {
                    // Mostly everything it has itself, sometimes only a part.
                    let part = if chance.percent(70) { 31 } else { chance.any() | 16 };
                    self.rights(message.handle) & part
                };
                let mut to = self.handle(chance, PROGRAM);
                // Often give the far end of a channel back. A program with both ends can
                // make something ready while an earlier request of its own waits for it.
                let from = self.handles.iter().find(|known| known.raw == message.handle);
                let from = from.map_or(OWN, |known| known.from);
                let giver = |known: &&Known| known.kind == PROGRAM && known.from == from;
                let giver = self.handles.iter().find(giver);
                if let (CHANNEL, Some(giver), true) = (kind, giver, chance.percent(70)) {
                    to = giver.raw;
                }
                message.args = [to, rights, self.label];
            }
            Call::HandleNarrow => {
                let kind = *chance.pick(&[MEMORY, MEMORY, CHANNEL, TASK, PROGRAM]).unwrap();
                message.handle = self.handle(chance, kind);
                let (offset, length) = if kind == MEMORY {
                    // Nearly always inside, or copies of copies would hardly exist.
                    let whole = self.length(message.handle);
                    let offset = chance.below(whole / 8 + 1);
                    let extra = if chance.percent(10) { whole / 4 } else { 0 };
                    (offset, whole - offset - chance.below(whole / 8 + 1) + extra)
                } else {
                    (0, 0)
                };
                let part = if chance.percent(70) { 31 } else { chance.any() | 16 };
                let rights = self.rights(message.handle) & part;
                message.args = [offset, length, rights];
            }
            Call::HandleRevoke => {
                let kind = 1 + chance.below(4);
                message.handle = self.to_cancel(chance, kind);
            }
            Call::HandleClose => {
                let kind = 1 + chance.below(3);
                message.handle = self.to_close(chance, kind);
            }
            Call::Random => message.time_limit_us = 1 + chance.below(most_wait),
            Call::TaskStart => {
                message.handle = self.handle(chance, MEMORY);
                let most = if chance.percent(5) { page } else { self.length(message.handle) };
                message.args = [chance.below(most), chance.any(), chance.below(4)];
            }
            Call::TaskEnd => {
                message.handle = self.handle(chance, TASK);
                message.args[0] = chance.below(100);
            }
            Call::Wait => {
                let kind = *chance.pick(&[0, TASK, CHANNEL, CHANNEL]).unwrap();
                message.handle = self.handle(chance, kind);
                message.time_limit_us = 1 + chance.below(most_wait);
            }
            Call::ChannelOpen => {
                message.handle = self.handle(chance, PROGRAM);
                self.label += 1;
                message.args[0] = self.label;
            }
            Call::ChannelSend => {
                message.handle = self.handle(chance, CHANNEL);
                let first = self.handles.iter().find(|known| known.kind == CHANNEL);
                if let (true, Some(first)) = (self.floods, first) {
                    message.handle = first.raw;
                }
                message.args = [chance.any(), self.next_id, 0];
                message.time_limit_us = 1 + chance.below(most_wait);
            }
            Call::ChannelReceive => {
                if chance.percent(60) {
                    message.handle = self.handle(chance, CHANNEL);
                }
                let given = |known: &&Known| known.kind == CHANNEL && known.from != OWN;
                let given = self.handles.iter().find(given);
                if let (true, Some(given)) = (self.floods && chance.percent(60), given) {
                    message.handle = given.raw; // Perhaps the other end of its own channel.
                }
                message.time_limit_us = 1 + chance.below(most_wait);
            }
            Call::ClockRead => {}
        }
        // A sensible program does not ask for something with a handle it does not have.
        let needs = !matches!(
            call,
            Call::Nop
                | Call::Log
                | Call::ClockRead
                | Call::Random
                | Call::PageAlloc
                | Call::ChannelReceive
        );
        let lacks =
            message.handle == 0 || matches!(call, Call::HandleShare) && message.args[0] == 0;
        if needs && lacks && !chance.percent(self.hostile) {
            message = Message::new(self.next_id, 0, [0; 3]);
            match chance.below(10) {
                0..4 => {
                    message.code = Call::PageAlloc as u32;
                    message.args[0] = 1 + chance.below(3);
                }
                4 => {
                    message.code = Call::ChannelReceive as u32;
                    message.time_limit_us = 1 + chance.below(500);
                }
                _ => message.code = Call::ClockRead as u32,
            }
        }
        if chance.percent(self.hostile) {
            match chance.below(7) {
                0 => message.flags = 1 << chance.below(32),
                1 => message.code = Call::ALL.len() as u32 + chance.below(1000) as u32,
                2 => message.args[chance.below(3) as usize] = chance.any(),
                3 => message.args[chance.below(3) as usize] = u64::MAX - chance.below(3),
                4 => message.args[chance.below(3) as usize] = 0,
                5 => message.handle = chance.any(),
                _ => message.time_limit_us = u64::MAX - chance.below(2),
            }
        }
        if cancels(message.code) {
            self.let_go(chance, message.handle);
        }
        self.open.push(message);
        message
    }

    /// Sends something again: an open request, as it should, or an old one.
    pub fn retry(&mut self, chance: &mut Chance) -> Option<Message> {
        if !chance.percent(self.hostile) {
            return chance.pick(&self.open).copied();
        }
        let from = chance.below(self.old.len().max(1) as u64) as usize;
        let mut message = *self.old.get(from)?;
        match chance.below(4) {
            0 => message.args[chance.below(3) as usize] ^= 1 << chance.below(64),
            1 => message.id = message.id.saturating_sub(chance.below(200)),
            2 => message.time_limit_us ^= 1,
            _ => {}
        }
        // Not the id of something still open: it would mistake the answers for each other.
        if self.open.iter().any(|open| open.id == message.id) { None } else { Some(message) }
    }

    /// Takes in a reply.
    pub fn learn(&mut self, reply: &Message) {
        let Some(at) = self.open.iter().position(|open| open.id == reply.id) else { return };
        let request = self.open.swap_remove(at);
        self.old.push_back(request);
        if self.old.len() > 100 {
            self.old.pop_front();
        }
        let status = Status::from_u32(reply.code);
        let cancels = cancels(request.code);
        let found = self.letting_go.iter().position(|known| known.raw == request.handle);
        if let (true, Some(at)) = (cancels, found) {
            let known = self.letting_go.swap_remove(at);
            if !matches!(status, Some(Status::Ok | Status::StaleHandle | Status::BadHandle)) {
                self.handles.push(known);
            }
        }
        self.short |= status == Some(Status::NoSpace);
        match status {
            Some(Status::Ok) => {}
            Some(Status::StaleHandle | Status::BadHandle) => {
                // Sharing uses two handles. Other calls will show which one is dead.
                if request.code != Call::HandleShare as u32 {
                    self.forget(request.handle);
                }
                return;
            }
            _ => return,
        }
        let length = if reply.args[0] > 0 { reply.args[0] } else { crate::PAGE_BYTES };
        let is_gift = request.code == Call::ChannelReceive as u32;
        let from = if is_gift { reply.args[1] } else { OWN };
        let mut add = |kind: u64, rights, length| {
            self.handles.push(Known { raw: reply.handle, kind, rights, length, from });
        };
        let full = |kind: u64| ALL[kind as usize % 5];
        match Call::from_u32(request.code) {
            Some(Call::PageAlloc) => add(MEMORY, full(MEMORY), length),
            Some(Call::TaskStart) => add(TASK, full(TASK), 0),
            Some(Call::ChannelOpen) => add(CHANNEL, full(CHANNEL), 0),
            Some(Call::ChannelReceive) if request.handle == 0 => {
                add(reply.args[2], full(reply.args[2]), crate::PAGE_BYTES);
            }
            Some(Call::HandleNarrow) => {
                let of = self.handles.iter().find(|known| known.raw == request.handle);
                let kind = of.map_or(MEMORY, |known| known.kind);
                let [_, length, rights] = request.args;
                self.handles.push(Known { raw: reply.handle, kind, rights, length, from });
            }
            _ if cancels => self.forget(request.handle),
            _ => {}
        }
    }

    /// Stops using a handle it is about to cancel, unless it wants trouble.
    fn let_go(&mut self, chance: &mut Chance, handle: u64) {
        if chance.percent(self.hostile) {
            return;
        }
        if let Some(at) = self.handles.iter().position(|known| known.raw == handle) {
            self.letting_go.push(self.handles.swap_remove(at));
        }
    }

    fn forget(&mut self, handle: u64) {
        self.handles.retain(|known| known.raw != handle);
        if self.dead.len() < 50 {
            self.dead.push(handle);
        }
    }

    /// Hears of a handle that belongs to someone else.
    pub fn overhear(&mut self, handle: u64) {
        self.dead.push(handle);
    }

    pub fn any_handle(&self, chance: &mut Chance) -> u64 {
        let kind = if chance.percent(80) { MEMORY } else { 1 + chance.below(4) };
        self.handle(chance, kind)
    }
}
