//! Attacks that once worked. Each of these got something through, or shut
//! someone out, before it was fixed.

mod common;
use common::*;

use chos_abi::call::Status;
use chos_abi::capability::Capability;
use chos_firewall::Direction::{Incoming, Outgoing as Out};
use chos_firewall::*;

fn stranger(n: u32) -> String {
    std::net::Ipv4Addr::from(0x0b00_0000 + n).to_string()
}

fn syn(from: (&str, u16), to: (&str, u16), sequence: u32) -> Vec<u8> {
    tcp(from, to, Segment::new(SYN, sequence, 0))
}

/// Pieces of a message only showed that its first piece was allowed, also after
/// the owner had blocked the program.
#[test]
fn a_new_block_also_stops_the_rest_of_a_message() {
    for (me, web) in [(ME, WEB), (ME6, WEB6)] {
        let mut net = Net::open();
        net.send(BROWSER, &udp((me, 4000), (web, 53), b"x"));
        let ours = cut((me, 4000), (web, 53), 7, &[7; 3000], 1200);
        let theirs = cut((web, 53), (me, 4000), 8, &[7; 3000], 1200);
        assert_eq!(net.send(BROWSER, &ours[0]), Reason::Connection);
        assert_eq!(net.receive(BROWSER, &theirs[0]), Reason::Connection);
        net.rule(Rule { program: BROWSER, ..block(Out) });
        assert_eq!(net.send(BROWSER, &ours[1]), Reason::NoFirstPiece);
        assert_eq!(net.receive(BROWSER, &theirs[1]), Reason::NoFirstPiece);
        // The same when a rule ends, or the network is no longer trusted.
        let mut net = Net::new();
        net.wall.set_network(&OWNER, Network::Private).unwrap();
        net.rule(Rule { on_public: false, ..allow(Incoming) });
        assert_eq!(net.receive(SERVER, &theirs[0]), Reason::Rule);
        net.wall.set_network(&OWNER, Network::Public).unwrap();
        assert_eq!(net.receive(SERVER, &theirs[1]), Reason::NoFirstPiece);
        net.wall.add_rule(net.now, &OWNER, &allow(Incoming), 100).unwrap();
        assert!(allowed(net.receive(SERVER, &theirs[0])));
        net.now += 100;
        assert_eq!(net.receive(SERVER, &theirs[1]), Reason::NoFirstPiece);
    }
}

/// An error message can carry any bytes its sender likes. A blocked computer could
/// keep sending those for as long as the connection was remembered.
#[test]
fn a_new_block_also_stops_error_messages() {
    for (me, web) in [(ME, WEB), (ME6, WEB6)] {
        let sent = udp((me, 4000), (web, 53), b"hello");
        let mut net = Net::open();
        net.send(BROWSER, &sent);
        assert_eq!(net.receive(BROWSER, &unreachable(web, me, &sent)), Reason::Connection);
        net.rule(Rule { program: GAME, ..block(Out) });
        assert_eq!(net.receive(BROWSER, &unreachable(web, me, &sent)), Reason::Connection);
        net.rule(Rule { program: BROWSER, ..block(Out) });
        assert_eq!(net.receive(BROWSER, &unreachable(web, me, &sent)), Reason::BlockRule);
        assert_eq!(net.wall.connections(net.now, BROWSER), 0);
        // chos must not answer about it either.
        let mut net = Net::new();
        let id = net.rule(allow(Incoming));
        let theirs = udp((web, 53), (me, 4000), b"hello");
        assert_eq!(net.receive(SERVER, &theirs), Reason::Rule);
        net.wall.remove_rule(&OWNER, id).unwrap();
        let error = unreachable(me, web, &theirs);
        assert_eq!(net.send(Program::SYSTEM, &error), Reason::NotRequested);
    }
}

/// Whoever asks a whole group takes answers from anyone near, but a block still
/// beats that.
#[test]
fn a_blocked_computer_cannot_answer_a_question_to_a_group() {
    for (me, group, near, bits) in
        [(ME, "192.168.1.255", NEAR, 32), (ME_LINK, "ff02::fb", NEAR6, 128)]
    {
        let mut net = Net::open();
        net.rule(Rule { remote: Remote::network(address(near), bits), ..block(Out) });
        let direct = udp((me, 4000), (near, 1900), b"hi");
        assert_eq!(net.send(BROWSER, &direct), Reason::BlockRule);
        assert_eq!(net.send(BROWSER, &udp((me, 4000), (group, 1900), b"?")), Reason::Default);
        let answer = |from| udp((from, 1900), (me, 4000), b"me");
        assert_eq!(net.receive(BROWSER, &answer(near)), Reason::BlockRule);
        let other = if near == NEAR { "192.168.1.10" } else { "fe80::10" };
        assert_eq!(net.receive(BROWSER, &answer(other)), Reason::Connection);
    }
    // A rule that only allows the group still lets the answers in.
    let mut net = Net::open();
    let group = "239.255.255.250";
    net.rule(Rule { remote: Remote::network(address(group), 32), ..allow(Out) });
    net.wall.set_outgoing(&OWNER, Outgoing::Ask).unwrap();
    assert_eq!(net.send(BROWSER, &udp((ME, 4000), (group, 1900), b"?")), Reason::Rule);
    assert_eq!(net.receive(BROWSER, &udp((NEAR, 1900), (ME, 4000), b"me")), Reason::Connection);
}

/// Connection requests with fake senders for two programs took all the places for
/// connections from outside, so nobody could reach a third program.
#[test]
fn a_flood_at_some_programs_does_not_shut_out_another() {
    let mut net = Net::new();
    net.rule(allow(Incoming));
    net.rule(Rule { protocol: Protocol::Icmp, program: Program::SYSTEM, ..allow(Incoming) });
    let mut n = 0;
    let mut flood = |net: &mut Net, count| {
        for _ in 0..count {
            let from = stranger(n);
            let (port, program) = [(81, BROWSER), (82, GAME)][n as usize % 2];
            net.receive(program, &syn((&from, 999), (ME, port), n));
            net.receive(program, &udp((&from, 999), (ME, port), b"x"));
            net.receive(Program::SYSTEM, &ping(&from, ME, n as u16));
            n += 1;
        }
    };
    flood(&mut net, 20_000);
    for i in 0..40u16 {
        let visitor = ("5.6.7.8", 1000 + i);
        assert_eq!(net.receive(SERVER, &syn(visitor, (ME, 80), 100)), Reason::Rule, "{i}");
        let answer = tcp((ME, 80), visitor, Segment::new(SYN | ACK, 500, 101));
        // The flood goes on while the visitor's answer is on its way.
        flood(&mut net, 2_000);
        assert_eq!(net.send(SERVER, &answer), Reason::Connection, "{i}");
        flood(&mut net, 2_000);
        let done = tcp(visitor, (ME, 80), Segment::new(ACK, 101, 501));
        assert_eq!(net.receive(SERVER, &done), Reason::Connection, "{i}");
    }
    assert!(net.wall.connections(net.now, Program::NONE) <= CONNECTIONS as u32 / 4);
}

/// Programs could fill the whole table with UDP, or with requests that nobody
/// answers, and keep everyone else off the network.
#[test]
fn many_programs_cannot_fill_the_table_with_unanswered_requests() {
    let mut net = Net::open();
    for i in 0..60_000u32 {
        let program = Program(100 + i % 6);
        let own = (ME, 1 + i as u16);
        net.send(program, &udp(own, (WEB, 53), b"x"));
        net.send(program, &syn(own, (WEB, 25), i));
    }
    assert_eq!(net.wall.connections(net.now, Program::NONE), CONNECTIONS as u32);
    for i in 0..300 {
        net.connect(BROWSER, (ME, 30_000 + i), (WEB, 443));
    }
}

/// Making room for one from outside must not cost one that a program here started.
#[test]
fn a_flood_never_pushes_out_what_started_here() {
    let mut net = Net::open();
    net.rule(allow(Incoming));
    for i in 0..30_000u32 {
        net.send(Program(100 + i % 4), &udp((ME, 1 + i as u16), (WEB, 53), b"x"));
    }
    let before = net.wall.connections(net.now, Program::NONE);
    assert_eq!(before, CONNECTIONS as u32, "the programs fill every place");
    for i in 0..20_000 {
        let packet = udp((&stranger(i), 999), (ME, 80), b"x");
        assert_eq!(net.receive(SERVER, &packet), Reason::TableFull);
    }
    assert_eq!(net.wall.connections(net.now, SERVER), 0);
}

/// The last packet of a handshake must name the number in our answer, which a fake
/// sender never sees. Anything within 66,000 was good enough, so a stranger could
/// guess his way to a connection that stays for two hours.
#[test]
fn a_fake_sender_cannot_guess_the_end_of_the_handshake() {
    let (visitor, me) = (("5.6.7.8", 1234), (ME, 80));
    let mut net = Net::new();
    net.rule(allow(Incoming));
    net.receive(SERVER, &syn(visitor, me, 100));
    let answer = tcp(me, visitor, Segment::new(SYN | ACK, 500_000, 101));
    assert_eq!(net.send(SERVER, &answer), Reason::Connection);
    for guess in [500_000, 499_999, 440_000, 500_002] {
        for flags in [ACK, FIN | ACK] {
            let end = tcp(visitor, me, Segment::new(flags, 101, guess));
            assert_eq!(net.receive(SERVER, &end), Reason::DoesNotFit, "{guess}");
        }
    }
    net.now += 1000;
    let end = tcp(visitor, me, Segment::new(ACK, 101, 500_001));
    assert_eq!(net.receive(SERVER, &end), Reason::Connection);
    net.now += 60_000;
    assert_eq!(net.receive(SERVER, &end), Reason::Connection, "now it is open");
}

/// chos's own messages to get an address passed a firewall that nobody had
/// started.
#[test]
fn a_firewall_that_was_not_started_lets_nothing_through() {
    let mut net = Net { wall: empty(), now: 5 };
    let packets = [
        udp(("0.0.0.0", 68), ("255.255.255.255", 67), b"discover"),
        neighbour("::", "ff02::1:ff00:5", 135, ME6),
        neighbour(NEAR6, "ff02::1", 136, NEAR6),
        icmp(NEAR6, "ff02::1", 134, 0, &[0; 12]),
    ];
    for packet in packets {
        for program in [Program::NONE, Program::SYSTEM, BROWSER] {
            assert!(!allowed(net.send(program, &packet)));
            assert!(!allowed(net.receive(program, &packet)));
        }
    }
}

#[test]
fn a_capability_for_other_bytes_is_not_enough() {
    let mut net = Net::new();
    let elsewhere = Capability { start: 1, ..FULL };
    let access = Access { capability: &elsewhere, ..OWNER };
    let added = net.wall.add_rule(net.now, &access, &allow(Incoming), 0);
    assert_eq!(added, Err(Status::OutOfRange));
}

/// The kernel delivers a packet only to the program in the verdict, so this must
/// be the one that runs the network and never another.
#[test]
fn neighbour_messages_go_to_chos_itself() {
    let mut net = Net::new();
    for program in [Program::NONE, Program::SYSTEM, BROWSER] {
        let verdict = net.pass(program, Incoming, &neighbour(NEAR6, ME_LINK, 135, ME_LINK));
        assert_eq!((verdict.reason, verdict.program), (Reason::Needed, Program::SYSTEM));
    }
}
