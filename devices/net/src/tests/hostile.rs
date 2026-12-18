//! Attacks that an independent review tried, and what they must not achieve.

use chos_firewall::Direction;

use super::pretend::{Kind, Random};
use super::programs::{HELLO, SERVER, connected, good, knock};
use super::router;
use super::whole::{NAUGHTY, OPEN, Pair, Pc, SECOND, TESTER, change, firewall};
use crate::network::{CONNECTIONS, Error, IpAddress};
use crate::packet::{outer, read_tcp};
use crate::tcp::{ACK, Segment};

fn is_arp(frame: &[u8]) -> bool {
    frame[12..14] == [8, 6]
}

/// Addresses of our own cable that nobody has. They cost a stranger nothing.
#[test]
fn visitors_who_do_not_exist_are_forgotten() {
    let mut pc = Pc::new(Kind::Virtio, 0x0b, firewall());
    pc.join();
    pc.net.listen(TESTER, OPEN).unwrap();
    for last in 100..200 {
        pc.bus.inbox.push_back(knock(&pc, IpAddress::v4(10, 77, 0, last), 99, &HELLO));
    }
    pc.with_router(60, |_| false);
    let mut asked = 0;
    for _ in 0..20_000 {
        for frame in pc.step(1000) {
            asked += is_arp(&frame) as u32;
            pc.bus.inbox.extend(router::answer(&frame));
        }
    }
    println!("{} visitors, {asked} questions in 20 s", pc.net.connections.visitors.count());
    assert_eq!(pc.net.connections.visitors.count(), 0);
    assert!(asked < 10, "{asked}");
}

/// The same, while we use the router, or while only visitors from far away need it.
#[test]
fn visitors_who_do_not_exist_do_not_hide_the_router() {
    for we_call in [true, false] {
        let mut pc = Pc::new(Kind::Virtio, 0x0b, firewall());
        pc.join();
        pc.net.listen(TESTER, OPEN).unwrap();
        let far = IpAddress::v4(203, 0, 113, 5);
        let mut random = Random(3);
        let mut sent = 0;
        let mut late = std::collections::VecDeque::from(vec![Vec::new(); 3]);
        for round in 0..3000 {
            for _ in 0..40 {
                let from = IpAddress::v4(10, 77, 0, 20 + random.below(200) as u8);
                pc.bus.inbox.push_back(knock(&pc, from, random.next() as u16 | 1, &HELLO));
            }
            if round % 100 == 0 && we_call {
                pc.net.connect(TESTER, far, 80).ok();
            } else if round % 100 == 0 {
                pc.bus.inbox.push_back(knock(&pc, far, round + 1, &HELLO));
            }
            pc.bus.inbox.extend(late.pop_front().unwrap());
            late.push_back(Vec::new());
            for frame in pc.step(1000) {
                late[2].extend(router::answer(&frame));
                sent += outer(&frame).is_some_and(|ip| ip.to == far) as u32;
            }
        }
        // A crowd may push out some visitors, but not all of them.
        assert!(sent >= 16, "we call: {we_call}, {sent} packets");
    }
}

/// Somebody who vanishes must not keep one of our places for ever.
#[test]
fn a_computer_that_vanishes_gives_its_place_back() {
    for quiet in [0, 50, 100] {
        let mut pair = Pair::new();
        let [client, _] = connected(&mut pair);
        let pc = &mut pair.pcs[0];
        pc.bus.now += quiet * SECOND;
        pc.net.send(TESTER, client, b"are you there?").unwrap();
        pc.with_router(100, |_| false);
        while let Ok(1..) = pc.net.receive(TESTER, client, &mut [0; 99]) {}
        assert_eq!(pc.net.receive(TESTER, client, &mut [0; 99]), Err(Error::Closed));
        pc.net.forget(TESTER, client).unwrap();
        pc.with_router(100, |_| false);
        assert!(pc.net.connection(0).is_none(), "quiet for {quiet} s: still there");
    }
}

/// Visitors who are served but never say goodbye.
#[test]
fn visitors_who_never_leave_do_not_keep_others_out() {
    let mut pc = Pc::new(Kind::Virtio, 0x0b, firewall());
    pc.join();
    let from = IpAddress::v4(203, 0, 113, 5);
    let mut served = 0;
    for visit in 0..3 * CONNECTIONS as u16 {
        let Ok(handle) = pc.net.listen(TESTER, OPEN) else { break };
        let mut next = Segment { flags: ACK, sequence: 1001, length: 4, ..HELLO };
        pc.bus.inbox.push_back(knock(&pc, from, 100 + visit, &HELLO));
        for _ in 0..50 {
            for frame in pc.step(1000) {
                pc.bus.inbox.extend(router::answer(&frame));
                let Some(ip) = outer(&frame) else { continue };
                if ip.to != from {
                    continue;
                }
                let (_, _, seg) = read_tcp(&frame, &ip).unwrap();
                next.acknowledged =
                    seg.sequence.wrapping_add(seg.length + (seg.flags & 3 != 0) as u32);
                pc.bus.inbox.push_back(knock(&pc, from, 100 + visit, &next));
                (next.sequence, next.length) = (1005, 0);
            }
            if pc.net.receive(TESTER, handle, &mut [0; 9]) == Ok(4) {
                pc.net.send(TESTER, handle, b"bye").unwrap();
                pc.net.forget(TESTER, handle).unwrap();
                served += 1;
            }
        }
    }
    assert_eq!(served, 3 * CONNECTIONS);
}

/// What a program sent before it closed the connection still arrives, even if the program
/// ends right after that.
#[test]
fn what_was_sent_before_the_end_still_arrives() {
    let mut pair = Pair::new();
    let [client, server] = connected(&mut pair);
    for _ in 0..200 {
        pair.step(good);
    }
    while let Ok(1..) = pair.pcs[1].net.receive(TESTER, server, &mut [0; 99]) {}
    let data = vec![7; 50_000];
    assert_eq!(pair.pcs[0].net.send(TESTER, client, &data), Ok(data.len()));
    pair.pcs[0].net.forget(TESTER, client).unwrap();
    pair.pcs[0].end(TESTER);
    let mut got = 0;
    let mut end = Ok(0);
    for _ in 0..5000 {
        pair.step(good);
        end = pair.pcs[1].net.receive(TESTER, server, &mut [0; 9999]);
        got += end.unwrap_or(0);
    }
    assert_eq!((got, end), (data.len(), Err(Error::Closed)));
}

/// Single messages of a program that has ended belong to nobody any more.
#[test]
fn an_ended_program_sends_no_more_messages() {
    let mut pc = Pc::new(Kind::Virtio, 0x0b, firewall());
    pc.join();
    let port = pc.net.open_port(TESTER, 5000).unwrap();
    pc.net.send_to(TESTER, port, IpAddress::v4(10, 77, 0, 1), 53, b"secret").unwrap();
    pc.end(TESTER);
    let blocked = pc.net.gate.counts(Direction::Outgoing).1;
    for _ in 0..100 {
        assert!(pc.step(1000).is_empty());
    }
    // Not even an attempt.
    assert_eq!(pc.net.gate.counts(Direction::Outgoing).1, blocked);
}

/// Whatever was done to them, and although the other computer is gone afterwards, all
/// places come back.
#[test]
fn nothing_is_left_after_a_hostile_network() {
    let mut pair = Pair::new();
    let mut worked = 0;
    for round in 0..40 {
        let mut servers = Vec::new();
        let mut clients = Vec::new();
        for _ in 0..6 {
            servers.extend(pair.pcs[1].net.listen(TESTER, OPEN));
            clients.extend(pair.pcs[0].net.connect(TESTER, SERVER, OPEN));
        }
        for _ in 0..300 {
            pair.step(|random, frame, arriving| {
                for _ in 0..3 {
                    arriving.push(change(random, &frame));
                }
                if random.below(20) > 0 {
                    arriving.push(frame);
                }
            });
            for (pc, handles) in pair.pcs.iter_mut().zip([&clients, &servers]) {
                for handle in handles {
                    let _ = pc.net.send(TESTER, *handle, &[7; 500]);
                    worked += pc.net.receive(TESTER, *handle, &mut [0; 3000]).unwrap_or(0);
                }
            }
        }
        for (pc, handles) in pair.pcs.iter_mut().zip([clients, servers]) {
            for handle in handles {
                // Some read to the end, and some are in a hurry.
                let _ = match round % 2 {
                    0 => pc.net.close(TESTER, handle),
                    _ => Ok(()),
                };
                pc.net.forget(TESTER, handle).unwrap();
            }
            pc.bus.now += round % 4 * 20 * SECOND;
        }
    }
    assert!(worked > 100_000, "{worked}");
    for pc in &mut pair.pcs {
        pc.with_router(130, |_| false);
        assert!((0..CONNECTIONS).all(|at| pc.net.connection(at).is_none()));
        assert_eq!(pc.net.connections.visitors.count(), 0);
    }
}

/// The last bytes of a program that ended are still on their way when others need all
/// places. The firewall must hear of the end all the same.
#[test]
fn a_crowd_does_not_hide_the_end_of_a_program() {
    let mut pair = Pair::new();
    let [_, server] = connected(&mut pair);
    let net = &mut pair.pcs[1].net;
    net.forget(TESTER, server).unwrap();
    pair.pcs[1].end(TESTER);
    // The other side got all of it, but does not say goodbye.
    for _ in 0..300 {
        pair.step(good);
    }
    let pc = &mut pair.pcs[1];
    while pc.net.connect(NAUGHTY, IpAddress::v4(203, 0, 113, 5), 80).is_ok() {}
    pc.end(NAUGHTY);
    for _ in 0..50_000 {
        pair.step(good);
    }
    // Otherwise the port would have to rest for some minutes.
    assert!(pair.pcs[1].net.listen(NAUGHTY, OPEN).is_ok());
}
