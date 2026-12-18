//! Several programs at once, and starting again while the drive keeps running.

use crate::disk::State;
use crate::error::Error;
use crate::files::{ADMIN, FILE, FOLDER, Id, Who};
use crate::sim::Machine;
use crate::sim::inspect::inspect;
use crate::sim::together::{restarted, run};

const BOSS: Who = Who { user: ADMIN, group: ADMIN };

/// A folder with so many files in it.
fn full_folder(machine: &mut Machine<512>, name: &[u8], count: u32) -> Id {
    let folder = machine.call(|disk| disk.create(BOSS, Id::TOP, name, FOLDER)).unwrap();
    for i in 0..count {
        let name = format!("file {i:03}");
        let id = machine.call(|disk| disk.create(BOSS, folder, name.as_bytes(), FILE)).unwrap();
        machine.call(|disk| disk.write(BOSS, id, 0, &[i as u8; 100])).unwrap();
    }
    folder
}

#[test]
fn calls_of_several_programs_mix() {
    for seed in 0..60 {
        run::<512>(seed, 6000);
    }
}

/// The program is stopped in the middle of a save, but the drive has power. Then the newest
/// head may be one that was never flushed, and nobody may rely on it yet.
#[test]
fn a_restart_promises_nothing_before_a_flush() {
    let mut unsure = 0;
    for turns in 0..400 {
        let mut machine = Machine::<512>::formatted(4096, turns);
        machine.drive.pace = 1;
        let id = machine.call(|disk| disk.create(BOSS, Id::TOP, b"file", FILE)).unwrap();
        machine.save();
        machine.call(|disk| disk.write(BOSS, id, 0, b"new")).unwrap();
        for _ in 0..turns % 40 {
            let _ = machine.disk.save();
            machine.turn();
        }
        let before = machine.disk.safe_changes();
        let mut machine = restarted::<512>(machine.drive);
        machine.drive.pace = 0;
        machine.disk.open(4096, 1, 1000, 0).unwrap();
        while machine.disk.state() == State::Opening {
            machine.turn();
        }
        let mut safe = machine.disk.safe_changes();
        if machine.disk.save() == Ok(()) {
            safe = machine.disk.changes();
        }
        unsure += (machine.disk.changes() > before) as u32;
        machine.drive.crash();
        machine.reopen(0);
        let after = machine.disk.changes();
        assert!(after >= safe, "{safe} was promised, but only {after} is there");
    }
    assert!(unsure > 3, "{unsure}");
}

/// What is being copied has no name yet, so nobody can get at it, also not by its number.
#[test]
fn half_a_copy_is_out_of_reach() {
    let mut machine = Machine::<512>::formatted(4096, 1);
    let folder = full_folder(&mut machine, b"folder", 40);
    let last = machine.disk.head.next_id;
    let copy = |machine: &mut Machine<512>| {
        machine.disk.copy_tree(BOSS, folder, Id::TOP, b"copy").map(|id| id.number)
    };
    while machine.disk.head.next_id < last + 3 {
        assert_eq!(copy(&mut machine), Err(Error::Later));
        machine.turn();
    }
    let entries = machine.disk.usage().entries;
    for number in last..machine.disk.head.next_id {
        let id = Id::now(number);
        assert_eq!(machine.call(|disk| disk.with_number(number)), Ok(Id::NONE));
        assert_eq!(machine.call(|disk| disk.touch(BOSS, id)), Err(Error::Gone));
        // Not even whether it is a file or a folder.
        assert_eq!(machine.call(|disk| disk.create(BOSS, id, b"new", FILE)), Err(Error::Gone));
        assert_eq!(machine.call(|disk| disk.write(BOSS, id, 0, b"new")), Err(Error::Gone));
        assert_eq!(machine.call(|disk| disk.set_mode(BOSS, id, 0o700)), Err(Error::Gone));
        assert_eq!(machine.call(|disk| disk.remove(BOSS, id)), Err(Error::Gone));
        assert_eq!(machine.call(|disk| disk.remove_tree(BOSS, id)), Err(Error::Gone));
        let other = machine.disk.copy_tree(BOSS, id, Id::TOP, b"other");
        assert!(matches!(other, Err(Error::Gone | Error::Later)), "{other:?}");
    }
    assert_eq!(machine.disk.usage().entries, entries);
    machine.call(|disk| disk.copy_tree(BOSS, folder, Id::TOP, b"copy")).unwrap();
    assert_eq!(machine.disk.usage().entries, entries + 41);
    machine.close();
    machine.drive.settle();
    inspect(&machine.drive).expect("sound");
}

/// Two programs copy at the same time. Both must come to an end.
#[test]
fn two_copies_at_once() {
    let mut machine = Machine::<512>::formatted(8192, 1);
    let sources = [b"one", b"two"].map(|name| full_folder(&mut machine, name, 200));
    let mut done = [false; 2];
    for _ in 0..20_000 {
        for (i, name) in [b"1", b"2"].iter().enumerate() {
            if !done[i] {
                match machine.disk.copy_tree(BOSS, sources[i], Id::TOP, *name) {
                    Ok(_) => done[i] = true,
                    Err(error) => assert_eq!(error, Error::Later),
                }
            }
        }
        machine.turn();
    }
    assert_eq!(done, [true; 2]);
}

/// Files move while the folder is copied. Each thing is copied into the folder that it was
/// found in, and nothing from anywhere else.
#[test]
fn moving_things_while_they_are_copied() {
    for turns in 1..60 {
        let mut machine = Machine::<512>::formatted(8192, turns);
        let folder = full_folder(&mut machine, b"folder", 60);
        let private = full_folder(&mut machine, b"private", 60);
        let ids: Vec<Id> = (0..60)
            .map(|i| {
                let name = format!("file {i:03}");
                machine.call(|disk| disk.find(BOSS, folder, name.as_bytes())).unwrap()
            })
            .collect();
        for _ in 0..turns {
            let _ = machine.disk.copy_tree(BOSS, folder, Id::TOP, b"copy");
            if machine.disk.copying.root == 0 {
                break;
            }
        }
        // The copy is made in steps, so one of these is the one it is at.
        for (i, id) in ids.iter().enumerate() {
            let name = format!("file {i:03} moved");
            machine.call(|disk| disk.move_to(BOSS, *id, private, name.as_bytes(), false)).unwrap();
        }
        let copy = match machine.call(|disk| disk.copy_tree(BOSS, folder, Id::TOP, b"copy")) {
            Err(Error::Exists) => machine.call(|disk| disk.find(BOSS, Id::TOP, b"copy")).unwrap(),
            other => other.unwrap(),
        };
        let mut at = machine.call(|disk| disk.first(BOSS, copy)).unwrap();
        while at.exists() {
            let mut name = crate::names::Name::new(b"");
            machine.call(|disk| disk.name(at, &mut name)).unwrap();
            assert!(!name.bytes().ends_with(b"moved"), "from another folder");
            at = machine.call(|disk| disk.next(at)).unwrap();
        }
        machine.close();
        machine.drive.settle();
        inspect(&machine.drive).expect("sound");
    }
}

/// A program asked for something and was closed before it heard that it was done. When
/// somebody asks for the same much later, it has to be done again.
#[test]
fn an_old_answer_is_not_given_to_a_new_question() {
    let mut machine = Machine::<512>::formatted(4096, 1);
    assert_eq!(machine.disk.snapshot(BOSS, b"daily"), Err(Error::Later));
    (0..200).for_each(|_| machine.turn());
    machine.call(|disk| disk.create(BOSS, Id::TOP, b"file", FILE)).unwrap();
    machine.disk.now += 24 * 3600;
    let number = machine.call(|disk| disk.snapshot(BOSS, b"daily")).unwrap();
    let found = machine.call(|disk| disk.find(BOSS, Id::top_of(number), b"file"));
    assert!(found.is_ok(), "the snapshot is from the day before");

    assert_eq!(machine.disk.go_back(BOSS, number), Err(Error::Later));
    (0..200).for_each(|_| machine.turn());
    machine.call(|disk| disk.create(BOSS, Id::TOP, b"later", FILE)).unwrap();
    machine.disk.now += 24 * 3600;
    machine.call(|disk| disk.go_back(BOSS, number)).unwrap();
    let found = machine.call(|disk| disk.find(BOSS, Id::TOP, b"later"));
    assert_eq!(found, Err(Error::NotFound), "it did not go back");
}

/// Snapshots hold on to everything on a full drive. Deleting them must give it all back.
#[test]
fn a_drive_that_snapshots_have_filled() {
    for seed in 0..30 {
        let mut machine = Machine::<512>::formatted(2048, seed);
        let empty = machine.disk.usage().free;
        let data = vec![seed as u8; 250_000];
        let mut numbers = Vec::new();
        for round in 0..400u32 {
            let name = format!("{}", round % 7);
            let result = machine
                .call(|disk| match disk.find(BOSS, Id::TOP, name.as_bytes()) {
                    Err(Error::NotFound) => disk.create(BOSS, Id::TOP, name.as_bytes(), FILE),
                    other => other,
                })
                .and_then(|id| machine.call(|disk| disk.write(BOSS, id, 0, &data)));
            match result {
                Ok(()) => {}
                Err(error) => assert_eq!(error, Error::DiskFull),
            }
            if round % 5 == seed as u32 % 5 {
                match machine.call(|disk| disk.snapshot(BOSS, b"s")) {
                    Ok(number) => numbers.push(number),
                    Err(error) => panic!("{error:?}: {}", machine.disk.describe()),
                }
            }
        }
        // Tries to delete everything first. That may not work while there are snapshots.
        while let Ok(id) = machine.call(|disk| disk.first(BOSS, Id::TOP)) {
            if !id.exists() || machine.call(|disk| disk.remove(BOSS, id)).is_err() {
                break;
            }
        }
        for number in numbers {
            machine.call(|disk| disk.delete_snapshot(BOSS, number)).unwrap();
        }
        (0..2000).for_each(|_| machine.turn());
        while let Ok(id) = machine.call(|disk| disk.first(BOSS, Id::TOP)) {
            if !id.exists() {
                break;
            }
            machine.call(|disk| disk.remove(BOSS, id)).unwrap();
        }
        (0..500).for_each(|_| machine.turn());
        machine.save();
        (0..500).for_each(|_| machine.turn());
        machine.save();
        let free = machine.disk.usage().free;
        assert!(free + 10 >= empty, "seed {seed}: {free} of {empty}: {}", machine.disk.describe());
    }
}

/// The file that is being copied moves into a folder beside it. What comes after it there
/// must not end up in the copy, where the same name may be there already.
#[test]
fn a_file_moves_to_where_the_copy_has_been() {
    for turns in 1..40 {
        let mut machine = Machine::<512>::formatted(8192, turns);
        let make = |machine: &mut Machine<512>, folder: Id, name: &[u8], kind: u32| {
            machine.call(|disk| disk.create(BOSS, folder, name, kind)).unwrap()
        };
        let top = make(&mut machine, Id::TOP, b"top", FOLDER);
        let inner = make(&mut machine, top, b"a", FOLDER);
        let moving = make(&mut machine, top, b"m", FILE);
        for name in [b"w", b"x", b"y", b"z"] {
            make(&mut machine, inner, name, FILE);
            make(&mut machine, top, name, FILE);
        }
        let entries = machine.disk.usage().entries;
        // Until the copy is at the file.
        machine.save();
        machine.call(|disk| disk.write(BOSS, moving, 0, &[1; 20_000])).unwrap();
        for _ in 0..turns {
            let _ = machine.disk.copy_tree(BOSS, top, Id::TOP, b"copy");
            machine.turn();
        }
        machine.call(|disk| disk.move_to(BOSS, moving, inner, b"n", false)).unwrap();
        match machine.call(|disk| disk.copy_tree(BOSS, top, Id::TOP, b"copy")) {
            Ok(_) | Err(Error::Exists) => {}
            Err(error) => panic!("{error:?}"),
        }
        // The file is in the copy once, twice or not at all, and all else once.
        let now = machine.disk.usage().entries;
        assert!((2 * entries - 2..=2 * entries).contains(&now), "{now} of {entries}");
        machine.close();
        machine.drive.settle();
        inspect(&machine.drive).expect("sound");
    }
}
