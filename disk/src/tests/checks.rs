//! Damage of every kind, and what the checking tool says about it.

use crate::block::{BLOCK_BYTES, Block};
use crate::disk::State;
use crate::error::Error;
use crate::files::{Id, Who};
use crate::hash;
use crate::head::{HEADS, Head, MAGIC, SUM_AT, Shape};
use crate::node::Item;
use crate::scrub::Report;
use crate::sim::drive::Drive;
use crate::sim::hostile::example;
use crate::sim::inspect::{inspect, newest_head};
use crate::sim::{Machine, Random};

const ADMIN: Who = Who { user: 0, group: 0 };

fn check(machine: &mut Machine<512>, repair: u32) -> Report {
    machine.call(|disk| disk.start_check(repair)).expect("start");
    for _ in 0..100_000 {
        if machine.disk.check_report().running == 0 {
            return machine.disk.check_report();
        }
        machine.turn();
    }
    panic!("the check never ends");
}

/// A drive with a bit of everything, and nothing left to clear away.
fn sound(seed: u64) -> Drive {
    let mut machine = Machine::<512>::new(example::<512>(4 * seed));
    machine.reopen(0);
    for _ in 0..500 {
        machine.turn();
    }
    machine.close();
    machine.drive.settle();
    machine.drive
}

#[test]
fn a_good_drive_is_good() {
    for seed in 1..20 {
        let mut machine = Machine::<512>::new(sound(seed));
        let found = inspect(&machine.drive).expect("sound");
        machine.reopen(0);
        let report = check(&mut machine, 1);
        assert!(report.is_good() && report.repaired == 0, "{report:?}");
        // Both copies of each node, and at least one block of the map and the head.
        let least = 2 * found.nodes + 4;
        assert!(report.checked >= least, "{} of {least}", report.checked);
    }
}

/// Changes one bit in a block that was written some time, one drive for each. Either nobody
/// needs that block any more, or the tool finds it.
#[test]
fn every_single_bad_block_is_found() {
    let total = std::sync::Mutex::new(Bad::default());
    std::thread::scope(|scope| {
        for thread in 0..6 {
            let total = &total;
            scope.spawn(move || {
                let good = sound(1 + thread / 2);
                let mut blocks: Vec<u64> = good.now.keys().copied().collect();
                blocks.sort();
                for &block in blocks.iter().skip(8 * (thread as usize % 2)).step_by(16) {
                    let one = spoil_one(&good, block);
                    let mut total = total.lock().unwrap();
                    total.harmless += one.harmless;
                    total.repaired += one.repaired;
                    total.damaged += one.damaged;
                    total.unseen += one.unseen;
                }
            });
        }
    });
    let Bad { harmless, repaired, damaged, unseen } = total.into_inner().unwrap();
    assert!(10 * unseen < damaged, "{unseen} of {damaged}");
    assert!(damaged > 40 && repaired > 20 && harmless > 5, "{damaged} {repaired} {harmless}");
}

#[derive(Default)]
struct Bad {
    harmless: u32,
    repaired: u32,
    damaged: u32,
    unseen: u32,
}

fn spoil_one(good: &Drive, block: u64) -> Bad {
    let mut random = Random::new(block);
    let mut machine = Machine::<512>::new(good.clone());
    let bit = random.below(8 * BLOCK_BYTES as u64) as usize;
    machine.drive.plant(block, |data| data.words[bit / 32] ^= 1 << (bit % 32));
    let was_bad = inspect(&machine.drive).is_err();
    machine.reopen(0);
    assert_eq!(machine.disk.state(), State::Ready, "block {block}");
    let report = check(&mut machine, 1);
    let mended = report.repaired + machine.disk.mended as u64;
    assert!(was_bad || report.is_good(), "block {block}: {report:?}");
    assert_eq!(report.lost + report.wrong, 0, "block {block}");
    let mut found = Bad::default();
    if report.damaged > 0 {
        assert!(report.file.exists(), "it says which file");
        let read = read_all(&mut machine, report.file);
        // In a snapshot, there may be old contents after the end, which nobody sees.
        let after_end = read.is_ok() && report.file.when != 0;
        found.unseen = after_end as u32;
        assert!(read == Err(Error::Damaged) || after_end, "never passed off as good");
    }
    machine.close();
    machine.drive.settle();
    // Starting may have written that block anew already. All else was repaired, or told.
    let is_bad = inspect(&machine.drive).is_err();
    assert_eq!(is_bad, report.damaged > 0, "block {block}: {report:?}");
    found.damaged = (report.damaged > 0) as u32;
    found.repaired = (mended > 0) as u32;
    found.harmless = (mended + report.damaged == 0) as u32;
    found
}

fn read_all(machine: &mut Machine<512>, id: Id) -> Result<u64, Error> {
    let (mut at, mut out) = (0, vec![0; 100_000]);
    loop {
        match machine.call(|disk| disk.read(ADMIN, id, at, &mut out))? {
            0 => return Ok(at),
            count => at += count as u64,
        }
    }
}

/// Using the file system repairs too: whatever is read from its good copy.
#[test]
fn reading_repairs_a_bad_copy() {
    let good = sound(2);
    let head = newest_head(&good).unwrap();
    for copy in 0..2 {
        let mut drive = good.clone();
        drive.plant(head.roots[0].addr[copy], |data| data.words[900] ^= 1);
        let mut machine = Machine::<512>::new(drive);
        machine.reopen(0);
        machine.call(|disk| disk.first(ADMIN, Id::TOP)).unwrap();
        // What opening read was read too early to be repaired. So it is read once more.
        machine.save();
        let mut random = Random::new(3);
        (0..60).for_each(|_| machine.disk.forget_half(&mut random));
        machine.call(|disk| disk.first(ADMIN, Id::TOP)).unwrap();
        machine.save();
        // The second copy is only read when the first is bad. Checking finds the rest.
        assert_eq!(machine.disk.mended, 1 - copy as u32);
        machine.close();
        machine.drive.settle();
        assert_eq!(inspect(&machine.drive).is_ok(), copy == 0);
    }
}

/// Without `repair`, it only tells.
#[test]
fn looking_changes_nothing() {
    let good = sound(2);
    let head = newest_head(&good).unwrap();
    for copy in 0..2 {
        let mut drive = good.clone();
        drive.plant(head.roots[0].addr[copy], |data| data.words[900] ^= 1);
        let before = drive.writes;
        let mut machine = Machine::<512>::new(drive);
        machine.reopen(1);
        let report = check(&mut machine, 1);
        assert_eq!((report.repaired, report.wrong), (0, 1), "{report:?}");
        assert_eq!(machine.drive.writes, before, "opened for reading only");
        assert_eq!(
            machine.call(|disk| disk.create(ADMIN, Id::TOP, b"new", 2)),
            Err(Error::ReadOnly)
        );
    }
}

/// Both copies are gone: it says so, and all that does not need them still works.
#[test]
fn a_lost_node_is_reported() {
    let good = sound(3);
    let head = newest_head(&good).unwrap();
    let mut drive = good.clone();
    for addr in head.roots[0].addr {
        drive.plant(addr, |data| data.words[900] ^= 1);
    }
    let mut machine = Machine::<512>::new(drive);
    machine.reopen(0);
    let report = check(&mut machine, 1);
    assert!(report.lost > 0 && report.repaired == 0, "{report:?}");
    assert_eq!(machine.call(|disk| disk.first(ADMIN, Id::TOP)), Err(Error::Damaged));
}

/// The space map says that a block is free, though it is in use, and all checksums are
/// right. Only the checking tool can see this, before it does harm.
#[test]
fn a_block_that_is_used_but_marked_free() {
    let good = sound(5);
    let head = newest_head(&good).unwrap();
    let shape = Shape::new(head.blocks);
    assert_eq!(shape.top, 0, "a small drive, with one block of map");
    let mut drive = good.clone();
    let used = head.roots[0].addr[0] as usize;
    let mut head = head;
    for addr in shape.map(0, 0, head.map.place) {
        drive.plant(addr, |data| data.words[used / 32] &= !(1 << (used % 32)));
        head.map.check = hash::sum(&drive.now[&addr]);
    }
    head.free += 1;
    head.map.free += 1;
    write_head(&mut drive, head);
    assert!(inspect(&drive).is_err());
    let mut machine = Machine::<512>::new(drive);
    machine.reopen(1);
    let report = check(&mut machine, 0);
    assert!(report.wrong >= 1 && report.lost == 0, "{report:?}");
}

fn write_head(drive: &mut Drive, mut head: Head) {
    use crate::head::Fields;
    for addr in Shape::new(head.blocks).head(head.commit % HEADS) {
        drive.plant(addr, |data| {
            data.clear();
            (data.words[0], data.words[1], data.words[2]) = (MAGIC[0], MAGIC[1], 1);
            head.pass(&mut Fields::writing(data, 4));
            let sum = hash::sum(data);
            data.words[SUM_AT..].copy_from_slice(&sum);
        });
    }
}

/// An encrypted drive, or one of a newer version, is refused and not touched.
#[test]
fn what_is_too_new_is_left_alone() {
    let mut drive = sound(1);
    let mut head = newest_head(&drive).unwrap();
    head.must_know = 1;
    write_head(&mut drive, head);
    let before = drive.writes;
    let mut machine = Machine::<512>::new(drive);
    machine.reopen(0);
    assert_eq!(machine.disk.state(), State::Unusable);
    assert_eq!(machine.disk.trouble(), Some(Error::TooNew));
    assert_eq!(machine.drive.writes, before);
}

#[test]
fn junk_is_not_a_file_system() {
    let mut random = Random::new(9);
    for round in 0..300 {
        let mut drive = if round % 2 == 0 { Drive::new(4096, round) } else { sound(1) };
        let blocks: Vec<u64> = if round % 2 == 0 {
            (0..40).chain(4056..4096).collect()
        } else {
            (0..HEADS).chain(drive.blocks - HEADS..drive.blocks).collect()
        };
        for block in blocks {
            // Whole blocks of junk, or a good head with a few wrong bytes.
            let count = if round % 2 == 0 { 1024 } else { 2 };
            for _ in 0..count {
                let (at, value) = (random.below(1024) as usize, random.number() as u32);
                drive.plant(block, |data| data.words[at] = value);
            }
        }
        let before = drive.writes;
        let mut machine = Machine::<512>::new(drive);
        machine.reopen(0);
        if machine.disk.state() != State::Ready {
            assert_eq!(machine.disk.trouble(), Some(Error::NoFileSystem));
            assert_eq!(machine.drive.writes, before);
        } else {
            assert!(round % 2 == 1);
        }
    }
}

/// Formatting a drive that was in use, with a power cut after any write. Nothing of it may
/// look like a good file once the new file system is there.
#[test]
fn formatting_ends_the_old_file_system() {
    let old = sound(1);
    let (mut none, mut new) = (0, 0);
    for writes in 0..60 {
        for seed in 0..4 {
            let mut machine = Machine::<512>::new(old.clone());
            machine.drive.random = Random::new(100 * writes + seed);
            machine.drive.pace = 1;
            let start = machine.drive.writes;
            machine.disk.format(old.blocks, [7, 7, 7, 7], 5).unwrap();
            let is_done = |machine: &Machine<512>| machine.disk.safe_save() > 0;
            while machine.drive.writes < start + writes && !is_done(&machine) {
                machine.turn();
            }
            let was_done = is_done(&machine);
            machine.drive.crash();
            machine.reopen(0);
            if machine.disk.state() != State::Ready {
                assert!(!was_done && machine.disk.trouble() == Some(Error::NoFileSystem));
                none += 1;
            } else if machine.disk.head.name == [7, 7, 7, 7] {
                assert_eq!(machine.call(|disk| disk.first(ADMIN, Id::TOP)), Ok(Id::NONE));
                machine.close();
                machine.drive.settle();
                inspect(&machine.drive).expect("sound");
                new += 1;
            } else {
                assert!(!was_done, "the old one came back");
            }
        }
    }
    assert!(none > 10 && new > 10, "{none} {new}");
}

/// The number after the last one does not exist, so asking for the next thing must not begin
/// again at the first. Here the place in the bin is the last number there is, once only in the
/// record of the file, and once in the bin too.
#[test]
fn a_place_that_is_the_last_number() {
    use crate::files::{FILE, RECORD_WORDS, Record};
    use crate::node::kind;
    for both in [false, true] {
        let mut machine = Machine::<512>::formatted(4096, 1);
        let id = machine.call(|disk| disk.create(ADMIN, Id::TOP, b"file", FILE)).unwrap();
        machine.call(|disk| disk.recycle(ADMIN, id)).unwrap();
        machine.close();
        let mut drive = machine.drive;
        change_items(&mut drive, crate::head::FILES, |data, item| {
            if item.kind == kind::ENTRY && item.id >= Id::BINS && both {
                data.set_long(item.first + 3, u64::MAX);
            } else if item.kind == kind::RECORD && item.id == id.number {
                assert!(Record::load(data, item.value).place < 1 << 62);
                data.set_long(item.value + RECORD_WORDS - 8, u64::MAX);
                assert_eq!(Record::load(data, item.value).place, u64::MAX);
            }
        });
        let mut machine = Machine::<512>::new(drive);
        machine.reopen(1);
        let next = machine.call(|disk| disk.next_in_bin(ADMIN, id));
        assert_eq!(next, Err(Error::Damaged));
        if let Ok(first) = machine.call(|disk| disk.first_in_bin(ADMIN)) {
            assert_eq!(machine.call(|disk| disk.next_in_bin(ADMIN, first)), Ok(Id::NONE));
        }
    }
}

/// The same for a list of snapshots.
#[test]
fn a_snapshot_with_the_last_number() {
    let mut machine = Machine::<512>::formatted(4096, 1);
    machine.call(|disk| disk.snapshot(ADMIN, b"now")).unwrap();
    machine.close();
    let mut drive = machine.drive;
    change_items(&mut drive, crate::head::BOOKS, |data, item| {
        if item.kind == crate::node::kind::SNAP {
            data.set_long(item.first + 3, u64::MAX);
        }
    });
    let mut machine = Machine::<512>::new(drive);
    machine.reopen(1);
    let mut after = 0;
    while let Ok(Some(snapshot)) = machine.call(|disk| disk.next_snapshot(after)) {
        assert!(snapshot.number > after, "the list has no end");
        after = snapshot.number;
    }
}

/// Changes a tree that is one block, and makes the checksums right again.
fn change_items(drive: &mut Drive, tree: usize, mut change: impl FnMut(&mut Block, Item)) {
    drive.settle();
    let mut head = newest_head(drive).unwrap();
    assert_eq!(head.roots[tree].level, 0);
    for addr in head.roots[tree].addr {
        drive.plant(addr, |data| {
            for slot in 0..data.count() {
                let item = data.item(slot);
                change(data, item);
            }
        });
        head.roots[tree].check = hash::sum(&drive.now[&addr]);
    }
    write_head(drive, head);
}

/// Without its newest head, a drive opens as it was one save earlier. That must not go
/// unnoticed. But nothing may be reported while all is well, also not on a new drive.
#[test]
fn a_missing_save_is_reported() {
    let mut machine = Machine::<512>::formatted(4096, 1);
    for round in 0..12u32 {
        let name = [b'a' + round as u8];
        machine.call(|disk| disk.create(ADMIN, Id::TOP, &name, crate::files::FOLDER)).unwrap();
        if round % 3 == 0 {
            machine.save();
            machine.drive.crash();
        } else {
            machine.close();
        }
        let head = newest_head(&machine.drive).unwrap();
        let places = Shape::new(head.blocks).head(head.commit % HEADS);
        for way in 0..4 {
            let mut other = Machine::<512>::new(machine.drive.clone());
            other.disk.now = machine.disk.now;
            match way {
                1 => other.drive.plant(places[0], |data| data.words[900] ^= 1),
                2 => places.map(|addr| other.drive.plant(addr, |data| data.words[900] ^= 1))[0],
                3 => other.drive.dead = places.to_vec(),
                _ => {}
            }
            other.reopen(1);
            let older = other.call(|disk| Ok(disk.older)).unwrap();
            assert_eq!(older, (way > 1) as u32, "round {round}, way {way}");
            assert_eq!(other.disk.head.commit < head.commit, way > 1);
        }
        machine.reopen(0);
        assert_eq!(machine.call(|disk| Ok(disk.older)), Ok(0));
    }
}
