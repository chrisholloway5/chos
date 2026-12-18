//! Several programs at once. Each one repeats its call until it gets an answer, and the
//! calls of the others come in between, as on a real desktop. Nobody can say in advance what
//! each answer is, so an independent reader checks afterwards that everything fits together.

use super::drive::Drive;
use super::inspect::inspect;
use super::{Machine, Random};
use crate::disk::State;
use crate::error::Error;
use crate::files::{FILE, FOLDER, Id, Who};

const PROGRAMS: usize = 4;
const NAMES: [&[u8]; 12] =
    [b"a", b"b", b"c", b"d", b"e", b"f", b"g", b"h", b"i", b"j", b"k", b"long name to fill nodes"];
const ADMIN: Who = Who { user: 0, group: 0 };

#[derive(Clone, Copy, Debug)]
struct Call {
    what: u64,
    who: Who,
    id: Id,
    to: Id,
    name: &'static [u8],
    size: u64,
}

/// What came of it, to see that the test reaches what it should.
#[derive(Clone, Copy, Default, Debug)]
pub struct Share {
    pub calls: u64,
    pub good: u64,
    pub copies: u64,
    pub crashes: u64,
}

impl Share {
    pub fn add(&mut self, other: &Share) {
        self.calls += other.calls;
        self.good += other.good;
        self.copies += other.copies;
        self.crashes += other.crashes;
    }
}

fn choose<const F: usize>(machine: &mut Machine<F>, random: &mut Random, ids: &[Id]) -> Call {
    let any = |random: &mut Random| ids[random.below(ids.len() as u64) as usize];
    let snapshot = match machine.disk.next_snapshot(0) {
        Ok(Some(snapshot)) => snapshot.number,
        _ => 0,
    };
    let mut id = any(random);
    if snapshot != 0 && random.below(6) == 0 {
        id.when = snapshot;
    }
    let who = if random.below(6) == 0 { Who { user: 1, group: 1 } } else { ADMIN };
    Call {
        what: random.below(40),
        who,
        id,
        to: any(random),
        name: NAMES[random.below(NAMES.len() as u64) as usize],
        size: random.below(30_000),
    }
}

/// Makes one call. Says which file it made, if any.
fn make<const F: usize>(machine: &mut Machine<F>, call: &Call) -> Result<Id, Error> {
    let disk = &mut machine.disk;
    let Call { what, who, id, to, name, size } = *call;
    let data = [what as u8 + 1; 30_000];
    let done = match what {
        0..=5 => return disk.create(who, to, name, FOLDER),
        6..=11 => return disk.create(who, to, name, FILE),
        12..=16 => disk.write(who, id, 0, &data[..size as usize]),
        17 => disk.cut_to(who, id, size / 4),
        18 => disk.grow_to(who, id, 10 * size),
        19..=24 => disk.move_to(who, id, to, name, size % 2 == 0),
        25..=30 => return disk.copy_tree(who, id, to, name),
        31 => disk.remove(who, id),
        32 => disk.remove_tree(who, id),
        33 => disk.recycle(who, id),
        34 => disk.restore(who, id),
        35 => disk.set_mode(who, id, 0o755),
        36 => disk.touch(who, id),
        37 => disk.snapshot(ADMIN, name).map(|_| ()),
        38 if id.when != 0 => match size % 4 {
            0 => disk.go_back(ADMIN, id.when),
            _ => disk.delete_snapshot(ADMIN, id.when),
        },
        _ => disk.save(),
    };
    done.map(|()| Id::NONE)
}

/// Runs it. Panics if anything is wrong.
pub fn run<const F: usize>(seed: u64, steps: u64) -> Share {
    let mut share = Share::default();
    let mut random = Random::new(seed ^ 0x1234);
    let mut machine = Machine::<F>::formatted(16_384, seed);
    machine.drive.pace = 60;
    let mut ids = vec![Id::TOP];
    let mut waiting: [Option<Call>; PROGRAMS] = [None; PROGRAMS];
    let mut last = std::collections::VecDeque::new();
    for step in 0..steps + 400_000 {
        let ending = step >= steps;
        if ending && waiting.iter().all(Option::is_none) {
            break;
        }
        assert!(step < steps + 399_999, "a call never ends: {waiting:?}");
        if !ending && random.happens(5) {
            share.crashes += 1;
            machine.drive.crash();
            inspect(&machine.drive).unwrap_or_else(|why| panic!("{why}, after {last:#?}"));
            machine.reopen(0);
            assert_eq!(machine.disk.state(), State::Ready);
            waiting = [None; PROGRAMS];
        }
        let program = random.below(PROGRAMS as u64) as usize;
        if random.below(5) == 0 {
            machine.turn();
        }
        let call = match waiting[program] {
            Some(call) => call,
            None if ending => continue,
            None => choose(&mut machine, &mut random, &ids),
        };
        let answer = make(&mut machine, &call);
        if answer == Err(Error::Later) {
            // Now and then a program is closed while it waits.
            waiting[program] = if random.happens(30) { None } else { Some(call) };
            continue;
        }
        waiting[program] = None;
        assert!(
            !matches!(answer, Err(Error::Damaged | Error::Stopped)),
            "{call:?}: {answer:?}, {}, after {last:#?}",
            machine.disk.describe()
        );
        last.push_back(format!("{call:?} {answer:?}"));
        if last.len() > 12 {
            last.pop_front();
        }
        share.calls += 1;
        share.good += answer.is_ok() as u64;
        share.copies += ((25..=30).contains(&call.what) && answer.is_ok()) as u64;
        if let Ok(id) = answer
            && id.exists()
        {
            if ids.len() > 60 {
                ids.remove(1);
            }
            ids.push(id);
        }
    }
    machine.close();
    machine.drive.settle();
    inspect(&machine.drive).unwrap_or_else(|why| panic!("{why}, after {last:#?}"));
    share
}

/// For the next start: everything the drive has is still there, flushed or not.
pub fn restarted<const F: usize>(mut drive: Drive) -> Machine<F> {
    drive.restart();
    Machine::new(drive)
}
