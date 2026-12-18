//! One TCP connection at a time, on a pretend cable between two of ours.
//!
//! Every packet is written into a frame and read back, so `packet.rs` is tested too. The
//! cable also watches: nobody may send more than the other side has offered.

use std::collections::BTreeMap;

use super::pretend::Random;
use crate::address::IpAddress;
use crate::packet::{Envelope, outer, read_tcp};
use crate::ranges::after;
use crate::tcp::{ACK, Greeting, NO_SCALE, RST, SYN, Segment, State, Tcp};

const SECOND: u64 = 1_000_000;
const LIMIT: u32 = 1460;

struct Side {
    tcp: Tcp,
    ring_in: Vec<u8>,
    ring_out: Vec<u8>,
    /// What its program wants to send, and how much of that is queued.
    wants: Vec<u8>,
    queued: usize,
    got: Vec<u8>,
    reads: bool,
    closes: bool,
    /// How far the other side may send, as far as it can know.
    edge: Option<u32>,
    /// What it can do. For partners that know less than we do.
    knows_reports: bool,
    knows_scale: bool,
}

type Chooser = Box<dyn FnMut(usize, &Segment) -> bool>;

/// What happens on the way. Of 1000 packets, so many are lost, repeated and late.
#[derive(Clone, Copy)]
struct Cable {
    lost: u64,
    repeated: u64,
    late: u64,
    /// One way, in microseconds.
    delay: u64,
}

const GOOD: Cable = Cable { lost: 0, repeated: 0, late: 0, delay: 5_000 };
const BAD: Cable = Cable { lost: 30, repeated: 20, late: 50, delay: 5_000 };

struct World {
    now: u64,
    sides: [Side; 2],
    cable: Cable,
    random: Random,
    /// What is on its way: when it arrives, and to whom.
    way: BTreeMap<(u64, u64), (usize, Vec<u8>)>,
    count: u64,
    sent: u64,
    /// Decides about single packets: side, packet number of that side, packet.
    drop: Chooser,
    envelope: Envelope,
}

fn side(room: usize, wants: Vec<u8>) -> Side {
    Side {
        tcp: Tcp::CLOSED,
        ring_in: vec![0; room],
        ring_out: vec![0; room],
        wants,
        queued: 0,
        got: Vec::new(),
        reads: true,
        closes: true,
        edge: None,
        knows_reports: true,
        knows_scale: true,
    }
}

fn noise(seed: u64, length: usize) -> Vec<u8> {
    let mut random = Random(seed);
    (0..length).map(|_| random.next() as u8).collect()
}

impl World {
    /// Side 0 calls side 1.
    fn new(cable: Cable, rooms: [usize; 2], lengths: [usize; 2], seed: u64) -> World {
        let mut sides =
            [side(rooms[0], noise(1, lengths[0])), side(rooms[1], noise(2, lengths[1]))];
        // Where the numbers start over is the most interesting place.
        let first = 0u32.wrapping_sub((seed % 5000) as u32);
        sides[0].tcp.connect(SECOND, first, LIMIT);
        sides[1].tcp.listen();
        World {
            now: SECOND,
            sides,
            cable,
            random: Random(seed),
            way: BTreeMap::new(),
            count: 0,
            sent: 0,
            drop: Box::new(|_, _| false),
            envelope: Envelope {
                from_card: [2; 6],
                to_card: [4; 6],
                from: IpAddress::v4(10, 0, 0, 1),
                to: IpAddress::v4(10, 0, 0, 2),
            },
        }
    }

    fn carry(&mut self, to: usize, seg: &Segment, ring: &[u8]) {
        if (self.drop)(1 - to, seg) || self.random.below(1000) < self.cable.lost {
            return;
        }
        let mut frame = vec![0; 1514];
        let length = self.envelope.tcp(&mut frame, [1, 2], seg, ring);
        frame.truncate(length);
        let copies = 1 + (self.random.below(1000) < self.cable.repeated) as u64;
        for _ in 0..copies {
            let mut when = self.now + self.cable.delay;
            if self.random.below(1000) < self.cable.late {
                when += self.random.below(self.cable.delay * 3 + 1);
            }
            self.count += 1;
            self.way.insert((when, self.count), (to, frame.clone()));
        }
    }

    fn arrive(&mut self, to: usize, frame: &[u8]) {
        let ip = outer(frame).expect("an IP packet");
        let (_, _, mut seg) = read_tcp(frame, &ip).expect("a TCP packet");
        if !self.sides[to].knows_reports || !self.sides[1 - to].knows_reports {
            (seg.can_report, seg.report_count) = (false, 0);
        }
        if !self.sides[to].knows_scale || !self.sides[1 - to].knows_scale {
            seg.scale = NO_SCALE;
        }
        let side = &mut self.sides[to];
        // The other side has now heard how much it may send.
        if side.tcp.state() != State::Listen && seg.has(ACK) && !seg.has(RST) {
            let scale = if seg.has(SYN) { 0 } else { self.scale(1 - to) };
            let edge = seg.acknowledged.wrapping_add(seg.window << scale);
            let side = &mut self.sides[to];
            if side.edge.is_none_or(|old| after(edge, old)) {
                side.edge = Some(edge);
            }
        }
        let side = &mut self.sides[to];
        let room = side.ring_in.len() as u32;
        if side.tcp.state() == State::Listen {
            if seg.flags == SYN {
                // Our own side normally does this in `visitors.rs`.
                side.tcp.connect(self.now, 0u32.wrapping_sub(77), LIMIT);
                side.tcp.receive(self.now, &seg, &[], &mut side.ring_in);
            }
            return;
        }
        let data = &frame[seg.at as usize..(seg.at + seg.length) as usize];
        let refuse = side.tcp.receive(self.now, &seg, data, &mut side.ring_in);
        assert!(side.tcp.unread() <= room);
        if refuse {
            let answer = seg.refusal();
            if answer.flags != 0 {
                self.carry(1 - to, &answer, &[0]);
            }
        }
    }

    fn scale(&self, of: usize) -> u32 {
        let both = self.sides[0].knows_scale && self.sides[1].knows_scale;
        let room = self.sides[of].ring_in.len();
        if both { (0..).find(|s| room >> s <= 0xffff).unwrap() } else { 0 }
    }

    /// What one side does in a moment.
    fn act(&mut self, at: usize) {
        let now = self.now;
        let side = &mut self.sides[at];
        if side.queued < side.wants.len()
            && let Some(count) = side.tcp.write(&mut side.ring_out, &side.wants[side.queued..])
        {
            side.queued += count;
        }
        let mut data = [0; 4000];
        let mut over = false;
        while side.reads {
            match side.tcp.read(&side.ring_in, &mut data) {
                Some(0) => break,
                None => {
                    over = true;
                    break;
                }
                Some(count) => side.got.extend(&data[..count]),
            }
        }
        if side.closes && side.queued == side.wants.len() && (at == 0 || over) {
            side.tcp.close();
        }
        side.tcp.watch(now);
        let mut burst = 0;
        loop {
            let side = &mut self.sides[at];
            let room = side.ring_in.len() as u32;
            let may = side.tcp.may_send(now, room);
            let seg = side.tcp.next(now, room);
            if seg.flags == 0 {
                break;
            }
            assert!(may, "it sends although it said it would not: {seg:?}");
            burst += 1;
            assert!(burst < 10_000, "it never stops sending");
            self.sent += 1;
            assert!(seg.length <= LIMIT);
            if let Some(edge) = side.edge
                && seg.length > 0
            {
                // One byte more is the question whether there is room again.
                let end = seg.sequence.wrapping_add(seg.length - (seg.length == 1) as u32);
                assert!(!after(end, edge), "{seg:?} goes past {edge}");
            }
            let ring = self.sides[at].ring_out.clone();
            self.carry(1 - at, &seg, if seg.length > 0 { &ring } else { &[0] });
        }
    }

    fn step(&mut self, us: u64) {
        self.now += us;
        while let Some(entry) = self.way.first_entry()
            && entry.key().0 <= self.now
        {
            let (to, frame) = entry.remove();
            self.arrive(to, &frame);
        }
        self.act(0);
        self.act(1);
    }

    /// Goes on until `done`, and returns how long that took.
    fn until(&mut self, seconds: u64, mut done: impl FnMut(&World) -> bool) -> u64 {
        let start = self.now;
        while !done(self) {
            let late = self.now - start > seconds * SECOND;
            let show = |s: &Side| (s.tcp.state(), s.queued, s.got.len());
            assert!(!late, "not done: {:?} {:?}", show(&self.sides[0]), show(&self.sides[1]));
            self.step(500);
        }
        self.now - start
    }

    fn is_complete(&self) -> bool {
        self.sides[0].got.len() == self.sides[1].wants.len()
            && self.sides[1].got.len() == self.sides[0].wants.len()
    }

    fn check(&self) {
        assert!(self.sides[0].got == self.sides[1].wants);
        assert!(self.sides[1].got == self.sides[0].wants);
    }

    fn is_closed(&self) -> bool {
        self.sides.iter().all(|side| side.tcp.state() == State::Closed)
    }
}

#[test]
fn bytes_arrive_once_and_in_order_whatever_the_cable_does() {
    for seed in 0..60 {
        let rooms = [[1 << 17, 1 << 17], [1 << 12, 1 << 17], [1 << 16, 1 << 14]];
        let lengths = [[200_000, 200_000], [300_000, 0], [1, 90_000]];
        let mut world =
            World::new(BAD, rooms[seed as usize % 3], lengths[seed as usize / 3 % 3], seed);
        world.sides[seed as usize % 2].knows_reports = seed % 4 < 2;
        world.sides[seed as usize % 2].knows_scale = seed % 8 < 4;
        world.until(120, World::is_complete);
        world.check();
        // Both say goodbye, also over a bad cable.
        world.until(200, World::is_closed);
        world.check();
        assert!(!world.sides[0].tcp.has_last_word() && !world.sides[1].tcp.has_last_word());
    }
}

#[test]
fn nearly_everything_can_get_lost() {
    let cable = Cable { lost: 300, repeated: 100, late: 300, delay: 2_000 };
    let mut done = 0;
    for seed in 0..20 {
        let mut world = World::new(cable, [1 << 14; 2], [40_000, 40_000], seed);
        let end = world.now + 600 * SECOND;
        while !world.is_complete() && world.now < end && !world.is_closed() {
            world.step(500);
        }
        // It may give up, but what did arrive must be right.
        for at in 0..2 {
            let got = &world.sides[at].got;
            assert!(*got == world.sides[1 - at].wants[..got.len()]);
        }
        done += world.is_complete() as u32;
    }
    assert!(done >= 15, "only {done} of 20 arrived");
}

/// How long a transfer takes when the packets for which `lose` is true get lost.
fn with_losses(length: usize, mut lose: impl FnMut(u32) -> bool + 'static) -> u64 {
    let mut world = World::new(GOOD, [1 << 17; 2], [length, 0], 3);
    let mut number = 0;
    world.drop = Box::new(move |side, seg| {
        if side == 1 || seg.length == 0 {
            return false;
        }
        number += 1;
        lose(number)
    });
    let time = world.until(60, World::is_complete);
    world.check();
    time
}

/// The round trip is 10 ms here. smoltcp waits a whole second after most losses.
#[test]
fn losses_are_repaired_within_a_few_round_trips() {
    let good = with_losses(100_000, |_| false);
    assert!(good < 40_000, "{good}");
    // After a loss, TCP has to go on at half the speed, and that takes time too.
    let one = with_losses(100_000, |n| n == 20);
    assert!(one < 105_000, "one packet: {one} instead of {good}");
    let many = with_losses(100_000, |n| (20..30).contains(&n));
    assert!(many < 135_000, "ten in a row: {many} instead of {good}");
    let every_fifth = with_losses(100_000, |n| n % 5 == 0 && n < 60);
    assert!(every_fifth < 600_000, "every fifth: {every_fifth} instead of {good}");
    // The very last one, after which nothing else arrives that would show the hole.
    let last = with_losses(100_000, |n| n == 69);
    assert!(last < 150_000, "the last: {last} instead of {good}");
    let repeated = with_losses(100_000, |n| n == 20 || n == 69);
    assert!(repeated < 400_000, "{repeated} instead of {good}");
    println!("good {good}, one {one}, ten {many}, fifth {every_fifth}, last {last}, {repeated}");
}

#[test]
fn a_lost_first_packet_costs_one_second() {
    for lost_side in 0..2 {
        let mut world = World::new(GOOD, [1 << 17; 2], [100, 100], 3);
        let mut first = true;
        world.drop = Box::new(move |side, _| side == lost_side && std::mem::take(&mut first));
        let time = world.until(5, World::is_complete);
        assert!((SECOND..SECOND + 100_000).contains(&time), "{time}");
    }
}

#[test]
fn it_slows_down_when_packets_are_lost() {
    // With one packet in ten lost, TCP must not go on sending at full speed.
    let mut world = World::new(GOOD, [1 << 17; 2], [1_000_000, 0], 3);
    let mut number = 0;
    world.drop = Box::new(move |side, seg| {
        number += (side == 0 && seg.length > 0) as u32;
        side == 0 && seg.length > 0 && number % 10 == 0
    });
    let time = world.until(60, World::is_complete);
    world.check();
    // At 128 KB for every 10 ms it would take 80 ms.
    assert!(time > 400_000, "{time}");
    // And it does not waste much: 685 packets are needed, and as many answers at most.
    assert!(world.sent < 1800, "{}", world.sent);
}

/// One lost packet means that the network was full. Half as much may then be on its way.
#[test]
fn one_loss_halves_what_is_on_its_way() {
    let mut world = World::new(GOOD, [1 << 17; 2], [5_000_000, 0], 3);
    let most_flying = |world: &mut World| {
        let mut most = 0;
        for _ in 0..40 {
            world.step(500);
            most = most.max(world.sides[0].tcp.flying());
        }
        most
    };
    world.until(5, |world| world.sides[1].got.len() > 1_000_000);
    let before = most_flying(&mut world);
    assert!(before > 120_000, "{before}");
    let mut lost = false;
    world.drop = Box::new(move |_, seg| seg.length > 0 && !std::mem::replace(&mut lost, true));
    let end = world.now + 30_000;
    world.until(1, |world| world.now > end);
    let after = most_flying(&mut world);
    assert!((before * 2 / 5..before * 2 / 3).contains(&after), "{before}, then {after}");
    world.until(60, World::is_complete);
    world.check();
}

/// When everything gets lost for a while, one packet at a time asks whether the network
/// is back, and less and less often (RFC 6298 section 5, RFC 5681 section 3.1).
#[test]
fn it_begins_slowly_after_a_long_silence() {
    let mut world = World::new(GOOD, [1 << 17; 2], [1_000_000, 0], 3);
    world.until(5, |world| world.sides[1].got.len() > 200_000);
    world.drop = Box::new(|side, _| side == 0);
    // The packets that were on their way, and the questions about the last of them.
    world.until(5, |world| world.way.is_empty());
    let end = world.now + 300_000;
    world.until(5, |world| world.now > end);
    let before = world.sent;
    let end = world.now + 5 * SECOND;
    world.until(6, |world| world.now > end);
    assert!((2..=6).contains(&(world.sent - before)), "{}", world.sent - before);
    // It is back. The first round trip carries one packet, the next one a few more.
    world.drop = Box::new(|_, _| false);
    let got = world.sides[1].got.len();
    let time = world.until(20, |world| world.sides[1].got.len() > got);
    assert!(time < 10 * SECOND);
    let before = world.sent;
    let end = world.now + 12_000;
    world.until(1, |world| world.now > end);
    assert!(world.sent - before < 20, "{}", world.sent - before);
    world.until(60, World::is_complete);
    world.check();
}

#[test]
fn a_program_that_does_not_read_only_stops_its_own_connection() {
    for lost in [0, 100] {
        let cable = Cable { lost, ..GOOD };
        let mut world = World::new(cable, [1 << 14; 2], [200_000, 0], 5);
        world.sides[1].reads = false;
        let before = world.now;
        while world.now < before + 400 * SECOND {
            world.step(1000);
        }
        assert_eq!(world.sides[0].tcp.state(), State::Established);
        let sent = world.sent;
        world.until(100, |world| world.now >= before + 410 * SECOND);
        assert!(world.sent - sent < 60, "too many questions: {}", world.sent - sent);
        world.sides[1].reads = true;
        world.until(60, World::is_complete);
        world.check();
    }
}

#[test]
fn silence_ends_a_connection_after_half_a_minute() {
    // In the middle, and before it began.
    for start in [SECOND, 0] {
        let mut world = World::new(GOOD, [1 << 14; 2], [200_000, 0], 5);
        world.until(2, |world| world.now >= SECOND + start / 50);
        world.cable.lost = 1000;
        let time = world.until(40, |world| world.sides[0].tcp.state() == State::Closed);
        assert!((29 * SECOND..33 * SECOND).contains(&time), "{time}");
    }
}

fn connected() -> World {
    let mut world = World::new(GOOD, [1 << 16; 2], [1000, 1000], 4);
    world.sides.iter_mut().for_each(|side| side.closes = false);
    world.until(2, World::is_complete);
    world.until(1, |world| world.way.is_empty());
    world
}

/// Somebody who does not see the packets guesses. RFC 5961.
#[test]
fn strangers_cannot_end_a_connection_or_add_to_it() {
    let mut world = connected();
    let now = world.now;
    let side = &mut world.sides[0];
    let (ours, theirs) = side.tcp.numbers();
    let mut hear = |now, seg: Segment, data: &[u8]| {
        side.tcp.receive(now, &seg, data, &mut side.ring_in);
        side.tcp.next(now, 1 << 16)
    };
    let packet = |flags, sequence, acknowledged| Segment {
        flags,
        sequence,
        acknowledged,
        window: 1000,
        ..Segment::NOTHING
    };
    // Resets and first packets that are close, but not exactly right.
    for (i, flags) in [RST, RST | ACK, SYN, SYN | ACK].into_iter().enumerate() {
        let time = now + (i as u64 + 1) * SECOND;
        let answer = hear(time, packet(flags, theirs.wrapping_add(5), ours), &[]);
        assert_eq!((answer.flags, answer.sequence, answer.acknowledged), (ACK, ours, theirs));
        // Only one answer at a time, however many of these come.
        for i in 0..1000 {
            let seg = packet(flags, theirs.wrapping_add(5 + i), ours);
            assert_eq!(hear(time + 1, seg, &[]).flags, 0);
        }
    }
    // Data that acknowledges what was never sent, or what is long gone.
    for wrong in [ours.wrapping_add(1), ours.wrapping_sub(70_000), ours ^ 1 << 31] {
        hear(now + 9 * SECOND, packet(ACK, theirs, wrong), b"evil");
    }
    // Data without any acknowledgement.
    hear(now + 9 * SECOND, packet(0, theirs, 0), b"evil");
    assert_eq!(world.sides[0].tcp.unread(), 0);
    assert_eq!(world.sides[0].tcp.state(), State::Established);
    // The real one is believed.
    let side = &mut world.sides[0];
    side.tcp.receive(now, &packet(RST, theirs, 0), &[], &mut side.ring_in);
    assert_eq!(side.tcp.state(), State::Closed);
    assert!(!side.tcp.has_last_word());
}

#[test]
fn random_packets_never_break_the_rules_or_the_program() {
    let mut random = Random(77);
    for round in 0..400 {
        let mut world = connected();
        let mut data = noise(round, 1460);
        for _ in 0..300 {
            let now = world.now + random.below(SECOND);
            world.now = now;
            let side = &mut world.sides[(round % 2) as usize];
            let (ours, theirs) = side.tcp.numbers();
            let length = [0, 1, 500, 1460][random.below(4) as usize];
            let near = |random: &mut Random, number: u32| match random.below(4) {
                0 | 1 => number,
                2 => number.wrapping_add(random.below(3000) as u32).wrapping_sub(1500),
                _ => random.next() as u32,
            };
            let mut seg = Segment {
                flags: random.next() as u32 & 31 & if random.below(3) > 0 { 24 } else { 31 },
                sequence: near(&mut random, theirs),
                acknowledged: near(&mut random, ours),
                window: random.next() as u32 & 0xffff,
                report_count: random.below(5) as u32,
                length: length as u32,
                ..Segment::NOTHING
            };
            for report in &mut seg.reports {
                *report = [near(&mut random, ours), near(&mut random, ours)];
            }
            data[0] = random.next() as u8;
            side.tcp.receive(now, &seg, &data[..length], &mut side.ring_in);
            if random.below(4) == 0 {
                side.tcp.write(&mut side.ring_out, &data);
            }
            if random.below(8) == 0 {
                side.tcp.read(&side.ring_in, &mut [0; 700]);
            }
            match random.below(200) {
                0 => side.tcp.close(),
                1 => side.tcp.use_smaller(random.below(1500) as u32),
                _ => {}
            }
            side.tcp.watch(now);
            for i in 0.. {
                let seg = side.tcp.next(now, 1 << 16);
                if seg.flags == 0 {
                    break;
                }
                assert!(seg.length <= LIMIT && i < 200, "{seg:?}");
            }
        }
    }
}

#[test]
fn both_can_call_at_the_same_time() {
    let mut world = World::new(BAD, [1 << 17; 2], [50_000, 50_000], 9);
    world.sides[1].tcp.connect(SECOND, 5, LIMIT);
    world.until(60, World::is_complete);
    world.check();
}

#[test]
fn a_smaller_network_on_the_way_gets_smaller_packets() {
    let mut world = World::new(GOOD, [1 << 17; 2], [200_000, 0], 9);
    world.drop = Box::new(|_, seg| seg.length > 1000);
    world.until(2, |world| world.sides[0].tcp.state() == State::Established);
    world.step(100);
    world.sides[0].tcp.use_smaller(1000);
    let time = world.until(5, World::is_complete);
    assert!(time < SECOND, "{time}");
}

#[test]
fn small_pieces_travel_together() {
    let mut world = World::new(GOOD, [1 << 17; 2], [0, 0], 9);
    world.sides.iter_mut().for_each(|side| side.closes = false);
    world.until(2, |world| world.sides[1].tcp.state() == State::Established);
    let before = world.sent;
    for i in 0..1000 {
        world.sides[0].wants.push(i as u8);
        world.step(100);
    }
    world.until(2, World::is_complete);
    world.check();
    // 100 ms are ten round trips, so about ten packets and their answers.
    assert!(world.sent - before < 40, "{}", world.sent - before);
}

#[test]
fn what_ends_it_is_said_only_to_those_who_know_us() {
    let mut tcp = Tcp::CLOSED;
    tcp.connect(1, 100, LIMIT);
    tcp.next(1, 1 << 16);
    tcp.abort();
    assert!(!tcp.has_last_word());
    let hello = Greeting {
        ours: 5,
        theirs: 9,
        window: 100,
        most: 0,
        scale: NO_SCALE,
        can_report: false,
        limit: LIMIT,
    };
    tcp.accept(1, &hello, 0, 1 << 16);
    tcp.abort();
    assert!(tcp.has_last_word());
    let seg = tcp.next(1, 1 << 16);
    assert_eq!((seg.flags, seg.sequence, seg.acknowledged), (RST | ACK, 6, 10));
    assert!(!tcp.has_last_word());
    assert_eq!(tcp.next(1, 1 << 16).flags, 0);
}

/// Nobody knew the way for a moment when we wanted to acknowledge something. After that
/// has worked, the other side may be silent for as long as it likes.
#[test]
fn silence_is_fine_when_nothing_is_open() {
    let mut world = connected();
    // Until nobody has anything left to say.
    let end = world.now + SECOND;
    world.until(2, |world| world.now > end);
    let now = world.now;
    let side = &mut world.sides[0];
    let (_, theirs) = side.tcp.numbers();
    side.tcp.has_no_way(now);
    // Something that does not fit has to be answered.
    let odd = Segment { flags: RST, sequence: theirs.wrapping_add(9), ..Segment::NOTHING };
    side.tcp.receive(now, &odd, &[], &mut side.ring_in);
    assert_eq!(side.tcp.next(now, 1 << 16).flags, ACK);
    world.until(70, |world| world.now > now + 60 * SECOND);
    assert_eq!(world.sides[0].tcp.state(), State::Established);
}

/// The last word of a connection cannot be sent. Then it must not wait for ever.
#[test]
fn a_last_word_without_a_way_is_given_up() {
    let mut world = connected();
    let now = world.now;
    let tcp = &mut world.sides[0].tcp;
    tcp.abort();
    tcp.has_no_way(now);
    tcp.has_no_way(now + SECOND);
    assert!(tcp.has_last_word());
    tcp.has_no_way(now + 4 * SECOND);
    assert!(!tcp.has_last_word());
}

/// Both have everything, but all acknowledgements got lost, so both repeat their data.
/// What they answer must not look like an old packet to the other one.
#[test]
fn both_can_repeat_their_data_at_the_same_time() {
    let mut world = connected();
    for side in &mut world.sides {
        side.wants.extend([7; 5 * LIMIT as usize]);
    }
    world.step(500);
    world.cable.lost = 1000;
    let end = world.now + 900_000;
    world.until(1, |world| world.now > end);
    assert!(world.is_complete());
    assert!(world.sides.iter().all(|side| side.tcp.flying() > 0));
    world.cable.lost = 0;
    let time = world.until(40, |world| world.sides.iter().all(|side| side.tcp.flying() == 0));
    assert!(time < 2 * SECOND, "{time}");
    assert!(world.sides.iter().all(|side| side.tcp.state() == State::Established));
}

/// A late packet offers room from a time when less had been acknowledged. RFC 9293
/// section 3.10.7.4 says not to believe it.
#[test]
fn a_late_packet_offers_no_room() {
    let mut world = connected();
    let now = world.now;
    let side = &mut world.sides[0];
    let (ours, theirs) = side.tcp.numbers();
    let data = [0; 3 * LIMIT as usize];
    side.tcp.write(&mut side.ring_out, &data);
    while side.tcp.next(now, 1 << 16).flags != 0 {}
    let mut hear = |sequence: u32, acknowledged, window| {
        let seg = Segment { flags: ACK, sequence, acknowledged, window, ..Segment::NOTHING };
        side.tcp.receive(now, &seg, b"data", &mut side.ring_in);
    };
    // It took two packets and has no more room. This repeats some data, so its own number
    // is lower than that of the one which was sent before it and comes after it.
    hear(theirs, ours.wrapping_add(2 * LIMIT), 0);
    hear(theirs.wrapping_add(4), ours, 3 * LIMIT);
    side.tcp.write(&mut side.ring_out, &data);
    let mut sent = 0;
    loop {
        let seg = side.tcp.next(now, 1 << 16);
        if seg.flags == 0 {
            break;
        }
        sent += seg.length;
    }
    assert_eq!(sent, 0);
}

/// Readers that stop and go on, writers with any amount of data, both calling at once,
/// networks that get narrower, and every kind of cable. `CHOS_NET_CABLES` is how many.
#[test]
fn every_kind_of_cable_and_reader_works() {
    let count = std::env::var("CHOS_NET_CABLES").map_or(2000, |count| count.parse().unwrap());
    for seed in 0..count {
        let mut random = Random(seed * 7919);
        let cable = Cable {
            lost: random.below(60),
            repeated: random.below(60),
            late: random.below(200),
            delay: 100 + random.below(40_000),
        };
        let rooms = [0; 2].map(|_| 1 << (12 + random.below(6)));
        let lengths = [0; 2].map(|_| 1 + random.below(120_000) as usize);
        let mut world = World::new(cable, rooms, lengths, seed);
        for side in &mut world.sides {
            side.knows_reports = random.below(4) > 0;
            side.knows_scale = random.below(4) > 0;
        }
        if random.below(5) == 0 {
            world.sides[1].tcp.connect(SECOND, random.next() as u32, LIMIT);
        }
        let start = world.now;
        while !world.is_complete() {
            for side in &mut world.sides {
                if random.below(100) == 0 {
                    side.reads = random.below(3) > 0;
                }
                if random.below(3000) == 0 {
                    side.tcp.use_smaller(400 + random.below(1000) as u32);
                }
            }
            world.step(300 + random.below(700));
            assert!(world.now - start < 60 * SECOND, "seed {seed}: {:?}", world.sides[0].tcp);
        }
        world.check();
        world.sides.iter_mut().for_each(|side| side.reads = true);
        world.until(200, World::is_closed);
    }
}
