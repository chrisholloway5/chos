//! What the Terminal shows.

use super::*;
use crate::list::{List, line};
use crate::range::Range;
use crate::text::Line;

fn show(state: &Drivers, list: List) -> Vec<String> {
    let (mut cursor, mut out, mut lines) = (0, Line::new(), vec![]);
    while line(state, list, &mut cursor, &mut out) {
        lines.push(String::from_utf8(out.bytes().into()).unwrap());
        assert!(lines.len() < 5000, "never ends");
    }
    lines
}

fn busy_pc() -> Pc {
    let mut pc = Pc::with_devices();
    for driver in [0, 1, 2, 4] {
        pc.install(driver, 0).unwrap();
    }
    pc.settle();
    let controller = pc.row_at(0x10, 0, 0);
    let (by, top, usb) = (pc.run_of(controller), pc.state.id(controller), pc.kit.usb[6]);
    pc.state.usb_arrived(by, top, 1, &usb.device, usb.settings(), 0).unwrap();
    pc.settle();
    pc
}

#[test]
fn lspci_is_in_order_and_names_ids_and_kind() {
    let pc = busy_pc();
    let plain = show(&pc.state, List::Lspci);
    assert_eq!(plain.len(), 44);
    assert!(plain.is_sorted());
    for expected in [
        "01:00.0 Graphics [0300]: NVIDIA [10de:2bb1] (rev a1)",
        "02:00.0 NVMe drive [0108]: Micron (Crucial) [c0a9:542b] (rev 00)",
        "0b:00.0 Network card, probably Wi-Fi [0280]: Qualcomm [17cb:1107] (rev 01)",
        "10:00.0 USB controller [0c03]: AMD [1022:43fd] (rev 01)",
    ] {
        assert!(plain.iter().any(|line| line == expected), "{expected}");
    }
    let full = show(&pc.state, List::LspciDrivers);
    let after = |start: &str| {
        let at = full.iter().position(|line| line.starts_with(start)).unwrap();
        full[at + 1].trim().to_string()
    };
    assert_eq!(after("02:00.0"), "crucial-nvme 1.0.0 (Working)");
    assert_eq!(after("01:00.0"), "chos itself runs on this. No driver may have it.");
    assert_eq!(after("0b:00.0"), "No installed driver fits this device.");
}

#[test]
fn the_other_lists() {
    let mut pc = busy_pc();
    let usb = show(&pc.state, List::Lsusb);
    assert_eq!(usb, ["Bus 10.0 Device 044: ID 0489:e10a Foxconn Bluetooth"]);
    let modules = show(&pc.state, List::Lsmod);
    assert_eq!(modules[0].split_whitespace().collect::<Vec<_>>(), ["Module", "Size", "Used", "by"]);
    assert!(modules.contains(&"usb-controller          300         6".into()), "{modules:?}");
    assert!(!modules.iter().any(|line| line.starts_with("usb-input")), "in use by nothing");
    pc.broken = vec![(V11, Fault::NeverReady)];
    pc.install(0, 1).unwrap();
    pc.state.set_driver_on(pc.state.find(b"crucial-nvme").unwrap(), false).unwrap();
    pc.wait(20_000);
    let drivers = show(&pc.state, List::Driverquery);
    let row =
        "nvme                    1.0.0       chos project         Running, went back from 1.1.0";
    assert!(drivers.contains(&row.into()), "{drivers:#?}");
    assert!(drivers.iter().any(|line| line.starts_with("crucial-nvme") && line.ends_with("Off")));
}

#[test]
fn every_device_is_listed_with_its_ids_kind_and_problem() {
    let pc = busy_pc();
    let all = show(&pc.state, List::Pnputil);
    let devices = pc.state.devices.iter().filter(|d| d.in_use()).count();
    assert_eq!(all.len(), devices * 7);
    let at = all.iter().position(|line| line.contains("VEN_1D6A")).unwrap();
    assert_eq!(
        all[at..at + 7],
        [
            "Instance ID:        PCI\\VEN_1D6A&DEV_94C0&SUBSYS_7E481462&REV_03 at 06:00.0",
            "Description:        Wired network card",
            "Maker:              Marvell (Aquantia)",
            "Status:             No driver",
            "Driver:             No installed driver fits this device.",
            "Protection:         Shared: not kept apart from 8 other devices",
            "",
        ]
    );
    let problems = show(&pc.state, List::PnputilProblems);
    assert!(problems.len() < all.len());
    assert!(!problems.iter().any(|line| line.contains("PCI bridge") || line.contains("Working")));
    assert!(problems.iter().any(|line| line.contains("chos itself runs on this")));
}

/// Devices come and go between two lines. What was written about one must never
/// continue with the facts of another.
#[test]
fn lists_never_mix_two_devices() {
    for list in [List::LspciDrivers, List::Pnputil] {
        let mut pc = busy_pc();
        let (mut cursor, mut out) = (0, Line::new());
        let text = |out: &Line| String::from_utf8(out.bytes().into()).unwrap();
        while !text(&out).contains("0c:00.0") && !text(&out).contains("VEN_10EC") {
            assert!(line(&pc.state, list, &mut cursor, &mut out));
        }
        // The 5 Gbit network card leaves, and another device takes its row.
        let row = pc.row_at(0x0c, 0, 0);
        pc.state.device_gone(pc.state.id(row), 0).unwrap();
        let place = crate::arrive::pci_place(0, 0, 9, 0);
        let protection = pc.kit.protection(8);
        let new = pc.state.pci_arrived(place, &pc.kit.answers[8], protection, 0).unwrap();
        assert_eq!(new.row as usize, row);
        assert!(line(&pc.state, list, &mut cursor, &mut out));
        let next = text(&out);
        let begins = if list == List::Pnputil { "Instance ID:" } else { "10:00.0 USB controller" };
        assert!(next.starts_with(begins), "{next}");
    }
}

#[test]
fn a_fixed_device_is_not_called_safe() {
    let mut pc = Pc::with_devices();
    pc.state.fixed_arrived(b"AMDI0040", [8, 5], &[Range::EMPTY; 2], 0, 0).unwrap();
    let all = show(&pc.state, List::Pnputil);
    let at = all.iter().position(|line| line.contains("AMDI0040")).unwrap();
    assert!(all[at + 5].ends_with("Not limited: it may be able to reach all memory"));
}

/// Nothing a device or a package says can put strange characters on the screen.
#[test]
fn lists_stay_readable_in_a_storm() {
    let kit = Kit::new();
    for seed in 0..40 {
        let mut state = empty();
        let mut storm = crate::storm::Storm::new(seed + 1000);
        storm.begin(&mut state, &kit, &mut crate::storm::Nobody);
        for event in 0..2000 {
            storm.go(&mut state, &kit, &mut crate::storm::Nobody);
            if event % 100 != 0 {
                continue;
            }
            let lists = [
                List::Lspci,
                List::LspciDrivers,
                List::Lsusb,
                List::Lsmod,
                List::Driverquery,
                List::Pnputil,
                List::PnputilProblems,
            ];
            for list in lists {
                for line in show(&state, list) {
                    assert!(line.len() < Line::MAX, "cut off: {line}");
                    assert!(line.bytes().all(|b| (b' '..=b'~').contains(&b)), "{line:?}");
                }
            }
        }
    }
}
