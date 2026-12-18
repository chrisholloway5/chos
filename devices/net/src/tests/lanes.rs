//! Many lanes at once, here one after the other. `gpu/` runs them on the GPU.

use std::collections::BTreeMap;

use chos_firewall::{Direction, Firewall, Reason};

use super::pretend::Random;
use super::whole::{OPEN, TESTER, firewall, repair};
use crate::Handle;
use crate::address::Cidr;
use crate::lanes::{Common, FRAMES, Frame, Lane, Marks, sort};
use crate::network::{Error, IpAddress, Secrets};
use crate::packet::{Envelope, outer, read_tcp};
use crate::tcp::{ACK, FIN, SYN, Segment};

const CARD: [u8; 6] = [2, 0, 0, 0, 0, 1];
const ROUTER: [u8; 6] = [2, 0, 0, 0, 0, 2];
const US: IpAddress = IpAddress::v4(10, 0, 0, 1);

fn zeroed<T>() -> Box<T> {
    // SAFETY: only used for lanes and marks, whose descriptions say that all zero is fine.
    unsafe { Box::new_zeroed().assume_init() }
}

fn common() -> Common {
    let cidr = Cidr { address: US, bits: 8, retiring: false };
    let visitors: Vec<_> = (0..32).map(|i| (IpAddress::v4(10, 0, 1, i), ROUTER)).collect();
    Common::fixed(CARD, cidr, Secrets([1, 2, 3, 4]), &visitors)
}

/// A packet from a made-up visitor. Its data says which piece it is.
fn frame(visitor: u16, seg: &Segment, data: &[u8]) -> Frame {
    let from = IpAddress::v4(10, 0, 1, visitor as u8 % 32);
    let envelope = Envelope { from_card: ROUTER, to_card: CARD, from, to: US };
    let mut ring = vec![0; 4096];
    ring[..data.len()].copy_from_slice(data);
    let mut bytes = [0; 1514];
    let seg = Segment { at: 0, length: data.len() as u32, ..*seg };
    let length = envelope.tcp(&mut bytes, [1000 + visitor, OPEN], &seg, &ring) as u32;
    Frame { length, bytes }
}

struct World {
    common: Common,
    lanes: Vec<(Box<Lane>, Box<Firewall>)>,
    marks: Vec<Marks>,
    now: u64,
}

impl World {
    fn new(count: usize) -> World {
        let mut lanes = Vec::new();
        for _ in 0..count {
            let mut wall = firewall();
            wall.add_address(US.wall(), 8).unwrap();
            lanes.push((zeroed(), wall));
        }
        let marks = (0..count).map(|_| *zeroed::<Marks>()).collect();
        World { common: common(), lanes, marks, now: 1_000_000 }
    }

    /// One batch. Returns the answers by visitor.
    fn batch(
        &mut self,
        frames: &[Frame],
        mut act: impl FnMut(usize, &mut Lane),
    ) -> BTreeMap<u16, Vec<(Segment, Vec<u8>)>> {
        // Backwards, because on the GPU this has no order either.
        for (i, frame) in frames.iter().enumerate().rev() {
            sort(&self.common, frame, i, &self.marks);
        }
        self.now += 1000;
        let mut answers = BTreeMap::<u16, Vec<_>>::new();
        for (i, (lane, wall)) in self.lanes.iter_mut().enumerate() {
            let mut output = vec![Frame { length: 0, bytes: [0; 1514] }; 200];
            let mut sent = 0;
            lane.begin(&self.common, self.now);
            let marks = &mut self.marks[i];
            while !lane.hear(&self.common, wall, frames, marks, &mut output, &mut sent) {}
            act(i, lane);
            lane.finish(&self.common, wall, &mut output, &mut sent);
            for frame in &output[..sent] {
                let bytes = &frame.bytes[..frame.length as usize];
                let ip = outer(bytes).expect("IP");
                let (_, to, seg) = read_tcp(bytes, &ip).expect("TCP");
                // A changed frame may have come from any port.
                let Some(visitor) = to.checked_sub(1000) else { continue };
                let data = bytes[seg.at as usize..(seg.at + seg.length) as usize].to_vec();
                answers.entry(visitor).or_default().push((seg, data));
            }
        }
        answers
    }
}

const HELLO: Segment = Segment { flags: SYN, sequence: 99, window: 60_000, ..Segment::NOTHING };

#[test]
fn every_connection_stays_in_order_in_its_lane() {
    const LANES: usize = 8;
    const VISITORS: u16 = 40;
    const PIECES: u32 = 12;
    let mut world = World::new(LANES);
    let mut waiting: Vec<Vec<Handle>> = vec![Vec::new(); LANES];
    world.batch(&[], |i, lane| {
        waiting[i].extend(std::iter::from_fn(|| lane.listen(TESTER, OPEN).ok()));
    });
    assert!(waiting.iter().all(|lane| lane.len() == crate::network::CONNECTIONS));
    let hellos: Vec<_> = (0..VISITORS).map(|visitor| frame(visitor, &HELLO, &[])).collect();
    let greetings = world.batch(&hellos, |_, _| {});
    assert_eq!(greetings.len(), VISITORS as usize);
    // All pieces of all visitors in one batch, mixed, but each in its own order.
    let mut random = Random(3);
    let mut next = [0; VISITORS as usize];
    let mut frames = Vec::new();
    while next.iter().any(|next| *next < PIECES) {
        let visitor = random.below(VISITORS as u64) as u16;
        let piece = &mut next[visitor as usize];
        if *piece < PIECES {
            let acknowledged = greetings[&visitor][0].0.sequence.wrapping_add(1);
            let is_last = *piece + 1 == PIECES;
            let flags = ACK | if is_last { FIN } else { 0 };
            let seg = Segment { flags, sequence: 100 + *piece * 4, acknowledged, ..HELLO };
            frames.push(frame(visitor, &seg, &[visitor as u8, *piece as u8, 0, 0]));
            *piece += 1;
        }
    }
    let mut got = BTreeMap::new();
    let mut used = 0;
    let answers = world.batch(&frames, |i, lane| {
        let before = got.len();
        for handle in &waiting[i] {
            let mut data = [0; 4096];
            let count = lane.receive(TESTER, *handle, &mut data).unwrap();
            if count > 0 {
                got.insert(data[0] as u16, data[..count].to_vec());
                assert_eq!(lane.send(TESTER, *handle, &data[..1]), Ok(1));
                lane.forget(TESTER, *handle).unwrap();
            }
        }
        used += (got.len() > before) as usize;
    });
    assert!(used > LANES / 2, "only {used} lanes had anything to do");
    for visitor in 0..VISITORS {
        let expected: Vec<u8> =
            (0..PIECES).flat_map(|piece| [visitor as u8, piece as u8, 0, 0]).collect();
        assert_eq!(got[&visitor], expected);
        let (last, data) = answers[&visitor].last().unwrap();
        assert_eq!(last.acknowledged, 100 + PIECES * 4 + 1);
        assert!(last.has(FIN) && data == &[visitor as u8], "{visitor}: {last:?}");
    }
}

#[test]
fn every_mark_is_found_once_and_in_order() {
    let common = common();
    let one = [*zeroed::<Marks>()];
    let mut random = Random(1);
    let hello = frame(1, &HELLO, &[]);
    let mut list: Vec<_> = (0..500).map(|_| random.below(FRAMES as u64) as usize).collect();
    for index in &list {
        assert!(sort(&common, &hello, *index, &one));
    }
    list.sort();
    list.dedup();
    let [mut marks] = one;
    let found: Vec<_> = std::iter::from_fn(|| marks.take()).collect();
    assert_eq!(found, list);
}

#[test]
fn hostile_frames_end_nowhere() {
    let mut world = World::new(4);
    let mut waiting = Vec::new();
    world.batch(&[], |_, lane| waiting.push(lane.listen(TESTER, OPEN).unwrap()));
    let mut random = Random(12);
    let mut marked = 0;
    for _ in 0..300 {
        let mut frames = Vec::new();
        for visitor in 0..40 {
            let flags = random.next() as u32 & 63;
            let seg = Segment {
                flags,
                sequence: 99 + random.below(3) as u32,
                acknowledged: random.next() as u32,
                window: random.next() as u32 & 0xffff,
                ..HELLO
            };
            let mut frame = frame(visitor, &seg, &[1; 30]);
            for _ in 0..random.below(4) {
                let at = random.below(90) as usize;
                frame.bytes[at] = random.next() as u8;
            }
            if random.below(2) == 0 {
                repair(&mut frame.bytes[..frame.length as usize]);
            }
            if random.below(9) == 0 {
                // Even a length that no frame can have.
                frame.length = random.next() as u32 >> random.below(32);
            }
            marked += sort(&world.common, &frame, 0, &[*zeroed::<Marks>()]) as u32;
            frames.push(frame);
        }
        world.batch(&frames, |i, lane| {
            // Without our number, nobody gets in.
            assert_eq!(lane.receive(TESTER, waiting[i], &mut [0; 9]), Ok(0));
            assert_eq!(
                lane.receive(super::whole::NAUGHTY, waiting[i], &mut []),
                Err(Error::NotYours)
            );
        });
    }
    let blocked: u64 = world
        .lanes
        .iter()
        .flat_map(|(_, wall)| Reason::ALL.iter().map(|why| wall.count(Direction::Incoming, *why)))
        .sum();
    assert!(marked > 6000 && blocked > 3000);
    println!("{marked} of 12000 were marked, the firewalls stopped {blocked}");
}

/// One thread has little time on a GPU, so a flood for one lane is cut into parts.
#[test]
fn a_flood_for_one_lane_is_handled_in_parts() {
    for allowed in [false, true] {
        let mut world = World::new(1);
        world.batch(&[], |_, lane| {
            lane.listen(TESTER, OPEN).unwrap();
        });
        let mut one = frame(1, &HELLO, &[]);
        // Otherwise the firewall drops it, for its checksum.
        one.bytes[50] ^= !allowed as u8;
        let frames = vec![one; 1000];
        for (i, frame) in frames.iter().enumerate() {
            sort(&world.common, frame, i, &world.marks);
        }
        let (lane, wall) = &mut world.lanes[0];
        let (mut calls, mut all) = (0, 0);
        loop {
            let mut output = vec![Frame { length: 0, bytes: [0; 1514] }; 64];
            let mut sent = 0;
            let marks = &mut world.marks[0];
            calls += 1;
            let is_done = lane.hear(&world.common, wall, &frames, marks, &mut output, &mut sent);
            all += sent;
            if is_done {
                break;
            }
        }
        assert!((15..=20).contains(&calls), "{calls} calls");
        assert_eq!(all > 0, allowed);
    }
}

/// Strangers on our own cable whose cards nobody knows must not push out the cards that
/// everybody else is reached with. A lane cannot ask for them again by itself.
#[test]
fn strangers_do_not_push_out_the_known_cards() {
    let mut world = World::new(1);
    let mut handles = Vec::new();
    world.batch(&[], |_, lane| handles.extend(lane.listen(TESTER, OPEN)));
    for round in 0..20 {
        let strangers: Vec<_> = (0..60)
            .map(|i| {
                let envelope = Envelope {
                    from_card: ROUTER,
                    to_card: CARD,
                    from: IpAddress::v4(10, 9, round, i),
                    to: US,
                };
                let mut bytes = [0; 1514];
                let length = envelope.tcp(&mut bytes, [9, OPEN], &HELLO, &[0]) as u32;
                Frame { length, bytes }
            })
            .collect();
        world.batch(&strangers, |_, _| {});
    }
    let hellos: Vec<_> = (0..32).map(|visitor| frame(visitor, &HELLO, &[])).collect();
    assert_eq!(world.batch(&hellos, |_, _| {}).len(), 32);
}
