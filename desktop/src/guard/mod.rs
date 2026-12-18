//! The firewall as the desktop uses it. The decisions are made by the crate `chos-firewall`,
//! which is not changed or helped along here. This file holds it, gives it the owner's rules,
//! and puts what it says in words.
//!
//! There is no network card yet, so no real packet ever gets here. Two things can be tried:
//!
//! - [`check`] asks "would this be allowed?". A second firewall with the same rules answers,
//!   so nothing is asked, counted or written down.
//! - [`practise`] hands a made-up packet to the firewall itself, as if a program had just
//!   connected. The question, the log and the counts then work as they will with a network.
//!
//! [`loosens`] says which changes let more through. Those are never made because a command
//! asked for them: the owner is asked first, see `command.rs`.

pub mod address;
pub mod command;
pub mod packet;

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Handle, Issuer, Rights};
use chos_firewall::{
    Access, Action, Address, Answer, Direction, Facts, Firewall, Network, Outgoing, Packet, Place,
    Program, Protocol, QUESTIONS, Question, RULES, Reason, Remote, Rule, Verdict, read,
};
use chos_shell::text::{Text, same_word};

use crate::apps::{App, COUNT, ME};
use crate::dates;
use crate::guard::packet::{BITS_V4, BITS_V6, EXAMPLE_V4, EXAMPLE_V6, MOST};
use crate::state::State;
use crate::words;
use crate::words::Words;

/// Two firewalls. They are kept after everything that the tests compare byte for byte,
/// because they have unused bytes in between. [`Memory::digest`] stands in for them.
#[repr(C)]
pub struct Walls {
    real: Firewall,
    /// For trying things out. It gets the rules of the real one when those have changed.
    trial: Firewall,
}

#[repr(C)]
pub struct Memory {
    /// The clock of the firewall, in milliseconds since the start. It never goes back.
    now: u64,
    /// The clock of the one for trying, which jumps so far that it forgets the last try.
    trial_now: u64,
    /// When the next rule ends, or zero.
    next_end: u64,
    /// A sum of all rules, questions, lines of the log and counts.
    digest: u64,
    /// 1 if the owner has switched the firewall off.
    off: u32,
    /// Raised by every change, and what it was when `trial` got the rules.
    version: u32,
    trial_version: u32,
    /// How many connections were made up, so that each has a port of its own.
    tries: u32,
    /// A change that the Terminal wants, until the owner says yes or no.
    pub asked: Change,
}

/// A rule in plain numbers, as the window and the Terminal put it together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Draft {
    /// 1 lets through, 0 blocks.
    pub allow: u32,
    /// 1 for what programs here start, 0 for what others start.
    pub out: u32,
    /// From [`number_of`], or 0 for every program.
    pub program: u32,
    /// As in [`Protocol`].
    pub protocol: u32,
    /// The first and the last one. 0 to 65535 means all.
    pub ports: [u32; 2],
    /// As in [`Place`].
    pub place: u32,
    /// One of [`BOTH`], [`ONLY_PUBLIC`] and [`ONLY_PRIVATE`].
    pub networks: u32,
    /// The addresses, if `place` is a range: the two halves of each.
    pub first: [u64; 2],
    pub last: [u64; 2],
    /// How long it lasts, or 0 for ever.
    pub lasts_ms: u64,
}

pub const BOTH: u32 = 0;
pub const ONLY_PUBLIC: u32 = 1;
pub const ONLY_PRIVATE: u32 = 2;

impl Draft {
    /// Blocks everything that goes out.
    pub const PLAIN: Draft = Draft {
        allow: 0,
        out: 1,
        program: 0,
        protocol: 0,
        ports: ALL_PORTS,
        place: 0,
        networks: BOTH,
        first: [0; 2],
        last: [0; 2],
        lasts_ms: 0,
    };

    pub fn set_range(&mut self, range: [Address; 2]) {
        self.place = Place::Range as u32;
        self.first = [range[0].high, range[0].low];
        self.last = [range[1].high, range[1].low];
    }

    fn range(&self) -> [Address; 2] {
        let address = |half: [u64; 2]| Address { high: half[0], low: half[1] };
        [address(self.first), address(self.last)]
    }

    /// A rule that is there already. `now` is the firewall's clock.
    fn of(rule: &Rule, now: u64) -> Draft {
        let mut draft = Draft {
            allow: rule.action as u32,
            out: rule.direction as u32,
            program: rule.program.0,
            protocol: rule.protocol as u32,
            ports: [rule.first_port as u32, rule.last_port as u32],
            place: rule.remote.place as u32,
            networks: match (rule.on_public, rule.on_private) {
                (true, false) => ONLY_PUBLIC,
                (false, true) => ONLY_PRIVATE,
                _ => BOTH,
            },
            lasts_ms: if rule.ends == 0 { 0 } else { rule.ends.saturating_sub(now).max(1) },
            ..Draft::PLAIN
        };
        if draft.place == Place::Range as u32 {
            draft.set_range([rule.remote.first, rule.remote.last]);
        }
        draft
    }

    fn rule(&self) -> Rule {
        let action = if self.allow != 0 { Action::Allow } else { Action::Block };
        let mut rule = Rule::new(action, direction(self.out));
        rule.program = Program(self.program);
        rule.protocol = protocol(self.protocol);
        rule.first_port = self.ports[0] as u16;
        rule.last_port = self.ports[1] as u16;
        rule.on_public = self.networks != ONLY_PRIVATE;
        rule.on_private = self.networks != ONLY_PUBLIC;
        rule.remote = match self.place {
            0 => Remote::ANYWHERE,
            1 => Remote::LOCAL_NETWORK,
            _ => {
                let [first, last] = self.range();
                Remote::range(first, last)
            }
        };
        rule
    }
}

pub const ALL_PORTS: [u32; 2] = [0, u16::MAX as u32];

/// One connection to try.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Attempt {
    pub out: u32,
    pub program: u32,
    /// As in [`Protocol`], but not 0.
    pub protocol: u32,
    /// The port on the side that is asked. Not used for a ping.
    pub port: u32,
    /// The other computer.
    pub other: [u64; 2],
}

impl Attempt {
    pub fn address(&self) -> Address {
        Address { high: self.other[0], low: self.other[1] }
    }

    pub fn protocol(&self) -> Protocol {
        protocol(self.protocol)
    }
}

/// What came of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Outcome {
    /// One of [`NO`], [`YES`] and [`ASKS`].
    pub answer: u32,
    /// As in [`Reason`], or [`SWITCHED_OFF`].
    pub reason: u32,
}

pub const NO: u32 = 0;
pub const YES: u32 = 1;
pub const ASKS: u32 = 2;
const SWITCHED_OFF: u32 = Reason::ALL.len() as u32;

/// Something to change. All zero bytes means nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Change {
    /// One of the numbers below.
    pub what: u32,
    /// For the network and for what goes out: the new value. For rules: the number of the
    /// one that goes.
    pub number: u32,
    /// The new rule.
    pub draft: Draft,
}

pub const NOTHING: u32 = 0;
/// 1 switches the firewall on, 0 off.
pub const POWER: u32 = 1;
/// 1 for a private network, 0 for a public one.
pub const NETWORK: u32 = 2;
/// 1 lets every program connect, 0 asks the first time.
pub const OUTGOING: u32 = 3;
pub const ADD: u32 = 4;
pub const REMOVE: u32 = 5;
/// The new rule comes in place of the old one.
pub const REPLACE: u32 = 6;

impl Change {
    pub const fn new(what: u32, number: u32) -> Change {
        Change { what, number, draft: Draft::PLAIN }
    }

    pub const fn add(draft: Draft) -> Change {
        Change { what: ADD, number: 0, draft }
    }
}

// ---- Programs ----

/// The firewall knows programs by number. The lowest ones are for parts of chos.
const FIRST_PROGRAM: u32 = 100;

pub const fn number_of(app: App) -> u32 {
    FIRST_PROGRAM + app as u32
}

/// The program with the rules. The firewall never gives it any network.
const MANAGER: Program = Program(number_of(App::Security));

pub fn program_name(number: u32) -> Words {
    let app = number.wrapping_sub(FIRST_PROGRAM);
    if app < COUNT {
        App::ALL[app as usize].name()
    } else if number == 0 {
        words!("Every program")
    } else if number == Program::SYSTEM.0 {
        words!("chos itself")
    } else {
        words!("A program that is not here any more")
    }
}

/// The programs that rules can be about, one after the other. `None` after the last.
pub fn program_at(place: u32) -> Option<App> {
    let (mut left, mut i) = (place, 0);
    while i < COUNT {
        let app = App::ALL[i as usize];
        if app.is_built() && !app.same(App::Security) {
            if left == 0 {
                return Some(app);
            }
            left -= 1;
        }
        i += 1;
    }
    None
}

pub fn program_count() -> u32 {
    let mut count = 0;
    while program_at(count).is_some() {
        count += 1;
    }
    count
}

/// The place of a program in that list, or 0.
pub fn place_of(number: u32) -> u32 {
    let mut place = 0;
    while let Some(app) = program_at(place) {
        if number_of(app) == number {
            return place;
        }
        place += 1;
    }
    0
}

/// The program with this name. `task-manager` works too, because a space needs quotes.
pub fn program_called(name: &[u8]) -> Option<App> {
    let mut place = 0;
    while let Some(app) = program_at(place) {
        let mut short = Text::<64>::new();
        let full = app.name();
        let mut i = 0;
        while i < full.bytes().len() {
            let byte = full.bytes()[i];
            short.push(if byte == b' ' { b'-' } else { byte });
            i += 1;
        }
        if same_word(full.bytes(), name) || same_word(short.bytes(), name) {
            return Some(app);
        }
        place += 1;
    }
    None
}

// ---- The firewall ----

const ISSUER: Issuer = Issuer { machine: 0, boot: 1 };
const OBJECT: u64 = 1;
const HANDLE: Handle = Handle { index: 1, generation: 1 };

/// What lets the Security program change the rules. Nothing else in chos has it.
fn capability() -> Capability {
    Capability {
        issuer: ISSUER,
        object: OBJECT,
        start: 0,
        length: 1,
        generation: 1,
        rights: Rights::READ.or(Rights::WRITE),
    }
}

impl Walls {
    /// Gets one ready. `secret` only matters against a flood of packets.
    fn start(wall: &mut Firewall) {
        // There is nothing random on this desktop yet. That has to come before a network does:
        // whoever knows this number can fill the table of connections more easily.
        const SECRET: [u64; 2] = [0x6368_6f73_0000_0001, 0x6669_7265_0000_0002];
        wall.start(ISSUER, OBJECT, MANAGER, SECRET);
        let _ = wall.add_address(EXAMPLE_V4, BITS_V4);
        let _ = wall.add_address(EXAMPLE_V6, BITS_V6);
    }
}

/// Called once, when chos starts.
pub fn start(state: &mut State) {
    Walls::start(&mut state.walls.real);
    Walls::start(&mut state.walls.trial);
    settle(state);
}

pub fn is_on(state: &State) -> bool {
    state.guard.off == 0
}

pub fn is_private(state: &State) -> bool {
    matches!(state.walls.real.network(), Network::Private)
}

/// True if programs may connect without asking.
pub fn is_open(state: &State) -> bool {
    matches!(state.walls.real.outgoing(), Outgoing::Allow)
}

/// True if there is a rule that ends by itself.
pub fn has_timed(state: &State) -> bool {
    state.guard.next_end != 0
}

pub fn rule_count(state: &State) -> u32 {
    state.walls.real.rules().len() as u32
}

/// The rule at a place in the list, and its number.
pub fn rule_at(state: &State, place: u32) -> Option<(u32, Draft)> {
    let rules = state.walls.real.rules();
    if place as usize >= rules.len() {
        return None;
    }
    let rule = &rules[place as usize];
    Some((rule.id, Draft::of(rule, state.guard.now)))
}

pub fn rule_with(state: &State, number: u32) -> Option<Draft> {
    let mut place = 0;
    while let Some((id, draft)) = rule_at(state, place) {
        if id == number {
            return Some(draft);
        }
        place += 1;
    }
    None
}

/// The program that has waited longest for an answer. Those up to the number `after` do not
/// count. The numbers only ever go up.
pub fn question(state: &State, after: u32) -> Option<Question> {
    let (mut first, mut at) = (None, 0);
    while at < QUESTIONS {
        if let Some(question) = state.walls.real.question(state.guard.now, at)
            && question.id > after
            && !matches!(first, Some(Question { id, .. }) if id < question.id)
        {
            first = Some(*question);
        }
        at += 1;
    }
    first
}

/// The question with this number, while it still waits.
pub fn question_with(state: &State, id: u32) -> Option<Question> {
    if id == 0 {
        return None;
    }
    question(state, id - 1).filter(|question| question.id == id)
}

/// How many seconds are left to answer.
pub fn seconds_left(state: &State, question: &Question) -> u64 {
    let end = question.asked + chos_firewall::ASK_MS;
    end.saturating_sub(state.guard.now).div_ceil(1000)
}

/// How many packets were let through, held and blocked since the start.
pub fn counts(state: &State) -> [u64; 3] {
    let mut counts = [0; 3];
    let mut i = 0;
    while i < EVERY.len() {
        let reason = EVERY[i];
        let kind = match reason {
            Reason::Connection | Reason::Rule | Reason::Default | Reason::Needed => YES,
            Reason::Asking => ASKS,
            _ => NO,
        };
        let wall = &state.walls.real;
        counts[kind as usize] +=
            wall.count(Direction::Incoming, reason) + wall.count(Direction::Outgoing, reason);
        i += 1;
    }
    counts
}

/// One line of the log, and the minute in which it happened.
pub fn log_line(state: &State, out: bool, back: u32) -> Option<(chos_firewall::Line, u32)> {
    let way = if out { Direction::Outgoing } else { Direction::Incoming };
    let line = *state.walls.real.log_line(way, back as usize)?;
    let ago = (state.guard.now.saturating_sub(line.time) / 60_000) as u32;
    Some((line, state.minutes.saturating_sub(ago)))
}

// ---- Changing it ----

/// True if the owner may change the firewall: only administrators may. Commands ask for the
/// account that runs them instead.
pub fn may_change(state: &State) -> bool {
    state.apps.files.accounts.is_admin(ME.user)
}

/// True if more can get through after this change than before.
pub fn loosens(state: &State, change: &Change) -> bool {
    match change.what {
        POWER => change.number == 0,
        OUTGOING => change.number != 0,
        NETWORK => change.number != 0 || public_opens(state),
        ADD => change.draft.allow != 0,
        REMOVE => matches!(rule_with(state, change.number), Some(rule) if rule.allow == 0),
        REPLACE => true,
        _ => false,
    }
}

/// True if a public network lets something through that a private one does not: there can be a
/// rule that allows it only there, or one that blocks it only at home.
fn public_opens(state: &State) -> bool {
    let mut place = 0;
    while let Some((_, rule)) = rule_at(state, place) {
        let only = if rule.allow != 0 { ONLY_PUBLIC } else { ONLY_PRIVATE };
        if rule.networks == only {
            return true;
        }
        place += 1;
    }
    false
}

/// Makes a change, or says why not.
pub fn apply(state: &mut State, change: &Change) -> Result<(), Status> {
    let now = state.guard.now;
    let capability = capability();
    let access = Access { caller: MANAGER, handle: HANDLE, capability: &capability };
    let wall = &mut state.walls.real;
    let (rule, lasts) = (change.draft.rule(), change.draft.lasts_ms);
    match change.what {
        POWER => state.guard.off = (change.number == 0) as u32,
        NETWORK => {
            let network = if change.number != 0 { Network::Private } else { Network::Public };
            wall.set_network(&access, network)?;
        }
        OUTGOING => {
            let outgoing = if change.number != 0 { Outgoing::Allow } else { Outgoing::Ask };
            wall.set_outgoing(&access, outgoing)?;
        }
        ADD => {
            wall.add_rule(now, &access, &rule, lasts)?;
        }
        REMOVE => wall.remove_rule(&access, change.number)?,
        REPLACE => {
            // The new one first, so that there is never a moment without either.
            wall.add_rule(now, &access, &rule, lasts)?;
            wall.remove_rule(&access, change.number)?;
        }
        _ => return Err(Status::BadArgument),
    }
    settle(state);
    Ok(())
}

/// Answers the question of a program, for everything that it sends.
pub fn answer(state: &mut State, question: u32, allow: bool, lasts_ms: u64) -> Result<(), Status> {
    let capability = capability();
    let access = Access { caller: MANAGER, handle: HANDLE, capability: &capability };
    let action = if allow { Action::Allow } else { Action::Block };
    state.walls.real.answer(state.guard.now, &access, question, action, lasts_ms)?;
    settle(state);
    Ok(())
}

/// Time went by.
pub fn tick(state: &mut State) {
    if state.ms as u64 > state.guard.now {
        state.guard.now = state.ms as u64;
    }
    if state.guard.next_end != 0 && state.guard.now >= state.guard.next_end {
        // The firewall drops what is over whenever it is told the time. No question has the
        // number zero, so this does nothing else.
        let _ = answer(state, 0, false, 0);
        settle(state);
    }
}

/// Called after anything changed in the firewall.
fn settle(state: &mut State) {
    let wall = &state.walls.real;
    let mut sum = Sum(0);
    let mut next_end = 0;
    let rules = wall.rules();
    let mut i = 0;
    while i < rules.len() {
        let rule = &rules[i];
        if rule.ends != 0 && (next_end == 0 || rule.ends < next_end) {
            next_end = rule.ends;
        }
        let draft = Draft::of(rule, 0);
        sum.add(rule.id as u64);
        sum.add((draft.allow | draft.out << 1 | draft.networks << 2 | draft.place << 4) as u64);
        sum.add((draft.program as u64) << 32 | draft.protocol as u64);
        sum.add((draft.ports[0] as u64) << 32 | draft.ports[1] as u64);
        sum.add(draft.first[0] ^ draft.last[0].rotate_left(7));
        sum.add(draft.first[1] ^ draft.last[1].rotate_left(7));
        sum.add(rule.ends);
        i += 1;
    }
    sum.add(wall.network() as u64 | (wall.outgoing() as u64) << 1);
    let mut at = 0;
    while at < QUESTIONS {
        if let Some(question) = wall.question(state.guard.now, at) {
            sum.add((question.id as u64) << 32 | question.program.0 as u64);
            sum.add(question.asked ^ question.remote.address.low.rotate_left(32));
        }
        at += 1;
    }
    let mut way = 0;
    while way < 2 {
        let direction = direction(way);
        let mut back = 0;
        while let Some(line) = wall.log_line(direction, back) {
            sum.add(line.time ^ (line.times as u64) << 32);
            sum.add((line.program.0 as u64) << 32 | line.reason as u64);
            sum.add(line.from.address.low ^ line.to.address.low.rotate_left(16));
            back += 1;
        }
        let mut i = 0;
        while i < EVERY.len() {
            sum.add(wall.count(direction, EVERY[i]));
            i += 1;
        }
        way += 1;
    }
    state.guard.digest = sum.0;
    state.guard.next_end = next_end;
    state.guard.version = state.guard.version.wrapping_add(1);
    state.changed = 1;
}

/// Stands for all that is in the firewall, see [`Walls`].
pub fn digest(state: &State) -> u64 {
    state.guard.digest
}

/// Adds numbers up so that no other order of them gives the same.
struct Sum(u64);

impl Sum {
    fn add(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

// ---- Trying it ----

/// What the firewall would say to this connection now. Changes nothing.
pub fn check(state: &mut State, attempt: &Attempt) -> Outcome {
    if !is_on(state) {
        return Outcome { answer: YES, reason: SWITCHED_OFF };
    }
    copy_rules(state);
    // Further than any question or connection lasts, so every try is the first one.
    state.guard.trial_now += 3_600_000;
    try_on(&mut state.walls.trial, state.guard.trial_now, attempt, port(state.guard.tries))
}

/// Hands a made-up packet to the firewall, as if this program had just connected.
pub fn practise(state: &mut State, attempt: &Attempt) -> Outcome {
    if !is_on(state) {
        return Outcome { answer: YES, reason: SWITCHED_OFF };
    }
    state.guard.tries = state.guard.tries.wrapping_add(1);
    let port = port(state.guard.tries);
    let outcome = try_on(&mut state.walls.real, state.guard.now, attempt, port);
    settle(state);
    outcome
}

/// The port that a program gets for the side that asks.
fn port(number: u32) -> u32 {
    49_152 + number % 16_384
}

fn try_on(wall: &mut Firewall, now: u64, attempt: &Attempt, port: u32) -> Outcome {
    let mut bytes = [0; MOST];
    let length = packet::write(attempt, port, &mut bytes) as u32;
    let way = direction(attempt.out);
    let packet = Packet { start: 0, length, program: Program(attempt.program), direction: way };
    let mut facts = Facts::UNREAD;
    read(&bytes, &packet, &mut facts);
    let Verdict { answer, reason, .. } = wall.decide(now, &packet, &facts);
    let answer = match answer {
        Answer::Allow => YES,
        Answer::Ask => ASKS,
        Answer::Block => NO,
    };
    Outcome { answer, reason: reason as u32 }
}

/// Gives the firewall for trying the same rules and settings, if they have changed.
fn copy_rules(state: &mut State) {
    if state.guard.trial_version == state.guard.version {
        return;
    }
    state.guard.trial_version = state.guard.version;
    let capability = capability();
    let access = Access { caller: MANAGER, handle: HANDLE, capability: &capability };
    let now = state.guard.trial_now;
    let Walls { real, trial } = &mut state.walls;
    while !trial.rules().is_empty() {
        let id = trial.rules()[trial.rules().len() - 1].id;
        if trial.remove_rule(&access, id).is_err() {
            break;
        }
    }
    let _ = trial.set_network(&access, real.network());
    let _ = trial.set_outgoing(&access, real.outgoing());
    // The ones that allow come first. The last places only take rules that block.
    let mut allow = 1;
    loop {
        let mut i = 0;
        while i < real.rules().len() {
            let rule = real.rules()[i];
            if rule.action as u32 == allow {
                // Without an end, because its clock is another one.
                let _ = trial.add_rule(now, &access, &rule, 0);
            }
            i += 1;
        }
        if allow == 0 {
            return;
        }
        allow = 0;
    }
}

fn direction(out: u32) -> Direction {
    if out != 0 { Direction::Outgoing } else { Direction::Incoming }
}

fn protocol(number: u32) -> Protocol {
    match number {
        1 => Protocol::Tcp,
        2 => Protocol::Udp,
        3 => Protocol::Icmp,
        _ => Protocol::Any,
    }
}

// ---- In words ----

/// Every reason once more, because code for the GPU cannot use a constant that is a slice.
const EVERY: [Reason; Reason::ALL.len()] = {
    let mut all = [Reason::ALL[0]; Reason::ALL.len()];
    let mut i = 0;
    while i < all.len() {
        all[i] = Reason::ALL[i];
        i += 1;
    }
    all
};

/// What each means.
const REASONS: [Words; Reason::ALL.len()] = {
    let mut all = [Words::new(""); Reason::ALL.len()];
    let mut i = 0;
    while i < all.len() {
        all[i] = Words::new(Reason::ALL[i].words());
        i += 1;
    }
    all
};

pub fn why(reason: u32) -> Words {
    if (reason as usize) < REASONS.len() {
        REASONS[reason as usize]
    } else {
        words!("The firewall is switched off")
    }
}

pub const fn protocol_name(number: u32) -> Words {
    match number {
        1 => words!("TCP"),
        2 => words!("UDP"),
        3 => words!("Ping"),
        _ => words!("Any kind"),
    }
}

/// Why a change was refused.
pub fn trouble(status: Status) -> Words {
    match status {
        Status::NoSpace => words!("There is no room for another rule. Remove one first."),
        Status::TimedOut => words!("That question was open for too long. The answer was no."),
        Status::NotAllowed => words!("The Security program cannot have rules about itself."),
        _ => words!("That makes no sense to the firewall."),
    }
}

pub type Sentence = Text<160>;

/// The whole rule as one sentence.
pub fn say_rule(draft: &Draft, out: &mut Sentence) {
    let (allow, all) = (draft.allow != 0, draft.program == 0);
    if draft.out != 0 {
        if all {
            out.add(if allow { b"Every program" } else { b"No program" });
        } else {
            out.add(program_name(draft.program).bytes());
        }
        // "No program may" already says no.
        out.add(if allow || all { b" may connect ".as_slice() } else { b" may not connect " });
        match draft.place {
            0 => out.add(b"anywhere"),
            1 => out.add(b"to computers on this network"),
            _ => {
                out.add(b"to ");
                say_place(draft, out);
            }
        }
    } else {
        match draft.place {
            0 => out.add(if allow { b"Anyone" } else { b"Nobody" }),
            1 => out.add(b"Computers on this network"),
            _ => say_place(draft, out),
        }
        let nobody = draft.place == 0 && !allow;
        let may =
            if allow || nobody { b" may connect to ".as_slice() } else { b" may not connect to " };
        out.add(may);
        if all {
            out.add(b"this PC");
        } else {
            out.add(program_name(draft.program).bytes());
        }
    }
    if draft.protocol != 0 {
        out.add(b", ");
        out.add(protocol_name(draft.protocol).bytes());
        if draft.ports != ALL_PORTS {
            out.add(if draft.ports[0] == draft.ports[1] {
                b" port ".as_slice()
            } else {
                b" ports "
            });
            address::say_ports(draft.ports, out);
        }
    }
    match draft.networks {
        ONLY_PUBLIC => out.add(b", on public networks"),
        ONLY_PRIVATE => out.add(b", on private networks"),
        _ => {}
    }
    if draft.lasts_ms != 0 {
        out.add(b", for ");
        say_time(draft.lasts_ms, out);
    }
}

fn say_place(draft: &Draft, out: &mut Sentence) {
    let [first, last] = draft.range();
    address::say_range(first, last, out);
}

/// Such as `59 minutes`, rounded up.
pub fn say_time<const N: usize>(ms: u64, out: &mut Text<N>) {
    let minutes = ms.div_ceil(60_000);
    let (number, hours) =
        if minutes > 120 { (minutes.div_ceil(60), true) } else { (minutes, false) };
    out.number(number);
    out.add(if hours {
        b" hours".as_slice()
    } else if number == 1 {
        b" minute"
    } else {
        b" minutes"
    });
}

/// What a change does, for the question whether the owner wants it.
pub fn say_change(state: &State, change: &Change, out: &mut Sentence) {
    match change.what {
        POWER if change.number == 0 => out.add(b"Switch the firewall off"),
        POWER => out.add(b"Switch the firewall on"),
        NETWORK if change.number != 0 => out.add(b"Treat this network as private"),
        NETWORK => out.add(b"Treat this network as public"),
        OUTGOING if change.number != 0 => out.add(b"Let every program connect"),
        OUTGOING => out.add(b"Ask before a program connects"),
        REMOVE => {
            out.add(b"Remove: ");
            if let Some(draft) = rule_with(state, change.number) {
                say_rule(&draft, out);
            }
        }
        _ => say_rule(&change.draft, out),
    }
}

/// One line of the log: who, where, and why it was stopped.
pub fn say_line(line: &chos_firewall::Line, out_way: bool, out: &mut Sentence) {
    if out_way {
        out.add(program_name(line.program.0).bytes());
        out.add(b" to ");
        address::say(line.to.address, out);
    } else {
        address::say(line.from.address, out);
        out.add(b" to ");
        // The firewall does not know whom a stranger wanted to reach.
        out.add(if line.program.0 == 0 {
            b"this PC".as_slice()
        } else {
            program_name(line.program.0).bytes()
        });
    }
    if line.protocol as u32 != 0 {
        out.add(b", ");
        out.add(protocol_name(line.protocol as u32).bytes());
    }
    if line.to.port > 0 && line.to.port <= u16::MAX as u32 {
        out.add(b" port ");
        out.number(line.to.port as u64);
    }
    if line.times > 1 {
        out.add(b", ");
        out.number(line.times as u64);
        out.add(b" times");
    }
}

/// When something happened, such as `14:05`.
pub fn say_when(state: &State, minutes: u32, out: &mut Text<16>) {
    if state.minutes == 0 {
        out.add(b"-");
    } else {
        dates::time(minutes, state.habits.half_days != 0, out);
    }
}

/// What must always be true, for the tests.
pub fn check_all(state: &State) -> Result<(), &'static str> {
    let me = &state.guard;
    if state.walls.real.rules().len() > RULES || me.off > 1 || me.asked.what > REPLACE {
        return Err("the firewall is in a state that does not exist");
    }
    // A rule can end while the owner is still thinking about it.
    let by_rules = me.asked.what == REMOVE || me.asked.what == NETWORK;
    if me.asked.what != NOTHING && !by_rules && !loosens(state, &me.asked) {
        return Err("the owner is asked about a harmless change");
    }
    Ok(())
}
