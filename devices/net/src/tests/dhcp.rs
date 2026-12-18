//! Getting and keeping an IPv4 address, from servers that change their minds.

use super::pretend::Kind;
use super::router;
use super::whole::{Pc, SECOND, firewall, repair};
use crate::network::IpAddress;

/// Where the options of a message start in its frame, after "what kind" (53, 1, kind).
const KIND: usize = 14 + 28 + 240 + 2;
const GIVEN: usize = 14 + 28 + 16;

fn is_dhcp(frame: &[u8], port: u8) -> bool {
    frame.len() > KIND && frame[23] == 17 && frame[36..38] == [0, port]
}

/// A PC on a cable where `change` may alter or drop what the DHCP server says.
struct World {
    pc: Pc,
    /// The kind of every question, whether it went to everybody, and when.
    asked: Vec<(u8, bool, u64)>,
}

impl World {
    fn new() -> World {
        World { pc: Pc::new(Kind::Virtio, 0x0a, firewall()), asked: Vec::new() }
    }

    fn run(&mut self, seconds: u64, mut change: impl FnMut(&mut Vec<u8>) -> bool) {
        let end = self.pc.bus.now + seconds * SECOND;
        while self.pc.bus.now < end {
            let now = self.pc.bus.now;
            for frame in self.pc.step(5000) {
                if is_dhcp(&frame, 67) {
                    self.asked.push((frame[KIND], frame[0] == 0xff, now));
                }
                for mut answer in router::answer(&frame) {
                    if !is_dhcp(&answer, 68) || change(&mut answer) {
                        repair(&mut answer);
                        self.pc.bus.inbox.push_back(answer);
                    }
                }
            }
        }
    }

    fn address(&self) -> Option<IpAddress> {
        self.pc.net.lease().map(|lease| lease.address)
    }
}

const OURS: Option<IpAddress> = Some(IpAddress::v4(10, 77, 0, 10));

#[test]
fn a_lease_is_renewed_in_time_and_ends_if_nobody_answers() {
    let mut world = World::new();
    world.run(10, |_| true);
    assert_eq!(world.address(), OURS);
    // The router gives an hour. Half of it later, we ask that server alone.
    world.asked.clear();
    world.run(1900, |_| true);
    assert_eq!(world.address(), OURS);
    assert!(matches!(world.asked[..], [(3, false, _)]), "{:?}", world.asked);
    // From now on nobody answers. First we ask the same one, then everybody.
    let renewed = world.asked[0].2;
    world.asked.clear();
    world.run(3400, |_| false);
    assert_eq!(world.address(), OURS);
    assert!(world.asked.len() < 20);
    for (kind, to_all, when) in &world.asked {
        let hour = when - renewed;
        assert_eq!((*kind, *to_all), (3, hour > 3150 * SECOND), "after {hour}");
    }
    assert!(world.asked.iter().any(|(_, to_all, _)| *to_all));
    world.run(300, |_| false);
    assert_eq!(world.address(), None);
    world.run(20, |_| true);
    assert_eq!(world.address(), OURS);
}

#[test]
fn a_no_starts_the_search_again() {
    let mut world = World::new();
    let mut refusals = 0;
    world.run(30, |answer| {
        if answer[KIND] == 5 && refusals < 2 {
            refusals += 1;
            answer[KIND] = 6;
        }
        true
    });
    assert_eq!((refusals, world.address()), (2, OURS));
    // The same when we ask to keep it.
    world.run(1900, |answer| {
        if answer[KIND] == 5 && refusals < 3 {
            refusals += 1;
            answer[KIND] = 6;
        }
        true
    });
    assert_eq!((refusals, world.address()), (3, OURS));
}

/// Each question gets an answer at once, so only we can slow this down.
#[test]
fn a_server_that_always_says_no_is_asked_slowly() {
    let mut world = World::new();
    world.run(30, |answer| {
        if answer[KIND] == 5 {
            answer[KIND] = 6;
        }
        true
    });
    assert_eq!(world.address(), None);
    assert!((20..70).contains(&world.asked.len()), "{}", world.asked.len());
    world.run(5, |_| true);
    assert_eq!(world.address(), OURS);
}

#[test]
fn a_renewed_lease_may_bring_another_address() {
    let mut world = World::new();
    world.run(10, |_| true);
    world.run(1900, |answer| {
        answer[GIVEN + 3] = 44;
        true
    });
    assert_eq!(world.address(), Some(IpAddress::v4(10, 77, 0, 44)));
    assert_eq!(world.pc.net.gate.v4, [10, 77, 0, 44]);
    assert!(world.pc.net.addresses().iter().all(|own| Some(own.address) != OURS));
}

#[test]
fn nonsense_from_a_server_is_not_believed() {
    type Change = fn(&mut Vec<u8>);
    let changes: [(&str, Change); 7] = [
        ("another question", |answer| answer[14 + 28 + 4] ^= 1),
        ("another card", |answer| answer[14 + 28 + 33] ^= 1),
        ("a group's address", |answer| answer[GIVEN] = 224),
        ("no address", |answer| answer[GIVEN..GIVEN + 4].fill(0)),
        ("not an answer", |answer| answer[14 + 28] = 1),
        ("no marker", |answer| answer[14 + 28 + 236] ^= 1),
        ("a cut option", |answer| answer[KIND + 2] = 200),
    ];
    for (what, change) in changes {
        let mut world = World::new();
        world.run(15, |answer| {
            change(answer);
            true
        });
        assert_eq!(world.address(), None, "{what}");
        // And it did not get stuck.
        world.run(60, |_| true);
        assert_eq!(world.address(), OURS, "{what}");
    }
}
