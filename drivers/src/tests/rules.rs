//! Which driver is used, what it gets, and what happens when it fails.

use super::*;
use crate::Refusal;
use crate::device::{Protection, Why};
use crate::package::{Kind, Match, Needs};
use crate::pci::Answers;
use crate::range::Range;
use crate::run::Grant;
use crate::sample;
use chos_abi::capability::{Issuer, Rights};

#[test]
fn the_most_exact_driver_wins() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    pc.install(0, 2).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V20));
    // Made for exactly this drive, so it wins although its version is lower.
    pc.install(1, 0).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("crucial-nvme", V10));
    let exact = pc.state.find(b"crucial-nvme").unwrap();
    pc.state.set_driver_on(exact, false).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V20));
    pc.state.set_driver_on(exact, true).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("crucial-nvme", V10));
    pc.state.remove(exact).unwrap();
    assert_eq!(pc.install(1, 0), Err(Refusal::Busy));
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V20));
    assert_eq!(pc.state.find(b"crucial-nvme"), None);
}

/// Each kind of match, from the most to the least exact.
#[test]
fn the_ranking_is_in_the_documented_order() {
    let mut pc = Pc::with_devices();
    let row = pc.row_at(0x0c, 0, 0);
    let ids = pc.state.devices[row].hardware.ids;
    let base = Match {
        kind: Kind::None,
        bus: 1,
        class: ids.class,
        subclass: ids.subclass,
        protocol: ids.protocol,
        part: 0,
        revision: ids.revision,
        vendor: ids.vendor,
        device: ids.device,
        sub_vendor: ids.sub_vendor,
        sub_device: ids.sub_device,
    };
    let order = [
        Kind::WideClass,
        Kind::Class,
        Kind::Model,
        Kind::ModelRevision,
        Kind::Board,
        Kind::BoardRevision,
    ];
    for (i, kind) in order.into_iter().enumerate() {
        let mut description = sample::describe(0, 0);
        description.name[..2].copy_from_slice(&[b'a' + i as u8, b'-']);
        description.version.matches[0] = Match { kind, ..base };
        description.version.needs = Needs::default();
        let file = sample::read_file(&sample::file_bytes(0, 0), b"");
        let package = sample::sign(&description, &sample::key(0), file);
        pc.state.approve(&package.digest).unwrap();
        let driver = pc.state.install(&package.bytes, &package.file, 0).unwrap();
        pc.settle();
        assert_eq!(pc.state.devices[row].driver as usize, driver, "{kind:?}");
        // A second one just as exact does not take over.
        description.name[0] = b'z' - i as u8;
        description.version.number = [9, 9, 9, 9];
        let package = sample::sign(&description, &sample::key(0), file);
        pc.state.approve(&package.digest).unwrap();
        pc.state.install(&package.bytes, &package.file, 0).unwrap();
        pc.settle();
        assert_eq!(pc.state.devices[row].driver as usize, driver, "{kind:?} again");
    }
}

#[test]
fn a_driver_gets_its_own_device_and_nothing_else() {
    let mut pc = Pc::with_devices();
    for driver in 0..8 {
        pc.install(driver, 0).unwrap();
    }
    pc.settle();
    let network = pc.row_at(6, 0, 0);
    let run = pc.run_of(network);
    let grants: Vec<Grant> = (0..).map_while(|n| pc.state.grant(run, n)).collect();
    let range = |start, length| Range::new(start, length).unwrap();
    let shared = range(0x10_0000_0000 + network as u64 * (8 << 20), 8 << 20);
    assert_eq!(
        grants,
        [
            Grant::Window { window: 0, range: range(0xdc80_0000, 512 << 10) },
            Grant::Window { window: 2, range: range(0xdc8a_0000, 4 << 10) },
            Grant::Window { window: 4, range: range(0xdc40_0000, 4 << 20) },
            Grant::Shared { range: shared },
            Grant::Interrupts { first: network as u32 * 8, count: 8 },
        ]
    );
    let issuer = Issuer { machine: 0, boot: 5 };
    let capability = grants[0].capability(issuer, 77).unwrap();
    assert_eq!(
        (capability.object, capability.start, capability.length),
        (77, 0xdc80_0000, 0x8_0000)
    );
    assert_eq!(capability.rights, Rights::READ.or(Rights::WRITE));
    assert_eq!(capability.generation, 0, "useless until the kernel puts it in a table");

    // All rights are gone once it has ended.
    pc.state.set_device_on(pc.state.id(network), false).unwrap();
    pc.settle();
    assert_eq!(pc.state.grant(run, 0), None);
    assert_eq!(pc.state.devices[network].why, Why::Off);
}

#[test]
fn unprotected_devices_wait_for_the_owner() {
    let mut pc = Pc::new();
    for i in 0..sample::DEVICES {
        let (place, answers) = (pc.kit.places[i], &pc.kit.answers[i]);
        pc.state.pci_arrived(place, answers, Protection::NONE, 0).unwrap();
    }
    pc.install(0, 0).unwrap();
    pc.settle();
    let drive = pc.row_at(2, 0, 0);
    assert_eq!(pc.state.devices[drive].why, Why::Unprotected);
    pc.state.accept_unprotected(pc.state.id(drive), true).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V10));
    assert_eq!(pc.state.devices[pc.row_at(0x78, 0, 0)].why, Why::Unprotected, "only that one");
    pc.state.accept_unprotected(pc.state.id(drive), false).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), None);
}

/// A driver can say that it shares no memory and still order its device to write
/// anywhere, so its word changes nothing.
#[test]
fn a_fixed_device_also_waits_for_the_owner() {
    let mut pc = Pc::with_devices();
    let name = b"AMDI0040";
    let windows = [Range::new(0xdf00_0000, 4096).unwrap(), Range::EMPTY];
    let id = pc.state.fixed_arrived(name, [8, 5], &windows, 1, 0).unwrap();
    let row = id.row as usize;
    let part = |at: usize| u16::from_le_bytes([name[at], name[at + 1]]);
    let entry = Match {
        kind: Kind::Model,
        bus: 3,
        vendor: part(0),
        device: part(2),
        sub_vendor: part(4),
        sub_device: part(6),
        ..Match::default()
    };
    let needs = [(1, 0), (0, 4096), (1, 4096)];
    for (i, (windows, dma)) in needs.into_iter().enumerate() {
        let needs = Needs { windows, interrupts: 1, dma };
        let driver = pc.custom(&[b's', b'd', b'0' + i as u8], entry, needs);
        pc.settle();
        assert_eq!(pc.state.devices[row].why, Why::Unprotected, "{needs:?}");
        pc.state.accept_unprotected(id, true).unwrap();
        pc.settle();
        assert!(pc.working(row).is_some());
        pc.state.accept_unprotected(id, false).unwrap();
        pc.state.remove(driver).unwrap();
        pc.settle();
    }
}

#[test]
fn the_card_chos_runs_on_is_out_of_reach() {
    // Its sound part arrives first and gets a driver, until the card itself shows
    // that the two cannot be kept apart.
    let mut pc = Pc::new();
    pc.arrive(1);
    let sound = pc.arrive(11);
    pc.install(7, 0).unwrap();
    pc.settle();
    assert_eq!(pc.working(sound), is("sound", V10));
    let card = pc.arrive(10);
    pc.settle();
    assert_eq!(pc.state.devices[sound].why, Why::TiedToChos);
    assert_eq!(pc.state.devices[card].why, Why::OwnedByChos);
}

#[test]
fn the_card_is_recognised_even_if_the_rest_makes_no_sense() {
    let mut pc = Pc::new();
    pc.arrive(1);
    pc.install(7, 0).unwrap();
    let mut answers = Answers { ..pc.kit.answers[10] };
    answers.config[0xa1] = 0x40; // Its feature list goes round in circles.
    let protection = pc.kit.protection(10);
    let card = pc.state.pci_arrived(pc.kit.places[10], &answers, protection, 0).unwrap();
    let sound = pc.arrive(11);
    pc.settle();
    assert_eq!(pc.state.device(card).unwrap().why, Why::OwnedByChos);
    assert_eq!(pc.state.devices[sound].why, Why::TiedToChos);
}

/// Otherwise anything that is plugged in could stop the drivers of its neighbours.
#[test]
fn a_device_elsewhere_cannot_pass_for_the_card() {
    let mut pc = Pc::with_devices();
    pc.install(2, 0).unwrap();
    pc.settle();
    let neighbour = pc.row_at(0x10, 0, 0);
    let place = crate::arrive::pci_place(0, 0x0b, 1, 0);
    let mut answers = Answers { ..pc.kit.answers[10] };
    for broken in [false, true] {
        answers.config[0xa1] = if broken { 0x40 } else { 0 };
        let group = pc.state.devices[neighbour].protection;
        let id = pc.state.pci_arrived(place, &answers, group, 0).unwrap();
        pc.state.review_all();
        pc.settle();
        let why = if broken { Why::Damaged } else { Why::OutOfPlace };
        assert_eq!(pc.state.device(id).unwrap().why, why);
        assert_eq!(pc.working(neighbour), is("usb-controller", V10));
        pc.state.device_gone(id, 0).unwrap();
    }
}

#[test]
fn a_driver_that_asks_for_what_is_not_there_is_not_used() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    for needs in [
        Needs { windows: 0b11, interrupts: 0, dma: 0 },
        Needs { windows: 1, interrupts: 0, dma: 9 << 20 },
    ] {
        let mut description = sample::describe(0, 0);
        description.version.needs = needs;
        let file = sample::read_file(&sample::file_bytes(0, 0), b"");
        let package = sample::sign(&description, &sample::key(0), file);
        pc.state.approve(&package.digest).unwrap();
        let driver = pc.state.install(&package.bytes, &package.file, 0).unwrap();
        pc.settle();
        assert_eq!(pc.state.devices[drive].why, Why::Lacking);
        pc.state.remove(driver).unwrap();
        pc.settle();
    }
}

/// One call of `poll` must stay short on the GPU, however much there is to decide.
#[test]
fn one_poll_decides_about_few_devices() {
    let mut pc = Pc::with_devices();
    pc.settle();
    pc.state.review_all();
    let waiting = |pc: &Pc| pc.state.devices.iter().filter(|d| d.in_use() && d.review != 0).count();
    let mut left = waiting(&pc);
    assert_eq!(left, sample::DEVICES);
    while left > 0 {
        let step = pc.state.poll(0);
        let now = waiting(&pc);
        assert!(left - now <= 16 && now < left, "{left} to {now}");
        assert_eq!(step == Step::Idle, now == 0);
        left = now;
    }
}

#[test]
fn a_new_version_that_never_gets_ready_is_rolled_back_at_once() {
    let mut pc = Pc::with_devices();
    pc.broken = vec![(V11, Fault::NeverReady)];
    let drives = [pc.row_at(2, 0, 0), pc.row_at(0x78, 0, 0)];
    let driver = pc.install(0, 0).unwrap();
    pc.settle();
    pc.install(0, 1).unwrap();
    pc.settle();
    assert_eq!(pc.working(drives[0]), None);
    pc.wait(11_000);
    for drive in drives {
        assert_eq!(pc.working(drive), is("nvme", V10));
    }
    let state = &mut pc.state;
    assert_eq!(state.drivers[driver].went_back_from(), Some(V11));
    assert_eq!(pc.install(0, 1), Err(Refusal::FailedBefore));
    // But a later version may try, and so may this one if the owner insists.
    pc.install(0, 2).unwrap();
    pc.settle();
    assert_eq!(pc.working(drives[0]), is("nvme", V20));
    assert_eq!(pc.state.drivers[driver].went_back_from(), None, "that is over");
    pc.state.roll_back(driver).unwrap();
    pc.state.try_again(driver).unwrap();
    pc.broken.clear();
    pc.install(0, 1).unwrap();
    pc.settle();
    assert_eq!(pc.working(drives[0]), is("nvme", V11));
}

#[test]
fn a_new_version_that_keeps_crashing_is_rolled_back() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    let driver = pc.install(0, 0).unwrap();
    pc.settle();
    pc.wait(601_000);
    assert_eq!(pc.state.drivers[driver].current.proven, 1);
    pc.broken = vec![(V20, Fault::Crashes)];
    pc.install(0, 2).unwrap();
    pc.settle();
    // It did get ready, so it gets three chances, with longer and longer pauses.
    assert_eq!(pc.working(drive), None);
    pc.wait(2_000);
    assert_eq!(pc.working(drive), None);
    pc.wait(5_000);
    assert_eq!(pc.working(drive), is("nvme", V10));
    assert_eq!(pc.state.drivers[driver].went_back_from(), Some(V20));
}

#[test]
fn the_last_version_that_worked_is_kept() {
    let mut pc = Pc::with_devices();
    let driver = pc.install(0, 0).unwrap();
    pc.settle();
    pc.wait(601_000);
    // 1.1 works, but is replaced before it has proved itself.
    pc.install(0, 1).unwrap();
    pc.settle();
    pc.install(0, 2).unwrap();
    assert_eq!(pc.state.drivers[driver].previous.number, V10);
    pc.settle();
    pc.wait(601_000);
    assert_eq!(pc.state.drivers[driver].current.proven, 1);
    assert_eq!(pc.install(0, 1), Err(Refusal::OlderVersion));
    pc.state.roll_back(driver).unwrap();
    pc.settle();
    assert_eq!(pc.working(pc.row_at(2, 0, 0)), is("nvme", V10));
    assert_eq!(pc.state.roll_back(driver), Err(Refusal::NothingToGoBackTo));
}

/// A version that you no longer allow is no way back.
#[test]
fn a_version_that_may_not_run_is_not_kept() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    pc.install(0, 0).unwrap();
    pc.settle();
    pc.wait(601_000);
    pc.install(0, 1).unwrap();
    pc.settle();
    pc.state.withdraw_approval(&pc.kit.packages[0].digest).unwrap();
    pc.broken = vec![(V20, Fault::NeverReady)];
    pc.install(0, 2).unwrap();
    pc.wait(20_000);
    assert_eq!(pc.working(drive), is("nvme", V11));
}

/// Any ten minutes, not only those that begin with the first failure.
#[test]
fn three_failures_within_ten_minutes_are_enough() {
    let mut pc = Pc::with_devices();
    // Only one drive, because working on another one would prove the version.
    pc.state.device_gone(pc.state.id(pc.row_at(0x78, 0, 0)), 0).unwrap();
    let drive = pc.row_at(2, 0, 0);
    pc.install(0, 0).unwrap();
    pc.settle();
    pc.install(0, 2).unwrap();
    pc.settle();
    let crash = |pc: &mut Pc, at: u64| {
        pc.wait(at - pc.now);
        let run = pc.run_of(drive);
        assert_eq!(pc.working(drive), is("nvme", V20));
        pc.running.retain(|r| *r != run);
        pc.state.ended(run, pc.now).unwrap();
        pc.wait(3_000);
    };
    crash(&mut pc, 1_000);
    crash(&mut pc, 590_000);
    crash(&mut pc, 602_000); // The first one no longer counts.
    crash(&mut pc, 606_000);
    assert_eq!(pc.working(drive), is("nvme", V10));
}

#[test]
fn without_an_older_version_the_next_best_driver_takes_over() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    pc.broken = vec![(V10, Fault::Crashes)];
    pc.install(1, 0).unwrap();
    pc.settle();
    pc.wait(10_000);
    assert_eq!(pc.state.devices[drive].why, Why::GaveUp);
    let tries = pc.log.len();
    pc.wait(100_000);
    assert_eq!(pc.log.len(), tries, "it really gave up");
    pc.install(0, 2).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V20));
    // Once repaired, the exact driver takes over again.
    pc.broken.clear();
    let driver = pc.state.find(b"crucial-nvme").unwrap();
    pc.state.try_again(driver).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("crucial-nvme", V10));
}

#[test]
fn failures_count_for_one_driver_only() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    pc.install(0, 0).unwrap();
    let exact = pc.install(1, 0).unwrap();
    pc.broken = vec![(V10, Fault::Crashes)];
    pc.settle();
    pc.wait(1_000);
    assert_eq!(pc.state.devices[drive].failures, 2);
    pc.state.set_driver_on(exact, false).unwrap();
    pc.wait(2_000);
    let device = &pc.state.devices[drive];
    assert_eq!((device.failures, device.given_up), (1, 0), "the first one of the other driver");
}

#[test]
fn a_silent_driver_is_ended_and_started_again() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    pc.install(0, 0).unwrap();
    pc.settle();
    let first = pc.run_of(drive);
    pc.broken = vec![(V10, Fault::Silent)];
    pc.wait(5_000);
    pc.broken.clear();
    pc.wait(2_000);
    let second = pc.run_of(drive);
    assert!(second.number > first.number);
    assert_eq!(pc.working(drive), is("nvme", V10));
    // Late reports about the first run change nothing.
    for report in [
        pc.state.ended(first, pc.now),
        pc.state.heartbeat(first, pc.now),
        pc.state.loaded(first, &[0; 32], pc.now),
    ] {
        assert_eq!(report, Err(Refusal::OldRun));
    }
    assert_eq!(pc.state.ready(second, pc.now), Err(Refusal::WrongTime));
    assert_eq!(pc.working(drive), is("nvme", V10));
}

#[test]
fn nothing_is_handed_on_before_the_old_driver_has_ended() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    pc.install(0, 0).unwrap();
    pc.settle();
    let old = pc.run_of(drive);
    // Only this one, so that nothing else can fail meanwhile.
    pc.state.device_gone(pc.state.id(pc.row_at(0x78, 0, 0)), 0).unwrap();
    pc.settle();
    pc.install(0, 2).unwrap();
    let mut asked = vec![];
    for second in 0..20 {
        loop {
            match pc.state.poll(second * 1000) {
                Step::Idle => break,
                Step::Stop { run, force } if run == old => asked.push((second, force)),
                Step::Stop { run, .. } => pc.state.ended(run, 0).unwrap(),
                Step::Load { run, .. } => assert_ne!(run.device, old.device, "too early"),
                _ => {}
            }
        }
    }
    assert_eq!(asked, [(0, false), (5, true), (10, true), (15, true)]);
    assert!(pc.state.grant(old, 0).is_some());
    pc.state.ended(old, 20_000).unwrap();
    pc.now = 20_000;
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V20));
}

#[test]
fn a_device_that_leaves_keeps_its_memory_until_its_driver_ended() {
    let mut pc = Pc::with_devices();
    pc.broken = vec![(V10, Fault::WontStop)];
    pc.install(0, 0).unwrap();
    pc.settle();
    let drive = pc.row_at(2, 0, 0);
    let run = pc.run_of(drive);
    pc.state.device_gone(pc.state.id(drive), 0).unwrap();
    // The same drive is back at once, while the old driver still holds on.
    let again = pc.arrive(12);
    assert_ne!(again, drive);
    assert_eq!(pc.state.devices[again].blocked, Why::Overlap);
    pc.state.ended(run, 0).unwrap();
    pc.settle();
    assert_eq!(pc.working(again), is("nvme", V10));
}

#[test]
fn setting_up_comes_first_and_only_once() {
    let mut state = empty();
    let kit = Kit::new();
    let early = state.pci_arrived(0, &kit.answers[0], Protection::NONE, 0);
    assert_eq!(early, Err(Refusal::NotSetUp));
    let mut bad = sample::setup();
    bad.kept[3] = Range::new(bad.dma.start() + 5, 1).unwrap();
    assert_eq!(state.set_up(&bad), Err(Refusal::BadSetup));
    bad.kept = [Range::EMPTY; 16];
    assert_eq!(state.set_up(&bad), Err(Refusal::BadSetup), "nothing is kept back");
    state.set_up(&sample::setup()).unwrap();
    assert_eq!(state.set_up(&sample::setup()), Err(Refusal::AlreadySetUp));
}

#[test]
fn a_clock_that_jumps_to_the_end_breaks_nothing() {
    let mut pc = Pc::with_devices();
    pc.now = u64::MAX - 10;
    pc.install(0, 0).unwrap();
    pc.settle();
    assert_eq!(pc.working(pc.row_at(2, 0, 0)), is("nvme", V10));
}

#[test]
fn fixed_devices_are_plain_entries() {
    let mut pc = Pc::with_devices();
    let none = [Range::EMPTY; 2];
    let first = pc.state.fixed_arrived(b"PNP0303\0", [9, 0], &none, 1, 0).unwrap();
    pc.state.fixed_arrived(b"MSFT0101", [0x10, 0], &none, 0, 0).unwrap();
    let mut description = sample::describe(0, 0);
    description.name[..5].copy_from_slice(b"keys-");
    let number = |at: usize| u16::from_le_bytes([b"PNP0303\0"[at], b"PNP0303\0"[at + 1]]);
    description.version.matches[0] = Match {
        kind: Kind::Model,
        bus: 3,
        vendor: number(0),
        device: number(2),
        sub_vendor: number(4),
        sub_device: number(6),
        ..Match::default()
    };
    description.version.needs = Needs { windows: 0, interrupts: 1, dma: 0 };
    let file = sample::read_file(&sample::file_bytes(0, 0), b"");
    let package = sample::sign(&description, &sample::key(0), file);
    pc.state.approve(&package.digest).unwrap();
    pc.state.install(&package.bytes, &package.file, 0).unwrap();
    pc.settle();
    assert_eq!(pc.working(first.row as usize), is("keys-", V10));
    assert_eq!(pc.running.len(), 1);
}
