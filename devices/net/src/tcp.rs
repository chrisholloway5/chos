//! One TCP connection.
//!
//! RFC 9293 is the standard. The names in capitals below are its own. Besides it:
//!
//! - RFC 6298: how long to wait before sending something again. Its advice of at least
//!   one second is from the time of slow clocks. Like Linux, we wait [`LEAST_WAIT`].
//! - RFC 5681, 6582, 6675 and 6928: how fast to send, and how to repair a loss.
//! - RFC 2018: telling which pieces arrived although an earlier one is missing.
//! - RFC 8985, section 7: noticing that the last piece of all was lost.
//! - RFC 5961: not believing a stranger who guesses the numbers roughly right.
//!
//! A connection changes only itself and its own two rings of bytes, so many threads can
//! each run their own ones. It never reads a clock: the caller says what time it is, in
//! microseconds. The size of a ring must be a power of two.

use crate::bytes::{put, take};
use crate::ranges::{Ranges, after, earlier, later};

pub(crate) const FIN: u32 = 1;
pub(crate) const SYN: u32 = 2;
pub(crate) const RST: u32 = 4;
pub(crate) const PSH: u32 = 8;
pub(crate) const ACK: u32 = 16;

/// The other side does not know the option for large windows.
pub(crate) const NO_SCALE: u32 = u32::MAX;
/// Pieces we can report in one packet.
pub(crate) const REPORTS: usize = 4;

const SECOND: u64 = 1_000_000;
/// Between a packet and its repetition: at first, at least, and at most.
const FIRST_WAIT: u32 = 1_000_000;
const LEAST_WAIT: u32 = 200_000;
const LONGEST_WAIT: u64 = 60 * SECOND;
/// The other side must answer within this time.
const SILENCE: u64 = 30 * SECOND;
/// If the last word cannot be sent by then, it never is.
const LAST_WORD: u64 = 3 * SECOND;
/// And within this time it must really have taken something that it had room for.
const STALLED: u64 = 120 * SECOND;
/// An acknowledgement may wait this long for data to travel with.
const PATIENCE: u64 = 20_000;
/// Extra time for an answer to a single packet, because others wait like that too.
const THEIR_PATIENCE: u64 = 50_000;
/// How long late packets of a closed connection are expected. As long as the firewall
/// lets them in.
const LATE: u64 = 10 * SECOND;
/// Between two answers to packets that do not fit, so that two computers that disagree
/// cannot keep each other busy.
const QUIET: u64 = SECOND / 2;
/// Nobody can make us send data in smaller portions than this.
const LEAST_DATA: u32 = 64;
/// Old acknowledgements are normal up to this many bytes back.
const OLD: u32 = 66_000;
const MOST_IN_FLIGHT: u32 = 1 << 26;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    Closed = 0,
    Listen = 1,
    SynSent = 2,
    SynReceived = 3,
    Established = 4,
    FinWait1 = 5,
    FinWait2 = 6,
    CloseWait = 7,
    Closing = 8,
    LastAck = 9,
    TimeWait = 10,
}

/// What the timer of a connection is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Timer {
    Off = 0,
    /// Send again what was not acknowledged.
    Again = 1,
    /// Ask whether the last packet got lost.
    Tail = 2,
    /// The other side had no room. Ask whether it has some now.
    Room = 3,
}

/// The TCP part of one packet. For one that arrives, `at` and `length` say where its
/// data is in the frame, and for one that leaves, where it is in the ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Segment {
    pub sequence: u32,
    pub acknowledged: u32,
    /// Zero means that there is nothing to send.
    pub flags: u32,
    pub window: u32,
    /// The most data in one packet, or zero if it does not say.
    pub most: u32,
    pub scale: u32,
    pub can_report: bool,
    pub reports: [[u32; 2]; REPORTS],
    pub report_count: u32,
    pub at: u32,
    pub length: u32,
}

impl Segment {
    pub const NOTHING: Segment = Segment {
        sequence: 0,
        acknowledged: 0,
        flags: 0,
        window: 0,
        most: 0,
        scale: NO_SCALE,
        can_report: false,
        reports: [[0; 2]; REPORTS],
        report_count: 0,
        at: 0,
        length: 0,
    };

    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// The answer to a packet for a connection that does not exist.
    pub fn refusal(&self) -> Segment {
        let end = self.length + self.has(SYN) as u32 + self.has(FIN) as u32;
        if self.has(RST) {
            Segment::NOTHING
        } else if self.has(ACK) {
            Segment { flags: RST, sequence: self.acknowledged, ..Segment::NOTHING }
        } else {
            let acknowledged = self.sequence.wrapping_add(end);
            Segment { flags: RST | ACK, acknowledged, ..Segment::NOTHING }
        }
    }
}

/// What both sides said about themselves in their first packets.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Greeting {
    /// The number of our first packet, and of theirs.
    pub ours: u32,
    pub theirs: u32,
    pub window: u32,
    pub most: u32,
    pub scale: u32,
    pub can_report: bool,
    /// The most data in one packet that our own network can carry.
    pub limit: u32,
}

/// All zero is a closed connection.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Tcp {
    state: State,
    /// The last thing to say: that this connection is over.
    say_reset: bool,
    /// The program does not read any more.
    is_deaf: bool,

    // What we send.
    first: u32,      // ISS
    unanswered: u32, // SND.UNA
    next: u32,       // SND.NXT. Goes back when much has to be sent again.
    /// The end of what was ever sent. Higher than `next` after it went back, and after
    /// a byte was sent that the other side had no room for.
    highest: u32,
    window: u32,      // SND.WND
    window_seq: u32,  // SND.WL1
    window_ack: u32,  // SND.WL2
    most_window: u32, // Max(SND.WND)
    /// The most data in one packet: what we send, and what our network can carry.
    most: u32,
    limit: u32,
    scale_out: u32,
    /// The ring starts with the byte that has the number `base`.
    base: u32,
    out_start: u32,
    out_count: u32,
    /// After the data comes the end.
    fin: bool,
    /// Where the latest small packet ended.
    small_end: u32,

    // What we receive.
    next_in: u32, // RCV.NXT
    /// They may send up to here, because we once said so. RCV.NXT + RCV.WND.
    edge: u32,
    scale_in: u32,
    can_scale: bool,
    in_start: u32,
    in_count: u32,
    /// The largest packet they sent.
    largest_in: u32,
    fin_seen: bool,
    fin_at: u32,
    /// Arrived, but something before it is missing. The bytes are already in the ring.
    early: Ranges,
    latest: u32,

    // Repairing losses, and how fast to send.
    can_report: bool,
    reported: Ranges,
    repeats: u32,
    repairing: bool,
    /// The first hole has to be filled now, whatever the limits say.
    urgent: bool,
    /// Everything before the last reported piece is lost.
    all_lost: bool,
    repair_end: u32,
    /// How far the repairing has got.
    again: u32,
    /// The end of what was ever sent when the latest hole was filled.
    mark: u32,
    in_flight: u32, // cwnd
    threshold: u32, // ssthresh
    grown: u32,
    probing: bool,
    probe_end: u32,

    // Time.
    average: u32, // SRTT
    spread: u32,  // RTTVAR
    wait: u32,    // RTO
    backoff: u32,
    timing: bool,
    timed_end: u32,
    timed_at: u64,
    timer: Timer,
    timer_at: u64,
    ack_now: bool,
    /// When to acknowledge at the latest, or zero.
    ack_at: u64,
    unacknowledged: u32,
    /// Since when we wait for any sign of life, or zero.
    asked: u64,
    /// When the other side last took something.
    moved: u64,
    sent_at: u64,
    complained: u64,
    ends: u64,
}

impl Tcp {
    pub const CLOSED: Tcp = Tcp {
        state: State::Closed,
        say_reset: false,
        is_deaf: false,
        first: 0,
        unanswered: 0,
        next: 0,
        highest: 0,
        window: 0,
        window_seq: 0,
        window_ack: 0,
        most_window: 0,
        most: 0,
        limit: 0,
        scale_out: 0,
        base: 0,
        out_start: 0,
        out_count: 0,
        fin: false,
        small_end: 0,
        next_in: 0,
        edge: 0,
        scale_in: 0,
        can_scale: false,
        in_start: 0,
        in_count: 0,
        largest_in: 0,
        fin_seen: false,
        fin_at: 0,
        early: Ranges::EMPTY,
        latest: 0,
        can_report: false,
        reported: Ranges::EMPTY,
        repeats: 0,
        repairing: false,
        urgent: false,
        all_lost: false,
        repair_end: 0,
        again: 0,
        mark: 0,
        in_flight: 0,
        threshold: 0,
        grown: 0,
        probing: false,
        probe_end: 0,
        average: 0,
        spread: 0,
        wait: FIRST_WAIT,
        backoff: 0,
        timing: false,
        timed_end: 0,
        timed_at: 0,
        timer: Timer::Off,
        timer_at: 0,
        ack_now: false,
        ack_at: 0,
        unacknowledged: 0,
        asked: 0,
        moved: 0,
        sent_at: 0,
        complained: 0,
        ends: 0,
    };

    pub fn state(&self) -> State {
        self.state
    }

    /// Waits for a visitor. `connections.rs` then calls [`Tcp::accept`].
    pub fn listen(&mut self) {
        *self = Tcp::CLOSED;
        self.state = State::Listen;
    }

    /// Starts connecting. `first` must be hard to guess, and `limit` is the most data in
    /// one packet that our own network can carry.
    pub fn connect(&mut self, now: u64, first: u32, limit: u32) {
        *self = Tcp::CLOSED;
        self.state = State::SynSent;
        self.number(first);
        self.limit = limit;
        self.asked = now.max(1);
    }

    /// A visitor has answered our answer. `took` is the time between the two, or zero if
    /// that is not known. `room` is the size of our ring.
    pub fn accept(&mut self, now: u64, hello: &Greeting, took: u64, room: u32) {
        *self = Tcp::CLOSED;
        self.number(hello.ours);
        self.unanswered = self.base;
        self.next = self.base;
        self.highest = self.base;
        self.limit = hello.limit;
        self.agree(now, hello, room);
        self.state = State::Established;
        self.learn_time(took);
    }

    fn number(&mut self, first: u32) {
        self.first = first;
        self.unanswered = first;
        self.next = first;
        self.highest = first;
        self.base = first.wrapping_add(1);
        self.repair_end = first;
        self.small_end = first;
    }

    /// Both sides have said what they can do.
    fn agree(&mut self, now: u64, hello: &Greeting, room: u32) {
        // Those who say nothing get what every computer must accept (RFC 9293, 3.7.1).
        let usual = if hello.limit > 1440 { 536 } else { 1220 };
        let wanted = if hello.most == 0 { usual } else { hello.most };
        self.most = wanted.min(hello.limit).max(LEAST_DATA);
        self.can_scale = hello.scale != NO_SCALE;
        if self.can_scale {
            self.scale_out = hello.scale.min(14);
            self.scale_in = scale_for(room);
        }
        self.can_report = hello.can_report;
        self.next_in = hello.theirs.wrapping_add(1);
        // This is what our first packet offered. It never counts in larger units.
        self.edge = self.next_in.wrapping_add(room.min(0xffff));
        self.window = hello.window;
        self.most_window = hello.window;
        self.window_seq = hello.theirs;
        self.window_ack = self.unanswered;
        // If even the greeting got lost, start carefully.
        self.in_flight = if self.backoff > 0 { self.most } else { self.first_flight() };
        self.threshold = MOST_IN_FLIGHT;
        self.backoff = 0;
        self.timing = false;
        self.timer = Timer::Off;
        self.asked = 0;
        self.moved = now;
        self.sent_at = now;
    }

    /// RFC 6928: ten packets, if they are not too large.
    fn first_flight(&self) -> u32 {
        (10 * self.most).min(14_600.max(2 * self.most))
    }

    // What programs do.

    /// True while it is not known yet whether there will be a connection.
    pub fn is_opening(&self) -> bool {
        matches!(self.state, State::Listen | State::SynSent | State::SynReceived)
    }

    /// Queues as much as fits and returns how much. `None` if nothing can be sent any
    /// more.
    pub fn write(&mut self, ring: &mut [u8], data: &[u8]) -> Option<usize> {
        if !matches!(self.state, State::Established | State::CloseWait) {
            return None;
        }
        let room = ring.len() - self.out_count as usize;
        let count = data.len().min(room);
        put(ring, self.out_start.wrapping_add(self.out_count), &data[..count]);
        self.out_count += count as u32;
        Some(count)
    }

    /// Copies what has arrived. `None` if there will not be any more.
    pub fn read(&mut self, ring: &[u8], data: &mut [u8]) -> Option<usize> {
        if self.in_count == 0 && !self.may_hear_more() {
            return None;
        }
        let count = data.len().min(self.in_count as usize);
        take(ring, self.in_start, &mut data[..count]);
        self.drop_read(count as u32);
        Some(count)
    }

    pub fn has_data(&self) -> bool {
        self.in_count > 0
    }

    /// Our next number and theirs, as the tests need them.
    #[cfg(test)]
    pub fn numbers(&self) -> (u32, u32) {
        (self.next, self.next_in)
    }

    /// How much was sent and is not acknowledged.
    #[cfg(test)]
    pub fn flying(&self) -> u32 {
        self.next.wrapping_sub(self.unanswered)
    }

    /// How much has arrived and waits for the program.
    #[cfg(test)]
    pub fn unread(&self) -> u32 {
        self.in_count
    }

    fn drop_read(&mut self, count: u32) {
        self.in_start = self.in_start.wrapping_add(count);
        self.in_count -= count;
    }

    fn may_hear_more(&self) -> bool {
        self.is_opening() || self.listens()
    }

    /// True until the other side has said that it is done.
    fn listens(&self) -> bool {
        matches!(self.state, State::Established | State::FinWait1 | State::FinWait2)
    }

    /// Sends what is queued and then says that this was all.
    pub fn close(&mut self) {
        match self.state {
            State::Listen | State::SynSent => self.state = State::Closed,
            State::SynReceived => self.abort(),
            State::Established => {
                self.state = State::FinWait1;
                self.fin = true;
            }
            State::CloseWait => {
                self.state = State::LastAck;
                self.fin = true;
            }
            _ => {}
        }
    }

    /// The program will not read any more. What still arrives is thrown away, but it is
    /// acknowledged, so that the other side can finish.
    pub fn stop_reading(&mut self) {
        self.is_deaf = true;
        self.drop_read(self.in_count);
    }

    /// Ends it at once, and tells the other side if that knows about us.
    pub fn abort(&mut self) {
        let is_known =
            !matches!(self.state, State::Closed | State::Listen | State::SynSent | State::TimeWait);
        self.say_reset |= is_known;
        self.state = State::Closed;
    }

    /// Ends it without a word, because nobody would hear it.
    pub fn vanish(&mut self) {
        self.say_reset = false;
        self.state = State::Closed;
    }

    /// True while the last message has not been sent.
    pub fn has_last_word(&self) -> bool {
        self.say_reset
    }

    // What arrives.

    /// Takes one packet of this connection. `data` is what it carries, and `ring` is for
    /// what we receive. True if it must be answered with [`Segment::refusal`].
    pub fn receive(&mut self, now: u64, seg: &Segment, data: &[u8], ring: &mut [u8]) -> bool {
        match self.state {
            State::Closed | State::Listen => return true,
            State::SynSent => return self.hear_answer(now, seg, ring.len() as u32),
            _ => {}
        }
        let length = data.len() as u32;
        let end = seg.sequence.wrapping_add(length + seg.has(SYN) as u32 + seg.has(FIN) as u32);
        if after(seg.sequence, self.edge) || after(self.next_in, end) {
            // Somebody who repeats data did not hear our acknowledgement.
            if length > 0 {
                self.ack_now = true;
            } else if !seg.has(RST) {
                self.complain(now);
            }
            return false;
        }
        if seg.has(RST) {
            if self.state == State::TimeWait {
                // RFC 1337: a connection that has ended properly stays that way.
            } else if seg.sequence == self.next_in {
                self.vanish();
            } else {
                self.complain(now);
            }
            return false;
        }
        if seg.has(SYN) {
            let answers = self.state == State::SynReceived
                && seg.has(ACK)
                && seg.acknowledged == self.highest
                && seg.sequence.wrapping_add(1) == self.next_in;
            if answers {
                // Both called at the same moment, and this is the answer to our call.
                self.state = State::Established;
                self.advance(now, seg.acknowledged);
                self.asked = 0;
                self.ack_now = true;
            } else {
                self.complain(now);
            }
            return false;
        }
        if !seg.has(ACK) {
            return false;
        }
        if self.state == State::SynReceived {
            if seg.acknowledged != self.highest {
                return true;
            }
            self.state = State::Established;
        }
        let oldest = self.unanswered.wrapping_sub(self.most_window.max(OLD));
        if after(seg.acknowledged, self.highest) || after(oldest, seg.acknowledged) {
            self.complain(now);
            return false;
        }
        self.hear_ack(now, seg, length);
        if length > 0 || seg.has(FIN) {
            self.hear_data(now, seg, data, ring);
        }
        false
    }

    /// True if this packet starts a new connection after this one has ended. RFC 9293
    /// section 3.10.7.4 allows that, because the higher number shows that it is not old.
    pub fn gives_way(&self, seg: &Segment) -> bool {
        self.state == State::TimeWait
            && seg.flags & (SYN | ACK | RST) == SYN
            && after(seg.sequence, self.next_in)
    }

    /// The answer to our first packet. RFC 9293 section 3.10.7.3.
    fn hear_answer(&mut self, now: u64, seg: &Segment, room: u32) -> bool {
        // Nothing can be acknowledged before it was sent.
        let right = seg.acknowledged == self.base && self.highest == self.base;
        if seg.has(ACK) && !right {
            return !seg.has(RST);
        }
        if seg.has(RST) {
            if seg.has(ACK) {
                self.vanish();
            }
            return false;
        }
        if !seg.has(SYN) {
            return false;
        }
        let took = if self.timing { now.saturating_sub(self.timed_at) } else { 0 };
        if seg.has(ACK) {
            self.unanswered = self.base;
            self.next = self.base;
        }
        let hello = Greeting {
            ours: self.first,
            theirs: seg.sequence,
            window: seg.window,
            most: seg.most,
            scale: seg.scale,
            can_report: seg.can_report,
            limit: self.limit,
        };
        self.agree(now, &hello, room);
        if seg.has(ACK) {
            self.state = State::Established;
            self.ack_now = true;
            self.learn_time(took);
        } else {
            // Both sides called each other at the same moment.
            self.state = State::SynReceived;
            self.next = self.first;
            self.asked = now.max(1);
        }
        false
    }

    /// Something does not fit. The true other side can tell from our answer what is
    /// wrong, and a stranger does not see it.
    fn complain(&mut self, now: u64) {
        if self.complained == 0 || now.saturating_sub(self.complained) >= QUIET {
            self.complained = now.max(1);
            self.ack_now = true;
        }
    }

    fn hear_ack(&mut self, now: u64, seg: &Segment, length: u32) {
        let number = seg.acknowledged;
        let window = seg.window << self.scale_out;
        let news = self.can_report && self.hear_reports(seg);
        let same = number == self.unanswered
            && length == 0
            && !seg.has(FIN)
            && window == self.window
            && self.next != self.unanswered;
        if self.probing && !after(self.probe_end, number) {
            // RFC 8985 section 7.4. A higher number means that the repeated packet
            // filled a hole, so something was lost. The same one again means that
            // nothing was.
            if after(number, self.probe_end) {
                self.slow_down();
                self.probing = false;
            } else if same && !news {
                self.probing = false;
            }
        }
        let is_news = after(number, self.unanswered);
        if is_news {
            self.advance(now, number);
        } else if same || news {
            self.repeats = self.repeats.saturating_add(1);
        }
        // A packet that acknowledges more was sent later, even if it only repeats data. One
        // that acknowledges less is old, and so is the room it offers.
        let is_newer = is_news
            || (number == self.unanswered
                && (after(seg.sequence, self.window_seq)
                    || (seg.sequence == self.window_seq && !after(self.window_ack, number))));
        if is_newer {
            if self.timer == Timer::Room && window > 0 && window != self.window {
                self.timer = Timer::Off;
                self.backoff = 0;
            }
            self.window = window;
            self.window_seq = seg.sequence;
            self.window_ack = number;
            self.most_window = self.most_window.max(window);
        }
        self.look_for_losses();
        if self.next != self.unanswered {
            self.asked = now.max(1);
        } else {
            (self.asked, self.moved) = (0, now);
        }
    }

    /// Notes which later pieces have arrived. True if any was new.
    fn hear_reports(&mut self, seg: &Segment) -> bool {
        let before = self.reported.bytes(self.unanswered, self.highest);
        for report in &seg.reports[..(seg.report_count as usize).min(REPORTS)] {
            let [start, end] = *report;
            // A piece right after what is acknowledged would be acknowledged too.
            let makes_sense = after(end, start)
                && after(start, self.unanswered)
                && after(start, seg.acknowledged)
                && !after(end, self.highest);
            if makes_sense {
                // If the list is full, that piece is only sent again.
                self.reported.add(start, end);
            }
        }
        self.reported.bytes(self.unanswered, self.highest) > before
    }

    /// The other side has everything up to `number`.
    fn advance(&mut self, now: u64, number: u32) {
        let flying = self.next.wrapping_sub(self.unanswered);
        let acknowledged = number.wrapping_sub(self.unanswered);
        if self.timing && !after(self.timed_end, number) {
            self.timing = false;
            self.learn_time(now.saturating_sub(self.timed_at));
        }
        self.unanswered = number;
        self.next = later(self.next, number);
        self.again = later(self.again, number);
        self.reported.forget_before(number);
        // The first packet and the last one carry numbers but no data.
        if after(number, self.base) {
            let count = number.wrapping_sub(self.base).min(self.out_count);
            self.base = self.base.wrapping_add(count);
            self.out_start = self.out_start.wrapping_add(count);
            self.out_count -= count;
        }
        self.repeats = 0;
        if !self.repairing {
            self.speed_up(flying, acknowledged);
        } else if after(self.repair_end, number) {
            // Only part of it. Without reports, that shows where the next hole is.
            self.urgent |= !self.can_report;
        } else {
            self.repairing = false;
            self.urgent = false;
            self.all_lost = false;
            // RFC 6582 section 3.2, step 3, its second way: half of what was too much.
            self.in_flight = self.threshold;
        }
        // Never leave these so far behind that they seem to lie ahead.
        self.repair_end = later(self.repair_end, number);
        self.small_end = later(self.small_end, number);
        self.backoff = 0;
        self.moved = now;
        self.set_timer(now);
        if self.fin && number == self.base.wrapping_add(self.out_count + 1) {
            match self.state {
                State::FinWait1 => self.state = State::FinWait2,
                State::Closing => self.wait_for_late_ones(now),
                State::LastAck => self.state = State::Closed,
                _ => {}
            }
        }
    }

    fn wait_for_late_ones(&mut self, now: u64) {
        self.state = State::TimeWait;
        self.ends = now + LATE;
        self.timer = Timer::Off;
    }

    /// RFC 5681 section 3.1, but only if what we may send was really used.
    fn speed_up(&mut self, flying: u32, acknowledged: u32) {
        if self.in_flight < self.threshold {
            if 2 * flying >= self.in_flight {
                // Twice as much after every round trip, as in Linux, even if one
                // acknowledgement speaks for a whole batch. That is usual on a GPU. After
                // a long wait it may speak for old packets, and then RFC 3465 says less.
                let is_old = after(self.repair_end, self.unanswered);
                let most = if is_old { self.most } else { acknowledged };
                self.in_flight += acknowledged.min(most);
            }
        } else if flying + self.most >= self.in_flight {
            self.grown += acknowledged;
            if self.grown >= self.in_flight {
                self.grown -= self.in_flight;
                self.in_flight += self.most;
            }
        }
        self.in_flight = self.in_flight.min(MOST_IN_FLIGHT);
    }

    fn slow_down(&mut self) {
        let flying = self.highest.wrapping_sub(self.unanswered);
        self.threshold = (flying / 2).max(2 * self.most);
        self.in_flight = self.threshold;
        self.grown = 0;
    }

    /// Starts repairing if enough later pieces have arrived. RFC 6675 section 5.
    fn look_for_losses(&mut self) {
        let all = self.reported.all();
        // Two round trips after everything was sent, only the last packet was reported.
        let tail = self.probing && !all.is_empty() && !after(self.probe_end, all[all.len() - 1][1]);
        if tail {
            self.probing = false;
        }
        if self.repairing {
            self.all_lost |= tail;
            // Something sent after the repairs has arrived, so they got lost too.
            let is_late = !all.is_empty()
                && !self.urgent
                && after(self.again, self.unanswered)
                && after(all[all.len() - 1][1], self.mark.wrapping_add(2 * self.most));
            if is_late {
                self.threshold = (self.threshold / 2).max(2 * self.most);
                self.in_flight = self.threshold;
                self.again = self.unanswered;
                self.urgent = true;
            }
            return;
        }
        let lost = tail || self.repeats >= 3 || after(self.lost_end(), self.unanswered);
        // After a long wait, everything is sent again anyway.
        if !lost || self.next == self.unanswered || after(self.repair_end, self.unanswered) {
            return;
        }
        self.slow_down();
        self.repairing = true;
        self.urgent = true;
        self.all_lost = tail;
        self.repair_end = self.highest;
        self.again = self.unanswered;
        self.timing = false;
    }

    /// What was not reported before this number counts as lost.
    fn lost_end(&self) -> u32 {
        let all = self.reported.all();
        let mut end = self.unanswered;
        let mut bytes = 0;
        let mut i = all.len();
        while i > 0 {
            i -= 1;
            bytes += all[i][1].wrapping_sub(all[i][0]);
            if self.all_lost || bytes > 2 * self.most || all.len() - i >= 3 {
                end = all[i][0];
                break;
            }
        }
        if self.urgent {
            let first = self.unanswered.wrapping_add(self.most);
            end = later(end, earlier(first, self.highest));
        }
        end
    }

    /// How many bytes are probably on their way right now.
    fn pipe(&self) -> u32 {
        let flying = self.next.wrapping_sub(self.unanswered);
        let mut gone = if self.can_report {
            self.reported.bytes(self.unanswered, self.next)
        } else {
            self.repeats.saturating_mul(self.most)
        };
        if self.repairing {
            let lost = self.lost_end();
            if after(lost, self.again) {
                let missing = lost.wrapping_sub(self.again) - self.reported.bytes(self.again, lost);
                gone = gone.saturating_add(missing);
            }
        }
        flying.saturating_sub(gone)
    }

    fn hear_data(&mut self, now: u64, seg: &Segment, data: &[u8], ring: &mut [u8]) {
        self.ack_now |= !self.listens();
        if self.state == State::TimeWait {
            self.ends = now + LATE;
        }
        if !self.listens() {
            // After the end there is nothing. This only repeats what we know.
            return;
        }
        let room = ring.len() as u32 - self.in_count;
        let last = self.next_in.wrapping_add(room);
        let mut start = seg.sequence;
        let mut end = start.wrapping_add(data.len() as u32);
        if seg.has(FIN) && !self.fin_seen && !after(end, last) && !after(self.next_in, end) {
            // Nothing can come after the end, so if something has, this is not it.
            let all = self.early.all();
            self.fin_seen = all.is_empty() || !after(all[all.len() - 1][1], end);
            self.fin_at = end;
        }
        // Cut off what we have, what does not fit, and what comes after the end.
        start = later(start, self.next_in);
        end = earlier(end, last);
        if self.fin_seen {
            end = earlier(end, self.fin_at);
        }
        let had_holes = !self.early.is_empty();
        let is_new = after(end, start);
        if is_new {
            let ahead = start.wrapping_sub(self.next_in);
            if ahead > 0 && !self.early.add(start, end) {
                // Too many holes. It will be sent again.
                self.ack_now = true;
                return;
            }
            let skipped = start.wrapping_sub(seg.sequence) as usize;
            let count = end.wrapping_sub(start) as usize;
            let at = self.in_start.wrapping_add(self.in_count + ahead);
            put(ring, at, &data[skipped..skipped + count]);
            if ahead > 0 {
                self.latest = start;
            } else {
                self.take_in(end);
            }
        }
        let is_over = self.fin_seen && self.next_in == self.fin_at;
        if is_over {
            self.next_in = self.next_in.wrapping_add(1);
            self.edge = later(self.edge, self.next_in);
            match self.state {
                State::Established => self.state = State::CloseWait,
                State::FinWait1 => self.state = State::Closing,
                _ => self.wait_for_late_ones(now),
            }
        }
        if self.is_deaf {
            self.drop_read(self.in_count);
        }
        // RFC 5681 section 4.2: at once if something is or was missing, and for every
        // second full packet. Everything else can wait a little.
        self.largest_in = self.largest_in.max(data.len() as u32);
        self.unacknowledged += data.len() as u32;
        let much = self.unacknowledged >= 2 * self.largest_in.max(536);
        if had_holes || !self.early.is_empty() || is_over || much || !is_new {
            self.ack_now = true;
        } else if self.ack_at == 0 {
            self.ack_at = now + PATIENCE;
        }
    }

    /// Everything up to `end` is there, and maybe more behind it.
    fn take_in(&mut self, mut end: u32) {
        for range in self.early.all() {
            if !after(range[0], end) {
                end = later(end, range[1]);
            }
        }
        self.early.forget_before(end);
        self.in_count += end.wrapping_sub(self.next_in);
        self.next_in = end;
        self.edge = later(self.edge, end);
    }

    // Time.

    /// RFC 6298 section 2. `took` is how long one answer took, or zero if unknown.
    fn learn_time(&mut self, took: u64) {
        if took == 0 {
            return;
        }
        let took = took.min(LONGEST_WAIT) as u32;
        if self.average == 0 {
            self.average = took;
            self.spread = took / 2;
        } else {
            self.spread = self.spread - self.spread / 4 + self.average.abs_diff(took) / 4;
            self.average = (self.average - self.average / 8 + took / 8).max(1);
        }
        let wait = self.average as u64 + 4 * self.spread as u64;
        self.wait = wait.clamp(LEAST_WAIT as u64, LONGEST_WAIT) as u32;
    }

    /// Twice as long after every try that got no answer.
    fn patience(&self) -> u64 {
        ((self.wait as u64) << self.backoff.min(8)).min(LONGEST_WAIT)
    }

    /// After something was sent or acknowledged.
    fn set_timer(&mut self, now: u64) {
        if self.highest == self.unanswered {
            self.timer = Timer::Off;
            return;
        }
        self.timer = Timer::Again;
        self.timer_at = now + self.patience();
        let is_calm = self.can_report
            && self.reported.is_empty()
            && !self.repairing
            && !self.probing
            && self.backoff == 0
            && self.average > 0
            && self.next == self.highest;
        if is_calm {
            let is_one = self.next.wrapping_sub(self.unanswered) <= self.most;
            let extra = if is_one { THEIR_PATIENCE } else { 0 };
            let tail = now + (2 * self.average as u64).max(10_000) + extra;
            if tail < self.timer_at {
                self.timer = Timer::Tail;
                self.timer_at = tail;
            }
        }
    }

    /// No answer came in time. RFC 6298 section 5 and RFC 5681 section 3.1.
    fn send_all_again(&mut self) {
        if self.backoff == 0 {
            self.slow_down();
        }
        self.in_flight = self.most;
        self.backoff += 1;
        // The other side may have thrown away what it reported, so believe nothing.
        self.reported.clear();
        self.repairing = false;
        self.urgent = false;
        self.all_lost = false;
        self.probing = false;
        self.repeats = 0;
        self.timing = false;
        self.repair_end = self.highest;
        self.next = self.unanswered;
        self.timer = Timer::Off;
    }

    /// The network cannot carry packets with more data than this.
    pub fn use_smaller(&mut self, most: u32) {
        let most = most.max(LEAST_DATA);
        if most < self.most && self.next != self.unanswered {
            self.most = most;
            self.timing = false;
            self.next = self.unanswered;
        }
    }

    /// Ends what has waited too long. Call it often.
    pub fn watch(&mut self, now: u64) {
        match self.state {
            State::Closed | State::Listen => {}
            State::TimeWait => {
                if now >= self.ends {
                    self.state = State::Closed;
                }
            }
            _ => {
                let silent = self.asked != 0 && now.saturating_sub(self.asked) > SILENCE;
                let stalled = self.next != self.unanswered
                    && self.state != State::SynSent
                    && now.saturating_sub(self.moved) > STALLED;
                if silent || stalled {
                    self.abort();
                }
            }
        }
    }

    /// There is something to send but no way to the other side.
    pub fn has_no_way(&mut self, now: u64) {
        if self.asked == 0 {
            self.asked = now.max(1);
        } else if self.say_reset && now.saturating_sub(self.asked) > LAST_WORD {
            // Otherwise it would keep its place for as long as the other side is gone.
            self.vanish();
        }
    }

    // What leaves.

    /// False if [`Tcp::next`] would certainly have nothing to send.
    pub fn may_send(&self, now: u64, room: u32) -> bool {
        if self.say_reset {
            return true;
        }
        match self.state {
            State::Closed | State::Listen => false,
            State::SynSent | State::SynReceived => self.next == self.first || self.is_due(now),
            _ => {
                let end = self.base.wrapping_add(self.out_count + self.fin as u32);
                self.ack_now
                    || (self.ack_at != 0 && now >= self.ack_at)
                    || self.is_due(now)
                    || self.repairing
                    || (end != self.next && self.timer != Timer::Room)
                    || self.has_more_room(room)
            }
        }
    }

    fn is_due(&self, now: u64) -> bool {
        self.timer != Timer::Off && now >= self.timer_at
    }

    /// The next packet to send. `room` is the size of the ring for receiving. Whoever
    /// calls this must send it, or it counts as lost.
    pub fn next(&mut self, now: u64, room: u32) -> Segment {
        if self.say_reset {
            self.say_reset = false;
            let (sequence, acknowledged) = (self.highest, self.next_in);
            return Segment { flags: RST | ACK, sequence, acknowledged, ..Segment::NOTHING };
        }
        match self.state {
            State::Closed | State::Listen => return Segment::NOTHING,
            State::SynSent | State::SynReceived => return self.greet(now, room),
            _ => {}
        }
        let mut found = Segment::NOTHING;
        if self.is_due(now) {
            match self.timer {
                Timer::Again => self.send_all_again(),
                Timer::Tail => found = self.probe_tail(now, room),
                _ => found = self.probe_room(now, room),
            }
        }
        if found.flags == 0 {
            found = self.repair(now, room);
        }
        if found.flags == 0 {
            found = self.send_new(now, room);
        }
        let due = self.ack_at != 0 && now >= self.ack_at;
        if found.flags == 0 && (self.ack_now || due || self.has_more_room(room)) {
            // Not `next`, which goes back when data is repeated. The other side would take
            // this for an old packet, and if it repeats data too, neither of the two would
            // ever hear the other. But a byte that only asked for room does not count.
            let number = earlier(self.highest, self.unanswered.wrapping_add(self.window));
            found = self.packet(now, room, number, 0, false);
            self.ack_now = false;
        }
        found
    }

    /// Our first packet, also when it has to be repeated.
    fn greet(&mut self, now: u64, room: u32) -> Segment {
        if self.is_due(now) {
            self.backoff += 1;
            self.next = self.first;
        }
        if self.next != self.first {
            return Segment::NOTHING;
        }
        self.next = self.base;
        self.highest = self.base;
        // The answer to a repeated packet does not say how long it took.
        self.timing = self.backoff == 0;
        self.timed_at = now;
        self.timer = Timer::Again;
        self.timer_at = now + self.patience();
        let mut hello = greeting(self.first, self.limit, room);
        if self.state == State::SynReceived {
            hello.flags |= ACK;
            hello.acknowledged = self.next_in;
            // Only offer what the other side knows.
            hello.can_report = self.can_report;
            if !self.can_scale {
                hello.scale = NO_SCALE;
            }
        }
        hello
    }

    /// Any packet but the first, with `length` bytes from `sequence` on.
    fn packet(&mut self, now: u64, room: u32, sequence: u32, length: u32, fin: bool) -> Segment {
        let mut found = Segment { flags: ACK, sequence, length, ..Segment::NOTHING };
        if length > 0 {
            let skipped = sequence.wrapping_sub(self.base);
            found.at = self.out_start.wrapping_add(skipped);
            if skipped + length == self.out_count {
                found.flags |= PSH;
            }
        }
        if fin {
            found.flags |= FIN;
        }
        if length > 0 || fin {
            self.sent_at = now;
            if self.asked == 0 {
                self.asked = now.max(1);
            }
        } else if self.highest == self.unanswered {
            // Nothing that has to be answered is open, whatever it took to send this.
            self.asked = 0;
        }
        found.acknowledged = self.next_in;
        found.window = self.offer(room);
        if length == 0 && self.can_report {
            self.report(&mut found);
        }
        self.ack_at = 0;
        self.unacknowledged = 0;
        // With data, there is no space to say what is missing. That follows separately.
        if self.early.is_empty() {
            self.ack_now = false;
        }
        found
    }

    /// RFC 2018 section 4: first the piece that grew last, then the others.
    fn report(&self, packet: &mut Segment) {
        let mut count = 0;
        for round in 0..2 {
            for range in self.early.all() {
                let is_newest = !after(range[0], self.latest) && after(range[1], self.latest);
                if is_newest == (round == 0) && count < REPORTS {
                    packet.reports[count] = *range;
                    count += 1;
                }
            }
        }
        packet.report_count = count as u32;
    }

    /// How much the other side may send, in its units. Never takes back an offer, and
    /// makes no tiny ones (RFC 9293 section 3.8.6.2.2).
    fn offer(&mut self, room: u32) -> u32 {
        if self.has_more_room(room) {
            let free = ((room - self.in_count) >> self.scale_in).min(0xffff) << self.scale_in;
            self.edge = later(self.edge, self.next_in.wrapping_add(free));
        }
        (self.edge.wrapping_sub(self.next_in) >> self.scale_in).min(0xffff)
    }

    /// True if there is enough new room to be worth a message.
    fn has_more_room(&self, room: u32) -> bool {
        if !self.listens() {
            return false;
        }
        let free = (room - self.in_count).min(0xffff << self.scale_in);
        let offered = self.edge.wrapping_sub(self.next_in);
        free.saturating_sub(offered) >= (2 * self.limit).min(room / 2)
    }

    /// True if this only waits for late packets and has nothing more to say.
    pub fn only_waits(&self, now: u64) -> bool {
        self.state == State::TimeWait && !self.may_send(now, 0)
    }

    /// True if the other side has everything, and our program wants nothing more. Only
    /// its goodbye is missing, and some never say it.
    pub fn only_lacks_goodbye(&self) -> bool {
        self.state == State::FinWait2 && self.is_deaf
    }

    /// True until both sides have got everything and said goodbye, or one has given up.
    pub fn is_unfinished(&self) -> bool {
        self.say_reset || !matches!(self.state, State::Closed | State::TimeWait)
    }

    /// Fills the next hole.
    fn repair(&mut self, now: u64, room: u32) -> Segment {
        if !self.repairing {
            return Segment::NOTHING;
        }
        let start = self.reported.skip(self.again);
        let end = self.reported.next_start(start, self.lost_end());
        if !after(end, start) {
            return Segment::NOTHING;
        }
        let data_end = self.base.wrapping_add(self.out_count);
        let length = earlier(end, data_end).wrapping_sub(start).min(self.most);
        if !self.urgent && self.pipe() + length > self.in_flight {
            return Segment::NOTHING;
        }
        let fin = after(end, data_end) && start.wrapping_add(length) == data_end;
        self.urgent = false;
        self.timing = false;
        self.mark = self.highest;
        self.again = start.wrapping_add(length + fin as u32);
        if self.timer == Timer::Off || start == self.unanswered {
            self.set_timer(now);
        }
        self.packet(now, room, start, length, fin)
    }

    /// Sends what was never sent, or after a long wait, what got no answer.
    fn send_new(&mut self, now: u64, room: u32) -> Segment {
        let data_end = self.base.wrapping_add(self.out_count);
        let end = data_end.wrapping_add(self.fin as u32);
        if after(self.highest, self.next) {
            self.next = self.reported.skip(self.next);
        }
        let start = self.next;
        if !after(end, start) {
            return Segment::NOTHING;
        }
        let repeats = after(self.highest, start);
        let window_end = self.unanswered.wrapping_add(self.window);
        let usable = if after(window_end, start) { window_end.wrapping_sub(start) } else { 0 };
        let left = data_end.wrapping_sub(start);
        let mut length = left.min(self.most).min(usable);
        if repeats {
            length = length.min(self.reported.next_start(start, end).wrapping_sub(start));
        }
        let fin = self.fin && length == left;
        // Small packets wait for company, but only one round trip: one of them may be on
        // its way at a time (RFC 9293 section 3.7.4, with Minshall's correction).
        let is_large =
            length > 0 && (length == self.most || repeats || 2 * length >= self.most_window);
        let is_last = length == left
            && (length > 0 || fin)
            && (self.fin || !after(self.small_end, self.unanswered));
        if !is_large && !is_last {
            if start == self.unanswered && self.timer != Timer::Room {
                self.timer = Timer::Room;
                self.timer_at = now + self.patience();
            }
            return Segment::NOTHING;
        }
        let nothing_flies = start == self.unanswered;
        if nothing_flies && !repeats && now.saturating_sub(self.sent_at) > self.wait as u64 {
            // What we knew about the network is old (RFC 5681 section 4.1).
            self.in_flight = self.in_flight.min(self.first_flight());
        }
        let pipe = self.pipe();
        if pipe > 0 && pipe + length > self.in_flight {
            return Segment::NOTHING;
        }
        let sent_end = start.wrapping_add(length + fin as u32);
        if !repeats {
            if nothing_flies {
                self.moved = now;
            }
            if !self.timing && self.backoff == 0 {
                self.timing = true;
                self.timed_end = sent_end;
                self.timed_at = now;
            }
        }
        self.next = sent_end;
        self.highest = later(self.highest, sent_end);
        if length < self.most {
            self.small_end = sent_end;
        }
        // A new packet puts off the question about the last one, but not the long wait.
        if self.timer != Timer::Again {
            self.set_timer(now);
        }
        self.packet(now, room, start, length, fin)
    }

    /// Two round trips without an answer. The last packet again makes the other side say
    /// what is missing. RFC 8985 section 7.3.
    fn probe_tail(&mut self, now: u64, room: u32) -> Segment {
        let data_end = self.base.wrapping_add(self.out_count);
        let end = earlier(self.highest, data_end);
        let start = later(self.unanswered, end.wrapping_sub(self.most));
        let length = if after(end, start) { end.wrapping_sub(start) } else { 0 };
        let fin = after(self.highest, data_end);
        self.probing = true;
        self.probe_end = self.highest;
        self.timing = false;
        self.timer = Timer::Again;
        self.timer_at = now + self.patience();
        self.packet(now, room, start, length, fin)
    }

    /// Sends as much as fits, or one byte that does not. The answer says how much room
    /// there is now. RFC 9293 section 3.8.6.1.
    fn probe_room(&mut self, now: u64, room: u32) -> Segment {
        let start = self.next;
        let left = self.base.wrapping_add(self.out_count).wrapping_sub(start);
        if left == 0 || start != self.unanswered {
            self.timer = Timer::Off;
            return Segment::NOTHING;
        }
        self.timing = false;
        let length = left.min(self.most).min(self.window);
        if length > 0 {
            // There is a little room, and nothing better came for a while.
            self.next = start.wrapping_add(length);
            self.highest = later(self.highest, self.next);
            self.small_end = self.next;
            self.timer = Timer::Again;
            self.timer_at = now + self.patience();
            return self.packet(now, room, start, length, false);
        }
        self.backoff += 1;
        // Often enough that one lost question does not look like silence.
        self.timer_at = now + self.patience().min(SILENCE / 6);
        // It does not count as on its way, because it will probably be thrown away.
        self.highest = later(self.highest, start.wrapping_add(1));
        self.packet(now, room, start, 1, false)
    }
}

/// The first packet of either side.
pub(crate) fn greeting(first: u32, limit: u32, room: u32) -> Segment {
    Segment {
        flags: SYN,
        sequence: first,
        window: room.min(0xffff),
        most: limit,
        scale: scale_for(room),
        can_report: true,
        ..Segment::NOTHING
    }
}

/// The window field has 16 bits, so larger windows are counted in larger units.
fn scale_for(room: u32) -> u32 {
    let mut scale = 0;
    while room >> scale > 0xffff && scale < 14 {
        scale += 1;
    }
    scale
}
