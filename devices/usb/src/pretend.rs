//! A pretend controller with pretend devices, for tests only.
//!
//! It is strict: anything the driver does that the specification does not allow
//! goes on a list of complaints. It can also misbehave in many ways, or answer
//! at random.

use chos_bus::{Bus, BusError};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// Above 4 GiB, so that a driver that drops the upper half is found out.
pub const BASE: u64 = 0x12_3456_7000;
pub const WINDOW_LEN: u32 = 0x2000;
pub const PORTS: usize = 8;
/// Ports from this number on are wired for USB 3.
const FIRST_USB3: usize = 5;
const OPERATIONAL: u32 = 0x40;
const RUNTIME: u32 = 0x1000;
const DOORBELLS: u32 = 0x1800;
const LEGACY: u32 = 0x800;
const SPARE: u32 = 3;
const SLOTS: usize = 32;

pub const OK: u32 = 1;
pub const TRANSACTION_ERROR: u32 = 4;
pub const TRB_ERROR: u32 = 5;
pub const STALL: u32 = 6;
pub const SHORT: u32 = 13;
const CONTEXT_ERROR: u32 = 19;

/// What a device says when asked to send or take something.
pub enum Say {
    Data(Vec<u8>),
    /// Nothing now. Ask again.
    Wait,
    Stall,
    Vanish,
}

pub enum Kind {
    Plain,
    /// `changed` has one bit for each thing that a hub can say about a socket.
    Hub {
        sockets: Vec<Option<usize>>,
        changed: Vec<u8>,
        enabled: Vec<bool>,
    },
    Input {
        waiting: VecDeque<(u8, Vec<u8>)>,
        lights: Vec<Vec<u8>>,
    },
    Stick(Box<Disk>),
    Speaker {
        setting: u8,
        heard: Vec<u8>,
        feedback: Vec<u8>,
        rate: u32,
        muted: Vec<bool>,
        /// It refuses to change its volume.
        fixed: bool,
    },
}

impl Kind {
    pub fn lights(&mut self) -> &mut Vec<Vec<u8>> {
        match self {
            Kind::Input { lights, .. } => lights,
            _ => panic!("no lights"),
        }
    }
}

/// Ways in which a stick can be wrong.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flaw {
    None,
    StallsStatusOnce,
    WrongTag,
    WrongMark,
    ImpossibleResidue,
    PhaseError,
    /// Says all is well, but leaves out the last half.
    HidesShortData,
    /// Says all is well, but admits that it kept only half of what was written.
    TakesHalf,
    /// Stops the data that should be written, and then says all is well.
    RefusesDataQuietly,
    /// Sends all the data, and then nothing more.
    ForgetsStatus,
    Silent,
    Vanishes,
}

pub struct Disk {
    pub bytes: Vec<u8>,
    pub block_len: usize,
    pub flaw: Flaw,
    /// How many more commands the flaw lasts.
    pub flaw_left: u32,
    /// Sense key for commands that read or write, 0 for none.
    pub error: u8,
    pub card: bool,
    /// The next time it must say why something failed: 1 it gives no answer, and
    /// has forgotten it when asked again; 2 its answer makes no sense.
    pub unclear: u8,
    sense: u8,
    tag: u32,
    sending: VecDeque<Vec<u8>>,
    taking: Option<(usize, usize)>,
    /// The next data is not wanted, because the command failed.
    refusing: bool,
    stalled: [bool; 2],
    status: Vec<u8>,
    said_changed: bool,
    pub commands: Vec<u8>,
    pub resets: u32,
}

pub struct Gadget {
    /// 1 full, 2 low, 3 high, 4 to 7 the kinds of USB 3.
    pub speed: u8,
    pub device: Vec<u8>,
    pub configuration: Vec<u8>,
    pub layouts: Vec<(u8, Vec<u8>)>,
    pub serial: &'static str,
    pub kind: Kind,
    pub chosen: u8,
    /// Requests that get no answer at all, as `what`.
    pub deaf_to: Vec<u8>,
    pub stall_on: Vec<u8>,
    pub asked: Vec<[u8; 8]>,
    /// The next packet's number for each endpoint, 0 or 1.
    toggles: [u8; 32],
}

#[derive(Clone, Copy, Default)]
struct End {
    on: bool,
    at: u64,
    cycle: u32,
    halted: bool,
    running: bool,
    kind: u32,
    packet: u32,
    burst: u32,
    knocked: bool,
    toggle: u8,
    /// Bytes already received of a block that is not complete.
    progress: u32,
    /// Sound takes its time: one packet every so often, and the next one is then.
    every: u64,
    due: u64,
}

struct Slot {
    gadget: Option<usize>,
    ends: [End; 32],
    addressed: bool,
}

#[derive(Clone, Copy, Default)]
struct PortState {
    gadget: Option<usize>,
    bits: u32,
    reset_done: u64,
}

/// Random misbehaviour.
pub struct Chaos {
    pub random: Random,
    /// Out of 10,000: how often a value the driver reads from memory is changed.
    pub values: u32,
    /// The same for the registers. Wrong ones there soon stop the controller.
    pub registers: u32,
    /// The same for whole events: lost, repeated, swapped or made up.
    pub events: u32,
    pub changed: u64,
}

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }
    pub fn below(&mut self, limit: u32) -> u32 {
        self.next() % limit.max(1)
    }
    /// The kind of number that breaks things.
    pub fn nasty(&mut self, good: u32) -> u32 {
        match self.below(8) {
            0 => 0,
            1 => u32::MAX,
            2 => good ^ 1 << self.below(32),
            3 => good.wrapping_add(self.below(5)).wrapping_sub(2),
            4 => self.below(256),
            5 => good ^ 0xff << (8 * self.below(4)),
            6 => 1 << self.below(32),
            _ => self.next(),
        }
    }
}

pub struct World {
    pub time: u64,
    /// Microseconds that pass each time the driver looks at the clock.
    pub pace: u64,
    pub memory: Vec<u8>,
    pub gadgets: Vec<Gadget>,
    pub complaints: Vec<String>,
    /// Requests outside the window or the memory. There must never be any.
    pub outside: u64,
    pub calls: u64,
    pub chaos: Option<Chaos>,
    pub plugged_in: bool,
    /// The controller ignores the command with this number.
    pub deaf_to: Option<u32>,
    pub never_resets: bool,
    pub never_stops: bool,
    pub resets: u32,
    /// Report the end of a short block twice, as some real controllers do.
    pub repeat_short: bool,
    pub sound_packets: u32,
    ports: [PortState; PORTS + 1],
    slots: Vec<Option<Slot>>,
    command: u32,
    halted: bool,
    broken: bool,
    legacy: u32,
    config: u32,
    contexts: u64,
    ring: (u64, u32),
    ring_knocked: bool,
    table: u64,
    table_len: u32,
    event: (u64, u32, u32),
    event_read: u64,
}

pub struct Sim(pub Rc<RefCell<World>>);

pub fn world(gadgets: Vec<Gadget>) -> Rc<RefCell<World>> {
    Rc::new(RefCell::new(World {
        time: 1,
        pace: 250,
        memory: vec![0; crate::MEMORY_MIN as usize + SPARE as usize * 4096],
        gadgets,
        complaints: Vec::new(),
        outside: 0,
        calls: 0,
        chaos: None,
        plugged_in: true,
        deaf_to: None,
        never_resets: false,
        never_stops: false,
        resets: 0,
        repeat_short: false,
        sound_packets: 0,
        ports: [PortState { bits: 1 << 9, ..Default::default() }; PORTS + 1],
        slots: (0..=SLOTS).map(|_| None).collect(),
        command: 1,
        halted: false,
        broken: false,
        legacy: 1 << 16 | 1,
        config: 0,
        contexts: 0,
        ring: (0, 1),
        ring_knocked: false,
        table: 0,
        table_len: 0,
        event: (0, 0, 1),
        event_read: 0,
    }))
}

impl World {
    fn complain(&mut self, text: impl Into<String>) {
        // While values are changed at random, the driver is fooled into mistakes.
        if self.chaos.is_none() {
            self.complaints.push(text.into());
        }
    }

    /// Plugs a device into a socket of the PC.
    pub fn plug(&mut self, port: usize, gadget: usize) {
        self.gadgets[gadget].unplug();
        let usb3 = self.gadgets[gadget].speed >= 4;
        assert_eq!(usb3, port >= FIRST_USB3, "wrong kind of socket");
        let p = &mut self.ports[port];
        p.gadget = Some(gadget);
        p.bits = 1 << 9 | 1 | (self.gadgets[gadget].speed as u32) << 10 | 1 << 17;
        if usb3 {
            p.bits |= 2; // the link comes up by itself
        }
        self.port_event(port);
    }

    pub fn unplug(&mut self, port: usize) {
        self.ports[port] = PortState { bits: 1 << 9 | 1 << 17, ..Default::default() };
        self.port_event(port);
    }

    pub fn hub_plug(&mut self, hub: usize, socket: usize, gadget: Option<usize>) {
        let usb3 = self.gadgets[hub].speed >= 4;
        if let Some(gadget) = gadget {
            self.gadgets[gadget].unplug();
            assert_eq!(usb3, self.gadgets[gadget].speed >= 4, "wrong kind of socket");
        }
        if let Kind::Hub { sockets, changed, enabled } = &mut self.gadgets[hub].kind {
            sockets[socket] = gadget;
            // A USB 3 link comes up by itself, and the hub mentions that too.
            changed[socket] = if usb3 { 1 | 1 << 6 } else { 1 };
            enabled[socket] = usb3 && gadget.is_some();
        }
        self.knock_all();
    }

    pub fn break_down(&mut self) {
        self.broken = true;
    }

    fn port_event(&mut self, port: usize) {
        if self.command & 1 != 0 {
            self.post([(port as u32) << 24, 0, OK << 24, 34 << 10]);
        }
    }

    // --- Memory, as the controller sees it.

    fn offset(&mut self, address: u64, len: usize) -> Option<usize> {
        let at = address.wrapping_sub(BASE) as usize;
        if address >= BASE && at.checked_add(len).is_some_and(|end| end <= self.memory.len()) {
            return Some(at);
        }
        self.complain(format!("the controller was sent to {address:#x}, {len} bytes"));
        None
    }
    fn word(&mut self, address: u64) -> u32 {
        match self.offset(address, 4) {
            Some(at) => u32::from_le_bytes(self.memory[at..at + 4].try_into().unwrap()),
            None => 0,
        }
    }
    fn long(&mut self, address: u64) -> u64 {
        self.word(address) as u64 | (self.word(address + 4) as u64) << 32
    }
    fn put_word(&mut self, address: u64, value: u32) {
        if let Some(at) = self.offset(address, 4) {
            self.memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    fn bytes(&mut self, address: u64, len: usize) -> Vec<u8> {
        self.check_page(address, len);
        self.offset(address, len).map_or(Vec::new(), |at| self.memory[at..at + len].to_vec())
    }
    fn put_bytes(&mut self, address: u64, bytes: &[u8]) {
        self.check_page(address, bytes.len());
        if let Some(at) = self.offset(address, bytes.len()) {
            self.memory[at..at + bytes.len()].copy_from_slice(bytes);
        }
    }
    fn check_page(&mut self, address: u64, len: usize) {
        if len > 0 && address >> 12 != (address + len as u64 - 1) >> 12 {
            self.complain("a piece of a buffer lies across two pages");
        }
    }

    // --- Events.

    pub fn post(&mut self, words: [u32; 4]) {
        let mut copies = 1;
        let mut words = words;
        if let Some(chaos) = &mut self.chaos
            && chaos.random.below(10_000) < chaos.events
        {
            chaos.changed += 1;
            match chaos.random.below(4) {
                0 => copies = 0,
                1 => copies = 2,
                2 => {
                    let i = chaos.random.below(4) as usize;
                    words[i] = chaos.random.nasty(words[i]);
                }
                _ => words = [0; 4].map(|_| chaos.random.next()),
            }
        }
        for _ in 0..copies {
            self.post_one(words);
        }
    }

    fn post_one(&mut self, words: [u32; 4]) {
        let (base, index, cycle) = self.event;
        if base == 0 || self.table_len == 0 {
            return;
        }
        let next = base + ((index + 1) % 256) as u64 * 16;
        if next == self.event_read & !15 {
            self.complain("the event queue is full");
            return;
        }
        let at = base + index as u64 * 16;
        for (i, word) in words.iter().take(3).enumerate() {
            self.put_word(at + i as u64 * 4, *word);
        }
        self.put_word(at + 12, words[3] & !1 | cycle);
        self.event = if index == 255 { (base, 0, cycle ^ 1) } else { (base, index + 1, cycle) };
    }

    fn post_transfer(&mut self, slot: usize, end: usize, at: u64, code: u32, left: u32) {
        let last = 32 << 10 | (slot as u32) << 24 | (end as u32) << 16;
        self.post([at as u32, (at >> 32) as u32, code << 24 | left, last]);
    }

    /// Time passes, and the controller does what it was told.
    fn tick(&mut self) {
        self.time += self.pace;
        self.halted = self.command & 1 == 0 || self.broken;
        if self.halted {
            return;
        }
        for port in 1..=PORTS {
            let p = &mut self.ports[port];
            if p.bits & 1 << 4 != 0 && self.time >= p.reset_done {
                p.bits = p.bits & !(1 << 4) | 1 << 21;
                if let Some(gadget) = p.gadget {
                    p.bits |= 2;
                    self.gadgets[gadget].reset();
                }
                self.port_event(port);
            }
        }
        let mut count = 0;
        while self.ring_knocked && count < 8 {
            self.run_command();
            count += 1;
        }
        for slot in 1..=SLOTS {
            let used = if self.slots[slot].is_some() { 32 } else { 0 };
            for end in 1..used {
                let mut count = 0;
                while count < 4 && self.slot_knocked(slot, end) {
                    self.run_end(slot, end);
                    count += 1;
                }
            }
        }
    }

    fn slot_knocked(&self, slot: usize, end: usize) -> bool {
        self.slots[slot].as_ref().is_some_and(|s| {
            let e = &s.ends[end];
            let resting = matches!(e.kind, 1 | 5) && self.time < e.due;
            e.on && e.knocked && e.running && !e.halted && !resting
        })
    }

    /// The next entry of a queue, after following links. `None` at its end.
    fn take_entry(&mut self, at: &mut u64, cycle: &mut u32) -> Option<(u64, [u32; 4])> {
        for _ in 0..3 {
            let last = self.word(*at + 12);
            if last & 1 != *cycle {
                return None;
            }
            let words = [self.word(*at), self.word(*at + 4), self.word(*at + 8), last];
            if last >> 10 & 63 == 6 {
                *at = (words[0] as u64 | (words[1] as u64) << 32) & !15;
                if last & 2 != 0 {
                    *cycle ^= 1;
                }
                continue;
            }
            let here = *at;
            *at += 16;
            return Some((here, words));
        }
        None
    }

    fn run_command(&mut self) {
        let (mut at, mut cycle) = self.ring;
        let Some((here, w)) = self.take_entry(&mut at, &mut cycle) else {
            self.ring_knocked = false;
            return;
        };
        self.ring = (at, cycle);
        let kind = w[3] >> 10 & 63;
        if self.deaf_to == Some(kind) {
            return;
        }
        let slot = (w[3] >> 24) as usize;
        let end = (w[3] >> 16 & 31) as usize;
        let input = w[0] as u64 | (w[1] as u64) << 32;
        let mut answer = slot;
        let code = match kind {
            9 => {
                let limit = (self.config & 0xff) as usize;
                match (1..=limit.min(SLOTS)).find(|&i| self.slots[i].is_none()) {
                    Some(free) => {
                        let ends = [End::default(); 32];
                        self.slots[free] = Some(Slot { gadget: None, ends, addressed: false });
                        answer = free;
                        OK
                    }
                    None => 9,
                }
            }
            _ if slot == 0 || slot > SLOTS || self.slots[slot].is_none() => {
                self.complain(format!("command {kind} for empty slot {slot}"));
                11
            }
            10 => {
                self.slots[slot] = None;
                OK
            }
            11 => self.address(slot, input),
            12 => self.configure(slot, input),
            13 => {
                let packet = self.word(input + 64 * 2 + 4) >> 16;
                if self.word(input) != 0 || self.word(input + 4) != 2 {
                    self.complain("a strange evaluate command");
                }
                self.slots[slot].as_mut().unwrap().ends[1].packet = packet;
                OK
            }
            14..=16 => self.change_end(kind, slot, end, input),
            _ => TRB_ERROR,
        };
        let last = 33 << 10 | (answer as u32) << 24;
        self.post([here as u32, (here >> 32) as u32, code << 24, last]);
    }

    fn change_end(&mut self, kind: u32, slot: usize, end: usize, pointer: u64) -> u32 {
        let e = &mut self.slots[slot].as_mut().unwrap().ends[end];
        if !e.on {
            self.complain(format!("command {kind} for unused endpoint {end}"));
            return 12;
        }
        match kind {
            14 if e.halted => {
                e.halted = false;
                e.running = false;
                e.toggle = 0;
                OK
            }
            15 if e.running && !e.halted => {
                e.running = false;
                OK
            }
            16 if !e.running && !e.halted => {
                e.at = pointer & !15;
                e.cycle = pointer as u32 & 1;
                e.progress = 0;
                OK
            }
            _ => CONTEXT_ERROR,
        }
    }

    fn address(&mut self, slot: usize, input: u64) -> u32 {
        if self.word(input + 4) != 3 || self.long(self.contexts + slot as u64 * 8) == 0 {
            self.complain("a strange address command");
        }
        let first = self.word(input + 64);
        let port = (self.word(input + 64 + 4) >> 16 & 0xff) as usize;
        let third = self.word(input + 64 + 8);
        let mut gadget = self.ports.get(port).and_then(|p| p.gadget);
        // Follow the path through the hubs.
        let (mut route, mut translator) = (first & 0xf_ffff, 0);
        while let (Some(hub), true) = (gadget, route != 0) {
            let socket = (route & 15) as usize;
            if self.gadgets[hub].speed == 3 {
                translator = (self.slot_of(hub) | socket << 8) as u32;
            }
            gadget = match &self.gadgets[hub].kind {
                Kind::Hub { sockets, enabled, .. } if enabled.get(socket) == Some(&true) => {
                    sockets[socket]
                }
                _ => None,
            };
            route >>= 4;
        }
        let Some(gadget) = gadget else { return TRANSACTION_ERROR };
        let speed = self.gadgets[gadget].speed;
        if first >> 20 & 15 != speed as u32 {
            self.complain(format!("told speed {}, not {speed}", first >> 20 & 15));
        }
        if speed < 3 && third & 0xffff != translator {
            self.complain(format!("told translator {third:#x}, not {translator:#x}"));
        }
        if self.gadgets[gadget].deaf_to.contains(&5) {
            return TRANSACTION_ERROR;
        }
        let first = self.read_end(input + 64 * 2);
        let s = self.slots[slot].as_mut().unwrap();
        s.gadget = Some(gadget);
        s.addressed = true;
        s.ends[1] = first;
        OK
    }

    fn slot_of(&self, gadget: usize) -> usize {
        let is = |s: &Option<Slot>| s.as_ref().is_some_and(|s| s.gadget == Some(gadget));
        self.slots.iter().position(is).unwrap_or(0)
    }

    fn read_end(&mut self, at: u64) -> End {
        let (first, second) = (self.word(at), self.word(at + 4));
        let pointer = self.long(at + 8);
        End {
            on: true,
            running: true,
            at: pointer & !15,
            cycle: pointer as u32 & 1,
            kind: second >> 3 & 7,
            packet: second >> 16,
            burst: second >> 8 & 0xff,
            every: 125 << (first >> 16 & 15),
            ..End::default()
        }
    }

    fn configure(&mut self, slot: usize, input: u64) -> u32 {
        let (drop, add) = (self.word(input), self.word(input + 4));
        let s = self.slots[slot].as_ref().unwrap();
        if !s.addressed || add & 3 != 1 || drop & 3 != 0 {
            self.complain("a strange configure command");
            return 17;
        }
        let entries = self.word(input + 64) >> 27;
        for i in 2..32 {
            if drop >> i & 1 != 0 {
                let e = self.slots[slot].as_ref().unwrap().ends[i];
                if e.on && (e.running || e.halted) {
                    self.complain(format!("endpoint {i} dropped while it was running"));
                }
                self.slots[slot].as_mut().unwrap().ends[i] = End::default();
            }
            if add >> i & 1 != 0 {
                let mut e = self.read_end(input + 64 * (i as u64 + 1));
                if i as u32 > entries || e.packet == 0 || e.kind == 0 {
                    self.complain(format!("a strange endpoint {i}"));
                }
                e.progress = 0;
                self.slots[slot].as_mut().unwrap().ends[i] = e;
            }
        }
        OK
    }

    /// Carries out one job on an endpoint.
    fn run_end(&mut self, slot: usize, end: usize) {
        let s = self.slots[slot].as_ref().unwrap();
        let (gadget, mut e) = (s.gadget, s.ends[end]);
        let (start, start_cycle) = (e.at, e.cycle);
        let Some((here, w)) = self.take_entry(&mut e.at, &mut e.cycle) else {
            e.knocked = false;
            self.put_end(slot, end, e);
            return;
        };
        let alive = gadget.filter(|&g| self.is_reachable(g));
        let (code, left, at) = if end == 1 {
            let Some((code, left, at)) = self.run_control(slot, alive, &mut e, here, w) else {
                return self.put_end(slot, end, e);
            };
            (code, left, at)
        } else {
            let mut pieces = vec![(here, w)];
            while pieces.last().unwrap().1[3] & 1 << 4 != 0 {
                let Some(next) = self.take_entry(&mut e.at, &mut e.cycle) else {
                    self.complain("a job ends in the middle");
                    break;
                };
                pieces.push(next);
            }
            match self.run_block(alive, end, &mut e, &pieces) {
                Some(result) => result,
                None => {
                    // Nothing to say yet. Stay on this entry.
                    (e.at, e.cycle) = (start, start_cycle);
                    e.knocked = false;
                    self.put_end(slot, end, e);
                    return;
                }
            }
        };
        let timed = matches!(e.kind, 1 | 5);
        e.due = e.due.max(self.time.saturating_sub(self.pace)) + e.every;
        e.halted = code != OK && code != SHORT && !timed;
        if e.halted {
            (e.at, e.cycle) = (start, start_cycle);
        }
        self.put_end(slot, end, e);
        if at != 0 {
            self.post_transfer(slot, end, at, code, left);
        }
    }

    fn put_end(&mut self, slot: usize, end: usize, e: End) {
        if let Some(s) = &mut self.slots[slot] {
            s.ends[end] = e;
        }
    }

    /// Is the device still plugged in, all the way up to the PC?
    fn is_reachable(&self, gadget: usize) -> bool {
        if self.ports.iter().any(|p| p.gadget == Some(gadget) && p.bits & 2 != 0) {
            return true;
        }
        self.gadgets.iter().enumerate().any(|(i, hub)| match &hub.kind {
            Kind::Hub { sockets, enabled, .. } => {
                let here = sockets.iter().zip(enabled).any(|(s, e)| *s == Some(gadget) && *e);
                here && self.is_reachable(i)
            }
            _ => false,
        })
    }

    /// One request on the control endpoint. `None`: it gets no answer.
    fn run_control(
        &mut self,
        slot: usize,
        gadget: Option<usize>,
        e: &mut End,
        here: u64,
        first: [u32; 4],
    ) -> Option<(u32, u32, u64)> {
        if first[3] >> 10 & 63 != 2 || first[3] & 1 << 6 == 0 || first[2] & 0x1_ffff != 8 {
            self.complain("a request does not start with its setup");
            return Some((TRB_ERROR, 0, here));
        }
        let mut setup = [0; 8];
        setup[..4].copy_from_slice(&first[0].to_le_bytes());
        setup[4..].copy_from_slice(&first[1].to_le_bytes());
        let length = u16::from_le_bytes([setup[6], setup[7]]) as usize;
        let incoming = setup[0] & 0x80 != 0;
        let mut data = None;
        if length > 0 {
            data = self.take_entry(&mut e.at, &mut e.cycle);
        }
        let status = self.take_entry(&mut e.at, &mut e.cycle);
        let Some((status_at, status)) = status else {
            self.complain("a request without an end");
            return Some((TRB_ERROR, 0, here));
        };
        let want = match (length > 0, incoming) {
            (false, _) => 0,
            (true, false) => 2,
            (true, true) => 3,
        };
        let status_in = status[3] >> 16 & 1 != 0;
        let data_good = data.is_none_or(|(_, w)| {
            w[3] >> 10 & 63 == 3
                && w[2] & 0x1_ffff == length as u32
                && (w[3] >> 16 & 1 != 0) == incoming
        });
        if first[3] >> 16 & 3 != want
            || status[3] >> 10 & 63 != 4
            || status_in == (incoming && length > 0)
            || !data_good
        {
            self.complain("a request whose parts do not fit together");
        }
        let Some(gadget) = gadget else {
            return Some((TRANSACTION_ERROR, length as u32, here));
        };
        let packet = match (self.gadgets[gadget].speed, self.gadgets[gadget].device[7]) {
            (4.., _) => 512,
            (_, packet) => packet as u32,
        };
        // Before the device has told us, 8 bytes is all we may ask for.
        if e.packet != packet && length > 8 {
            self.complain(format!("control packets of {}, not {packet}", e.packet));
        }
        let address = data.map(|(_, w)| w[0] as u64 | (w[1] as u64) << 32);
        let sent = match address {
            Some(address) if !incoming => self.bytes(address, length),
            _ => Vec::new(),
        };
        self.gadgets[gadget].asked.push(setup);
        if self.gadgets[gadget].deaf_to.contains(&setup[1]) {
            return None;
        }
        match self.answer(gadget, setup, &sent) {
            Say::Data(mut bytes) => {
                bytes.truncate(length);
                if let (Some(address), true) = (address, incoming) {
                    self.put_bytes(address, &bytes);
                    if bytes.len() < length {
                        let left = (length - bytes.len()) as u32;
                        self.post_transfer(slot, 1, data.unwrap().0, SHORT, left);
                    }
                }
                Some((OK, 0, status_at))
            }
            Say::Wait => None,
            Say::Stall => Some((STALL, length as u32, data.map_or(status_at, |d| d.0))),
            Say::Vanish => Some((TRANSACTION_ERROR, length as u32, here)),
        }
    }

    fn answer(&mut self, gadget: usize, setup: [u8; 8], sent: &[u8]) -> Say {
        let [to, what, value, value_high, index, _, _, _] = setup;
        if self.gadgets[gadget].stall_on.contains(&what) {
            return Say::Stall;
        }
        // A hub's sockets need the devices in them.
        let mut reset = None;
        let usb3 = self.gadgets[gadget].speed >= 4;
        let speeds: Vec<u8> = self.gadgets.iter().map(|g| g.speed).collect();
        if let Kind::Hub { sockets, changed, enabled } = &mut self.gadgets[gadget].kind {
            let socket = index as usize;
            match (to, what, value) {
                (0xa0, 6, _) if value_high == if usb3 { 0x2a } else { 0x29 } => {
                    let ports = sockets.len() as u8 - 1;
                    let mut text = vec![9, 0x29, ports, 0, 0, 1, 0, 0, 0];
                    if usb3 {
                        (text[0], text[1]) = (12, 0x2a);
                        text.extend([0; 3]);
                    }
                    return Say::Data(text);
                }
                (0x20, 12, _) if usb3 => {}
                (0xa3, 0, _) if socket < sockets.len() => {
                    let power = if usb3 { 1 << 9 } else { 1 << 8 };
                    let mut state = power | (enabled[socket] as u32) << 1;
                    if let Some(inside) = sockets[socket] {
                        state |= 1;
                        state |= match speeds[inside] {
                            2 => 1 << 9,
                            3 => 1 << 10,
                            _ => 0,
                        };
                    }
                    state |= (changed[socket] as u32) << 16;
                    if sockets[socket].is_some() && usb3 {
                        state &= !(7 << 10); // these mean something else here
                    }
                    return Say::Data(state.to_le_bytes().to_vec());
                }
                (0x23, 3, 4 | 28) if socket < sockets.len() && (value == 4 || usb3) => {
                    enabled[socket] = sockets[socket].is_some();
                    reset = sockets[socket];
                    changed[socket] |= if value == 28 { 3 << 4 } else { 1 << 4 };
                }
                (0x23, 1, _) if socket < sockets.len() => {
                    let names = if usb3 {
                        [16, 0, 0, 19, 20, 29, 25, 26]
                    } else {
                        [16, 17, 18, 19, 20, 0, 0, 0]
                    };
                    let Some(bit) = names.iter().position(|&name| name == value) else {
                        return Say::Stall;
                    };
                    changed[socket] &= !(1 << bit);
                }
                (0x23, 3, 8) | (0x20, 1, _) => {}
                _ => return self.gadgets[gadget].answer(setup, sent),
            }
            if let Some(inside) = reset {
                self.gadgets[inside].reset();
            }
            return Say::Data(Vec::new());
        }
        self.gadgets[gadget].answer(setup, sent)
    }

    /// One block of data. `None`: the device has nothing to say now.
    fn run_block(
        &mut self,
        gadget: Option<usize>,
        end: usize,
        e: &mut End,
        pieces: &[(u64, [u32; 4])],
    ) -> Option<(u32, u32, u64)> {
        let timed = matches!(e.kind, 1 | 5);
        let first = pieces[0];
        for (i, (_, w)) in pieces.iter().enumerate() {
            let kind = w[3] >> 10 & 63;
            let tells = w[3] & 1 << 5 != 0;
            let last = i + 1 == pieces.len();
            if kind != if timed { 5 } else { 1 } || (!timed && tells != last) {
                self.complain("a strange entry in a data queue");
            }
        }
        let Some(gadget) = gadget else {
            return Some((TRANSACTION_ERROR, 0, first.0));
        };
        let len = |w: &[u32; 4]| (w[2] & 0x1_ffff) as usize;
        let whole: usize = pieces.iter().map(|(_, w)| len(w)).sum();
        let incoming = end % 2 == 1;
        let number = (end / 2) as u8;
        if !timed && self.gadgets[gadget].toggles[end] != e.toggle {
            self.complain(format!("endpoint {end}: packet numbers are out of step"));
        }
        let last = pieces.last().unwrap();
        let tell = if last.1[3] & 1 << 5 != 0 { last.0 } else { 0 };
        if !incoming {
            self.sound_packets += timed as u32;
            if timed && whole > e.packet as usize * (e.burst as usize + 1) {
                self.complain("too much sound in one packet");
            }
            let mut bytes = Vec::new();
            for (_, w) in pieces {
                bytes.extend(self.bytes(w[0] as u64 | (w[1] as u64) << 32, len(w)));
            }
            return match self.gadgets[gadget].take(number, &bytes) {
                Say::Data(_) => {
                    self.flip(gadget, end, e, whole);
                    Some((OK, 0, tell))
                }
                Say::Wait => None,
                Say::Stall => Some((STALL, whole as u32, first.0)),
                Say::Vanish => Some((TRANSACTION_ERROR, whole as u32, first.0)),
            };
        }

        let mut bytes = match self.gadgets[gadget].send(number) {
            Say::Data(bytes) => bytes,
            Say::Wait => return None,
            Say::Stall => return Some((STALL, len(&first.1) as u32, first.0)),
            Say::Vanish => return Some((TRANSACTION_ERROR, len(&first.1) as u32, first.0)),
        };
        self.flip(gadget, end, e, bytes.len());
        if bytes.len() > whole {
            return Some((3, 0, first.0)); // "babble": it sent more than it may
        }
        if let Kind::Stick(_) = self.gadgets[gadget].kind
            && let Some(chaos) = &mut self.chaos
            && chaos.random.below(10_000) < chaos.values
            && !bytes.is_empty()
        {
            chaos.changed += 1;
            let i = chaos.random.below(bytes.len() as u32) as usize;
            bytes[i] = chaos.random.next() as u8;
        }
        let mut done = 0;
        for (i, (at, w)) in pieces.iter().enumerate() {
            let part = len(w).min(bytes.len() - done);
            self.put_bytes(w[0] as u64 | (w[1] as u64) << 32, &bytes[done..done + part]);
            done += part;
            if part < len(w) {
                let left = (len(w) - part) as u32;
                if self.repeat_short && i + 1 < pieces.len() {
                    let slot = self.slot_of(gadget);
                    self.post_transfer(slot, end, *at, SHORT, left);
                    return Some((OK, 0, last.0));
                }
                return Some((SHORT, left, *at));
            }
        }
        Some((OK, 0, tell))
    }

    /// Both sides count packets with one bit.
    fn flip(&mut self, gadget: usize, end: usize, e: &mut End, bytes: usize) {
        let packets = bytes.div_ceil(e.packet.max(1) as usize).max(1);
        e.toggle ^= (packets % 2) as u8;
        self.gadgets[gadget].toggles[end] = e.toggle;
    }

    /// A device has something new to say, so waiting endpoints look again.
    pub fn knock_all(&mut self) {
        for slot in self.slots.iter_mut().flatten() {
            for end in &mut slot.ends[2..] {
                end.knocked = end.on;
            }
        }
    }

    fn register(&mut self, offset: u32) -> u32 {
        match offset {
            0x00 => 0x0110_0000 | OPERATIONAL,
            0x04 => (PORTS as u32) << 24 | 1 << 8 | SLOTS as u32,
            0x08 => SPARE << 27,
            0x10 => (LEGACY / 4) << 16 | 1 << 2 | 1,
            0x14 => DOORBELLS,
            0x18 => RUNTIME,
            0x40 => self.command,
            0x44 => self.halted as u32 | (self.broken as u32) << 2,
            0x48 => 1,
            LEGACY => self.legacy | 4 << 8,
            0x810 => 3 << 24 | 2,
            0x818 => (PORTS as u32 - 4) << 8 | FIRST_USB3 as u32,
            0x440.. if offset < 0x440 + 16 * PORTS as u32 && offset.is_multiple_of(16) => {
                self.ports[(offset as usize - 0x440) / 16 + 1].bits
            }
            _ => 0,
        }
    }

    fn set_register(&mut self, offset: u32, value: u32) {
        let low = |old: u64| old & !0xffff_ffff | value as u64;
        let high = |old: u64| old & 0xffff_ffff | (value as u64) << 32;
        match offset {
            0x40 => {
                let value = value | self.never_stops as u32;
                if value & 2 != 0 && !self.never_resets {
                    if !self.halted {
                        self.complain("reset while running");
                    }
                    self.resets += 1;
                    self.broken = false;
                    self.slots = (0..=SLOTS).map(|_| None).collect();
                    for port in &mut self.ports {
                        port.bits &= !(2 | 1 << 4);
                    }
                }
                self.command = if self.never_resets { value } else { value & !2 };
                self.halted = value & 1 == 0;
                if value & 1 != 0 {
                    for port in 1..=PORTS {
                        if let Some(gadget) = self.ports[port].gadget
                            && self.gadgets[gadget].speed >= 4
                        {
                            self.ports[port].bits |= 2;
                        }
                    }
                }
            }
            0x58 => self.ring.0 = low(self.ring.0) & !63,
            0x5c => self.ring = (high(self.ring.0), 1),
            0x70 => self.contexts = low(self.contexts),
            0x74 => self.contexts = high(self.contexts),
            0x78 => self.config = value,
            // Only the two bits that say whose it is can be changed.
            LEGACY => self.legacy = value & 1 << 24 | 1,
            0x1028 => self.table_len = value,
            0x1030 => self.table = low(self.table),
            0x1034 => {
                self.table = high(self.table);
                let base = self.long(self.table);
                self.event = (base, 0, 1);
            }
            0x1038 => self.event_read = low(self.event_read),
            0x103c => self.event_read = high(self.event_read),
            0x440.. if offset < 0x440 + 16 * PORTS as u32 && offset.is_multiple_of(16) => {
                let port = (offset as usize - 0x440) / 16 + 1;
                let p = &mut self.ports[port];
                p.bits &= !(value & 0xfe_0000);
                if value & 2 != 0 {
                    p.bits &= !2;
                    self.complain("a port was switched off");
                }
                if value & (1 << 4 | 1 << 31) != 0 {
                    let p = &mut self.ports[port];
                    p.bits = p.bits & !2 | 1 << 4;
                    p.reset_done = self.time + 10_000;
                }
                if value & 1 << 9 == 0 {
                    self.complain("a port lost its power");
                }
            }
            0x1800.. if offset < 0x1800 + 4 * (SLOTS as u32 + 1) => {
                let slot = (offset as usize - 0x1800) / 4;
                let end = value as usize & 31;
                if slot == 0 {
                    self.ring_knocked = true;
                } else if let Some(s) = &mut self.slots[slot]
                    && s.ends[end].on
                {
                    s.ends[end].knocked = true;
                    if !s.ends[end].halted {
                        s.ends[end].running = true;
                    }
                } else {
                    self.complain(format!("knocked on slot {slot}, endpoint {end}"));
                }
            }
            _ => {}
        }
    }

    /// Now and then, the driver gets to see something else than the truth.
    fn twist(&mut self, value: u32, register: bool) -> u32 {
        if let Some(chaos) = &mut self.chaos
            && chaos.random.below(10_000) < if register { chaos.registers } else { chaos.values }
        {
            chaos.changed += 1;
            return chaos.random.nasty(value);
        }
        value
    }

    fn check(&mut self, offset: u32, len: u32) -> Result<(), BusError> {
        self.calls += 1;
        if !offset.is_multiple_of(4) || offset >= len {
            self.outside += 1;
            return Err(BusError::OutOfRange);
        }
        if self.plugged_in { Ok(()) } else { Err(BusError::Gone) }
    }
}

impl Bus for Sim {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let w = &mut *self.0.borrow_mut();
        w.check(offset, if window == 0 { WINDOW_LEN } else { 0 })?;
        let value = w.register(offset);
        Ok(w.twist(value, true))
    }
    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        let w = &mut *self.0.borrow_mut();
        w.check(offset, if window == 0 { WINDOW_LEN } else { 0 })?;
        w.set_register(offset, value);
        Ok(())
    }
    fn memory_size(&self) -> u32 {
        self.0.borrow().memory.len() as u32
    }
    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        let w = &mut *self.0.borrow_mut();
        let len = w.memory.len() as u32;
        w.check(offset & !3, len)?;
        Ok(BASE + offset as u64)
    }
    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        let w = &mut *self.0.borrow_mut();
        let len = w.memory.len() as u32;
        w.check(offset, len)?;
        let value = w.word(BASE + offset as u64);
        Ok(w.twist(value, false))
    }
    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        let w = &mut *self.0.borrow_mut();
        let len = w.memory.len() as u32;
        w.check(offset, len)?;
        w.put_word(BASE + offset as u64, value);
        Ok(())
    }
    fn barrier(&mut self) {}
    fn now_us(&mut self) -> u64 {
        let w = &mut *self.0.borrow_mut();
        w.tick();
        w.time
    }
}

impl Gadget {
    pub fn new(speed: u8, class: u8, configuration: Vec<u8>, kind: Kind) -> Gadget {
        let packet = [0, 64, 8, 64, 9][speed.min(4) as usize];
        let device =
            vec![18, 1, 0, 2, class, 0, 0, packet, 0x34, 0x12, 0x78, 0x56, 0, 1, 0, 0, 3, 1];
        Gadget {
            speed,
            device,
            configuration,
            layouts: Vec::new(),
            serial: "SERIAL-1",
            kind,
            chosen: 0,
            deaf_to: Vec::new(),
            stall_on: Vec::new(),
            asked: Vec::new(),
            toggles: [0; 32],
        }
    }

    fn unplug(&mut self) {
        self.reset();
        if let Kind::Hub { enabled, .. } = &mut self.kind {
            enabled.fill(false);
        }
    }

    fn reset(&mut self) {
        self.chosen = 0;
        self.toggles = [0; 32];
        let usb3 = self.speed >= 4;
        match &mut self.kind {
            Kind::Hub { enabled, changed, sockets } => {
                for (i, socket) in sockets.iter().enumerate() {
                    enabled[i] = usb3 && socket.is_some();
                    changed[i] = socket.is_some() as u8;
                }
            }
            Kind::Stick(disk) => disk.reset(),
            Kind::Speaker { setting, .. } => *setting = 0,
            _ => {}
        }
    }

    /// A key or a movement, as a report on this endpoint.
    pub fn report(&mut self, end: u8, bytes: &[u8]) {
        if let Kind::Input { waiting, .. } = &mut self.kind {
            waiting.push_back((end, bytes.to_vec()));
        }
    }

    pub fn disk(&mut self) -> &mut Disk {
        match &mut self.kind {
            Kind::Stick(disk) => disk,
            _ => panic!("not a stick"),
        }
    }

    /// Requests that every device, or this kind of device, knows.
    fn answer(&mut self, setup: [u8; 8], sent: &[u8]) -> Say {
        let [to, what, value, kind, index, high, _, _] = setup;
        match (to, what, kind) {
            (0x80, 6, 1) => Say::Data(self.device.clone()),
            (0x80, 6, 2) => Say::Data(self.configuration.clone()),
            (0x80, 6, 3) => {
                let mut text = vec![2 + self.serial.len() as u8 * 2, 3];
                text.extend(self.serial.bytes().flat_map(|letter| [letter, 0]));
                Say::Data(text)
            }
            (0x81, 6, 0x22) => match self.layouts.iter().find(|(i, _)| *i == index) {
                Some((_, layout)) => Say::Data(layout.clone()),
                None => Say::Stall,
            },
            (0x00, 9, _) => {
                self.chosen = value;
                self.toggles = [0; 32];
                Say::Data(Vec::new())
            }
            (0x02, 1, 0) => {
                let end = (index & 15) as usize * 2 + (index >> 7) as usize;
                self.toggles[end] = 0;
                if let Kind::Stick(disk) = &mut self.kind {
                    disk.stalled[(index >> 7) as usize] = false;
                }
                Say::Data(Vec::new())
            }
            (0x21, _, _) | (0x22, _, _) | (0xa1, _, _) | (0x01, 11, _) => match &mut self.kind {
                Kind::Input { lights, .. } if what == 9 => {
                    lights.push(sent.to_vec());
                    Say::Data(Vec::new())
                }
                Kind::Input { .. } if what == 0x0a || what == 0x0b => Say::Data(Vec::new()),
                Kind::Stick(disk) if what == 0xff => {
                    disk.reset();
                    disk.resets += 1;
                    Say::Data(Vec::new())
                }
                Kind::Speaker { setting, rate, muted, fixed, .. } => match (to, what, kind) {
                    (0x01, 11, _) => {
                        *setting = value;
                        Say::Data(Vec::new())
                    }
                    // The clock, entity 9, or the volume control, entity 5.
                    (0x21, 1, 1) if high == 9 => {
                        *rate = u32::from_le_bytes(sent.try_into().unwrap());
                        Say::Data(Vec::new())
                    }
                    (0xa1, 1, 1) if high == 9 => Say::Data(rate.to_le_bytes().to_vec()),
                    (0xa1, 2, 2) if high == 5 => {
                        Say::Data(vec![1, 0, 0x00, 0xc4, 0x00, 0x06, 0x80, 0])
                    }
                    (0xa1, 0x82, 2) if high == 5 => Say::Data(vec![0x00, 0xc4]),
                    (0xa1, 0x83, 2) if high == 5 => Say::Data(vec![0x00, 0x06]),
                    (0x21, 1, 1) if high == 5 => {
                        muted[value as usize] = sent[0] != 0;
                        Say::Data(Vec::new())
                    }
                    (0x21, 1, 2) if high == 5 && !*fixed => Say::Data(Vec::new()),
                    (0x22, 1, 1) => {
                        *rate = u32::from_le_bytes([sent[0], sent[1], sent[2], 0]);
                        Say::Data(Vec::new())
                    }
                    _ => Say::Stall,
                },
                _ => Say::Stall,
            },
            _ => Say::Stall,
        }
    }

    /// The device sends something.
    fn send(&mut self, end: u8) -> Say {
        if self.chosen == 0 {
            return Say::Vanish;
        }
        match &mut self.kind {
            Kind::Hub { changed, .. } => {
                let bits: u32 =
                    changed.iter().enumerate().map(|(i, c)| ((*c != 0) as u32) << i).sum();
                let len = changed.len().div_ceil(8);
                if bits == 0 { Say::Wait } else { Say::Data(bits.to_le_bytes()[..len].to_vec()) }
            }
            Kind::Input { waiting, .. } => {
                match waiting.iter().position(|(number, _)| *number == end) {
                    Some(i) => Say::Data(waiting.remove(i).unwrap().1),
                    None => Say::Wait,
                }
            }
            Kind::Stick(disk) => disk.send(),
            Kind::Speaker { feedback, .. } => Say::Data(feedback.clone()),
            Kind::Plain => Say::Stall,
        }
    }

    /// The device is given something.
    fn take(&mut self, _end: u8, bytes: &[u8]) -> Say {
        match &mut self.kind {
            Kind::Stick(disk) if self.chosen != 0 => disk.take(bytes),
            Kind::Speaker { setting, heard, .. } if *setting != 0 => {
                heard.extend(bytes);
                Say::Data(Vec::new())
            }
            _ => Say::Vanish,
        }
    }
}

impl Disk {
    pub fn new(blocks: usize, block_len: usize) -> Disk {
        let mut random = Random(99);
        Disk {
            bytes: (0..blocks * block_len).map(|_| random.next() as u8).collect(),
            block_len,
            flaw: Flaw::None,
            flaw_left: 0,
            error: 0,
            card: true,
            unclear: 0,
            sense: 0,
            tag: 0,
            sending: VecDeque::new(),
            taking: None,
            refusing: false,
            stalled: [false; 2],
            status: Vec::new(),
            said_changed: false,
            commands: Vec::new(),
            resets: 0,
        }
    }

    fn reset(&mut self) {
        self.sending.clear();
        self.taking = None;
        self.refusing = false;
        self.status.clear();
    }

    /// Swaps the card for another one. The stick mentions that once.
    pub fn change_card(&mut self, bytes: Vec<u8>) {
        self.bytes = bytes;
        self.said_changed = true;
    }

    fn send(&mut self) -> Say {
        if self.stalled[1] {
            return Say::Stall;
        }
        match self.sending.pop_front() {
            // An empty entry stands for "stop here".
            Some(bytes) if bytes.is_empty() => {
                self.stalled[1] = true;
                Say::Stall
            }
            Some(bytes) => Say::Data(bytes),
            None => Say::Wait,
        }
    }

    fn take(&mut self, bytes: &[u8]) -> Say {
        if let Some((at, len)) = self.taking.take() {
            assert_eq!(bytes.len(), len);
            self.bytes[at..at + len].copy_from_slice(bytes);
            let status = std::mem::take(&mut self.status);
            self.sending.push_back(status);
            return Say::Data(Vec::new());
        }
        if std::mem::take(&mut self.refusing) {
            return Say::Stall;
        }
        if bytes.len() != 31 || bytes[..4] != *b"USBC" {
            return Say::Stall;
        }
        let flaw = if self.flaw_left > 0 { self.flaw } else { Flaw::None };
        self.flaw_left = self.flaw_left.saturating_sub(1);
        if flaw == Flaw::Vanishes {
            return Say::Vanish;
        }
        self.tag = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let asked = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let incoming = bytes[12] & 0x80 != 0;
        let c = &bytes[15..31];
        self.commands.push(c[0]);
        let big = |at: usize| u32::from_be_bytes(c[at..at + 4].try_into().unwrap()) as usize;

        let flaw = if c[0] == 3 && self.unclear == 1 { Flaw::Silent } else { flaw };
        let mut failed = false;
        let mut data = Vec::new();
        let moves = matches!(c[0], 0x28 | 0x2a);
        let end = big(2) + u16::from_be_bytes([c[7], c[8]]) as usize;
        let too_far = moves && end * self.block_len > self.bytes.len();
        // Both the command and its wrapper say how much data there is.
        let unclear = moves && u16::from_be_bytes([c[7], c[8]]) as usize * self.block_len != asked;
        if c[0] != 0x12 && c[0] != 3 && (self.said_changed || !self.card) {
            self.sense = if self.said_changed { 6 } else { 2 };
            self.said_changed = false;
            failed = true;
        } else if moves && self.error != 0 {
            self.sense = self.error;
            failed = true;
        } else if too_far || unclear {
            self.sense = 5;
            failed = true;
        } else {
            match c[0] {
                0x12 => data = [&[0, 0x80, 4, 2, 31, 0, 0, 0][..], &[b' '; 28]].concat(),
                0x00 | 0x35 => {}
                0x03 => {
                    data = vec![0x70, 0, self.sense, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    if std::mem::take(&mut self.unclear) == 2 {
                        data = vec![5; 18];
                    }
                    self.sense = 0; // it says so only once
                }
                0x25 => {
                    let last = (self.bytes.len() / self.block_len) as u32 - 1;
                    data = [last.to_be_bytes(), (self.block_len as u32).to_be_bytes()].concat();
                }
                0x28 | 0x2a => {
                    let at = big(2) * self.block_len;
                    let len = u16::from_be_bytes([c[7], c[8]]) as usize * self.block_len;
                    if c[0] == 0x28 {
                        data = self.bytes[at..at + len].to_vec();
                    } else {
                        self.taking = Some((at, len));
                    }
                }
                _ => {
                    self.sense = 5;
                    failed = true;
                }
            }
        }
        data.truncate(asked);
        if flaw == Flaw::HidesShortData && incoming {
            data.truncate(asked / 2);
        }
        let mut missing = if self.taking.is_some() { 0 } else { asked - data.len() } as u32;
        if flaw == Flaw::HidesShortData {
            missing = 0;
        }
        if flaw == Flaw::TakesHalf && self.taking.is_some() {
            missing = asked as u32 / 2;
        }
        if flaw == Flaw::RefusesDataQuietly {
            self.taking = None;
        }
        let mut tag = self.tag;
        let mut mark = *b"USBS";
        match flaw {
            Flaw::WrongTag => tag ^= 1,
            Flaw::WrongMark => mark[3] = b'?',
            Flaw::ImpossibleResidue => missing = asked as u32 + 1,
            _ => {}
        }
        let code = if flaw == Flaw::PhaseError { 2 } else { failed as u8 };
        let mut status = mark.to_vec();
        status.extend(tag.to_le_bytes());
        status.extend(missing.to_le_bytes());
        status.push(code);

        if flaw == Flaw::Silent {
            self.taking = None;
            return Say::Data(Vec::new());
        }
        if self.taking.is_some() {
            self.status = status;
            return Say::Data(Vec::new());
        }
        if incoming && asked > 0 {
            // A command that fails has no data, which stops the endpoint.
            self.sending.push_back(data);
        }
        self.refusing = asked > 0 && !incoming;
        if flaw == Flaw::StallsStatusOnce {
            self.sending.push_back(Vec::new());
        }
        if flaw != Flaw::ForgetsStatus {
            self.sending.push_back(status);
        }
        Say::Data(Vec::new())
    }
}

// --- Descriptors of ordinary devices.

pub fn configuration(parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let len = (body.len() + 9) as u16;
    let mut all = vec![9, 2, len as u8, (len >> 8) as u8, 1, 1, 0, 0x80, 50];
    all.extend(body);
    all
}

pub const fn interface(number: u8, setting: u8, class: u8, sub: u8, protocol: u8) -> [u8; 9] {
    [9, 4, number, setting, 1, class, sub, protocol, 0]
}

pub const fn endpoint(address: u8, kind: u8, packet: u16, interval: u8) -> [u8; 7] {
    [7, 5, address, kind, packet as u8, (packet >> 8) as u8, interval]
}

fn input(speed: u8, simple: u8, packet: u16, layout: &[u8]) -> Gadget {
    let configuration = configuration(&[
        &interface(0, 0, 3, (simple != 0) as u8, simple),
        &[9, 0x21, 0x11, 1, 0, 1, 0x22, layout.len() as u8, (layout.len() >> 8) as u8],
        &endpoint(0x81, 3, packet, 8),
        &[6, 0x30, 0, 0, 0, 0][..if speed >= 4 { 6 } else { 0 }],
    ]);
    let kind = Kind::Input { waiting: VecDeque::new(), lights: Vec::new() };
    let mut gadget = Gadget::new(speed, 0, configuration, kind);
    gadget.layouts.push((0, layout.to_vec()));
    gadget
}

pub fn keyboard(speed: u8) -> Gadget {
    input(speed, 1, 8, &crate::hid::SIMPLE_KEYBOARD)
}

pub fn mouse(speed: u8) -> Gadget {
    input(speed, 2, 4, &crate::hid::SIMPLE_MOUSE)
}

pub fn hub(speed: u8, sockets: usize) -> Gadget {
    let configuration = configuration(&[
        &interface(0, 0, 9, 0, 0),
        &endpoint(0x81, 3, 2, 12),
        &[6, 0x30, 0, 0, 2, 0][..if speed >= 4 { 6 } else { 0 }],
    ]);
    let kind = Kind::Hub {
        sockets: vec![None; sockets + 1],
        changed: vec![0; sockets + 1],
        enabled: vec![false; sockets + 1],
    };
    Gadget::new(speed, 9, configuration, kind)
}

pub fn stick(speed: u8, disk: Disk) -> Gadget {
    let packet = [0, 64, 0, 512, 1024][speed.min(4) as usize];
    let more = &[6, 0x30, 15, 0, 0, 0][..if speed >= 4 { 6 } else { 0 }];
    let configuration = configuration(&[
        &interface(0, 0, 8, 6, 0x50),
        &endpoint(0x81, 2, packet, 0),
        more,
        &endpoint(0x02, 2, packet, 0),
        more,
    ]);
    Gadget::new(speed, 0, configuration, Kind::Stick(Box::new(disk)))
}

/// A release 1 device: 48,000 Hz, two channels of 16 bits, at full speed.
pub fn old_speaker() -> Gadget {
    let configuration = configuration(&[
        &interface(0, 0, 1, 1, 0),
        &[9, 0x24, 1, 0, 1, 0, 0, 1, 1],
        &[12, 0x24, 2, 1, 1, 1, 0, 2, 3, 0, 0, 0],
        &[10, 0x24, 6, 5, 1, 1, 1, 2, 2, 0],
        &[9, 0x24, 3, 3, 1, 3, 0, 5, 0],
        &interface(1, 0, 1, 2, 0),
        &interface(1, 1, 1, 2, 0),
        &[7, 0x24, 1, 1, 1, 1, 0],
        &[14, 0x24, 2, 1, 2, 2, 16, 2, 0x44, 0xac, 0, 0x80, 0xbb, 0],
        &[9, 5, 1, 9, 196, 0, 1, 0, 0],
        &[7, 0x25, 1, 1, 0, 0, 0],
    ]);
    speaker(1, configuration, Vec::new())
}

/// A release 2 device: 24 bits in 4 bytes, at high speed, with its own clock.
pub fn new_speaker() -> Gadget {
    let configuration = configuration(&[
        &[8, 11, 0, 2, 1, 0, 0x20, 0],
        &interface(0, 0, 1, 1, 0x20),
        &[9, 0x24, 1, 0, 2, 8, 64, 0, 0],
        &[8, 0x24, 0x0a, 9, 1, 7, 0, 0],
        &[8, 0x24, 0x0b, 8, 1, 9, 3, 0],
        &[17, 0x24, 2, 1, 1, 1, 0, 8, 2, 3, 0, 0, 0, 0, 0, 0, 0],
        &[18, 0x24, 6, 5, 1, 3, 0, 0, 0, 12, 0, 0, 0, 12, 0, 0, 0, 0],
        &[12, 0x24, 3, 3, 2, 3, 0, 5, 8, 0, 0, 0],
        &interface(1, 0, 1, 2, 0x20),
        &interface(1, 1, 1, 2, 0x20),
        &[16, 0x24, 1, 1, 0, 1, 1, 0, 0, 0, 2, 3, 0, 0, 0, 0],
        &[6, 0x24, 2, 1, 4, 24],
        &endpoint(0x01, 5, 64, 1),
        &[8, 0x25, 1, 0, 0, 0, 0, 0],
        &endpoint(0x81, 0x11, 4, 4),
    ]);
    speaker(3, configuration, vec![0, 0, 6, 0])
}

fn speaker(speed: u8, configuration: Vec<u8>, feedback: Vec<u8>) -> Gadget {
    let (heard, muted) = (Vec::new(), vec![true; 3]);
    let kind = Kind::Speaker { setting: 0, heard, feedback, rate: 44_100, muted, fixed: false };
    Gadget::new(speed, 0, configuration, kind)
}
