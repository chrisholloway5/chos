//! Large files, large drives, deep folders, and the numbers kept for encryption.

use std::collections::HashMap;

use crate::error::Error;
use crate::files::{Body, DEPTH_MAX, FILE, FOLDER, Id, SIZE_MAX, Who};
use crate::head::MAX_BLOCKS;
use crate::node::{Pointer, kind};
use crate::sim::inspect::inspect;
use crate::sim::{Machine, Random};

const ADMIN: Who = Who { user: 0, group: 0 };
const GB: u64 = 1 << 30;

fn close_and_open(machine: &mut Machine<1024>) {
    machine.close();
    machine.drive.settle();
    inspect(&machine.drive).expect("sound");
    machine.reopen(0);
}

/// From the smallest drive to 256 TB. The pretend drive only keeps what was written.
#[test]
fn drives_of_every_size() {
    let part = 32768;
    for (blocks, many) in [
        (2048, 10),
        (part, 10),
        (part + 1, 10),
        (128 * part - 1, 10),
        (128 * part + 5, 800), // Enough to fill more than one part of the space map.
        ((16 << 40) / 4096, 800),
        ((20 << 40) / 4096 + 7, 10),
        (MAX_BLOCKS, 10),
    ] {
        let mut machine = Machine::<1024>::formatted(blocks, 1);
        let start = machine.disk.usage();
        assert!(start.blocks == blocks && start.free < blocks);
        assert!(start.free + blocks / 64 + blocks / 8000 + 400 >= blocks, "{start:?}");
        let data = vec![7; 200_000];
        let id = machine.call(|disk| disk.create(ADMIN, Id::TOP, b"file", FILE)).unwrap();
        for i in 0..many {
            let result = machine.call(|disk| disk.write(ADMIN, id, i * 200_000, &data));
            assert_eq!(result, Ok(()), "{blocks} blocks, part {i}");
        }
        close_and_open(&mut machine);
        let mut out = vec![0; 200_000];
        for i in 0..many {
            let read = machine.call(|disk| disk.read(ADMIN, id, i * 200_000, &mut out));
            assert!(read == Ok(200_000) && out == data, "{blocks} blocks, part {i}");
        }
        machine.call(|disk| disk.remove(ADMIN, id)).unwrap();
        for _ in 0..3000 {
            machine.turn();
        }
        close_and_open(&mut machine);
        let end = machine.disk.usage().free;
        assert!(end + 8 >= start.free, "all space comes back: {end} of {}", start.free);
    }
    for blocks in [0, 1, 2047, MAX_BLOCKS + 1, u64::MAX] {
        let mut disk = crate::sim::new_disk::<1024>();
        assert_eq!(disk.format(blocks, [1; 4], 0), Err(Error::NoFileSystem));
        assert_eq!(disk.open(blocks, 1, 0, 0), Err(Error::NoFileSystem));
    }
}

/// Files beyond 4 GB, with holes that take no space.
#[test]
fn files_of_more_than_4_gb() {
    let mut machine = Machine::<1024>::formatted(1 << 20, 2);
    let id = machine.call(|disk| disk.create(ADMIN, Id::TOP, b"film", FILE)).unwrap();
    let free = machine.disk.usage().free;
    machine.call(|disk| disk.grow_to(ADMIN, id, 5 * GB)).unwrap();
    let mut places = vec![0, 4 * GB - 5000, 4 * GB - 1, 4 * GB + 12_345, 5 * GB];
    for (i, &at) in places.iter().enumerate() {
        machine.call(|disk| disk.write(ADMIN, id, at, &[i as u8 + 1; 10_000])).unwrap();
    }
    machine.call(|disk| disk.grow_to(ADMIN, id, SIZE_MAX - 3)).unwrap();
    places.push(SIZE_MAX - 3);
    machine.call(|disk| disk.write(ADMIN, id, SIZE_MAX - 3, &[6; 3])).unwrap();
    let late = machine.call(|disk| disk.write(ADMIN, id, SIZE_MAX, &[6; 1]));
    assert_eq!(late, Err(Error::TooBig));
    close_and_open(&mut machine);
    assert_eq!(machine.call(|disk| disk.info(id)).unwrap().size, SIZE_MAX);
    assert!(free < machine.disk.usage().free + 60, "holes take no space");
    let mut out = [9; 4];
    for (at, expected) in [
        (0, [1; 4]),
        (9_998, [1, 1, 0, 0]),
        (4 * GB - 5002, [0, 0, 2, 2]),
        (4 * GB - 3, [2, 2, 3, 3]),
        (4 * GB + 9_997, [3, 3, 0, 0]),
        (4 * GB + 12_343, [0, 0, 4, 4]),
        (5 * GB - 2, [0, 0, 5, 5]),
        (SIZE_MAX / 2, [0; 4]),
        (SIZE_MAX - 4, [0, 6, 6, 6]),
    ] {
        assert_eq!(machine.call(|disk| disk.read(ADMIN, id, at, &mut out)), Ok(4));
        assert_eq!(out, expected, "at {at}");
    }
    // What was cut off does not come back when the file grows again.
    machine.call(|disk| disk.cut_to(ADMIN, id, 4 * GB - 4000)).unwrap();
    machine.call(|disk| disk.grow_to(ADMIN, id, 6 * GB)).unwrap();
    for at in [4 * GB - 4000, 4 * GB - 1, 4 * GB + 12_345, 5 * GB] {
        machine.call(|disk| disk.read(ADMIN, id, at, &mut out)).unwrap();
        assert_eq!(out, [0; 4], "at {at}");
    }
    close_and_open(&mut machine);
}

#[test]
fn folders_are_not_too_deep() {
    let mut machine = Machine::<1024>::formatted(8192, 3);
    let folder = |machine: &mut Machine<1024>, at: Id, name: &[u8]| {
        machine.call(|disk| disk.create(ADMIN, at, name, FOLDER))
    };
    let mut at = Id::TOP;
    let mut all = Vec::new();
    for _ in 0..DEPTH_MAX {
        at = folder(&mut machine, at, b"deeper").unwrap();
        all.push(at);
    }
    assert_eq!(folder(&mut machine, at, b"deeper"), Err(Error::PathTooLong));
    // The same by moving or copying something that is deep itself.
    let other = folder(&mut machine, Id::TOP, b"other").unwrap();
    let inner = folder(&mut machine, other, b"inner").unwrap();
    let last = all[all.len() - 2];
    let moved = machine.call(|disk| disk.move_to(ADMIN, other, last, b"other", false));
    assert_eq!(moved, Err(Error::PathTooLong));
    let copied = machine.call(|disk| disk.copy_tree(ADMIN, other, last, b"other"));
    assert_eq!(copied, Err(Error::PathTooLong));
    // Nothing fits in the deepest folder, not even something with nothing in it.
    let deepest = at;
    let file = machine.call(|disk| disk.create(ADMIN, Id::TOP, b"file", FILE)).unwrap();
    let moved = machine.call(|disk| disk.move_to(ADMIN, file, deepest, b"file", false));
    assert_eq!(moved, Err(Error::PathTooLong));
    let copied = machine.call(|disk| disk.copy_tree(ADMIN, file, deepest, b"file"));
    assert_eq!(copied, Err(Error::PathTooLong));
    machine.call(|disk| disk.recycle(ADMIN, file)).unwrap();
    let restored = machine.call(|disk| disk.restore_to(ADMIN, file, deepest, b"file"));
    assert_eq!(restored, Err(Error::PathTooLong));
    machine.call(|disk| disk.restore(ADMIN, file)).unwrap();
    machine.call(|disk| disk.remove(ADMIN, file)).unwrap();
    // It fits once there is less in it, though nobody has told the folder.
    machine.call(|disk| disk.remove(ADMIN, inner)).unwrap();
    machine.call(|disk| disk.move_to(ADMIN, other, last, b"other", false)).unwrap();
    let mut path = vec![0; 4096];
    let len = machine.call(|disk| disk.path(other, crate::paths::Style::Linux, &mut path)).unwrap();
    assert!(path[..len].ends_with(b"/deeper/other"));
    machine.call(|disk| disk.remove_tree(ADMIN, all[0])).unwrap();
    close_and_open(&mut machine);
    assert_eq!(machine.disk.usage().entries, 1);
}

/// For encryption, no number may ever be used for two different contents, also not by a
/// save that a power cut has stopped. This looks at every block that reached the drive.
#[test]
fn numbers_are_never_used_twice() {
    let mut seen: HashMap<u64, [u32; 4]> = HashMap::new();
    let mut random = Random::new(4);
    let mut machine = Machine::<1024>::formatted(8192, 4);
    let shape = crate::head::Shape::new(8192);
    machine.drive.pace = 20;
    let mut looked = 0;
    for round in 0..4000u32 {
        let name = [b'a' + random.below(26) as u8];
        let id = match machine.call(|disk| disk.find(ADMIN, Id::TOP, &name)) {
            Ok(id) => id,
            Err(_) => machine.call(|disk| disk.create(ADMIN, Id::TOP, &name, FILE)).unwrap(),
        };
        let data = vec![round as u8; random.below(30_000) as usize];
        match random.below(12) {
            0 => machine.save(),
            1 => {
                for _ in 0..random.below(12) {
                    let _ = machine.disk.save();
                    machine.turn();
                }
                machine.drive.crash();
                machine.reopen(0);
                continue;
            }
            2 => machine.call(|disk| disk.remove(ADMIN, id)).unwrap(),
            _ => machine.call(|disk| disk.write(ADMIN, id, 0, &data)).unwrap(),
        }
        if round % 10 != 0 {
            continue;
        }
        let mut note = |unique: u64, check: [u32; 4]| {
            let before = *seen.entry(unique).or_insert(check);
            assert_eq!(before, check, "number {unique} was used twice");
            looked += 1;
        };
        for (addr, block) in &machine.drive.now {
            if machine.drive.is_torn(*addr) || !block.is_node(block.level(), &shape) {
                continue;
            }
            for slot in 0..block.count() {
                let item = block.item(slot);
                if block.level() > 0 {
                    let pointer = Pointer::load(block, item.value);
                    assert_eq!(pointer.key, 0);
                    note(pointer.unique, pointer.check);
                } else if item.kind == kind::BODY && block.words[item.value] & 0xff == 1 {
                    let body = Body::load(block, item.value);
                    assert_eq!(body.key, 0);
                    for i in 0..body.count as usize {
                        let at = item.value + Body::WORDS + 4 * i;
                        let check = [0, 1, 2, 3].map(|j| block.words[at + j]);
                        note(body.unique + i as u64, check);
                    }
                }
            }
        }
    }
    assert!(seen.len() > 3000 && looked > 100_000, "{} {looked}", seen.len());
}
