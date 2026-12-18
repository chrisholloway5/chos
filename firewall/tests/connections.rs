//! Following connections, their time limits, and floods.

mod common;
use common::*;

use chos_firewall::Direction::{Incoming, Outgoing as Out};
use chos_firewall::*;

const A: (&str, u16) = (ME, 4000);
const B: (&str, u16) = (WEB, 443);

fn out(flags: u8, sequence: u32, acknowledged: u32) -> Vec<u8> {
    tcp(A, B, Segment::new(flags, sequence, acknowledged))
}

fn back(flags: u8, sequence: u32, acknowledged: u32) -> Vec<u8> {
    tcp(B, A, Segment::new(flags, sequence, acknowledged))
}

#[test]
fn impossible_flags_are_refused() {
    let mut net = Net::open();
    net.rule(allow(Incoming));
    net.connect(BROWSER, A, B);
    let mut refused = 0;
    for flags in 0..64 {
        let reason = net.receive(BROWSER, &back(flags, 501, 101));
        let known = flags & (FIN | SYN | RST | ACK);
        let fine = [SYN, RST, ACK, SYN | ACK, RST | ACK, FIN | ACK].contains(&known);
        assert_eq!(reason != Reason::Damaged, fine, "{flags:#b}");
        refused += u32::from(!fine);
    }
    assert_eq!(refused, 40);
}

#[test]
fn bad_tcp_options_are_refused() {
    for (options, fine) in [
        ([1, 1, 1, 0], true),
        ([3, 3, 7, 0], true),
        ([3, 0, 0, 0], false), // Would never end.
        ([3, 1, 0, 0], false),
        ([3, 5, 0, 0], false), // Past the end.
        ([1, 1, 1, 3], false), // No room for its length.
    ] {
        let segment = Segment { options: &options, ..Segment::new(SYN, 1, 0) };
        let expected = if fine { Reason::Default } else { Reason::Damaged };
        assert_eq!(Net::open().send(BROWSER, &tcp(A, B, segment)), expected, "{options:?}");
    }
}

#[test]
fn only_a_request_starts_a_connection() {
    let mut net = Net::open();
    net.rule(allow(Incoming));
    for flags in [ACK, SYN | ACK, RST, RST | ACK, FIN | ACK] {
        assert_eq!(net.send(BROWSER, &out(flags, 1, 1)), Reason::NoConnection);
        assert_eq!(net.receive(BROWSER, &back(flags, 1, 1)), Reason::NoConnection);
    }
}

#[test]
fn the_first_answer_must_know_the_number() {
    for flags in [SYN | ACK, RST | ACK] {
        let mut net = Net::open();
        net.send(BROWSER, &out(SYN, 100, 0));
        for guess in [0, 99, 100, 102, 5000, u32::MAX] {
            assert_eq!(net.receive(BROWSER, &back(flags, 500, guess)), Reason::DoesNotFit);
        }
        assert_eq!(net.receive(BROWSER, &back(ACK, 500, 101)), Reason::DoesNotFit);
        assert_eq!(net.receive(BROWSER, &back(RST, 500, 0)), Reason::DoesNotFit);
        assert_eq!(net.send(BROWSER, &out(SYN, 100, 0)), Reason::Connection, "a repeat");
        assert_eq!(net.receive(BROWSER, &back(flags, 500, 101)), Reason::Connection);
    }
}

#[test]
fn packets_must_fit_the_window() {
    let mut net = Net::open();
    net.connect(BROWSER, A, B);
    // Both sides have room for 60,000 bytes.
    let mut check = |sequence: u32, ack: u32, fits: bool| {
        let expected = if fits { Reason::Connection } else { Reason::DoesNotFit };
        assert_eq!(net.receive(BROWSER, &back(ACK, sequence, ack)), expected, "{sequence} {ack}");
    };
    check(501, 101, true);
    check(501 + 60_001, 101, false); // No room for that.
    check(501u32.wrapping_sub(60_001), 101, false); // From long ago.
    check(501u32.wrapping_sub(60_000), 101, true);
    check(501, 102, false); // We never sent that.
    check(501, 101u32.wrapping_sub(66_001), false);
    check(501, 101u32.wrapping_sub(66_000), true);
    check(501 + 60_000, 101, true);
}

/// A whole conversation, with numbers that start over halfway.
#[test]
fn a_long_transfer_gets_through() {
    for scales in [Some([8, 7]), None] {
        let mut net = Net::open();
        let (mine, theirs) = (u32::MAX - 100_000, u32::MAX - 3);
        let options = scales.map(|[a, b]| [[3, 3, a, 0], [3, 3, b, 0]]);
        let options: [&[u8]; 2] = match &options {
            Some([a, b]) => [a, b],
            None => [&[], &[]],
        };
        let start = Segment { options: options[0], window: 60_000, ..Segment::new(SYN, mine, 0) };
        assert_eq!(net.send(BROWSER, &tcp(A, B, start)), Reason::Default);
        let number = mine.wrapping_add(1);
        let agree = Segment { options: options[1], ..Segment::new(SYN | ACK, theirs, number) };
        assert_eq!(net.receive(BROWSER, &tcp(B, A, agree)), Reason::Connection);

        // Scaled by 7 or 8 bits, 1,000 is about 128,000 or 256,000.
        let window = if scales.is_some() { 1000 } else { 60_000 };
        let room = if let Some([_, b]) = scales { 1000 << b } else { 60_000 };
        let data = [0x55; 1400];
        let (mut sent, mut answered) = (number, number);
        let reply = theirs.wrapping_add(1);
        let ours = |sequence, data| {
            tcp(A, B, Segment { data, window, ..Segment::new(ACK, sequence, reply) })
        };
        let yes = |number| tcp(B, A, Segment { window, ..Segment::new(ACK, reply, number) });
        assert_eq!(net.send(BROWSER, &ours(sent, &[])), Reason::Connection);
        assert_eq!(net.receive(BROWSER, &yes(sent)), Reason::Connection);
        for _ in 0..300 {
            // Fill the window, then confirm half of it.
            while sent.wrapping_sub(answered) + 1400 <= room {
                assert_eq!(net.send(BROWSER, &ours(sent, &data)), Reason::Connection);
                sent = sent.wrapping_add(1400);
            }
            // A packet that got lost is sent again.
            assert_eq!(net.send(BROWSER, &ours(answered, &data)), Reason::Connection);
            answered = answered.wrapping_add(sent.wrapping_sub(answered) / 2);
            assert_eq!(net.receive(BROWSER, &yes(answered)), Reason::Connection);
        }
        let far = sent.wrapping_add(room * 2);
        assert_eq!(net.send(BROWSER, &ours(far, &data)), Reason::DoesNotFit);
    }
}

#[test]
fn a_stranger_cannot_close_a_connection() {
    let mut net = Net::open();
    net.connect(BROWSER, A, B);
    // In the window, but not the exact number: our own code decides what it means.
    assert_eq!(net.receive(BROWSER, &back(RST, 700, 0)), Reason::Connection);
    assert_eq!(net.receive(BROWSER, &back(RST, 4_000_000, 0)), Reason::DoesNotFit);
    assert_eq!(net.receive(BROWSER, &back(SYN, 501, 0)), Reason::DoesNotFit);
    assert_eq!(net.receive(BROWSER, &back(SYN | ACK, 600, 101)), Reason::DoesNotFit);
    net.now += 3_600_000;
    assert_eq!(net.send(BROWSER, &out(ACK, 101, 501)), Reason::Connection, "still open");
    // The exact number does close it.
    assert_eq!(net.receive(BROWSER, &back(RST, 501, 0)), Reason::Connection);
    net.now += 10_000;
    assert_eq!(net.send(BROWSER, &out(ACK, 101, 501)), Reason::NoConnection);
}

#[test]
fn a_closed_connection_is_soon_forgotten() {
    let mut net = Net::open();
    net.connect(BROWSER, A, B);
    assert_eq!(net.send(BROWSER, &out(FIN | ACK, 101, 501)), Reason::Connection);
    assert_eq!(net.receive(BROWSER, &back(ACK, 501, 102)), Reason::Connection);
    net.now += 200_000;
    assert_eq!(net.receive(BROWSER, &back(FIN | ACK, 501, 102)), Reason::Connection);
    for _ in 0..9 {
        // Late packets still pass, but do not keep it open.
        assert_eq!(net.send(BROWSER, &out(ACK, 102, 502)), Reason::Connection);
        net.now += 1000;
    }
    net.now += 1000;
    assert_eq!(net.send(BROWSER, &out(ACK, 102, 502)), Reason::NoConnection);
    // The same ports can be used again at once.
    net.connect(BROWSER, A, B);
    net.send(BROWSER, &out(RST | ACK, 101, 501));
    net.connect(BROWSER, A, B);
}

#[test]
fn each_kind_of_connection_has_its_time() {
    let udp_out = udp(A, (WEB, 53), b"x");
    let udp_back = udp((WEB, 53), A, b"y");
    // Asked over TCP, with no answer.
    for (wait, reason) in [(29_999, Reason::Connection), (30_000, Reason::NoConnection)] {
        let mut net = Net::open();
        net.send(BROWSER, &out(SYN, 100, 0));
        net.now += wait;
        assert_eq!(net.receive(BROWSER, &back(SYN | ACK, 500, 101)), reason);
    }
    // Open over TCP.
    for (wait, reason) in [(7_439_999, Reason::Connection), (7_440_000, Reason::NoConnection)] {
        let mut net = Net::open();
        net.connect(BROWSER, A, B);
        net.now += wait;
        assert_eq!(net.receive(BROWSER, &back(ACK, 501, 101)), reason);
    }
    // UDP before and after an answer.
    for (answered, limit) in [(false, 30_000), (true, 180_000)] {
        for (wait, reason) in [(limit - 1, Reason::Connection), (limit, Reason::NotRequested)] {
            let mut net = Net::open();
            net.send(BROWSER, &udp_out);
            if answered {
                net.receive(BROWSER, &udp_back);
                net.send(BROWSER, &udp_out);
            }
            net.now += wait;
            assert_eq!(net.receive(BROWSER, &udp_back), reason);
        }
    }
    // Packets from outside alone cannot keep it open.
    let mut net = Net::open();
    net.send(BROWSER, &udp_out);
    for _ in 0..29 {
        net.now += 1000;
        assert_eq!(net.receive(BROWSER, &udp_back), Reason::Connection);
    }
    net.now += 1000;
    assert_eq!(net.receive(BROWSER, &udp_back), Reason::NotRequested);
}

#[test]
fn a_program_that_ended_leaves_nothing_behind() {
    let mut net = Net::open();
    net.connect(BROWSER, A, B);
    net.send(GAME, &udp((ME, 5), (WEB, 53), b"x"));
    net.send(BROWSER, &udp((ME, 6), (WEB, 53), b"x"));
    let first = &cut((ME, 6), (WEB, 53), 1, &[0; 2000], 1200);
    net.send(BROWSER, &first[0]);
    net.wall.program_ended(Program::NONE);
    assert_eq!(net.wall.connections(net.now, BROWSER), 2);
    net.wall.program_ended(BROWSER);
    assert_eq!(net.wall.connections(net.now, BROWSER), 0);
    assert_eq!(net.wall.connections(net.now, Program::NONE), 1);
    // Another program that gets the same port does not get its packets.
    assert_eq!(net.receive(SERVER, &back(ACK, 501, 101)), Reason::NoConnection);
    assert_eq!(net.send(BROWSER, &first[1]), Reason::NoFirstPiece);
}

/// How many of 1,000 new connections of a program succeed, out and in.
fn how_many(net: &mut Net, program: Program, reply: bool) -> u32 {
    let mut count = 0;
    for i in 0..1000u16 {
        let own = (ME, 10_000 + i);
        let reason = net.send(program, &tcp(own, B, Segment::new(SYN, 100, 0)));
        let answer = tcp(B, own, Segment::new(SYN | ACK, 500, 101));
        let fine = allowed(reason) && (!reply || allowed(net.receive(program, &answer)));
        count += u32::from(fine);
    }
    count
}

#[test]
fn one_program_cannot_use_up_the_table() {
    let mut net = Net::open();
    let mut refused = 0;
    for i in 0..60_000u32 {
        let own = (ME, 1 + i as u16);
        let start = net.send(GAME, &tcp(own, B, Segment::new(SYN, 100, 0)));
        if !allowed(start) {
            assert_eq!(start, Reason::TooManyConnections);
            refused += 1;
            continue;
        }
        net.receive(GAME, &tcp(B, own, Segment::new(SYN | ACK, 500, 101)));
        net.send(GAME, &tcp(own, B, Segment::new(ACK, 101, 501)));
    }
    let most = CONNECTIONS as u32 / 4;
    assert_eq!(net.wall.connections(net.now, GAME), most, "a quarter, and no more");
    assert_eq!(refused, 60_000 - most);
    assert_eq!(how_many(&mut net, BROWSER, true), 1000);
}

#[test]
fn one_program_cannot_use_up_the_table_with_udp() {
    let mut net = Net::open();
    for port in 1..60_000 {
        // Its own oldest ones make room, so it is never refused either.
        assert!(allowed(net.send(GAME, &udp((ME, port), (WEB, 53), b"x"))));
    }
    assert_eq!(net.wall.connections(net.now, GAME), CONNECTIONS as u32 / 4);
    assert_eq!(how_many(&mut net, BROWSER, true), 1000);
}

#[test]
fn a_flood_from_outside_cannot_use_up_the_table() {
    let mut net = Net::open();
    // Without a rule, it does not even get in.
    for i in 0..50_000u32 {
        let from = std::net::Ipv4Addr::from(0x0b00_0000 + i).to_string();
        let syn = tcp((&from, 999), (ME, 80), Segment::new(SYN, i, 0));
        assert_eq!(net.receive(SERVER, &syn), Reason::NotRequested);
    }
    assert_eq!(net.wall.connections(net.now, Program::NONE), 0);

    // A visitor that is already connected to an open port.
    let visitor = ("5.6.7.8", 1234);
    net.rule(Rule { direction: Incoming, ..allow(Incoming) });
    for (from, to, segment, ours) in [
        (visitor, (ME, 80), Segment::new(SYN, 100, 0), false),
        ((ME, 80), visitor, Segment::new(SYN | ACK, 500, 101), true),
        (visitor, (ME, 80), Segment::new(ACK, 101, 501), false),
    ] {
        let direction = if ours { Out } else { Incoming };
        assert_eq!(net.pass(SERVER, direction, &tcp(from, to, segment)).answer, Answer::Allow);
    }
    for i in 0..100_000u32 {
        let from = std::net::Ipv4Addr::from(0x0b00_0000 + i).to_string();
        let (port, program) = if i % 2 == 0 { (80, SERVER) } else { (81, GAME) };
        let syn = tcp((&from, 999), (ME, port), Segment::new(SYN, i, 0));
        let reason = net.receive(program, &syn);
        assert!(matches!(reason, Reason::Rule | Reason::TooManyConnections), "{reason:?}");
        if i % 10 == 0 {
            net.receive(program, &udp((&from, 999), (ME, port), b"x"));
        }
    }
    let used = net.wall.connections(net.now, Program::NONE);
    assert_eq!(used, CONNECTIONS as u32 / 4, "a quarter, and no more");
    let data = tcp(visitor, (ME, 80), Segment { data: b"hi", ..Segment::new(ACK, 101, 501) });
    assert_eq!(net.receive(SERVER, &data), Reason::Connection, "the visitor is still there");
    // Everyone can still connect, also the program under attack.
    assert_eq!(how_many(&mut net, BROWSER, true), 1000);
    net.wall.program_ended(BROWSER);
    assert_eq!(how_many(&mut net, SERVER, true), 1000);
}

#[test]
fn pieces_cannot_use_up_their_table() {
    let mut net = Net::open();
    net.send(GAME, &udp((ME, 5), (WEB, 53), b"x"));
    net.send(BROWSER, &udp((ME, 6), (WEB, 53), b"x"));
    let first = |port, id| cut((WEB, 53), (ME, port), id, &[0; 2000], 1200).remove(0);
    let fine = (0..1000).filter(|&id| allowed(net.receive(GAME, &first(5, id)))).count();
    assert_eq!(fine, 8);
    assert_eq!(net.receive(GAME, &first(5, 5000)), Reason::TooManyPieces);
    assert_eq!(net.receive(BROWSER, &first(6, 5000)), Reason::Connection);
}

/// Even many programs together only get blocked, never let through unseen. Only
/// open connections can fill the table: unanswered ones make room.
#[test]
fn a_full_table_blocks() {
    let mut net = Net::open();
    let mut full = 0;
    for program in 0..8 {
        for i in 0..8_000u16 {
            let own = (ME, 1 + i);
            let other = (NEAR, 1000 + program);
            let name = Program(100 + u32::from(program));
            let reason = net.send(name, &tcp(own, other, Segment::new(SYN, 100, 0)));
            let answer = tcp(other, own, Segment::new(SYN | ACK, 500, 101));
            if allowed(reason) {
                assert_eq!(net.receive(name, &answer), Reason::Connection);
                let done = tcp(own, other, Segment::new(ACK, 101, 501));
                assert_eq!(net.send(name, &done), Reason::Connection);
            } else {
                assert!(matches!(reason, Reason::TableFull | Reason::TooManyConnections));
                full += u32::from(reason == Reason::TableFull);
                assert_eq!(net.receive(Program::NONE, &answer), Reason::NoConnection);
            }
        }
    }
    assert!(full > 0);
    assert_eq!(net.wall.connections(net.now, Program::NONE), CONNECTIONS as u32);
    assert_eq!(how_many(&mut net, BROWSER, true), 0);
    net.now += 7_440_000;
    assert_eq!(net.wall.connections(net.now, Program::NONE), 0);
    assert_eq!(how_many(&mut net, BROWSER, true), 1000);
}
