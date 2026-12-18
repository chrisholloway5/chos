//! What programs notice: how connections and ports end, and what happens when many or
//! unfriendly visitors come at once.

use chos_firewall::{Direction, Protocol};

use super::pretend::{Kind, Random};
use super::router;
use super::whole::{NAUGHTY, OPEN, Pair, Pc, SECOND, TESTER, firewall};
use crate::gate::two;
use crate::network::{CONNECTIONS, Error, IpAddress};
use crate::packet::{Envelope, outer, read_tcp};
use crate::tcp::{ACK, RST, SYN, Segment};

pub const SERVER: IpAddress = IpAddress::v4(10, 77, 0, 11);

pub fn good(_: &mut Random, frame: Vec<u8>, arriving: &mut Vec<Vec<u8>>) {
    arriving.push(frame);
}

/// A connection that has carried a few bytes both ways.
pub fn connected(pair: &mut Pair) -> [crate::Handle; 2] {
    let server = pair.pcs[1].net.listen(TESTER, OPEN).unwrap();
    let client = pair.pcs[0].net.connect(TESTER, SERVER, OPEN).unwrap();
    let mut done = [false; 2];
    for _ in 0..20_000 {
        pair.step(good);
        for (i, handle) in [client, server].into_iter().enumerate() {
            let net = &mut pair.pcs[i].net;
            let _ = net.send(TESTER, handle, b"hello");
            done[i] |= matches!(net.receive(TESTER, handle, &mut [0; 100]), Ok(1..));
        }
        if done == [true; 2] {
            return [client, server];
        }
    }
    panic!("they never met");
}

/// The firewall only lets the last message out if it hears of the end after it.
#[test]
fn when_a_program_ends_the_other_side_hears_it_at_once() {
    let mut pair = Pair::new();
    let [_, server] = connected(&mut pair);
    let blocked = pair.pcs[0].net.gate.counts(Direction::Outgoing).1;
    pair.pcs[0].end(TESTER);
    // Until that message has left, nothing new can begin under the same name.
    assert_eq!(pair.pcs[0].net.listen(TESTER, OPEN), Err(Error::Busy));
    let mut resets = 0;
    for _ in 0..50 {
        pair.step(|_, frame, arriving| {
            if let Some((_, _, seg)) = outer(&frame).and_then(|ip| read_tcp(&frame, &ip)) {
                resets += seg.has(RST) as u32;
            }
            arriving.push(frame);
        });
    }
    // One more if something of theirs was still on its way.
    assert!((1..=2).contains(&resets), "{resets}");
    assert_eq!(pair.pcs[0].net.gate.counts(Direction::Outgoing).1, blocked);
    let mut rest = [0; 100];
    while let Ok(1..) = pair.pcs[1].net.receive(TESTER, server, &mut rest) {}
    assert_eq!(pair.pcs[1].net.receive(TESTER, server, &mut rest), Err(Error::Closed));
    assert!(pair.pcs[0].net.connection(0).is_none());
    assert_eq!(pair.pcs[0].net.gate.owner(Protocol::Tcp, OPEN), chos_firewall::Program::NONE);
    assert!(pair.pcs[0].net.listen(TESTER, OPEN).is_ok());
}

/// And if it cannot leave, because the other computer is gone, that is over soon too.
#[test]
fn a_program_that_ends_without_a_network_leaves_nothing_behind() {
    let mut pc = Pc::new(Kind::Virtio, 0x0a, firewall());
    pc.join();
    // Nobody has this address, so there is never a card to send to.
    pc.net.connect(TESTER, IpAddress::v4(10, 77, 0, 99), 80).unwrap();
    pc.end(TESTER);
    pc.with_router(4, |_| false);
    assert!(pc.net.connection(0).is_none());
    assert!(pc.net.open_port(TESTER, 0).is_ok());
}

/// The firewall still remembers for whom a closed port was used, so nobody else may have
/// it until then. The same program can have it back.
#[test]
fn a_closed_port_rests_before_somebody_else_gets_it() {
    let mut pc = Pc::new(Kind::Virtio, 0x0a, firewall());
    pc.join();
    let to = IpAddress::v4(10, 77, 0, 1);
    for protocol in [Protocol::Udp, Protocol::Tcp] {
        let open = |pc: &mut Pc, program| match protocol {
            Protocol::Udp => pc.net.open_port(program, OPEN),
            _ => pc.net.listen(program, OPEN),
        };
        let close = |pc: &mut Pc, program, handle| match protocol {
            Protocol::Udp => {
                // It closes only after what was queued has left.
                let _ = pc.net.send_to(program, handle, to, 9, b"last words");
                pc.net.close_port(program, handle).unwrap();
            }
            _ => pc.net.forget(program, handle).unwrap(),
        };
        let first = open(&mut pc, TESTER).unwrap();
        close(&mut pc, TESTER, first);
        pc.with_router(1, |_| false);
        assert_eq!(open(&mut pc, NAUGHTY), Err(Error::PortTaken));
        let again = open(&mut pc, TESTER).unwrap();
        // Used again, it does not become free in the middle of that.
        pc.with_router(1, |_| false);
        pc.bus.now += 241 * SECOND;
        pc.with_router(1, |_| false);
        assert_eq!(open(&mut pc, NAUGHTY), Err(Error::PortTaken));
        close(&mut pc, TESTER, again);
        pc.with_router(1, |_| false);
        assert_eq!(open(&mut pc, NAUGHTY), Err(Error::PortTaken));
        pc.bus.now += 241 * SECOND;
        pc.with_router(1, |_| false);
        let other = open(&mut pc, NAUGHTY).unwrap();
        close(&mut pc, NAUGHTY, other);
        // A program that has stopped needs nothing any more.
        pc.end(NAUGHTY);
        assert!(open(&mut pc, TESTER).is_ok());
        pc.end(TESTER);
    }
}

/// A packet to our PC from a made-up computer behind the router.
pub fn knock(pc: &Pc, from: IpAddress, from_port: u16, seg: &Segment) -> Vec<u8> {
    let to = pc.net.addresses().iter().find(|own| own.address.is_v4()).unwrap().address;
    let envelope = Envelope { from_card: router::CARD, to_card: pc.bus.address, from, to };
    let mut frame = vec![0; 1514];
    let length = envelope.tcp(&mut frame, [from_port, OPEN], seg, &[0; 4096]);
    frame.truncate(length);
    frame
}

pub const HELLO: Segment =
    Segment { flags: SYN, sequence: 1000, window: 60_000, ..Segment::NOTHING };

/// Thousands knock and never say another word, while one real visitor wants to come in.
#[test]
fn a_crowd_at_the_door_does_not_keep_a_visitor_out() {
    let mut pair = Pair::new();
    let mut random = Random(4);
    let server = pair.pcs[1].net.listen(TESTER, OPEN).unwrap();
    // Two at first, for ever silent, with only one place to wait at.
    for port in [1, 2] {
        let frame = knock(&pair.pcs[1], IpAddress::v4(203, 0, 113, 5), port, &HELLO);
        pair.pcs[1].bus.inbox.push_back(frame);
    }
    let mut client = None;
    let mut knocks = 0;
    for step in 0..60_000 {
        pair.step(good);
        let pc = &mut pair.pcs[1];
        for _ in 0..2 {
            let from = IpAddress::v4(198, 18, random.next() as u8, random.below(250) as u8 + 1);
            let frame = knock(pc, from, random.next() as u16 | 1, &HELLO);
            pc.bus.inbox.push_back(frame);
            knocks += 1;
        }
        // Nobody among them took the place of the program.
        let mut got = [0; 4];
        match pc.net.receive(TESTER, server, &mut got) {
            Ok(4) => {
                println!("in after {step} steps of 0.2 ms, {knocks} others knocked");
                assert_eq!(got, *b"good");
                assert!(pc.net.connections.visitors.count() > 8);
                return;
            }
            other => assert_eq!(other, Ok(0)),
        }
        if step == 200 {
            client = pair.pcs[0].net.connect(TESTER, SERVER, OPEN).ok();
        }
        if let Some(client) = client {
            let _ = pair.pcs[0].net.send(TESTER, client, b"good");
        }
    }
    panic!("the real visitor did not get in");
}

/// Without our answer nobody can finish the greeting, so a false sender gets nowhere.
#[test]
fn guessing_our_number_does_not_open_the_door() {
    let mut pc = Pc::new(Kind::Virtio, 0x0b, firewall());
    pc.join();
    let server = pc.net.listen(TESTER, OPEN).unwrap();
    let from = IpAddress::v4(203, 0, 113, 5);
    let mut random = Random(6);
    pc.bus.inbox.push_back(knock(&pc, from, 99, &HELLO));
    pc.with_router(1, |_| false);
    for _ in 0..3000 {
        let guess = Segment {
            flags: ACK,
            sequence: 1001,
            acknowledged: random.next() as u32,
            length: 10,
            ..HELLO
        };
        pc.bus.inbox.push_back(knock(&pc, from, 99, &guess));
        pc.step(100);
        assert_eq!(pc.net.receive(TESTER, server, &mut [0; 4]), Ok(0));
    }
    assert_eq!(pc.net.state(TESTER, server), Ok(crate::tcp::State::Listen));
}

/// More visitors than places, one after the other: those that are over make room.
#[test]
fn many_short_visits_fit_into_a_few_places() {
    let mut pair = Pair::new();
    let mut visits = 0;
    let mut ends: [Option<crate::Handle>; 2] = [None; 2];
    for _ in 0..400_000 {
        pair.step(good);
        if ends[1].is_none() {
            ends[1] = pair.pcs[1].net.listen(TESTER, OPEN).ok();
        }
        if ends[0].is_none() && ends[1].is_some() {
            ends[0] = pair.pcs[0].net.connect(TESTER, SERVER, OPEN).ok();
            if let Some(client) = ends[0] {
                let _ = pair.pcs[0].net.send(TESTER, client, b"x");
            }
        }
        let [Some(client), Some(server)] = ends else { continue };
        let _ = pair.pcs[0].net.send(TESTER, client, b"x");
        if matches!(pair.pcs[1].net.receive(TESTER, server, &mut [0; 9]), Ok(1..)) {
            pair.pcs[1].net.forget(TESTER, server).unwrap();
            pair.pcs[0].net.forget(TESTER, client).unwrap();
            ends = [None; 2];
            visits += 1;
            if visits == 10 * CONNECTIONS {
                return;
            }
        }
    }
    panic!("only {visits} visits");
}

/// Something on the way only takes packets of 1000 bytes, and says so.
#[test]
fn a_narrow_network_on_the_way_is_found_out() {
    let mut pair = Pair::new();
    let [client, server] = connected(&mut pair);
    let data = vec![7; 100_000];
    let (mut sent, mut got, mut refused) = (0, 0, 0);
    for step in 0..50_000 {
        let net = &mut pair.pcs[0].net;
        sent += net.send(TESTER, client, &data[sent..]).unwrap();
        let mut back = Vec::new();
        pair.step(|_, frame, arriving| {
            if frame.len() <= 1014 || two(&frame, 12) != 0x0800 {
                arriving.push(frame);
                return;
            }
            refused += 1;
            let mut body = vec![3, 4, 0, 0, 0, 0, 1000u16.to_be_bytes()[0], 1000u16 as u8];
            body.extend(&frame[14..14 + 28]);
            let mut error = [&frame[6..12], &router::CARD, &[8, 0, 0x45, 0]].concat();
            error.extend((20 + body.len() as u16).to_be_bytes());
            error.extend([0, 0, 0, 0, 64, 1, 0, 0, 10, 77, 0, 1]);
            error.extend(&frame[26..30]);
            error.extend(body);
            error.resize(60.max(error.len()), 0);
            super::whole::repair(&mut error);
            back.push(error);
        });
        pair.pcs[0].bus.inbox.extend(back);
        while let Ok(count @ 1..) = pair.pcs[1].net.receive(TESTER, server, &mut [0; 5000]) {
            got += count;
        }
        if got >= data.len() {
            println!("{refused} packets were too large, done after {step} steps of 0.2 ms");
            assert!((1..40).contains(&refused));
            return;
        }
    }
    panic!("{got} bytes arrived, {refused} packets were refused");
}
