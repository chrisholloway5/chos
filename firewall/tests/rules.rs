//! Defaults, rules, questions and who may change them.

mod common;
use common::*;

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Handle, Issuer, Rights};
use chos_firewall::Direction::{Incoming, Outgoing as Out};
use chos_firewall::*;

fn syn(from: (&str, u16), to: (&str, u16)) -> Vec<u8> {
    tcp(from, to, Segment::new(SYN, 100, 0))
}

#[test]
fn zero_bytes_block_everything() {
    let mut net = Net { wall: empty(), now: 5 };
    for program in [Program::NONE, Program::SYSTEM, BROWSER] {
        assert!(!allowed(net.receive(program, &syn((WEB, 1), (ME, 80)))));
        assert!(!allowed(net.send(program, &syn((ME, 1), (WEB, 80)))));
    }
    assert!(net.wall.add_rule(0, &OWNER, &allow(Incoming), 0).is_err());
    assert_eq!(Verdict::BLOCKED.answer as u32, 0);
    assert_eq!(Verdict::BLOCKED.reason as u32, 0);
}

#[test]
fn incoming_is_blocked_unless_it_answers_us() {
    for (me, web, web2) in [(ME, WEB, "93.184.216.35"), (ME6, WEB6, "2606:2800::2")] {
        let mut net = Net::open();
        assert_eq!(net.receive(SERVER, &syn((web, 5), (me, 80))), Reason::NotRequested);
        assert_eq!(net.receive(SERVER, &udp((web, 5), (me, 80), b"x")), Reason::NotRequested);
        assert_eq!(net.receive(SERVER, &ping(web, me, 1)), Reason::NotRequested);

        net.connect(BROWSER, (me, 4000), (web, 443));
        assert_eq!(net.send(BROWSER, &udp((me, 4000), (web, 53), b"x")), Reason::Default);
        let reply = net.pass(Program::NONE, Incoming, &udp((web, 53), (me, 4000), b"y"));
        assert_eq!((reply.answer, reply.program), (Answer::Allow, BROWSER));
        // Another port, another computer, another port of ours.
        for (from, to) in [((web, 54), 4000), ((web2, 53), 4000), ((web, 53), 4001)] {
            let reason = net.receive(BROWSER, &udp(from, (me, to), b"y"));
            assert_eq!(reason, Reason::NotRequested);
        }
        // The reply to one program does not go to another.
        let reason = net.receive(GAME, &udp((web, 53), (me, 4000), b"y"));
        assert_eq!(reason, Reason::OtherProgram);
        let reason = net.send(GAME, &udp((me, 4000), (web, 53), b"x"));
        assert_eq!(reason, Reason::OtherProgram);
    }
}

#[test]
fn pings_out_get_their_answer_and_pings_in_need_a_rule() {
    for (me, web) in [(ME, WEB), (ME6, WEB6)] {
        let mut net = Net::open();
        assert_eq!(net.receive(BROWSER, &pong(web, me, 7)), Reason::NoConnection);
        assert_eq!(net.send(BROWSER, &ping(me, web, 7)), Reason::Default);
        // chos handles ICMP itself, so the kernel names it as the receiver.
        let reply = net.pass(Program::SYSTEM, Incoming, &pong(web, me, 7));
        assert_eq!((reply.answer, reply.program), (Answer::Allow, BROWSER));
        assert_eq!(net.receive(BROWSER, &pong(web, me, 8)), Reason::NoConnection);
        // A ping from the same place with the same number is not an answer.
        assert_eq!(net.receive(BROWSER, &ping(web, me, 7)), Reason::NotRequested);
        assert_eq!(net.send(Program::SYSTEM, &pong(me, web, 7)), Reason::NoConnection);

        net.rule(Rule { protocol: Protocol::Icmp, ..allow(Incoming) });
        let asked = net.pass(Program::NONE, Incoming, &ping(web, me, 7));
        assert_eq!((asked.reason, asked.program), (Reason::Rule, Program::SYSTEM));
        assert_eq!(net.send(BROWSER, &pong(me, web, 7)), Reason::OtherProgram);
        assert_eq!(net.send(Program::SYSTEM, &pong(me, web, 7)), Reason::Connection);
    }
}

/// Each field of a rule is tried with a packet that fits and ones that just miss.
#[test]
fn a_rule_matches_exactly_what_it_says() {
    let rule = Rule {
        program: SERVER,
        protocol: Protocol::Tcp,
        first_port: 80,
        last_port: 90,
        remote: Remote::range(address("10.0.0.5"), address("10.0.0.9")),
        ..allow(Incoming)
    };
    let mut net = Net::open();
    let mut try_one = |rule: Rule, program, packet: &[u8], fits: bool| {
        let id = net.rule(rule);
        let expected = if fits { Reason::Rule } else { Reason::NotRequested };
        assert_eq!(net.receive(program, packet), expected, "{rule:?}");
        net.wall.remove_rule(&OWNER, id).unwrap();
        assert_eq!(net.receive(program, packet), Reason::NotRequested, "the rule is gone");
    };
    for (port, fits) in [(79, false), (80, true), (85, true), (90, true), (91, false)] {
        try_one(rule, SERVER, &syn(("10.0.0.5", 99), (ME, port)), fits);
    }
    for (last, fits) in [(4, false), (5, true), (9, true), (10, false)] {
        try_one(rule, SERVER, &syn((&format!("10.0.0.{last}"), 99), (ME, 80)), fits);
    }
    let packet = syn(("10.0.0.5", 99), (ME, 80));
    try_one(rule, GAME, &packet, false);
    try_one(rule, Program::NONE, &packet, false);
    try_one(Rule { program: Program::NONE, ..rule }, GAME, &packet, true);
    try_one(Rule { protocol: Protocol::Udp, ..rule }, SERVER, &packet, false);
    try_one(Rule { direction: Out, ..rule }, SERVER, &packet, false);
    try_one(Rule { on_public: false, ..rule }, SERVER, &packet, false);
    try_one(Rule { on_private: false, ..rule }, SERVER, &packet, true);
    let any = Rule { remote: Remote::ANYWHERE, ..rule };
    let local = Rule { remote: Remote::LOCAL_NETWORK, ..rule };
    for (from, me, near) in [
        (NEAR, ME, true),
        (WEB, ME, false),
        (NEAR6, ME_LINK, true),
        ("2001:db8:1::77", ME6, true),
        ("2001:db8:2::77", ME6, false),
    ] {
        try_one(any, SERVER, &syn((from, 9), (me, 80)), true);
        try_one(local, SERVER, &syn((from, 9), (me, 80)), near);
    }
    // All of IPv6 is not all of IPv4, and the other way round.
    let all6 = Rule { remote: Remote::network(Address::NONE, 0), ..rule };
    let all4 = Rule { remote: Remote::network(Address::NONE_V4, 0), ..rule };
    for (from, me, is6) in [(WEB, ME, false), (WEB6, ME6, true)] {
        try_one(all6, SERVER, &syn((from, 9), (me, 80)), is6);
        try_one(all4, SERVER, &syn((from, 9), (me, 80)), !is6);
    }
}

/// For outgoing connections the port and address are the other computer's.
#[test]
fn outgoing_rules_look_at_the_other_side() {
    let mut net = Net::open();
    net.rule(Rule {
        protocol: Protocol::Udp,
        first_port: 53,
        last_port: 53,
        remote: Remote::network(address(WEB), 16),
        ..block(Out)
    });
    assert_eq!(net.send(BROWSER, &udp((ME, 9), (WEB, 53), b"")), Reason::BlockRule);
    assert_eq!(net.send(BROWSER, &udp((ME, 53), (WEB, 9), b"")), Reason::Default);
    assert_eq!(net.send(BROWSER, &udp((ME, 9), ("93.185.0.1", 53), b"")), Reason::Default);
    assert_eq!(net.send(BROWSER, &syn((ME, 9), (WEB, 53))), Reason::Default);
}

#[test]
fn rules_that_make_no_sense_are_refused() {
    let mut net = Net::new();
    let [a, b] = ["10.0.0.5", "10.0.0.9"].map(address);
    let rule = allow(Incoming);
    let bad = [
        Rule { protocol: Protocol::Tcp, first_port: 9, last_port: 8, ..rule },
        Rule { first_port: 80, last_port: 80, ..rule },
        Rule { protocol: Protocol::Icmp, last_port: 80, ..rule },
        Rule { on_public: false, on_private: false, ..rule },
        Rule { remote: Remote::range(b, a), ..rule },
        Rule { remote: Remote::range(a, address(WEB6)), ..rule },
    ];
    for rule in bad {
        assert_eq!(net.wall.add_rule(0, &OWNER, &rule, 0), Err(Status::BadArgument), "{rule:?}");
    }
    assert_eq!(net.wall.rules().len(), 0);
}

#[test]
fn a_block_beats_an_allow_in_any_order() {
    let packets = [syn((NEAR, 9), (ME, 80)), udp((NEAR, 9), (ME, 80), b"x")];
    let narrow = Rule {
        program: SERVER,
        protocol: Protocol::Tcp,
        first_port: 80,
        last_port: 80,
        ..block(Incoming)
    };
    for rules in [[narrow, allow(Incoming)], [allow(Incoming), narrow]] {
        let mut net = Net::new();
        for rule in rules {
            net.rule(rule);
        }
        assert_eq!(net.receive(SERVER, &packets[0]), Reason::BlockRule);
        assert_eq!(net.receive(SERVER, &packets[1]), Reason::Rule);
        assert_eq!(net.receive(GAME, &packets[0]), Reason::Rule);
    }
    // The same for outgoing, also for chos itself.
    let mut net = Net::open();
    net.rule(allow(Out));
    net.rule(block(Out));
    for program in [BROWSER, Program::SYSTEM] {
        assert_eq!(net.send(program, &syn((ME, 5), (WEB, 80))), Reason::BlockRule);
    }
}

#[test]
fn an_allowed_port_without_a_program_stays_shut() {
    let mut net = Net::new();
    net.rule(allow(Incoming));
    assert_eq!(net.receive(Program::NONE, &syn((WEB, 5), (ME, 80))), Reason::NobodyListening);
    assert_eq!(net.send(Program::NONE, &syn((ME, 5), (WEB, 80))), Reason::NoProgram);
}

#[test]
fn every_change_reaches_open_connections() {
    let data = |from, to| tcp(from, to, Segment { data: b"hi", ..Segment::new(ACK, 101, 501) });
    let (me, web) = ((ME, 4000), (WEB, 443));
    // A new block.
    let mut net = Net::open();
    net.connect(BROWSER, me, web);
    let id = net.rule(Rule { program: BROWSER, ..block(Out) });
    assert_eq!(net.send(BROWSER, &data(me, web)), Reason::BlockRule);
    net.wall.remove_rule(&OWNER, id).unwrap();
    assert_eq!(net.send(BROWSER, &data(me, web)), Reason::NoConnection, "it was cut off");
    // A rule about another program changes nothing.
    net.connect(BROWSER, me, web);
    net.rule(Rule { program: GAME, ..block(Out) });
    assert_eq!(net.send(BROWSER, &data(me, web)), Reason::Connection);
    // Now ask: it waits, and goes on after a yes.
    net.wall.set_outgoing(&OWNER, Outgoing::Ask).unwrap();
    let held = net.pass(BROWSER, Out, &data(me, web));
    assert_eq!(held.answer, Answer::Ask);
    let reply = net.pass(BROWSER, Incoming, &tcp(web, me, Segment::new(ACK, 501, 103)));
    assert_eq!((reply.answer, reply.reason), (Answer::Block, Reason::Asking));
    net.wall.answer(net.now, &OWNER, held.question, Action::Allow, 0).unwrap();
    assert_eq!(net.send(BROWSER, &data(me, web)), Reason::Connection);
}

#[test]
fn a_private_rule_stops_in_a_cafe() {
    let mut net = Net::new();
    net.wall.set_network(&OWNER, Network::Private).unwrap();
    net.rule(Rule { on_public: false, program: SERVER, ..allow(Incoming) });
    let (near, me) = ((NEAR, 9), (ME, 80));
    assert_eq!(net.receive(SERVER, &udp(near, me, b"x")), Reason::Rule);
    assert_eq!(net.send(SERVER, &udp(me, near, b"x")), Reason::Connection);
    net.wall.set_network(&OWNER, Network::Public).unwrap();
    assert_eq!(net.send(SERVER, &udp(me, near, b"x")), Reason::NotRequested);
    // Joining another network always starts as public, with nothing left over.
    net.wall.set_network(&OWNER, Network::Private).unwrap();
    assert_eq!(net.receive(SERVER, &udp(near, me, b"x")), Reason::Rule);
    net.wall.new_network();
    assert_eq!(net.wall.network(), Network::Public);
    assert_eq!(net.wall.connections(net.now, Program::NONE), 0);
    net.wall.add_address(address(ME), 24).unwrap();
    assert_eq!(net.receive(SERVER, &udp(near, me, b"x")), Reason::NotRequested);
}

#[test]
fn a_rule_ends_on_time_and_so_do_its_connections() {
    let mut net = Net::new();
    net.wall.add_rule(net.now, &OWNER, &allow(Incoming), 5000).unwrap();
    net.rule(Rule { program: GAME, ..allow(Incoming) });
    let start = net.now;
    net.now = start + 4999;
    assert_eq!(net.receive(SERVER, &udp((NEAR, 9), (ME, 80), b"x")), Reason::Rule);
    assert_eq!(net.wall.rules().len(), 2);
    net.now = start + 5000;
    assert_eq!(net.send(SERVER, &udp((ME, 80), (NEAR, 9), b"x")), Reason::NotRequested);
    assert_eq!(net.wall.rules().len(), 1);
    assert_eq!(net.receive(GAME, &udp((NEAR, 9), (ME, 81), b"x")), Reason::Rule);
    // The clock going back does not bring it back.
    net.now = start;
    assert_eq!(net.receive(SERVER, &udp((NEAR, 9), (ME, 80), b"x")), Reason::NotRequested);
    // The longest time does not wrap round to "over".
    net.wall.add_rule(net.now, &OWNER, &allow(Incoming), u64::MAX).unwrap();
    assert_eq!(net.receive(SERVER, &udp((NEAR, 9), (ME, 80), b"x")), Reason::Rule);
}

#[test]
fn a_question_is_asked_once_and_answered_once() {
    let mut net = Net::new();
    assert_eq!(net.wall.outgoing(), Outgoing::Ask, "asking is the default");
    let packet = syn((ME, 4000), (WEB, 443));
    let first = net.pass(BROWSER, Out, &packet);
    assert_eq!((first.answer, first.reason), (Answer::Ask, Reason::Asking));
    let again = net.pass(BROWSER, Out, &udp((ME, 1), (WEB, 2), b""));
    assert_eq!(again.question, first.question, "one question for each program");
    let game = net.pass(GAME, Out, &packet);
    assert_ne!(game.question, first.question);

    let open: Vec<_> = (0..QUESTIONS).filter_map(|i| net.wall.question(net.now, i)).collect();
    assert_eq!(open.len(), 2);
    let q = open.iter().find(|q| q.program == BROWSER).unwrap();
    assert_eq!((q.id, q.packets, q.protocol), (first.question, 2, Protocol::Tcp));
    assert_eq!((q.remote.address, q.remote.port), (address(WEB), 443));

    let mut answer = |id, action| net.wall.answer(net.now, &OWNER, id, action, 0);
    assert!(answer(first.question, Action::Allow).is_ok());
    assert!(answer(game.question, Action::Block).is_ok());
    for id in [first.question, game.question, 0, 99] {
        assert_eq!(answer(id, Action::Allow), Err(Status::BadArgument));
    }
    assert_eq!(net.send(BROWSER, &packet), Reason::Rule);
    assert_eq!(net.send(GAME, &syn((ME, 4001), (WEB, 443))), Reason::BlockRule);
    // chos itself never causes a question.
    assert_eq!(net.send(Program::SYSTEM, &udp((ME, 5), (WEB, 53), b"")), Reason::Default);
}

#[test]
fn no_answer_means_no() {
    let mut net = Net::new();
    let packet = syn((ME, 4000), (WEB, 443));
    let start = net.now;
    let first = net.pass(BROWSER, Out, &packet);
    net.now = start + ASK_MS - 1;
    assert_eq!(net.send(BROWSER, &packet), Reason::Asking);
    net.now = start + ASK_MS;
    assert_eq!(net.send(BROWSER, &packet), Reason::NotAnswered);
    assert_eq!((0..QUESTIONS).filter_map(|i| net.wall.question(net.now, i)).count(), 0);
    let late = net.wall.answer(net.now, &OWNER, first.question, Action::Allow, 0);
    assert_eq!(late, Err(Status::TimedOut));
    // Stopping and starting again does not get a program a new question sooner.
    net.wall.program_ended(BROWSER);
    net.now = start + ASK_MS + QUIET_MS - 1;
    assert_eq!(net.send(BROWSER, &packet), Reason::NotAnswered);
    net.now += 1;
    let second = net.pass(BROWSER, Out, &packet);
    assert_eq!(second.answer, Answer::Ask);
    assert_ne!(second.question, first.question);
}

#[test]
fn too_many_questions_means_no() {
    let mut net = Net::new();
    let packet = syn((ME, 4000), (WEB, 443));
    for i in 0..QUESTIONS as u32 {
        assert_eq!(net.send(Program(100 + i), &packet), Reason::Asking);
        net.now += 1;
    }
    assert_eq!(net.send(BROWSER, &packet), Reason::TooManyQuestions);
    // Once the first one is over, its place goes to someone else.
    net.now = 1000 + ASK_MS;
    assert_eq!(net.send(BROWSER, &packet), Reason::Asking);
    assert_eq!(net.send(Program(101), &packet), Reason::Asking);
}

#[test]
fn only_the_right_capability_can_change_anything() {
    let mut net = Net::new();
    let question = net.pass(BROWSER, Out, &syn((ME, 4000), (WEB, 443))).question;
    let id = net.rule(Rule { program: GAME, ..block(Out) });
    let before = net.wall.clone();

    let read = Capability { rights: Rights::READ, ..FULL };
    let elsewhere = Capability { object: OBJECT + 1, ..FULL };
    let empty = Capability { length: 0, ..FULL };
    let old_boot = Capability { issuer: Issuer { machine: 0, boot: 4 }, ..FULL };
    let cancelled = Capability { generation: 3, ..FULL };
    let cases = [
        (&read, HANDLE, MANAGER, Status::NotAllowed),
        (&elsewhere, HANDLE, MANAGER, Status::NotAllowed),
        (&empty, HANDLE, MANAGER, Status::OutOfRange),
        (&old_boot, HANDLE, MANAGER, Status::StaleHandle),
        (&cancelled, HANDLE, MANAGER, Status::StaleHandle),
        (&FULL, Handle::NONE, MANAGER, Status::BadHandle),
        (&FULL, HANDLE, Program::NONE, Status::NotAllowed),
    ];
    for (capability, handle, caller, status) in cases {
        let access = Access { caller, handle, capability };
        let rule = Rule { program: SERVER, ..allow(Out) };
        let wall = &mut net.wall;
        assert_eq!(wall.add_rule(0, &access, &rule, 0), Err(status));
        assert_eq!(wall.remove_rule(&access, id), Err(status));
        assert_eq!(wall.answer(0, &access, question, Action::Allow, 0), Err(status));
        assert_eq!(wall.set_outgoing(&access, Outgoing::Allow), Err(status));
        assert_eq!(wall.set_network(&access, Network::Private), Err(status));
    }
    assert!(*net.wall == *before, "a refused change must leave no trace");
    let reader = Access { capability: &read, ..OWNER };
    assert_eq!(net.wall.check(&reader, Rights::READ), Ok(()));
}

#[test]
fn a_program_can_never_change_its_own_rules() {
    let mut net = Net::new();
    // Even with a full capability.
    let me = Access { caller: GAME, ..OWNER };
    let packet = syn((ME, 4000), (WEB, 443));
    let question = net.pass(GAME, Out, &packet).question;
    let blocked = net.rule(Rule { program: GAME, ..block(Incoming) });
    let everyone = net.rule(block(Incoming));
    let wall = &mut net.wall;
    let (own, all) = (Rule { program: GAME, ..allow(Out) }, allow(Out));
    assert_eq!(wall.add_rule(0, &me, &own, 0), Err(Status::NotAllowed));
    assert_eq!(wall.add_rule(0, &me, &all, 0), Err(Status::NotAllowed), "it is in 'all' too");
    assert_eq!(wall.answer(0, &me, question, Action::Allow, 0), Err(Status::NotAllowed));
    for change in [
        wall.remove_rule(&me, blocked),
        wall.remove_rule(&me, everyone),
        wall.set_outgoing(&me, Outgoing::Allow),
        wall.set_network(&me, Network::Private),
    ] {
        assert_eq!(change, Err(Status::NotAllowed));
    }
    // About another program it may.
    assert!(wall.add_rule(0, &me, &Rule { program: SERVER, ..all }, 0).is_ok());
    // The manager can change what is about everyone, and so gets no network.
    let own = Rule { program: MANAGER, ..all };
    assert_eq!(wall.add_rule(0, &OWNER, &own, 0), Err(Status::NotAllowed));
    wall.remove_rule(&OWNER, everyone).unwrap();
    net.rule(all);
    net.rule(allow(Incoming));
    assert_eq!(net.send(MANAGER, &packet), Reason::Manager);
    assert_eq!(net.receive(MANAGER, &syn((WEB, 5), (ME, 80))), Reason::Manager);
}

#[test]
fn there_is_always_room_to_block() {
    let mut net = Net::new();
    for i in 0..RULES - RULES_FOR_BLOCKING {
        net.rule(Rule { program: Program(100 + i as u32), ..allow(Out) });
    }
    assert_eq!(net.wall.add_rule(0, &OWNER, &allow(Out), 0), Err(Status::NoSpace));
    let question = net.pass(BROWSER, Out, &syn((ME, 4000), (WEB, 443))).question;
    let mut answer = |action| net.wall.answer(net.now, &OWNER, question, action, 0);
    assert_eq!(answer(Action::Allow), Err(Status::NoSpace));
    assert!(answer(Action::Block).is_ok(), "the question stays open");
    for _ in 1..RULES_FOR_BLOCKING {
        net.rule(block(Incoming));
    }
    assert_eq!(net.wall.add_rule(0, &OWNER, &block(Out), 0), Err(Status::NoSpace));
    // Ids are never used twice.
    let last = net.wall.rules()[RULES - 1].id;
    net.wall.remove_rule(&OWNER, last).unwrap();
    assert!(net.rule(block(Out)) > last);
}

#[test]
fn addresses_are_checked_and_limited() {
    let mut net = Net::new();
    let wall = &mut net.wall;
    for (text, bits) in [("0.0.0.0", 8), ("127.0.0.1", 8), ("224.0.0.1", 24), ("::1", 64)] {
        assert_eq!(wall.add_address(address(text), bits), Err(Status::BadArgument), "{text}");
    }
    for (text, bits) in [(ME, 7), (ME, 33), (ME6, 129), (ME6, 0)] {
        assert_eq!(wall.add_address(address(text), bits), Err(Status::BadArgument), "{bits}");
    }
    for i in 3..OWN as u32 {
        wall.add_address(Address::v4(0x0a00_0000 + i), 24).unwrap();
    }
    assert_eq!(wall.add_address(Address::v4(0x0a00_0001), 24), Err(Status::NoSpace));
    // The same address again only changes its network.
    assert_eq!(wall.add_address(address(ME), 16), Ok(()));
    wall.remove_address(address(ME));
    wall.add_address(Address::v4(0x0a00_0001), 24).unwrap();
    wall.set_outgoing(&OWNER, Outgoing::Allow).unwrap();
    assert_eq!(net.send(BROWSER, &syn((ME, 5), (WEB, 80))), Reason::FakeSender);
    assert_eq!(net.send(BROWSER, &syn(("10.0.0.1", 5), (WEB, 80))), Reason::Default);
}

#[test]
fn the_log_says_what_why_and_how_often() {
    let mut net = Net::new();
    for port in 0..500 {
        net.now += 1;
        net.receive(SERVER, &syn((WEB, 1000 + port), (ME, 22)));
    }
    net.receive(SERVER, &syn((NEAR, 1000), (ME, 22)));
    let count = |way| net.wall.count(way, Reason::NotRequested);
    assert_eq!((count(Incoming), count(Out)), (501, 0));
    let line = net.wall.log_line(Incoming, 1).unwrap();
    assert_eq!((line.times, line.time, line.program), (500, 1500, SERVER));
    assert_eq!((line.from.address, line.to.port), (address(WEB), 22));
    assert_eq!(line.reason.words(), "Nothing on this computer asked for it");
    assert!(net.wall.log_line(Incoming, 2).is_none());

    // A flood from outside does not push out what our own programs did.
    net.rule(Rule { program: GAME, ..block(Out) });
    net.send(GAME, &syn((ME, 5), (WEB, 80)));
    for port in 1..=5000 {
        net.receive(Program::NONE, &syn((WEB, 5), (ME, port)));
    }
    assert_eq!(net.wall.log_line(Out, 0).unwrap().program, GAME);
    assert_eq!(net.wall.log_line(Incoming, LOG - 1).unwrap().to.port, 5000 - LOG as u32 + 1);
    assert!(net.wall.log_line(Incoming, LOG).is_none());
    assert!(net.wall.log_line(Incoming, usize::MAX).is_none());
    for reason in Reason::ALL {
        assert!(reason.words().len() > 10 && reason.words().is_ascii());
    }
}
