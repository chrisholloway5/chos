//! Everything the firewall remembers, and the decision about each packet.

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Handle, Issuer, Rights};

use crate::address::{Address, End, Own};
use crate::connection::{Connection, NOWHERE, Table};
use crate::log::{Answer, Line, Log, Reason, Verdict};
use crate::packet::{ACK, FINE, Facts, Kind, Packet, SYN, read};
use crate::piece::Pieces;
use crate::question::{QUESTIONS, Question, Questions};
use crate::rule::{Action, Direction, Network, New, Program, Protocol, Remote, Rule};
use crate::tcp::{Fit, Tcp};

/// The most rules there can be.
pub const RULES: usize = 128;
/// The last of these are kept for rules that block, so that a long list of
/// allowed programs never makes it impossible to block one.
pub const RULES_FOR_BLOCKING: usize = 32;
/// The most addresses this computer can have. IPv6 uses several at a time.
pub const OWN: usize = 16;

/// What happens when a program connects and no rule says anything about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Outgoing {
    /// Ask the owner the first time.
    Ask = 0,
    Allow = 1,
}

/// Proof that a program may change the firewall.
#[derive(Clone, Copy)]
pub struct Access<'a> {
    /// Who is asking, according to the kernel.
    pub caller: Program,
    pub handle: Handle,
    /// The row `handle` points to in the caller's own table.
    pub capability: &'a Capability,
}

/// All zero bytes is a valid firewall that blocks everything. It is too large for
/// the stack, so make it in place and then call [`Firewall::start`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Firewall {
    /// The latest time seen, in milliseconds. Never goes back.
    now: u64,
    issuer: Issuer,
    object: u64,
    manager: Program,
    network: Network,
    outgoing: Outgoing,
    /// Raised when a rule or setting changes, so that every open connection is
    /// judged again.
    version: u32,
    last_rule: u32,
    rule_count: u32,
    own_count: u32,
    /// When the next rule ends, or zero.
    next_end: u64,
    own: [Own; OWN],
    rules: [Rule; RULES],
    questions: Questions,
    log: Log,
    pieces: Pieces,
    table: Table,
}

/// Starting up, and what the kernel tells the firewall. No program may reach
/// these.
impl Firewall {
    /// Call this once, on memory that is all zero bytes.
    ///
    /// `object` is what capabilities for this firewall refer to. `manager` is the
    /// program with the firewall's settings. It can change things that affect
    /// every program, so it never gets any network itself. `secret` must be random
    /// and different at every start. Without a manager, nothing gets through.
    pub fn start(&mut self, issuer: Issuer, object: u64, manager: Program, secret: [u64; 2]) {
        self.issuer = issuer;
        self.object = object;
        self.manager = manager;
        self.table.secret = secret;
    }

    /// The computer left its network or joined another one. Forgets all addresses
    /// and connections, and treats the new network as public.
    pub fn new_network(&mut self) {
        self.own_count = 0;
        self.network = Network::Public;
        self.changed();
        self.table.clear(Program::NONE);
    }

    /// The computer got an address. Its first `bits` bits are the same for the
    /// whole local network. Call this before testing whether the address is free.
    pub fn add_address(&mut self, address: Address, bits: u32) -> Result<(), Status> {
        // With fewer than 8, half the internet would count as local.
        if !address.is_one_computer() || bits < 8 || bits > address.size() {
            return Err(Status::BadArgument);
        }
        self.remove_address(address);
        if self.own_count as usize == OWN {
            return Err(Status::NoSpace);
        }
        self.own[self.own_count as usize] = Own { address, bits };
        self.own_count += 1;
        self.changed();
        Ok(())
    }

    pub fn remove_address(&mut self, address: Address) {
        for i in 0..self.own_count as usize {
            if self.own[i].address == address {
                self.own_count -= 1;
                self.own[i] = self.own[self.own_count as usize];
                self.changed();
                return;
            }
        }
    }

    /// A program has stopped, so another one may now get its ports. Do not give
    /// away a port of a program that still runs: until its old connections are
    /// forgotten, the new one could not reach the same computers from it.
    pub fn program_ended(&mut self, program: Program) {
        if program != Program::NONE {
            self.table.clear(program);
            self.pieces.clear(program);
        }
    }
}

/// What programs can ask for through the kernel. Every change needs [`Access`].
impl Firewall {
    /// Checks a capability. Before showing a program anything from the functions
    /// below that only look, check it for `Rights::READ`.
    pub fn check(&self, access: &Access, wanted: Rights) -> Result<(), Status> {
        access.capability.check_current(access.handle, self.issuer)?;
        if access.capability.object != self.object || access.caller == Program::NONE {
            return Err(Status::NotAllowed);
        }
        // The firewall counts as an object of one byte, the one at 0.
        match access.capability.check_access(0, 1, wanted) {
            Ok(0) => Ok(()),
            Ok(_) => Err(Status::OutOfRange),
            Err(status) => Err(status),
        }
    }

    /// `about` is the program a change is about, or `NONE` for all of them. Then
    /// it is about the caller too, so only the manager may, which has no network.
    fn may_change(&self, access: &Access, about: Program) -> Result<(), Status> {
        self.check(access, Rights::WRITE)?;
        let own = about == access.caller;
        if own || (about == Program::NONE && access.caller != self.manager) {
            return Err(Status::NotAllowed);
        }
        Ok(())
    }

    /// Adds a rule and returns its id. It ends after `lasts_ms` milliseconds, or
    /// never if that is zero. `id` and `ends` in `rule` are ignored.
    pub fn add_rule(
        &mut self,
        now: u64,
        access: &Access,
        rule: &Rule,
        lasts_ms: u64,
    ) -> Result<u32, Status> {
        self.may_change(access, rule.program)?;
        if !rule.makes_sense() {
            return Err(Status::BadArgument);
        }
        self.set_time(now);
        let room = match rule.action {
            Action::Block => RULES,
            Action::Allow => RULES - RULES_FOR_BLOCKING,
        };
        let at = self.rule_count as usize;
        if at >= room || self.last_rule == u32::MAX {
            return Err(Status::NoSpace);
        }
        self.last_rule += 1;
        self.rules[at] = *rule;
        self.rules[at].id = self.last_rule;
        self.rules[at].ends = if lasts_ms == 0 { 0 } else { self.now.saturating_add(lasts_ms) };
        self.rule_count += 1;
        self.rules_changed();
        Ok(self.last_rule)
    }

    pub fn remove_rule(&mut self, access: &Access, id: u32) -> Result<(), Status> {
        self.check(access, Rights::WRITE)?;
        for at in 0..self.rule_count as usize {
            if self.rules[at].id == id {
                self.may_change(access, self.rules[at].program)?;
                self.drop_rule(at);
                self.rules_changed();
                return Ok(());
            }
        }
        Err(Status::BadArgument)
    }

    /// Answers an open question with a rule for everything that program sends out.
    /// Returns the rule's id.
    pub fn answer(
        &mut self,
        now: u64,
        access: &Access,
        question: u32,
        action: Action,
        lasts_ms: u64,
    ) -> Result<u32, Status> {
        self.check(access, Rights::WRITE)?;
        self.set_time(now);
        let at = self.questions.find(question);
        if at == QUESTIONS {
            return Err(Status::BadArgument);
        }
        let question = self.questions.get(at);
        if !question.is_open(self.now) {
            return Err(Status::TimedOut);
        }
        let mut rule = Rule::new(action, Direction::Outgoing);
        rule.program = question.program;
        let id = self.add_rule(now, access, &rule, lasts_ms)?;
        self.questions.remove(at);
        Ok(id)
    }

    pub fn set_outgoing(&mut self, access: &Access, outgoing: Outgoing) -> Result<(), Status> {
        self.may_change(access, Program::NONE)?;
        self.outgoing = outgoing;
        self.changed();
        Ok(())
    }

    pub fn set_network(&mut self, access: &Access, network: Network) -> Result<(), Status> {
        self.may_change(access, Program::NONE)?;
        self.network = network;
        self.changed();
        Ok(())
    }

    pub fn network(&self) -> Network {
        self.network
    }

    pub fn outgoing(&self) -> Outgoing {
        self.outgoing
    }

    /// All rules, in no special order.
    pub fn rules(&self) -> &[Rule] {
        &self.rules[..self.rule_count as usize]
    }

    /// The question in place `at`, from 0 to `QUESTIONS`, if one is open there.
    pub fn question(&self, now: u64, at: usize) -> Option<&Question> {
        if at >= QUESTIONS || !self.questions.get(at).is_open(now) {
            return None;
        }
        Some(self.questions.get(at))
    }

    /// A line of the log. `back` is 0 for the newest one.
    pub fn log_line(&self, direction: Direction, back: usize) -> Option<&Line> {
        self.log.line(direction, back)
    }

    /// How many packets ended this way since the start.
    pub fn count(&self, direction: Direction, reason: Reason) -> u64 {
        self.log.count(direction, reason)
    }

    /// Open connections of one program, or of all. Looks through the whole table,
    /// so do not call it for every packet.
    pub fn connections(&self, now: u64, program: Program) -> u32 {
        self.table.count(now, program)
    }
}

/// Deciding about packets.
impl Firewall {
    /// Reads and decides many packets. Returns how many verdicts were written,
    /// which is the shorter of the two lists. `bytes` must be out of reach of every
    /// program, or a packet could change after it was checked.
    pub fn check_batch(
        &mut self,
        now: u64,
        bytes: &[u8],
        packets: &[Packet],
        verdicts: &mut [Verdict],
    ) -> usize {
        let count = if packets.len() < verdicts.len() { packets.len() } else { verdicts.len() };
        let mut facts = Facts::UNREAD;
        for i in 0..count {
            read(bytes, &packets[i], &mut facts);
            verdicts[i] = self.decide(now, &packets[i], &facts);
        }
        count
    }

    /// Decides one packet that [`read`] has looked at. On a GPU, read the whole
    /// batch first with many threads, then call this for each packet in order, with
    /// one thread. One packet can take 50 microseconds there, so give each launch at
    /// most 1,000. `now` is in milliseconds.
    pub fn decide(&mut self, now: u64, packet: &Packet, facts: &Facts) -> Verdict {
        self.set_time(now);
        let mut verdict = Verdict { program: packet.program, ..Verdict::BLOCKED };
        match self.judge(packet, facts, &mut verdict) {
            Ok(reason) => {
                verdict.reason = reason;
                verdict.answer = Answer::Allow;
            }
            Err(reason) => {
                verdict.reason = reason;
                // Only our own programs can wait for an answer.
                if reason == Reason::Asking && packet.direction == Direction::Outgoing {
                    verdict.answer = Answer::Ask;
                }
            }
        }
        self.log.add(self.now, packet.direction, facts, &verdict);
        verdict
    }

    /// `Ok` allows the packet, and `Err` does not.
    fn judge(
        &mut self,
        packet: &Packet,
        facts: &Facts,
        verdict: &mut Verdict,
    ) -> Result<Reason, Reason> {
        if self.manager == Program::NONE {
            return Err(Reason::NotChecked); // Not started yet.
        }
        if facts.problem != FINE {
            return Err(facts.problem);
        }
        let ours = packet.direction == Direction::Outgoing;
        if packet.program == Program::NONE {
            if ours {
                return Err(Reason::NoProgram);
            }
        } else if packet.program == self.manager {
            return Err(Reason::Manager);
        }
        let mut group = false;
        self.check_addresses(packet, facts, ours, &mut group)?;
        match facts.kind {
            Kind::Piece => {
                let (now, way) = (self.now, packet.direction);
                verdict.program = self.pieces.next(now, way, packet.program, facts)?;
                Ok(Reason::Connection)
            }
            Kind::Neighbour => {
                if !ours {
                    verdict.program = Program::SYSTEM;
                }
                self.neighbour(packet.program, facts, ours)
            }
            Kind::Error => self.error(facts, ours, verdict),
            Kind::Tcp | Kind::Udp | Kind::Echo => {
                let reason = self.connection(facts, ours, group, verdict)?;
                if facts.piece.is_cut {
                    self.pieces.start(self.now, packet.direction, verdict.program, facts)?;
                }
                Ok(reason)
            }
        }
    }

    /// Refuses addresses that cannot be real. Sets `group` if the packet goes to a
    /// group of computers and not to one.
    fn check_addresses(
        &self,
        packet: &Packet,
        facts: &Facts,
        ours: bool,
        group: &mut bool,
    ) -> Result<(), Reason> {
        let (from, to) = (facts.from.address, facts.to.address);
        let (mut from_own, mut to_own) = (false, false);
        let mut from_group = false;
        *group = to.is_multicast() || to == Address::EVERYONE_V4;
        for i in 0..self.own_count as usize {
            let own = &self.own[i];
            from_own |= from == own.address;
            to_own |= to == own.address;
            from_group |= from == own.everyone();
            *group |= to == own.everyone();
        }
        let group = *group;
        // Nothing else makes sense for more than one computer.
        if group && !matches!(facts.kind, Kind::Udp | Kind::Neighbour | Kind::Piece) {
            return Err(Reason::WrongAddress);
        }
        if ours {
            // Before it has an address, only chos itself can ask for one.
            let asks_for_address = packet.program == Program::SYSTEM
                && ((is_dhcp(facts, 68, 67) && from == Address::NONE_V4)
                    || (facts.kind == Kind::Neighbour && from == Address::NONE));
            if !from_own && !asks_for_address {
                return Err(Reason::FakeSender);
            }
            // What is meant for this computer must not go out on the cable.
            if to_own || !(group || to.is_one_computer()) {
                return Err(Reason::WrongAddress);
            }
        } else {
            let neighbour = facts.kind == Kind::Neighbour;
            // "Is anyone using this address?", and the answer "yes, I am" when it
            // is the one this computer wanted.
            let test = neighbour && facts.message == 135 && from == Address::NONE && group;
            let taken = neighbour && facts.message == 136 && from == facts.target;
            let real = from.is_one_computer() && !from_group && (!from_own || taken);
            if !real && !test {
                return Err(Reason::FakeSender);
            }
            if !to_own && !group {
                return Err(Reason::WrongAddress);
            }
        }
        Ok(())
    }

    /// True if this address is on the same network as this computer.
    fn is_local(&self, address: Address) -> bool {
        if address.is_link_local() || address == Address::EVERYONE_V4 || stays_local(address) {
            return true;
        }
        for i in 0..self.own_count as usize {
            if self.own[i].address.shares(address, self.own[i].bits) {
                return true;
            }
        }
        false
    }

    /// The messages without which IPv6 does not work. [`read`] has checked that
    /// they come from this network.
    fn neighbour(&self, program: Program, facts: &Facts, ours: bool) -> Result<Reason, Reason> {
        if ours && program != Program::SYSTEM {
            return Err(Reason::SystemOnly);
        }
        let needed = match facts.message {
            // Asking for a router, and joining or leaving a group.
            133 | 131 | 132 | 143 => ours,
            // A router, or a question about groups, from right next to us.
            134 | 130 => !ours && facts.from.address.is_link_local(),
            // "Who has this address?" matters only if it is ours.
            135 => ours || self.is_own(facts.target),
            _ => true,
        };
        if needed { Ok(Reason::Needed) } else { Err(Reason::NotNeeded) }
    }

    fn is_own(&self, address: Address) -> bool {
        for i in 0..self.own_count as usize {
            if self.own[i].address == address {
                return true;
            }
        }
        false
    }

    /// An error message is only believed if it is about something we really sent,
    /// and only sent if it is about something we really got.
    fn error(
        &mut self,
        facts: &Facts,
        ours: bool,
        verdict: &mut Verdict,
    ) -> Result<Reason, Reason> {
        if ours && verdict.program != Program::SYSTEM {
            return Err(Reason::SystemOnly);
        }
        let (own, other) = if ours {
            (&facts.about_to, &facts.about_from)
        } else {
            (&facts.about_from, &facts.about_to)
        };
        let at = self.table.find(self.now, own, other, facts.about_protocol);
        if at == NOWHERE {
            return Err(Reason::NoConnection);
        }
        self.judge_again(at, own, other, &mut verdict.question)?;
        let c = self.table.at(at);
        // True if the packet it complains about was sent by whoever asked first.
        let asker = (c.direction == Direction::Outgoing) != ours;
        if c.protocol == Protocol::Tcp && !c.tcp.on_its_way(facts.about_sequence, asker) {
            return Err(Reason::DoesNotFit);
        }
        verdict.program = c.program;
        Ok(Reason::Connection)
    }

    /// TCP, UDP and ping.
    fn connection(
        &mut self,
        facts: &Facts,
        ours: bool,
        group: bool,
        verdict: &mut Verdict,
    ) -> Result<Reason, Reason> {
        let now = self.now;
        let protocol = facts.protocol;
        let (mut own, mut other) = (facts.from, facts.to);
        if !ours {
            (own, other) = (facts.to, facts.from);
        }
        // An address offered to a computer that has none is sent to everyone.
        let offer = !ours && own.address == Address::EVERYONE_V4 && is_dhcp(facts, 67, 68);
        if offer {
            own.address = Address::NONE_V4;
        }
        // chos itself answers pings.
        if !ours && protocol == Protocol::Icmp {
            verdict.program = Program::NONE;
        }
        let anyone = End { address: Address::NONE, port: other.port };
        let mut new = New {
            program: verdict.program,
            direction: if ours { Direction::Outgoing } else { Direction::Incoming },
            protocol,
            remote: other,
            port: facts.to.port,
        };

        let mut at = if ours && group {
            // Judged every time, because the table does not say which group it was.
            self.judge_new(&new, &mut verdict.question)?;
            self.table.find(now, &own, &anyone, protocol)
        } else {
            self.table.find(now, &own, &other, protocol)
        };
        let asked_group =
            !ours && protocol == Protocol::Udp && (offer || self.is_local(other.address));
        let mut answers_group = false;
        if at == NOWHERE && asked_group {
            at = self.table.find(now, &own, &anyone, protocol);
            answers_group = at != NOWHERE;
        }

        if at != NOWHERE {
            let version = self.version;
            let c = self.table.at(at);
            if new.program != Program::NONE && new.program != c.program {
                return Err(Reason::OtherProgram);
            }
            verdict.program = c.program;
            if ours && group {
                c.version = version; // Judged just now.
            }
            self.judge_again(at, &own, &other, &mut verdict.question)?;
            // The group was allowed, but maybe not everyone in it.
            if answers_group {
                new.program = verdict.program;
                new.direction = Direction::Outgoing;
                new.port = other.port;
                let local = self.is_local(other.address);
                if self.has_rule(&new, local, Action::Block) {
                    return Err(Reason::BlockRule);
                }
            }
            let c = self.table.at(at);
            let asker = ours == (c.direction == Direction::Outgoing);
            let fit =
                if protocol == Protocol::Tcp { c.tcp.next(facts, asker, ours) } else { Fit::Yes };
            match fit {
                Fit::Yes => {
                    c.touch(now, ours);
                    return Ok(Reason::Connection);
                }
                Fit::Last => {
                    self.table.remove(at);
                    return Ok(Reason::Connection);
                }
                Fit::No => return Err(Reason::DoesNotFit),
                Fit::New => self.table.remove(at),
            }
            // The program may only be known from the old connection.
            verdict.program = new.program;
        }

        // Only a packet that asks for a connection can start one.
        let starts = match protocol {
            Protocol::Tcp => facts.flags & (SYN | ACK) == SYN,
            Protocol::Icmp => facts.to.port == End::PING,
            _ => true,
        };
        if !starts {
            return Err(Reason::NoConnection);
        }
        if !ours && protocol == Protocol::Icmp {
            new.program = Program::SYSTEM;
            verdict.program = Program::SYSTEM;
        }
        let reason = self.judge_new(&new, &mut verdict.question)?;
        if new.program == Program::NONE {
            return Err(Reason::NobodyListening);
        }
        if group && !ours {
            // The answer comes from our own address and is judged by itself.
            return Ok(reason);
        }
        let mut connection = Connection {
            own,
            other: if group { anyone } else { other },
            protocol,
            direction: new.direction,
            program: new.program,
            version: self.version,
            answered: false,
            ends: 0,
            used: now,
            tcp: if protocol == Protocol::Tcp { Tcp::start(facts) } else { Tcp::UNUSED },
        };
        connection.touch(now, ours);
        self.table.add(now, &connection)?;
        Ok(reason)
    }

    /// Judges a connection in the table again if any rule or setting has changed
    /// since the last time.
    fn judge_again(
        &mut self,
        at: usize,
        own: &End,
        other: &End,
        question: &mut u32,
    ) -> Result<(), Reason> {
        let version = self.version;
        let c = self.table.at(at);
        if c.version == version {
            return Ok(());
        }
        let outgoing = c.direction == Direction::Outgoing;
        let again = New {
            program: c.program,
            direction: c.direction,
            protocol: c.protocol,
            remote: *other,
            port: if outgoing { other.port } else { own.port },
        };
        if let Err(reason) = self.judge_new(&again, question) {
            // Keep it while the owner thinks about it.
            if reason != Reason::Asking {
                self.table.remove(at);
            }
            return Err(reason);
        }
        self.table.at(at).version = version;
        Ok(())
    }

    /// True if a rule with this action is about this connection.
    fn has_rule(&self, new: &New, local: bool, action: Action) -> bool {
        for i in 0..self.rule_count as usize {
            let rule = &self.rules[i];
            if rule.action == action && rule.matches(new, self.network, local) {
                return true;
            }
        }
        false
    }

    /// Goes through the rules for a new connection. `Ok` allows it.
    fn judge_new(&mut self, new: &New, question: &mut u32) -> Result<Reason, Reason> {
        let local = self.is_local(new.remote.address);
        if self.has_rule(new, local, Action::Block) {
            return Err(Reason::BlockRule);
        }
        if self.has_rule(new, local, Action::Allow) {
            return Ok(Reason::Rule);
        }
        if new.direction == Direction::Incoming {
            return Err(Reason::NotRequested);
        }
        // Without this, the owner would be asked about the network itself.
        if new.program == Program::SYSTEM || self.outgoing == Outgoing::Allow {
            return Ok(Reason::Default);
        }
        Err(self.questions.ask(self.now, new, question))
    }

    /// Moves the clock and ends the rules whose time is over.
    fn set_time(&mut self, now: u64) {
        if now > self.now {
            self.now = now;
        }
        if self.next_end == 0 || self.now < self.next_end {
            return;
        }
        let mut at = 0;
        while at < self.rule_count as usize {
            if self.rules[at].ends != 0 && self.now >= self.rules[at].ends {
                self.drop_rule(at);
            } else {
                at += 1;
            }
        }
        self.rules_changed();
    }

    fn drop_rule(&mut self, at: usize) {
        self.rule_count -= 1;
        self.rules[at] = self.rules[self.rule_count as usize];
    }

    /// Makes sure that nothing is allowed because of how things were before.
    fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
        // Later pieces do not say what they belong to, so they cannot be judged
        // again. The sender has to repeat the whole message.
        self.pieces.clear(Program::NONE);
    }

    fn rules_changed(&mut self) {
        self.changed();
        self.next_end = 0;
        for i in 0..self.rule_count as usize {
            let ends = self.rules[i].ends;
            if ends != 0 && (self.next_end == 0 || ends < self.next_end) {
                self.next_end = ends;
            }
        }
    }
}

/// True for the messages with which a computer gets its IPv4 address.
fn is_dhcp(facts: &Facts, from: u32, to: u32) -> bool {
    facts.kind == Kind::Udp
        && facts.from.port == from
        && facts.to.port == to
        && facts.to.address == Address::EVERYONE_V4
}

/// True for groups that routers do not pass on to the internet.
fn stays_local(address: Address) -> bool {
    const ON_LINK: Remote = Remote::network(Address::v4(0xe000_0000), 24);
    const HOME: Remote = Remote::network(Address::v4(0xefff_0000), 16);
    (ON_LINK.first.up_to(address) && address.up_to(ON_LINK.last))
        || (HOME.first.up_to(address) && address.up_to(HOME.last))
        || (address.is_multicast() && !address.is_v4() && (address.high >> 48) & 15 == 2)
}
