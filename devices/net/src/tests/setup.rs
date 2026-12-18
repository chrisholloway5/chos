//! Getting IPv6 addresses, with neighbours and routers that are not to be trusted.

use super::pretend::{ADDRESS, Random};
use crate::address::{Cidr, IpAddress, Own};
use crate::setup::{Setup, Stage};

const SECOND: u64 = 1_000_000;
const ROUTER: [u8; 16] = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
const NETWORK: [u8; 8] = [0x20, 1, 0xd, 0xb8, 0, 0, 0, 5];

/// A message as the firewall would have let it in. It checks the checksum, not we.
fn message(from: &[u8; 16], hops: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = vec![0; 54];
    frame[12..14].copy_from_slice(&[0x86, 0xdd]);
    frame[14] = 0x60;
    frame[18..20].copy_from_slice(&(body.len() as u16).to_be_bytes());
    frame[20..22].copy_from_slice(&[58, hops]);
    frame[22..38].copy_from_slice(from);
    frame.extend(body);
    frame
}

fn router(life: u16, network: &[u8; 8], valid: u32) -> Vec<u8> {
    let mut body = vec![134, 0, 0, 0, 64, 0];
    body.extend(life.to_be_bytes());
    body.extend([0; 8]);
    body.extend([3, 4, 64, 0xc0]);
    body.extend(valid.to_be_bytes());
    body.extend(valid.min(100).to_be_bytes());
    body.extend([0; 4]);
    body.extend(network);
    body.extend([0; 8]);
    body
}

fn about(kind: u8, address: &[u8; 16]) -> Vec<u8> {
    let mut body = vec![kind, 0, 0, 0, 0, 0, 0, 0];
    body.extend(address);
    body
}

/// Lets time pass, and returns everything that was sent.
fn run(setup: &mut Setup, now: &mut u64, seconds: u64) -> Vec<Vec<u8>> {
    let mut sent = Vec::new();
    for _ in 0..seconds * 10 {
        let mut frame = [0; 1514];
        loop {
            let length = setup.next(*now, &mut frame);
            if length == 0 {
                break;
            }
            sent.push(frame[..length].to_vec());
        }
        setup.end_old(*now);
        *now += SECOND / 10;
    }
    sent
}

fn begun() -> (Setup, u64) {
    let mut setup = Setup::new();
    setup.start(ADDRESS, 77);
    (setup, SECOND)
}

#[test]
fn an_address_is_tested_before_it_is_used() {
    let (mut setup, mut now) = begun();
    let sent = run(&mut setup, &mut now, 1);
    // One question, from nobody, about the address.
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0][54], &sent[0][22..38]), (135, &[0; 16][..]));
    assert_eq!(sent[0][62..78], setup.places[0].address);
    assert_eq!(setup.places[0].stage, Stage::Asked);
    run(&mut setup, &mut now, 1);
    assert_eq!(setup.places[0].stage, Stage::Ready);
}

#[test]
fn a_taken_address_is_replaced_and_three_are_enough() {
    let (mut setup, mut now) = begun();
    let mut seen = Vec::new();
    for _ in 0..3 {
        run(&mut setup, &mut now, 0);
        let address = setup.places[0].address;
        assert!(!seen.contains(&address));
        seen.push(address);
        setup.look(now, &message(&ROUTER, 255, &about(136, &address)));
    }
    assert_eq!(setup.places[0].stage, Stage::Taken);
    run(&mut setup, &mut now, 10);
    assert_eq!(setup.places[0].stage, Stage::Taken);
}

#[test]
fn our_address_is_defended() {
    let (mut setup, mut now) = begun();
    run(&mut setup, &mut now, 20);
    let address = setup.places[0].address;
    setup.look(now, &message(&[0; 16], 255, &about(135, &address)));
    let sent = run(&mut setup, &mut now, 1);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0][54], &sent[0][62..78]), (136, &address[..]));
    assert_eq!(setup.places[0].stage, Stage::Ready);
    // A neighbour who claims it later cannot take it away.
    setup.look(now, &message(&ROUTER, 255, &about(136, &address)));
    assert_eq!(setup.places[0].stage, Stage::Ready);
}

#[test]
fn a_router_gives_an_address_that_ends_in_time() {
    let (mut setup, mut now) = begun();
    let sent = run(&mut setup, &mut now, 20);
    // Three questions to routers that do not exist, then silence.
    assert_eq!(sent.iter().filter(|frame| frame[54] == 133).count(), 3);
    setup.look(now, &message(&ROUTER, 255, &router(60, &NETWORK, 600)));
    run(&mut setup, &mut now, 2);
    let place = *setup.places.iter().find(|p| p.address[..8] == NETWORK).expect("an address");
    assert!(place.stage == Stage::Ready && place.on_link);
    assert_eq!(setup.router, ROUTER);
    let sent = run(&mut setup, &mut now, 70);
    assert_eq!(setup.router, [0; 16]);
    // Perhaps there is another one now.
    assert_eq!(sent.iter().filter(|frame| frame[54] == 133).count(), 3);
    run(&mut setup, &mut now, 600);
    assert!(setup.places.iter().all(|p| p.address[..8] != NETWORK));
}

#[test]
fn one_false_message_cannot_end_an_address_early() {
    let (mut setup, mut now) = begun();
    run(&mut setup, &mut now, 2);
    setup.look(now, &message(&ROUTER, 255, &router(1800, &NETWORK, 86400)));
    run(&mut setup, &mut now, 2);
    setup.look(now, &message(&ROUTER, 255, &router(1800, &NETWORK, 1)));
    run(&mut setup, &mut now, 10);
    assert!(setup.places.iter().any(|p| p.address[..8] == NETWORK));
    now += 7200 * SECOND;
    run(&mut setup, &mut now, 1);
    assert!(setup.places.iter().all(|p| p.address[..8] != NETWORK));
}

#[test]
fn messages_from_elsewhere_do_not_count() {
    let (mut setup, mut now) = begun();
    run(&mut setup, &mut now, 2);
    // It passed another router, or does not come from a router's own address.
    setup.look(now, &message(&ROUTER, 254, &router(60, &NETWORK, 600)));
    let mut far = ROUTER;
    far[..2].copy_from_slice(&[0x20, 1]);
    setup.look(now, &message(&far, 255, &router(60, &NETWORK, 600)));
    // Networks that nobody may announce.
    setup.look(now, &message(&ROUTER, 255, &router(0, &[0xff; 8], 600)));
    setup.look(now, &message(&ROUTER, 255, &router(0, &[0xfe, 0x80, 0, 0, 0, 0, 0, 0], 600)));
    run(&mut setup, &mut now, 2);
    assert_eq!(setup.router, [0; 16]);
    assert!(setup.places[1..].iter().all(|p| p.stage == Stage::Empty));
}

#[test]
fn random_messages_do_no_harm() {
    let mut random = Random(11);
    let (mut setup, mut now) = begun();
    for i in 0..300_000 {
        let mut body = match random.below(3) {
            0 => {
                about(135 + random.below(2) as u8, &setup.places[random.below(3) as usize].address)
            }
            _ => router(
                random.next() as u16,
                &[0x20, random.below(6) as u8, 0, 0, 0, 0, 0, 0],
                random.next() as u32,
            ),
        };
        for _ in 0..random.below(4) {
            let at = random.below(body.len() as u64) as usize;
            body[at] = random.next() as u8;
        }
        body.truncate(random.below(body.len() as u64 * 4) as usize + 1);
        let mut from = ROUTER;
        from[15] = random.below(3) as u8;
        let from = if random.below(4) == 0 { [0; 16] } else { from };
        setup.look(now, &message(&from, 255, &body));
        if i % 8 == 0 {
            run(&mut setup, &mut now, random.below(2));
            now += random.below(2000) * SECOND;
        }
        if i % 5000 == 0 {
            setup.start(ADDRESS, i);
        }
        assert!(setup.places[0].address[..2] == [0xfe, 0x80]);
    }
}

/// A router takes a network out of use by shortening the time in which new
/// conversations may use it. Those that have begun go on.
#[test]
fn an_address_retires_before_it_ends() {
    let (mut setup, mut now) = begun();
    let place = |setup: &Setup| *setup.places.iter().find(|p| p.address[..8] == NETWORK).unwrap();
    run(&mut setup, &mut now, 2);
    // `router` says 100 seconds, of the 600 in which the address works.
    setup.look(now, &message(&ROUTER, 255, &router(1800, &NETWORK, 600)));
    run(&mut setup, &mut now, 90);
    assert!(!place(&setup).retiring);
    setup.changed = false;
    run(&mut setup, &mut now, 12);
    assert!(place(&setup).retiring && place(&setup).stage == Stage::Ready && setup.changed);
    setup.look(now, &message(&ROUTER, 255, &router(1800, &NETWORK, 600)));
    run(&mut setup, &mut now, 1);
    assert!(!place(&setup).retiring);
    // At once, for a router that is being replaced.
    setup.look(now, &message(&ROUTER, 255, &router(1800, &NETWORK, 0)));
    run(&mut setup, &mut now, 1);
    assert!(place(&setup).retiring && place(&setup).stage == Stage::Ready);
}

#[test]
fn new_conversations_avoid_an_address_that_retires() {
    let address = |net: u16, last: u16| IpAddress::v6(0x2001, 0xdb8, net, 0, 0, 0, 0, last);
    let cidr = |net, retiring| Cidr { address: address(net, 1), bits: 64, retiring };
    let local = IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 1);
    let mut own = Own::new(ADDRESS);
    own.add(Cidr { address: local, bits: 64, retiring: false });
    own.add(cidr(1, true));
    // Better than none.
    assert_eq!(own.source(address(9, 9)), address(1, 1));
    own.add(cidr(2, false));
    assert_eq!(own.source(address(9, 9)), address(2, 1));
    assert_eq!(own.source(address(1, 9)), address(2, 1));
    assert_eq!(own.source(IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 9)), local);
    assert_eq!(own.source(IpAddress::v4(10, 0, 0, 1)), IpAddress::NONE);
}
