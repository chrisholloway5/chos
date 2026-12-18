//! Packets that try to fool the firewall, and the few special ones it must accept.

mod common;
use common::*;

use chos_firewall::Direction::{Incoming, Outgoing as Out};
use chos_firewall::*;

/// A firewall with everything allowed, so only the safety checks can block.
fn wide_open() -> Net {
    let mut net = Net::open();
    net.rule(allow(Incoming));
    net
}

/// Replaces bytes and then makes the header checksum right again.
fn with(packet: &[u8], at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut p = packet.to_vec();
    p[at..at + bytes.len()].copy_from_slice(bytes);
    fix_header(&mut p);
    p
}

#[test]
fn every_cut_off_packet_is_refused() {
    let segment = Segment { options: &[3, 3, 7, 0], data: b"hello", ..Segment::new(SYN, 1, 0) };
    for (me, web, link) in [(ME, WEB, NEAR), (ME6, WEB6, NEAR6)] {
        let mut packets = vec![
            tcp((web, 5), (me, 80), segment),
            udp((web, 5), (me, 80), b"hello"),
            ping(web, me, 3),
            unreachable(web, me, &udp((me, 80), (web, 5), b"hello")),
        ];
        if link == NEAR6 {
            packets.push(neighbour(link, ME_LINK, 135, ME_LINK));
            packets.push(with_header(&packets[1].clone(), 60, &[0, 0, 1, 4, 0, 0, 0, 0]));
        }
        for packet in packets {
            let mut net = wide_open();
            for length in 0..packet.len() {
                let reason = net.receive(SERVER, &packet[..length]);
                assert_eq!(reason, Reason::Damaged, "{length} of {}", packet.len());
            }
            // The length in the header matches, but the contents are missing.
            let header = if web == WEB { 20 } else { 40 };
            for length in header..packet.len() {
                let mut short = packet[..length].to_vec();
                let field = if web == WEB { length } else { length - 40 } as u16;
                let at = if web == WEB { 2 } else { 4 };
                short[at..at + 2].copy_from_slice(&field.to_be_bytes());
                fix_header(&mut short);
                assert!(!allowed(net.receive(SERVER, &short)), "{length} of {}", packet.len());
            }
        }
    }
}

#[test]
fn padding_after_the_packet_is_left_out() {
    let mut net = wide_open();
    let mut packet = udp((WEB, 5), (ME, 80), b"hi");
    let length = packet.len() as u32;
    packet.extend([0xee; 16]);
    let mut facts = Facts::UNREAD;
    let mut place =
        Packet { start: 0, length: packet.len() as u32, program: SERVER, direction: Incoming };
    read(&packet, &place, &mut facts);
    assert_eq!(facts.length, length);
    assert_eq!(net.wall.decide(1, &place, &facts).answer, Answer::Allow);
    // A place outside the batch, also one that would wrap round.
    for (start, size) in [(0, 99), (99, 0), (40, 20), (u32::MAX, 2), (1, u32::MAX)] {
        (place.start, place.length) = (start, size);
        read(&packet, &place, &mut facts);
        assert_eq!(net.wall.decide(1, &place, &facts).reason, Reason::Damaged);
    }
    // And one that nobody has read.
    let verdict = net.wall.decide(1, &place, &Facts::UNREAD);
    assert_eq!((verdict.answer, verdict.reason), (Answer::Block, Reason::NotChecked));
}

#[test]
fn bad_headers_are_refused() {
    let mut net = wide_open();
    let old = udp((WEB, 5), (ME, 80), b"hello!");
    let new = udp((WEB6, 5), (ME6, 80), b"hello!");
    let cases = [
        ("version 5", with(&old, 0, &[0x55]), Reason::Damaged),
        ("header of 16 bytes", with(&old, 0, &[0x44]), Reason::Damaged),
        ("length below the header", with(&old, 2, &[0, 19]), Reason::Damaged),
        ("reserved bit", with(&old, 6, &[0x80]), Reason::Damaged),
        ("no hops left", with(&old, 8, &[0]), Reason::Damaged),
        ("no hops left", with(&new, 7, &[0]), Reason::Damaged),
        ("protocol 47", with(&old, 9, &[47]), Reason::UnknownProtocol),
        ("protocol 47", with(&new, 6, &[47]), Reason::UnknownProtocol),
        ("ICMPv6 in IPv4", with(&old, 9, &[58]), Reason::UnknownProtocol),
        ("ICMPv4 in IPv6", with(&new, 6, &[1]), Reason::UnknownProtocol),
        ("longer than the packet", with(&old, 2, &[0, 99]), Reason::Damaged),
        ("longer than the packet", with(&new, 4, &[0, 99]), Reason::Damaged),
    ];
    for (name, packet, reason) in cases {
        assert_eq!(net.receive(SERVER, &packet), reason, "{name}");
    }
}

/// Any single changed bit is either noticed or in a part without a checksum.
#[test]
fn bad_checksums_are_refused() {
    for (me, web) in [(ME, WEB), (ME6, WEB6)] {
        let start = if web == WEB { 20 } else { 40 };
        for packet in [
            tcp((web, 5), (me, 80), Segment { data: b"odd", ..Segment::new(SYN, 1, 0) }),
            udp((web, 5), (me, 80), b"odd"),
            ping(web, me, 3),
        ] {
            let mut net = wide_open();
            assert!(allowed(net.receive(SERVER, &packet)));
            let first = if web == WEB { 0 } else { start };
            for bit in first * 8..packet.len() * 8 {
                let mut p = packet.clone();
                p[bit / 8] ^= 1 << (bit % 8);
                assert!(!allowed(net.receive(SERVER, &p)), "bit {bit}");
            }
        }
    }
    // "No checksum" is allowed for UDP over IPv4 only.
    let mut net = wide_open();
    let mut old = udp((WEB, 5), (ME, 80), b"x");
    old[26..28].fill(0);
    assert_eq!(net.receive(SERVER, &old), Reason::Rule);
    let mut new = udp((WEB6, 5), (ME6, 80), b"x");
    new[46..48].fill(0);
    assert_eq!(net.receive(SERVER, &new), Reason::BadChecksum);
}

#[test]
fn options_that_choose_the_route_are_refused() {
    let plain = udp((WEB, 5), (ME, 80), b"hello");
    let mut net = wide_open();
    let mut with_options = |options: &[u8]| {
        let mut p = plain[..20].to_vec();
        p.extend(options);
        p.extend(&plain[20..]);
        p[0] = 0x45 + options.len() as u8 / 4;
        let length = p.len() as u16;
        p[2..4].copy_from_slice(&length.to_be_bytes());
        fix_header(&mut p);
        net.receive(SERVER, &p)
    };
    assert_eq!(with_options(&[1, 1, 1, 0]), Reason::Rule);
    assert_eq!(with_options(&[148, 4, 0, 0]), Reason::Connection);
    assert_eq!(with_options(&[1, 148, 4, 0, 0, 0, 0, 0]), Reason::Connection);
    for bad in [
        [131, 4, 4, 0], // Loose source route.
        [137, 4, 4, 0], // Strict source route.
        [7, 4, 4, 0],   // Record the route.
        [148, 0, 0, 0],
        [148, 8, 0, 0],
        [1, 148, 4, 0],
        [1, 1, 1, 148],
    ] {
        assert_eq!(with_options(&bad), Reason::UnsafeOptions, "{bad:?}");
    }
}

#[test]
fn chains_of_ipv6_headers_have_a_limit() {
    let plain = udp((WEB6, 5), (ME6, 80), b"hello");
    let pad: &[u8] = &[0, 0, 1, 4, 0, 0, 0, 0];
    let mut net = wide_open();
    let mut packet = plain.clone();
    for _ in 0..4 {
        packet = with_header(&packet, 60, pad);
        assert!(allowed(net.receive(SERVER, &packet)));
    }
    packet = with_header(&packet, 60, pad);
    assert_eq!(net.receive(SERVER, &packet), Reason::UnsafeOptions);
    let mut check = |packet: &[u8], reason| assert_eq!(net.receive(SERVER, packet), reason);

    let hop = with_header(&plain, 0, pad);
    check(&hop, Reason::Connection);
    check(&with_header(&hop, 60, pad), Reason::UnsafeOptions); // Not the first.
    check(&with_header(&hop, 0, pad), Reason::UnsafeOptions); // Twice.
    check(&with_header(&plain, 43, pad), Reason::UnsafeOptions); // Chooses the route.
    check(&with_header(&plain, 51, pad), Reason::UnknownProtocol);
    check(&with_header(&plain, 59, pad), Reason::UnknownProtocol);
    // A header that is longer than the packet.
    check(&with_header(&plain, 60, &[0, 9, 1, 4, 0, 0, 0, 0]), Reason::Damaged);
    // Options: unknown, jumbo, longer than their header, cut off.
    for (options, reason) in [
        ([0x3e, 4, 0, 0, 0, 0], Reason::UnsafeOptions),
        ([0xc2, 4, 0, 1, 0, 0], Reason::UnsafeOptions),
        ([1, 5, 0, 0, 0, 0], Reason::Damaged),
        ([1, 3, 0, 0, 0, 1], Reason::Damaged),
    ] {
        check(&with_header(&plain, 60, &[&[0, 0], options.as_slice()].concat()), reason);
    }
}

#[test]
fn fake_senders_are_refused() {
    let mut net = wide_open();
    for from in [
        ME,
        "127.0.0.1",
        "0.0.0.0",
        "0.1.2.3",
        "224.0.0.5",
        "240.0.0.1",
        "255.255.255.255",
        "192.168.1.255",
    ] {
        let reason = net.receive(SERVER, &udp((from, 5), (ME, 80), b"x"));
        assert_eq!(reason, Reason::FakeSender, "{from}");
    }
    for from in [ME6, ME_LINK, "::", "::1", "ff02::1", "::ffff:1.2.3.4", "::1.2.3.4"] {
        let reason = net.receive(SERVER, &udp((from, 5), (ME6, 80), b"x"));
        assert_eq!(reason, Reason::FakeSender, "{from}");
    }
    for to in ["192.168.1.6", "127.0.0.1", "10.0.0.255"] {
        let reason = net.receive(SERVER, &udp((WEB, 5), (to, 80), b"x"));
        assert_eq!(reason, Reason::WrongAddress, "{to}");
    }
    // The same for what our own programs send.
    for from in [NEAR, "0.0.0.0", "127.0.0.1"] {
        let reason = net.send(BROWSER, &udp((from, 5), (WEB, 80), b"x"));
        assert_eq!(reason, Reason::FakeSender, "{from}");
    }
    for to in [ME, "127.0.0.1", "0.0.0.0", "250.1.2.3"] {
        let reason = net.send(BROWSER, &udp((ME, 5), (to, 80), b"x"));
        assert_eq!(reason, Reason::WrongAddress, "{to}");
    }
    assert_eq!(net.send(BROWSER, &udp((ME6, 5), ("::1", 80), b"x")), Reason::WrongAddress);
    // Only UDP may go to many computers at once.
    for to in ["192.168.1.255", "255.255.255.255", "224.0.0.251"] {
        let syn = Segment::new(SYN, 1, 0);
        assert_eq!(net.receive(SERVER, &tcp((NEAR, 5), (to, 80), syn)), Reason::WrongAddress);
        assert_eq!(net.receive(SERVER, &ping(NEAR, to, 1)), Reason::WrongAddress, "{to}");
        assert_eq!(net.receive(SERVER, &udp((NEAR, 5), (to, 80), b"x")), Reason::Rule);
    }
}

#[test]
fn pieces_follow_the_first_one() {
    let data = vec![7; 3000];
    for (me, web) in [(ME, WEB), (ME6, WEB6)] {
        let pieces = cut((web, 53), (me, 4000), 99, &data, 1200);
        assert_eq!(pieces.len(), 3);
        let mut net = Net::open();
        // Not requested, so none of it.
        assert_eq!(net.receive(BROWSER, &pieces[0]), Reason::NotRequested);
        assert_eq!(net.receive(BROWSER, &pieces[1]), Reason::NoFirstPiece);

        net.send(BROWSER, &udp((me, 4000), (web, 53), b"x"));
        // The last two may change places, but the first must come first.
        assert_eq!(net.receive(Program::NONE, &pieces[2]), Reason::NoFirstPiece);
        for i in [0, 2, 1] {
            let verdict = net.pass(Program::NONE, Incoming, &pieces[i]);
            assert_eq!((verdict.reason, verdict.program), (Reason::Connection, BROWSER));
        }
        assert_eq!(net.receive(BROWSER, &pieces[1]), Reason::NoFirstPiece, "all there");
        // Sent by us, only the program that started it may go on.
        let pieces = cut((me, 4000), (web, 53), 7, &data, 1200);
        assert_eq!(net.send(BROWSER, &pieces[0]), Reason::Connection);
        net.send(GAME, &udp((me, 4001), (web, 53), b"x"));
        let same_id = cut((me, 4001), (web, 53), 7, &data, 1200);
        assert_eq!(net.send(GAME, &same_id[0]), Reason::OtherProgram);
        assert_eq!(net.send(GAME, &pieces[1]), Reason::OtherProgram);
        assert_eq!(net.send(BROWSER, &pieces[1]), Reason::Connection);
        net.now += 15_000;
        assert_eq!(net.send(BROWSER, &pieces[2]), Reason::NoFirstPiece, "too late");
    }
}

#[test]
fn suspicious_pieces_are_refused() {
    let data = vec![7; 3000];
    let mut message = udp_contents(53, 4000, &data);
    seal(WEB.parse().unwrap(), ME.parse().unwrap(), 17, &mut message);
    for (me, web) in [(ME, WEB), (ME6, WEB6)] {
        let start = |id| {
            let mut net = Net::open();
            net.send(BROWSER, &udp((me, 4000), (web, 53), b"x"));
            let first = piece(web, me, id, 0, true, &message[..1200]);
            assert_eq!(net.receive(BROWSER, &first), Reason::Connection);
            net
        };
        let part = |from: usize, to: usize, more| piece(web, me, 5, from, more, &message[from..to]);
        // Overlap by one unit, inside, and an exact repeat. Each spoils the rest.
        for overlap in [part(1192, 2400, true), part(0, 1200, true), part(600, 1112, true)] {
            let mut net = start(5);
            assert_eq!(net.receive(BROWSER, &overlap), Reason::OverlappingPiece);
            assert_eq!(net.receive(BROWSER, &part(1200, 2400, true)), Reason::OverlappingPiece);
            assert_eq!(net.receive(BROWSER, &part(0, 1200, true)), Reason::OverlappingPiece);
        }
        let mut net = start(5);
        let long = [message.as_slice(), &[0; 800]].concat();
        let cases = [
            ("too small", piece(web, me, 5, 1200, true, &message[..504])),
            ("not a multiple of 8", piece(web, me, 5, 1200, true, &message[..1001])),
            ("too small at the start", piece(web, me, 6, 0, true, &message[..256])),
            ("past the longest packet", piece(web, me, 5, 65_504, false, &message[..16])),
            ("starts with a wrong length", piece(web, me, 6, 0, true, &long[..3200])),
        ];
        for (name, packet) in cases {
            assert_eq!(net.receive(BROWSER, &packet), Reason::BadPiece, "{name}");
        }
        for (name, packet) in [
            ("longer than it said", piece(web, me, 5, 2400, false, &long[2400..3200])),
            ("ends too soon", piece(web, me, 5, 1200, false, &message[1200..2000])),
            ("goes on after its end", piece(web, me, 5, 2000, true, &long[2000..3008])),
        ] {
            let mut net = start(5);
            assert_eq!(net.receive(BROWSER, &packet), Reason::BadPiece, "{name}");
            assert_eq!(net.receive(BROWSER, &part(1200, 2400, true)), Reason::OverlappingPiece);
        }
    }
    // Only UDP may come in pieces.
    let mut net = wide_open();
    for (protocol, at) in [(6, 9), (1, 9)] {
        let first = piece(WEB, ME, 6, 0, true, &message[..1200]);
        assert_eq!(net.receive(SERVER, &with(&first, at, &[protocol])), Reason::BadPiece);
        let later = piece(WEB, ME, 6, 1200, true, &message[..1200]);
        assert_eq!(net.receive(SERVER, &with(&later, at, &[protocol])), Reason::BadPiece);
    }
    // A whole message with the header for pieces is fine, but not for neighbours.
    let whole = with_header(&udp((WEB6, 5), (ME6, 80), b"x"), 44, &[0; 8]);
    assert_eq!(net.receive(SERVER, &whole), Reason::Rule);
    assert_eq!(net.receive(SERVER, &with_header(&whole, 44, &[0; 8])), Reason::BadPiece);
    let ask = with_header(&neighbour(NEAR6, ME_LINK, 135, ME_LINK), 44, &[0; 8]);
    assert_eq!(net.receive(SERVER, &ask), Reason::Damaged);
}

#[test]
fn errors_must_be_about_something_we_sent() {
    for (me, web, router) in [(ME, WEB, "192.168.1.1"), (ME6, WEB6, "2001:db8:1::1")] {
        let sent = udp((me, 4000), (web, 53), b"hello");
        let mut net = Net::open();
        // Even when everything else is allowed in.
        net.rule(allow(Incoming));
        assert_eq!(net.receive(BROWSER, &unreachable(router, me, &sent)), Reason::NoConnection);
        net.send(BROWSER, &sent);
        for packet in [unreachable(router, me, &sent), too_big(router, me, 1400, &sent)] {
            let verdict = net.pass(Program::SYSTEM, Incoming, &packet);
            assert_eq!((verdict.reason, verdict.program), (Reason::Connection, BROWSER));
        }
        // About a packet that came from the other side, or another protocol.
        let theirs = udp((web, 53), (me, 4000), b"hello");
        assert_eq!(net.receive(BROWSER, &unreachable(web, me, &theirs)), Reason::NoConnection);
        let wrong = tcp((me, 4000), (web, 53), Segment::new(SYN, 1, 0));
        assert_eq!(net.receive(BROWSER, &unreachable(web, me, &wrong)), Reason::NoConnection);
        // "Send packets of 100 bytes" would slow everything down.
        assert_eq!(net.receive(BROWSER, &too_big(router, me, 100, &sent)), Reason::Damaged);

        // For TCP it must be about a byte that is on its way right now.
        net.connect(BROWSER, (me, 4001), (web, 443));
        let own = |sequence| {
            let data = Segment { data: b"hello", ..Segment::new(ACK, sequence, 501) };
            tcp((me, 4001), (web, 443), data)
        };
        assert_eq!(net.receive(BROWSER, &too_big(router, me, 1400, &own(101))), Reason::DoesNotFit);
        net.send(BROWSER, &own(101));
        assert_eq!(net.receive(BROWSER, &too_big(router, me, 1400, &own(101))), Reason::Connection);
        for sequence in [100, 106, 5_000_000] {
            let packet = too_big(router, me, 1400, &own(sequence));
            assert_eq!(net.receive(BROWSER, &packet), Reason::DoesNotFit, "{sequence}");
        }
        // About a ping, but never about another error.
        let asked = ping(me, web, 7);
        assert_eq!(net.receive(BROWSER, &unreachable(router, me, &asked)), Reason::NoConnection);
        net.send(BROWSER, &asked);
        assert_eq!(net.receive(BROWSER, &unreachable(router, me, &asked)), Reason::Connection);
        let error = unreachable(me, web, &theirs);
        assert_eq!(net.receive(BROWSER, &unreachable(router, me, &error)), Reason::NotNeeded);
        // Going out, only chos may send them, and only about what came in.
        assert_eq!(net.send(BROWSER, &unreachable(me, web, &theirs)), Reason::SystemOnly);
        assert_eq!(net.send(Program::SYSTEM, &unreachable(me, web, &theirs)), Reason::Connection);
        let other = udp((web, 54), (me, 4000), b"hello");
        assert_eq!(net.send(Program::SYSTEM, &unreachable(me, web, &other)), Reason::NoConnection);
    }
}

#[test]
fn ipv6_can_find_its_neighbours_and_nothing_more() {
    let mut net = Net::new();
    net.rule(block(Incoming)); // No rule can break the network itself.
    let advert = icmp(NEAR6, "ff02::1", 134, 0, &[64, 0, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0]);
    let query = icmp(NEAR6, "ff02::1", 130, 0, &[0; 24]);
    let good = [
        neighbour(NEAR6, ME_LINK, 135, ME_LINK),
        neighbour("::", "ff02::1:ff00:5", 135, ME6), // "Is this address free?"
        neighbour(NEAR6, ME_LINK, 136, NEAR6),
        neighbour(ME6, "ff02::1", 136, ME6), // "No, I have that address already."
        advert.clone(),
        with_header(&query, 0, &[0, 0, 5, 2, 0, 0, 1, 0]),
    ];
    for (i, packet) in good.iter().enumerate() {
        assert_eq!(net.receive(Program::NONE, packet), Reason::Needed, "{i}");
    }
    let hops = |packet: &[u8], hops| with(packet, 7, &[hops]);
    let zero_option = icmp(NEAR6, ME_LINK, 135, 0, &{
        let mut rest = [0; 28];
        rest[4..20].copy_from_slice(&"fe80::5".parse::<std::net::Ipv6Addr>().unwrap().octets());
        rest[20] = 1; // An option with length zero would never end.
        rest
    });
    let bad = [
        (hops(&good[0], 254), Reason::FakeSender), // Came through a router.
        (hops(&good[4], 64), Reason::FakeSender),
        (hops(&query, 64), Reason::FakeSender),
        (neighbour(NEAR6, ME_LINK, 135, "fe80::77"), Reason::NotNeeded),
        (neighbour(NEAR6, ME_LINK, 136, "ff02::1"), Reason::Damaged),
        (neighbour("::", ME_LINK, 135, ME_LINK), Reason::FakeSender),
        (neighbour("::", "ff02::1", 136, NEAR6), Reason::FakeSender),
        (neighbour(ME6, "ff02::1", 136, NEAR6), Reason::FakeSender),
        (icmp(WEB6, "ff02::1", 134, 0, &[0; 12]), Reason::NotNeeded), // Not next to us.
        (icmp(NEAR6, ME_LINK, 133, 0, &[0; 4]), Reason::NotNeeded),   // We are no router.
        (icmp(NEAR6, ME_LINK, 137, 0, &[0; 36]), Reason::NotNeeded),  // Redirect.
        (icmp(NEAR6, ME_LINK, 134, 1, &[0; 12]), Reason::Damaged),
        (zero_option, Reason::Damaged),
    ];
    for (i, (packet, reason)) in bad.iter().enumerate() {
        assert_eq!(net.receive(Program::NONE, packet), *reason, "{i}");
    }
    let router = icmp(ME_LINK, "ff02::2", 133, 0, &[0; 4]);
    let who = neighbour(ME_LINK, "ff02::1:ff00:9", 135, NEAR6);
    let free = neighbour("::", "ff02::1:ff00:5", 135, ME6);
    let here = neighbour(ME_LINK, NEAR6, 136, ME_LINK);
    for packet in [router, who, free, here] {
        assert_eq!(net.send(Program::SYSTEM, &packet), Reason::Needed);
        // A program could otherwise pose as another computer.
        assert!(!allowed(net.send(BROWSER, &packet)));
    }
    let fake_router = icmp(ME_LINK, "ff02::1", 134, 0, &[0; 12]);
    assert_eq!(net.send(Program::SYSTEM, &fake_router), Reason::NotNeeded);
    // The old kind of redirect.
    let redirect = icmp(NEAR, ME, 5, 1, &[0; 36]);
    assert_eq!(net.receive(Program::NONE, &redirect), Reason::NotNeeded);
}

#[test]
fn a_computer_can_get_its_address() {
    let mut net = Net::new();
    net.wall.new_network();
    let everyone = "255.255.255.255";
    let ask = udp(("0.0.0.0", 68), (everyone, 67), b"discover");
    let offer = udp(("192.168.1.1", 67), (everyone, 68), b"offer");
    assert_eq!(net.receive(Program::SYSTEM, &offer), Reason::NotRequested);
    assert_eq!(net.send(BROWSER, &ask), Reason::FakeSender);
    assert_eq!(net.send(Program::SYSTEM, &ask), Reason::Default);
    assert_eq!(net.receive(Program::SYSTEM, &offer), Reason::Connection);
    let other_port = udp(("192.168.1.1", 66), (everyone, 68), b"offer");
    assert_eq!(net.receive(Program::SYSTEM, &other_port), Reason::NotRequested);
    let other = udp(("0.0.0.0", 70), (WEB, 80), b"x");
    assert_eq!(net.send(Program::SYSTEM, &other), Reason::FakeSender);
    net.now += 5000;
    assert_eq!(net.receive(Program::SYSTEM, &offer), Reason::NotRequested, "too late");
}

#[test]
fn a_question_to_a_group_can_be_answered_by_anyone_near() {
    for (me, group, near, far) in [
        (ME, "239.255.255.250", NEAR, WEB),
        (ME, "192.168.1.255", NEAR, WEB),
        (ME_LINK, "ff02::fb", NEAR6, WEB6),
    ] {
        let mut net = Net::open();
        assert_eq!(net.send(BROWSER, &udp((me, 4000), (group, 1900), b"who?")), Reason::Default);
        let reply = |from, port| udp((from, port), (me, 4000), b"me");
        let verdict = net.pass(Program::NONE, Incoming, &reply(near, 1900));
        assert_eq!((verdict.reason, verdict.program), (Reason::Connection, BROWSER));
        assert_eq!(net.receive(BROWSER, &reply(near, 1901)), Reason::NotRequested);
        assert_eq!(net.receive(BROWSER, &reply(far, 1900)), Reason::NotRequested);
        net.now += 5000;
        assert_eq!(net.receive(BROWSER, &reply(near, 1900)), Reason::NotRequested);
        // Each question is judged, also while an earlier one is still open.
        net.send(BROWSER, &udp((me, 4000), (group, 1900), b"who?"));
        let network = Remote::network(address(group), 32);
        net.rule(Rule { remote: network, ..block(Out) });
        let again = udp((me, 4000), (group, 1900), b"who?");
        assert_eq!(net.send(BROWSER, &again), Reason::BlockRule);
    }
}

#[test]
fn a_batch_gives_the_same_answers_as_one_at_a_time() {
    let mut random = Random(3);
    let (mut one, mut many) = (Net::open(), Net::open());
    let (mut bytes, mut packets, mut expected) = (vec![], vec![], vec![]);
    for _ in 0..500 {
        let (port, ours) = (1 + random.below(20) as u16, random.one_in(2));
        let (a, b) = ((ME, port), (WEB, 53));
        let packet = if ours { udp(a, b, b"x") } else { udp(b, a, b"y") };
        let direction = if ours { Out } else { Incoming };
        expected.push(one.pass(BROWSER, direction, &packet));
        let start = bytes.len() as u32;
        packets.push(Packet { start, length: packet.len() as u32, program: BROWSER, direction });
        bytes.extend(packet);
    }
    let mut verdicts = vec![Verdict::BLOCKED; 500];
    assert_eq!(many.wall.check_batch(many.now, &bytes, &packets, &mut verdicts), 500);
    assert_eq!(verdicts, expected);
    assert!(*one.wall == *many.wall);
    // Without room for a verdict, a packet is not decided at all.
    assert_eq!(many.wall.check_batch(many.now, &bytes, &packets, &mut verdicts[..7]), 7);
}
