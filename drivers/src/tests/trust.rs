//! Unsigned, unapproved or altered drivers never run.

use super::*;
use crate::Refusal;
use crate::device::Why;
use crate::package::{DESCRIPTION, Description, FileKind, PACKAGE};
use crate::sample::{self, GOOD};

#[test]
fn every_kind_of_bad_package_is_refused() {
    let mut pc = Pc::with_devices();
    let refusals: Vec<Refusal> = (GOOD..sample::PACKAGES)
        .map(|i| {
            let package = &pc.kit.packages[i];
            pc.state.install(&package.bytes, &package.file, 0).unwrap_err()
        })
        .collect();
    assert_eq!(
        refusals,
        [
            Refusal::NotSigned,
            Refusal::NotSigned,
            Refusal::NotSigned,
            Refusal::WrongFile,
            Refusal::NotSigned,
            Refusal::WindowsDriver,
        ]
    );
    assert!(pc.state.drivers.iter().all(|driver| !driver.in_use()));
}

#[test]
fn changing_any_bit_of_a_package_makes_it_useless() {
    let pc = Pc::new();
    let package = &pc.kit.packages[0];
    for bit in 0..PACKAGE * 8 {
        let mut bytes = package.bytes;
        bytes[bit / 8] ^= 1 << (bit % 8);
        // Checking a signature is slow, so try every bit of it but not of the rest,
        // where the approval already covers every bit.
        if bit < DESCRIPTION * 8 && bit % 41 != 0 {
            let mut text = [0; DESCRIPTION];
            text.copy_from_slice(&bytes[..DESCRIPTION]);
            assert!(!pc.state.is_approved(&crate::sha256::sha256(&text)));
            continue;
        }
        let mut state = pc.state.clone();
        // Even if the owner would approve it.
        let mut text = [0; DESCRIPTION];
        text.copy_from_slice(&bytes[..DESCRIPTION]);
        state.approvals = 0;
        state.approve(&crate::sha256::sha256(&text)).unwrap();
        assert!(state.install(&bytes, &package.file, 0).is_err(), "bit {bit}");
    }
}

#[test]
fn both_a_signature_and_an_approval_are_needed() {
    let mut pc = Pc::with_devices();
    let digest = pc.kit.packages[0].digest;
    pc.state.withdraw_approval(&digest).unwrap();
    assert_eq!(pc.install(0, 0), Err(Refusal::NotApproved));
    pc.state.approve(&digest).unwrap();
    pc.install(0, 0).unwrap();
    pc.settle();
    let drive = pc.row_at(2, 0, 0);
    assert_eq!(pc.working(drive), is("nvme", V10));

    pc.state.withdraw_approval(&digest).unwrap();
    pc.settle();
    assert_eq!((pc.working(drive), pc.state.devices[drive].why), (None, Why::NotApproved));
    pc.state.approve(&digest).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V10));

    let key = pc.kit.keys[0];
    pc.state.withdraw_key(&key).unwrap();
    pc.settle();
    assert_eq!((pc.working(drive), pc.state.devices[drive].why), (None, Why::KeyWithdrawn));
    assert_eq!(pc.state.add_key(&key, b"chos project"), Err(Refusal::NotSigned), "maybe stolen");
    assert_eq!(pc.install(0, 1), Err(Refusal::NotSigned));

    // The maker gets a new key, and signs the same driver again.
    let new = sample::key(5);
    pc.state.add_key(&new.pk, b"chos project").unwrap();
    let file = sample::read_file(&sample::file_bytes(0, 0), b"");
    let package = sample::sign(&sample::describe(0, 0), &new, file);
    pc.state.install(&package.bytes, &package.file, 0).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V10));
}

#[test]
fn an_altered_file_never_runs() {
    let mut pc = Pc::with_devices();
    let drive = pc.row_at(2, 0, 0);
    pc.broken = vec![(V10, Fault::Altered)];
    pc.install(0, 0).unwrap();
    pc.settle();
    pc.wait(60_000);
    assert!(pc.running.is_empty());
    assert_eq!(pc.state.devices[drive].why, Why::Altered);
    assert_eq!(pc.log.iter().filter(|line| line.starts_with("load")).count(), 1, "{:?}", pc.log);
    // Installing the same version again repairs it.
    pc.broken.clear();
    pc.install(0, 0).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V10));

    // With an older version at hand, that one is used meanwhile, even if the
    // altered one had worked for a long time.
    pc.install(0, 2).unwrap();
    pc.settle();
    pc.wait(601_000);
    pc.broken = vec![(V20, Fault::Altered)];
    pc.state.ended(pc.run_of(drive), pc.now).unwrap();
    pc.running.retain(|run| run.device as usize != drive);
    pc.wait(3_000);
    assert_eq!(pc.working(drive), is("nvme", V10));
    pc.broken.clear();
    pc.install(0, 2).unwrap();
    pc.settle();
    assert_eq!(pc.working(drive), is("nvme", V20));
}

/// Until the file was found to be right, and also when it was not, or when that
/// took too long.
#[test]
fn a_file_that_was_not_checked_gets_no_rights() {
    for wrong_file in [true, false] {
        let mut pc = Pc::with_devices();
        pc.install(0, 0).unwrap();
        let mut dropped = 0;
        for second in 0..20 {
            loop {
                match pc.state.poll(second * 1000) {
                    Step::Idle => break,
                    Step::Load { run, .. } if wrong_file => {
                        pc.state.loaded(run, &[9; 32], 0).unwrap();
                        assert_eq!(pc.state.grant(run, 0), None);
                    }
                    Step::Start { .. } => panic!("it was never checked"),
                    Step::Stop { run, .. } => {
                        assert_eq!(pc.state.grant(run, 0), None);
                        pc.state.ended(run, 0).unwrap();
                        dropped += 1;
                    }
                    _ => {}
                }
            }
        }
        assert!(dropped > 0);
    }
}

#[test]
fn a_key_belongs_to_one_name() {
    let mut pc = Pc::new();
    let key = pc.kit.keys[0];
    assert_eq!(pc.state.add_key(&key, b"chos project"), Ok(0), "it was there already");
    assert_eq!(pc.state.add_key(&key, b"Second Maker"), Err(Refusal::OtherMaker));
    for name in [b"" as &[u8], b"a\0b", b"\x1b[2J", &[b'x'; 33]] {
        assert_eq!(pc.state.add_key(&[7; 32], name), Err(Refusal::BadName));
    }
}

/// The file may come in pieces of any size.
#[test]
fn a_file_is_read_the_same_in_any_pieces() {
    let bytes: Vec<u8> = (0..20_000u32).map(|i| (i * 7 % 251) as u8).collect();
    for size in [1, 5, 19, 20, 4095, 4096, 4097, 20_000] {
        let mut check = crate::package::FileCheck::new();
        let mut at = 0;
        while at < bytes.len() {
            let took = check.feed(&bytes[at..bytes.len().min(at + size)]);
            assert!(took > 0 && took <= crate::package::PIECE);
            at += took;
        }
        let file = check.finish(b"");
        assert_eq!((file.length(), file.kind()), (20_000, FileKind::Unknown));
        assert_eq!(*file.sha256(), crate::sha256::sha256(&bytes));
    }
    let mut check = crate::package::FileCheck::new();
    for byte in b"MZ and the rest" {
        check.feed(&[*byte]);
    }
    assert_eq!(check.finish(b"").kind(), FileKind::Windows);
}

#[test]
fn nobody_can_take_over_the_name_of_another_driver() {
    let mut pc = Pc::with_devices();
    pc.install(0, 0).unwrap();
    let mut description = sample::describe(0, 2);
    description.maker = pc.kit.makers[1];
    let file = sample::read_file(&sample::file_bytes(0, 2), b"");
    let package = sample::sign(&description, &sample::key(1), file);
    pc.state.approve(&package.digest).unwrap();
    let refused = pc.state.install(&package.bytes, &package.file, 0);
    assert_eq!(refused, Err(Refusal::OtherMaker));
}

#[test]
fn foreign_drivers_are_recognised() {
    let kind = |name: &[u8], start: &[u8]| FileKind::of(name, start);
    assert_eq!(kind(b"disk.bin", b"MZ\x90"), FileKind::Windows);
    for name in [b"nvme.SYS" as &[u8], b"oem12.inf"] {
        assert_eq!(kind(name, b""), FileKind::Windows);
    }
    let elf = |machine: u8| {
        let mut start = *b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x01\0\0\0";
        start[18] = machine;
        start
    };
    assert_eq!(kind(b"driver", &elf(62)), FileKind::Linux);
    assert_eq!(kind(b"nvme.ko.zst", b"\x28\xb5\x2f\xfd"), FileKind::Linux);
    assert_eq!(kind(b"driver", &elf(190)), FileKind::Unknown, "a GPU program");
    for (kind, name) in [(FileKind::Windows, "Windows"), (FileKind::Linux, "Linux")] {
        let text = String::from_utf8(kind.explain().into()).unwrap();
        assert!(text.contains(name) && text.contains("chos can't load it"));
    }
}

#[test]
fn descriptions_survive_a_round_trip_and_hide_nothing() {
    let read = |change: &dyn Fn(&mut [u8; DESCRIPTION])| {
        let mut bytes = sample::describe(4, 1).write();
        change(&mut bytes);
        let mut out = Description::default();
        Description::read(&bytes, &mut out).map(|()| out.write() == bytes)
    };
    assert_eq!(read(&|_| {}), Ok(true));
    type Change = dyn Fn(&mut [u8; DESCRIPTION]);
    let bad: [&Change; 10] = [
        &|b| b[0] = 0,
        &|b| b[8] = 2,
        &|b| b[12] = 0x40,
        &|b| b[13] = 9,
        &|b| b[14] = 0,
        &|b| b[14] = 17,
        &|b| b[17] = b'/',
        &|b| b[47] = b'x',
        &|b| b[50] = 0x1b, // Would let a name give orders to the terminal.
        &|b| b[511] = 1,
    ];
    for (i, change) in bad.into_iter().enumerate() {
        assert_eq!(read(change), Err(Refusal::BadPackage), "{i}");
    }
}
