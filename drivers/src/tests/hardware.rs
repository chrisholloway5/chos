//! Reading what devices say about themselves, true or not.

use super::*;
use crate::Refusal;
use crate::arrive::pci_place;
use crate::device::{Hardware, Ids, Protection, Why};
use crate::package::{Kind, Match, Needs};
use crate::pci::{self, Answers};
use crate::range::Range;
use crate::sample;
use crate::storm::Storm;
use crate::usb::{self, Parts};

/// The recorded settings of a virtual PC: place, answers.
fn qemu() -> Vec<(u32, Answers)> {
    let number = |text: &str| u8::from_str_radix(text, 16).unwrap();
    let mut all = vec![];
    for line in include_str!("qemu-pci.txt").lines().filter(|line| !line.starts_with('#')) {
        let mut words = line.split(' ');
        let place = words.next().unwrap();
        let place = pci_place(0, number(&place[..2]), number(&place[3..5]), number(&place[6..]));
        let hex = words.next().unwrap();
        let config = std::array::from_fn(|i| number(&hex[i * 2..i * 2 + 2]));
        let sizes =
            std::array::from_fn(|_| u32::from_str_radix(words.next().unwrap(), 16).unwrap());
        all.push((place, Answers { config, sizes }));
    }
    all
}

#[test]
fn reads_a_recorded_pc() {
    let mut state = empty();
    let range = |start, length| Range::new(start, length).unwrap();
    let mut setup = sample::setup();
    setup.spaces = [Range::EMPTY; 4];
    setup.spaces[0] = range(0x8000_0000, 0x6000_0000);
    setup.spaces[1] = range(0xc0_0000_0000, 0x1_0000_0000);
    state.set_up(&setup).unwrap();
    let mut rows = std::collections::HashMap::new();
    for (place, answers) in qemu() {
        let id = state.pci_arrived(place, &answers, Protection::group(place), 0).unwrap();
        rows.insert(place, id.row as usize);
    }
    assert_eq!(rows.len(), 11);
    let device = |bus, number, function| &state.devices[rows[&pci_place(0, bus, number, function)]];
    for row in rows.values() {
        assert_eq!(state.devices[*row].blocked, Why::Nothing);
    }

    // The same numbers as QEMU's own `info pci`.
    let bridge = &device(0, 1, 0).hardware.bridge;
    assert_eq!((bridge.first_bus, bridge.last_bus), (1, 1));
    assert_eq!(bridge.memory[0], range(0x8040_0000, 0x20_0000));
    assert_eq!(bridge.memory[1], range(0xc0_0000_0000, 0x2000_0000));
    let nvme = device(1, 0, 0);
    assert_eq!(nvme.parent as usize, rows[&pci_place(0, 0, 1, 0)]);
    assert_eq!(nvme.hardware.windows[0], range(0x8040_0000, 0x4000));
    assert_eq!((nvme.hardware.ids.class, nvme.hardware.ids.subclass), (1, 8));
    assert_eq!(nvme.hardware.interrupts, 65, "QEMU's NVMe drive has 65 interrupts");
    let network = &device(3, 0, 0).hardware;
    assert_eq!((network.ids.vendor, network.ids.device), (0x8086, 0x10d3));
    assert_eq!(network.windows[1], range(0x8000_0000, 0x2_0000));
    assert_eq!(network.windows[2], Range::EMPTY, "ports are not memory");
    assert_eq!(network.windows[3], range(0x8004_0000, 0x4000));
}

#[test]
fn lists_every_device_of_this_pc() {
    let mut pc = Pc::with_devices();
    pc.settle();
    let listed = pc.state.devices.iter().filter(|d| d.in_use()).count();
    assert_eq!(listed, sample::DEVICES);
    let why = |pc: &Pc, bus, device, function| {
        let device = &pc.state.devices[pc.row_at(bus, device, function)];
        (device.stage, device.why)
    };
    assert_eq!(why(&pc, 1, 0, 0), (Stage::Resting, Why::OwnedByChos));
    assert_eq!(why(&pc, 0, 2, 1), (Stage::Resting, Why::NotNeeded));
    for (bus, function) in [(2, 0), (6, 0), (0x0b, 0), (0x0c, 0), (0x10, 0), (0x79, 4)] {
        assert_eq!(why(&pc, bus, 0, function), (Stage::Resting, Why::NoDriver));
    }
}

fn nvme() -> Answers {
    let (_, answers) = qemu().swap_remove(2);
    answers
}

/// Reads changed settings, and says whether they were believed.
fn believes(change: impl Fn(&mut Answers)) -> bool {
    let mut answers = nvme();
    change(&mut answers);
    pci::read(&answers, &mut Hardware::default())
}

#[test]
fn impossible_pci_settings_are_refused() {
    assert!(believes(|_| {}));
    assert!(!believes(|a| a.config[0x0e] = 2), "unknown layout");
    assert!(!believes(|a| a.config[0x0e] = 1), "a drive that claims to be a bridge");
    assert!(!believes(|a| a.config[0x11] = 0x10), "window not at a multiple of its size");
    assert!(!believes(|a| a.sizes[0] = 0xffff_5004), "size is not a power of two");
    assert!(!believes(|a| a.sizes[0] = 0xffff_c000), "its kind changes when asked");
    assert!(!believes(|a| a.sizes[0] = 4), "half a size");
    assert!(!believes(|a| {
        a.config[0x24] = 4; // The last register cannot be half of a pair.
        a.sizes[5] = 0xffff_f004;
    }));
    assert!(!believes(|a| {
        a.config[0x18..0x1c].copy_from_slice(&0x8040_0000u32.to_le_bytes());
        a.sizes[2] = 0xffff_f000; // Two of its own windows overlap.
    }));
    assert!(!believes(|a| a.config[0x34] = 0x10), "feature list inside the fixed part");
    for (code, good) in [(5, true), (6, false), (7, false)] {
        let many = believes(|a| {
            a.config[0x34] = 0x40;
            a.config[0x40..0x44].copy_from_slice(&[5, 0, code << 1, 0]);
        });
        assert_eq!(many, good, "32 interrupts is the most this kind can have");
    }
}

#[test]
fn a_feature_list_that_goes_in_circles_ends() {
    let circle = |from: usize, to: u8| {
        believes(|a| {
            a.config[0x34] = 0x40;
            a.config[0x40..].fill(0);
            a.config[0x41] = 0x80;
            a.config[from] = to;
        })
    };
    assert!(circle(0x81, 0));
    assert!(!circle(0x81, 0x40));
    assert!(!circle(0x81, 0x80));
    // The longest list that is possible: every place once.
    assert!(believes(|a| {
        a.config[0x34] = 0x40;
        for at in (0x40..0x100).step_by(4) {
            a.config[at] = 0;
            a.config[at + 1] = if at == 0xfc { 0 } else { at as u8 + 4 };
        }
    }));
}

#[test]
fn reads_recorded_usb_devices() {
    let kit = Kit::new();
    let mut seen = vec![];
    for sample in &kit.usb {
        let (mut ids, mut parts) = (Ids::default(), Parts::default());
        assert!(usb::read_device(&sample.device, &mut ids));
        assert!(usb::read_parts(sample.settings(), &mut parts), "{:04x}", ids.device);
        seen.push((ids.vendor, parts.count, parts.items[0].class, parts.items[0].pipes_in));
    }
    assert_eq!(seen[0], (0x0627, 1, 3, 1 << 1));
    assert_eq!(seen[2], (0x46f4, 2, 1, 0));
    assert_eq!(seen[3], (0x0409, 1, 9, 1 << 1));
    assert_eq!(seen[4], (0x46f4, 1, 8, 1 << 1));
    assert_eq!(seen[6], (0x0489, 2, 0xe0, 1 << 1 | 1 << 2));
}

#[test]
fn impossible_usb_descriptors_are_refused() {
    let kit = Kit::new();
    let bluetooth = kit.usb[6].settings().to_vec();
    let believes = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = bluetooth.clone();
        change(&mut bytes);
        usb::read_parts(&bytes, &mut Parts::default())
    };
    assert!(believes(&|_| {}));
    assert!(!believes(&|b| b.truncate(40)), "shorter than it says");
    assert!(!believes(&|b| b[9] = 0), "a piece without a length would never end");
    assert!(!believes(&|b| b[9] = 1));
    assert!(!believes(&|b| b[9] = 200), "a piece that runs past the end");
    assert!(!believes(&|b| b[4] = 3), "promises more parts than there are");
    assert!(!believes(&|b| b[20] = 0x80), "the control pipe belongs to nobody");
    assert!(!believes(&|b| b[20] = 0x91), "bits that have no meaning");
    // Both parts claim pipe 0x81, so their drivers would disturb each other.
    let at = bluetooth.windows(2).position(|w| w == [5, 0x83]).unwrap() + 1;
    assert!(!believes(&|b| b[at] = 0x81));
    // 17 parts.
    let mut many = vec![9, 2, 0, 0, 17, 1, 0, 0x80, 0];
    for part in 0..17 {
        many.extend([9, 4, part, 0, 0, 3, 0, 0, 0]);
    }
    many[2] = many.len() as u8;
    assert!(!usb::read_parts(&many, &mut Parts::default()));
    assert!(!usb::read_parts(&[], &mut Parts::default()));
}

/// The engine never crashes on nonsense, and never believes something impossible.
#[test]
fn a_million_mutated_descriptors() {
    let kit = Kit::new();
    let mut random = Storm::new(11);
    let (mut believed, mut refused) = (0, 0);
    let qemu = qemu();
    for round in 0..1_000_000u32 {
        let good = if round % 2 == 0 {
            let source = if round % 4 == 0 {
                &kit.answers[random.below(sample::DEVICES as u32) as usize]
            } else {
                &qemu[random.below(qemu.len() as u32) as usize].1
            };
            let mut answers = Answers { config: source.config, sizes: source.sizes };
            for _ in 0..1 + random.below(6) {
                let end = [0x40, 256][random.below(2) as usize];
                let at = random.below(end) as usize;
                answers.config[at] = random.below(256) as u8;
                if random.below(3) == 0 {
                    answers.sizes[random.below(6) as usize] ^= 1 << random.below(32);
                }
            }
            let mut hardware = Hardware::default();
            let good = pci::read(&answers, &mut hardware);
            if good {
                for (i, a) in hardware.windows.iter().enumerate() {
                    assert!(a.is_empty() || a.length().is_power_of_two());
                    assert!(hardware.windows[..i].iter().all(|b| !a.shares_page(*b)));
                }
                assert!(hardware.interrupts <= 2048);
            }
            good
        } else {
            let mut usb = kit.usb[random.below(sample::USB as u32) as usize];
            let length = usb.length;
            for _ in 0..1 + random.below(4) {
                usb.settings[random.below(length) as usize] = random.below(256) as u8;
            }
            let mut parts = Parts::default();
            let good = usb::read_parts(usb.settings(), &mut parts);
            if good {
                assert!((1..=usb::PARTS).contains(&(parts.count as usize)));
                let parts = &parts.items[..parts.count as usize];
                for (i, a) in parts.iter().enumerate() {
                    for b in &parts[..i] {
                        assert_ne!(a.number, b.number);
                        assert_eq!((a.pipes_in & b.pipes_in, a.pipes_out & b.pipes_out), (0, 0));
                    }
                }
            }
            good
        };
        if good { believed += 1 } else { refused += 1 }
    }
    // Both kinds must be common, or this tests nothing.
    assert!(believed > 100_000 && refused > 100_000, "{believed} {refused}");
}

#[test]
fn nobody_can_claim_memory_that_is_not_theirs() {
    let mut pc = Pc::with_devices();
    let place = pci_place(0, 0, 9, 0);
    let claim = |pc: &mut Pc, start: u64| {
        let mut answers = nvme();
        answers.config[0x10..0x14].copy_from_slice(&(start as u32 | 4).to_le_bytes());
        answers.config[0x14..0x18].copy_from_slice(&((start >> 32) as u32).to_le_bytes());
        let id = pc.state.pci_arrived(place, &answers, Protection::group(99), 0).unwrap();
        let why = pc.state.device(id).unwrap().blocked;
        pc.state.device_gone(id, 0).unwrap();
        why
    };
    assert_eq!(claim(&mut pc, 0xdf00_0000), Why::Nothing);
    assert_eq!(claim(&mut pc, 0xd800_0000), Why::OwnedByChos, "the card's registers");
    assert_eq!(claim(&mut pc, 0xa0_01ff_c000), Why::OwnedByChos, "the end of video memory");
    assert_eq!(claim(&mut pc, 0xddc0_0000), Why::Overlap, "the first NVMe drive");
    assert_eq!(claim(&mut pc, 0xdcc8_0000), Why::Overlap, "a SATA controller");
    assert_eq!(claim(&mut pc, 0x1000_0000), Why::OutOfPlace, "ordinary memory");
    assert_eq!(claim(&mut pc, 0x10_0000_0000), Why::OutOfPlace, "shared memory");
}

#[test]
fn a_bridge_cannot_lie_about_where_it_leads() {
    let mut pc = Pc::with_devices();
    let mut claim = |first: u8, last: u8| {
        let mut answers = Answers { config: pc.kit.answers[4].config, sizes: [0; 6] };
        answers.config[0x19] = first;
        answers.config[0x1a] = last;
        answers.config[0x20..0x24].copy_from_slice(&[0xf0, 0xff, 0, 0]);
        let place = pci_place(0, 0, 9, 0);
        let id = pc.state.pci_arrived(place, &answers, Protection::NONE, 0).unwrap();
        let why = pc.state.device(id).unwrap().blocked;
        pc.state.device_gone(id, 0).unwrap();
        why
    };
    assert_eq!(claim(0x80, 0x90), Why::Nothing);
    assert_eq!(claim(0x80, 0x7f), Why::Damaged);
    assert_eq!(claim(0x10, 0x90), Why::Damaged, "leads to buses of another bridge");
    // And nothing can appear on a bus that no bridge leads to.
    let lost = pc.state.pci_arrived(pci_place(0, 0xee, 0, 0), &nvme(), Protection::NONE, 0);
    assert_eq!(lost, Err(Refusal::NoPath));
}

/// A bridge passes on only what its own bridge passes on.
#[test]
fn a_bridge_behind_a_bridge_stays_within_it() {
    let mut pc = Pc::with_devices();
    let place = pci_place(0, 8, 1, 0); // Behind the bridge to buses 9 to 0x11.
    let parent = pc.row_at(4, 8, 0);
    let above = pc.state.devices[parent].hardware.bridge;
    assert_eq!((above.first_bus, above.last_bus), (8, 0x11));
    pc.state.device_gone(pc.state.id(pc.row_at(8, 0, 0)), 0).unwrap();
    let mut claim = |last: u8, memory: [u8; 4]| {
        let mut answers = Answers { config: pc.kit.answers[4].config, sizes: [0; 6] };
        answers.config[0x19] = 9;
        answers.config[0x1a] = last;
        answers.config[0x20..0x24].copy_from_slice(&memory);
        let id = pc.state.pci_arrived(place, &answers, Protection::NONE, 0).unwrap();
        let why = pc.state.device(id).unwrap().blocked;
        pc.state.device_gone(id, 0).unwrap();
        why
    };
    let inside = [0xa0, 0xdc, 0xb0, 0xdc];
    assert_eq!(claim(0x11, inside), Why::Nothing);
    assert_eq!(claim(0x12, inside), Why::Damaged, "more buses");
    assert_eq!(claim(0x11, [0x90, 0xdc, 0xb0, 0xdc]), Why::Damaged, "more memory");
}

/// The number of a row is used again, but not together with the same generation.
#[test]
fn an_old_id_never_means_a_new_device() {
    let mut pc = Pc::with_devices();
    pc.install(0, 0).unwrap();
    pc.settle();
    let drive = pc.state.id(pc.row_at(2, 0, 0));
    pc.state.device_gone(drive, 0).unwrap();
    // Its driver still runs, so the row is not free yet, but the device has left.
    assert_eq!(pc.state.device(drive), None);
    assert_eq!(pc.state.set_device_on(drive, false), Err(Refusal::NotFound));
    pc.settle();
    let again = pc.arrive(12);
    assert_eq!(again, drive.row as usize);
    assert_eq!(pc.state.device(drive), None);
    assert!(pc.state.device(pc.state.id(again)).is_some());
}

#[test]
fn a_usb_controller_must_work_before_it_can_report() {
    let mut pc = Pc::with_devices();
    pc.broken = vec![(V10, Fault::NeverReady)];
    pc.install(2, 0).unwrap();
    pc.settle();
    let controller = pc.row_at(0x10, 0, 0);
    let (by, top, usb) = (pc.run_of(controller), pc.state.id(controller), pc.kit.usb[0]);
    let early = pc.state.usb_arrived(by, top, 1, &usb.device, usb.settings(), 0);
    assert_eq!(early, Err(Refusal::WrongTime));
}

/// However many hubs and parts are plugged in: all of a device is listed, or none.
#[test]
fn usb_devices_are_never_half_listed() {
    let mut pc = Pc::with_devices();
    pc.install(2, 0).unwrap();
    pc.settle();
    let controller = pc.row_at(0x10, 0, 0);
    let (by, top) = (pc.run_of(controller), pc.state.id(controller));
    let (hub, sound) = (pc.kit.usb[5], pc.kit.usb[7]);
    let listed = |pc: &Pc| pc.state.devices.iter().filter(|d| d.in_use()).count();

    // Hub behind hub, as deep as it goes.
    let mut parent = top;
    let mut hubs = 0;
    let refusal = loop {
        let before = listed(&pc);
        match pc.state.usb_arrived(by, parent, 1, &hub.device, hub.settings(), 0) {
            Ok(id) => parent = id,
            Err(refusal) => {
                assert_eq!(listed(&pc), before);
                break refusal;
            }
        }
        hubs += 1;
    };
    assert_eq!(refusal, Refusal::TooDeep);
    assert!(hubs >= 5, "USB allows 5 hubs in a row, and this PC only {hubs}");

    // Then devices of three rows each, until there is no room.
    let mut port = 1;
    let refusal = loop {
        port += 1;
        let before = listed(&pc);
        match pc.state.usb_arrived(by, top, port, &sound.device, sound.settings(), 0) {
            Ok(_) => assert_eq!(listed(&pc), before + 3),
            Err(refusal) => {
                assert_eq!(listed(&pc), before);
                break refusal;
            }
        }
    };
    assert_eq!(refusal, Refusal::Full);
}

#[test]
fn devices_come_and_go_with_everything_behind_them() {
    let mut pc = Pc::with_devices();
    pc.install(0, 0).unwrap();
    pc.install(2, 0).unwrap();
    pc.settle();
    let network = pc.row_at(6, 0, 0);
    let old = pc.state.id(network);
    assert_eq!(
        pc.state.pci_arrived(pc.kit.places[20], &pc.kit.answers[20], Protection::NONE, 0),
        Err(Refusal::PlaceTaken)
    );
    // The chip that everything on the board hangs on.
    let top = pc.state.id(pc.row_at(0, 2, 1));
    pc.state.device_gone(top, 0).unwrap();
    assert_eq!(pc.state.device(old), None);
    pc.settle();
    let left = |pc: &Pc| pc.state.devices.iter().filter(|d| d.in_use()).count();
    assert_eq!(left(&pc), sample::DEVICES - 20);
    assert_eq!(pc.state.set_device_on(old, true), Err(Refusal::NotFound), "an old id");
    for i in 0..sample::DEVICES {
        let (place, answers) = (pc.kit.places[i], &pc.kit.answers[i]);
        let _ = pc.state.pci_arrived(place, answers, pc.kit.protection(i), 0);
    }
    pc.settle();
    assert_eq!(left(&pc), sample::DEVICES);
    assert_eq!(pc.working(pc.row_at(0x10, 0, 0)), is("usb-controller", V10));
}

#[test]
fn usb_parts_get_their_own_drivers_and_pipes() {
    let mut pc = Pc::with_devices();
    for driver in [2, 4, 5] {
        pc.install(driver, 0).unwrap();
    }
    pc.settle();
    let controller = pc.row_at(0x10, 0, 0);
    let by = pc.run_of(controller);
    let top = pc.state.id(controller);
    let plug = |pc: &mut Pc, by, parent, port, i: usize| {
        let usb = pc.kit.usb[i];
        pc.state.usb_arrived(by, parent, port, &usb.device, usb.settings(), 0)
    };
    let hub = plug(&mut pc, by, top, 1, 5).unwrap();
    let sound = plug(&mut pc, by, hub, 2, 7).unwrap();
    assert_eq!(plug(&mut pc, by, hub, 2, 0), Err(Refusal::PlaceTaken));
    assert_eq!(plug(&mut pc, by, sound, 1, 0), Err(Refusal::NoPath), "not a hub");
    let other = pc.run_of(pc.row_at(0x12, 0, 0));
    assert_eq!(plug(&mut pc, other, hub, 3, 0), Err(Refusal::NotAllowed), "not its controller");
    let drive = pc.run_of(pc.row_at(2, 0, 0));
    assert_eq!(plug(&mut pc, drive, hub, 3, 0), Err(Refusal::OldRun));
    pc.settle();

    let part = |pc: &Pc, number: u32| {
        let found = |d: &crate::device::Device| {
            d.bus == Bus::UsbPart && d.parent == sound.row && d.place == number
        };
        pc.state.devices.iter().position(found).unwrap()
    };
    assert_eq!(pc.working(part(&pc, 0)), is("usb-sound", V10));
    assert_eq!(pc.working(part(&pc, 7)), is("usb-input", V10));
    let run = pc.run_of(part(&pc, 7));
    let grant =
        crate::run::Grant::Usb { device: sound.row, part: 7, pipes_in: 1 << 7, pipes_out: 0 };
    assert_eq!((pc.state.grant(run, 0), pc.state.grant(run, 1)), (Some(grant), None));

    // The hub itself works through its controller, so nobody else gets its pipe.
    let any_hub = Match { kind: Kind::WideClass, bus: 2, class: 9, ..Match::default() };
    pc.custom(b"hub", any_hub, Needs::default());
    pc.settle();
    let part = pc.state.devices.iter().find(|d| d.parent == hub.row && d.bus == Bus::UsbPart);
    assert_eq!((part.unwrap().stage, part.unwrap().why), (Stage::Resting, Why::NotNeeded));

    // Without its controller, a USB device cannot be reached.
    pc.running.retain(|r| *r != by);
    pc.state.ended(by, 0).unwrap();
    pc.settle();
    assert_eq!(pc.state.device(hub), None);
    assert_eq!(pc.state.device(sound), None);
    assert_eq!(plug(&mut pc, by, top, 1, 5), Err(Refusal::OldRun), "an earlier run");
}

#[test]
fn a_full_table_refuses_politely() {
    let mut pc = Pc::new();
    let mut count = 0;
    let refusal = loop {
        // Plain chips without memory, so that nothing overlaps.
        let place = (count >> 8) << 16 | (count & 0xff);
        match pc.state.pci_arrived(place, &pc.kit.answers[8], Protection::NONE, 0) {
            Ok(_) => count += 1,
            Err(refusal) => break refusal,
        }
    };
    assert_eq!((count as usize, refusal), (crate::device::DEVICES, Refusal::Full));
}
