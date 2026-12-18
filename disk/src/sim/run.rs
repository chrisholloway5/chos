//! Random work on a pretend drive, compared with the model, with power cuts at random or at
//! every single write.

use std::collections::BTreeMap;

use super::drive::{Drive, Faults};
use super::inspect::inspect;
use super::model::{Model, compare};
use super::{Machine, Random};
use crate::disk::{Disk, State};
use crate::error::Error;
use crate::files::{FILE, FOLDER, Id, STICKY, Who};
use crate::snapshots::Ask;

#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub seed: u64,
    pub blocks: u64,
    pub ops: u64,
    /// The most bytes in one write.
    pub largest: u64,
    /// Files and folders at the same time.
    pub files: usize,
    /// The power goes, or the program stops, after so many operations of 10,000.
    pub crashes: u32,
    /// Tries a power cut after every so many writes to the drive, beside the normal work.
    /// 0: never.
    pub cut_every: u64,
    /// The same as [`Drive::pace`].
    pub pace: u32,
    pub faults: Faults,
    pub snapshots: bool,
    /// More large writes than small ones.
    pub heavy: bool,
    /// See [`Drive::ignores_flush`].
    pub ignores_flush: u32,
    /// See [`Machine::forgetful`].
    pub forgetful: u32,
    /// Begins with so many folders inside each other, and most happens in the deepest.
    pub chain: u32,
}

impl Plan {
    pub fn new(seed: u64) -> Self {
        Plan {
            seed,
            blocks: 8192,
            ops: 2000,
            largest: 30_000,
            files: 60,
            crashes: 20,
            cut_every: 0,
            pace: 40,
            faults: Faults::NONE,
            snapshots: true,
            heavy: false,
            ignores_flush: 0,
            forgetful: 0,
            chain: 0,
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Tally {
    pub ops: u64,
    pub refused: u64,
    pub full: u64,
    pub saves: u64,
    pub crashes: u64,
    pub cuts: u64,
    pub writes: u64,
    pub mended: u64,
    /// Runs that ended because the drive was too bad. Nothing wrong was passed off as good.
    pub gave_up: u64,
}

impl Tally {
    pub fn add(&mut self, other: &Tally) {
        self.ops += other.ops;
        self.refused += other.refused;
        self.full += other.full;
        self.saves += other.saves;
        self.crashes += other.crashes;
        self.cuts += other.cuts;
        self.writes += other.writes;
        self.mended += other.mended;
        self.gave_up += other.gave_up;
    }
}

const ADMIN: Who = Who { user: 0, group: 0 };
/// Some of these are the same to the file system.
const NAMES: [&str; 22] = [
    "a",
    "A",
    "b",
    "notes",
    "Notes.txt",
    "notes.txt",
    "été",
    "ÉTÉ",
    "Straße",
    "дом",
    "ДОМ",
    "写真",
    "file 1",
    "file 2",
    "x.",
    "con:",
    "home",
    "Users",
    "tmp",
    "z",
    "long name with many words in it",
    "another rather long name, to make the nodes split sooner.txt",
];

struct Runner<const F: usize> {
    machine: Machine<F>,
    /// For trying what a power cut would leave.
    other: Option<Machine<F>>,
    model: Model,
    /// The model at each save, by the number of changes.
    saves: BTreeMap<u64, Model>,
    random: Random,
    plan: Plan,
    tally: Tally,
    cut_at: u64,
    /// What has been promised by now.
    promised: u64,
    /// The model as it will be when going back is done.
    going_back: Option<Model>,
    /// A folder that is being deleted bit by bit.
    removing: Option<u64>,
    /// The model does not know yet what has happened.
    quiet: bool,
}

/// Runs a plan. Panics if anything is wrong.
pub fn run<const F: usize>(plan: &Plan) -> Tally {
    let mut machine = Machine::<F>::formatted(plan.blocks, plan.seed);
    machine.drive.faults = plan.faults;
    machine.drive.pace = plan.pace;
    machine.drive.ignores_flush = plan.ignores_flush;
    machine.forgetful = plan.forgetful;
    let model = Model::new(1000);
    let mut runner = Runner {
        machine,
        other: None,
        model,
        saves: BTreeMap::new(),
        random: Random::new(plan.seed ^ 0xabcd),
        plan: *plan,
        tally: Tally::default(),
        cut_at: plan.cut_every,
        promised: 0,
        going_back: None,
        removing: None,
        quiet: false,
    };
    runner.remember();
    let mut folder = Id::TOP.number;
    for _ in 0..plan.chain {
        let (at, name) = (Id::now(folder), b"deeper");
        let new = runner.call(|disk| disk.create(ADMIN, at, name, FOLDER)).expect("it is new");
        runner.model.create(ADMIN, folder, name, FOLDER, new.number);
        folder = new.number;
    }
    for _ in 0..plan.ops {
        match runner.step() {
            Ok(()) => {}
            Err(error) => {
                // Only a bad drive may end it like this.
                let excuse = plan.faults.any()
                    && matches!(error, Error::Damaged | Error::Stopped | Error::NoFileSystem);
                assert!(excuse, "{error:?}: {}", runner.machine.disk.describe());
                runner.tally.gave_up += 1;
                return runner.tally;
            }
        }
    }
    if plan.faults.any() {
        return runner.tally;
    }
    runner.machine.save();
    compare(&mut runner.machine, &runner.model).expect("at the end");
    runner.machine.close();
    runner.machine.drive.settle();
    inspect(&runner.machine.drive).expect("at the end");
    runner.machine.reopen(0);
    compare(&mut runner.machine, &runner.model).expect("after closing");
    runner.tally
}

impl Faults {
    pub fn any(&self) -> bool {
        self.read_fails
            + self.write_fails
            + self.flush_fails
            + self.read_flips
            + self.write_flips
            + self.lost_writes
            + self.astray
            > 0
    }
}

impl<const F: usize> Runner<F> {
    fn remember(&mut self) {
        let mut model = self.model.clone();
        let asked = &self.machine.disk.asked;
        if matches!(asked.what, Ask::Written | Ask::Made) {
            // A snapshot is part of the save that is being made.
            model.snapshots.push((asked.number, model.nodes.clone()));
        }
        self.saves.insert(self.machine.disk.changes(), model);
        let safe = self.machine.disk.safe_changes();
        self.saves = self.saves.split_off(&safe);
    }

    /// The model deletes as much of a folder as the real one has deleted so far.
    fn follow_removal(&mut self, who: Who) {
        let Some(id) = self.removing.take() else { return };
        let gone = self.model.nodes.len() as u64 - self.machine.disk.usage().entries;
        for _ in 0..gone {
            self.model.remove_deepest(who, id).expect("it is gone");
        }
    }

    /// A turn of the machine. What is saved in it is remembered, to compare it later.
    fn turn(&mut self) {
        let (saving, before) = (self.machine.disk.is_saving(), self.machine.disk.changes());
        let number = self.machine.drive.writes;
        let (mut cuts, mut at) = (Vec::new(), self.cut_at);
        let every = self.plan.cut_every;
        self.machine.turn_with(&mut |drive: &Drive, disk: &Disk<F>| {
            if every > 0 && drive.writes >= at {
                at = drive.writes + every;
                cuts.push((drive.clone(), disk.safe_changes()));
            }
        });
        self.cut_at = at;
        self.promised = self.machine.disk.safe_changes();
        self.tally.writes += self.machine.drive.writes - number;
        if self.quiet {
            return;
        }
        let changed = self.machine.disk.changes() != before;
        if changed && let Some(model) = self.going_back.take() {
            self.model = model;
        }
        let began = !saving && self.machine.disk.is_saving();
        self.tally.saves += began as u64;
        if began || changed {
            self.remember();
        }
        for (drive, safe) in cuts {
            self.try_cut(drive, safe);
        }
    }

    fn call<T>(
        &mut self,
        mut what: impl FnMut(&mut Disk<F>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        for _ in 0..super::PATIENCE {
            match what(&mut self.machine.disk) {
                Err(Error::Later) => {
                    if let Some(id) = self.removing {
                        self.follow_removal(ADMIN);
                        self.removing = Some(id);
                    }
                    self.turn();
                }
                answer => return answer,
            }
        }
        panic!("the answer is always Later: {}", self.machine.disk.describe());
    }

    /// Looks at what a power cut would leave, without disturbing the work.
    fn try_cut(&mut self, mut drive: Drive, safe: u64) {
        self.tally.cuts += 1;
        drive.random = Random::new(self.random.number());
        drive.crash();
        (drive.pace, drive.faults) = (0, Faults::NONE);
        let mut other = self.other.take().unwrap_or_else(|| Machine::new(Drive::new(1, 0)));
        other.drive = drive;
        self.check_after_cut(&mut other, safe);
        self.other = Some(other);
    }

    /// Opens a drive after a power cut, and compares it with what was promised.
    fn check_after_cut(&self, machine: &mut Machine<F>, safe: u64) -> Model {
        if let Err(why) = inspect(&machine.drive) {
            panic!("after a power cut: {why} (seed {})", self.plan.seed);
        }
        machine.reopen(0);
        assert_eq!(machine.disk.state(), State::Ready, "it does not open after a power cut");
        // Clearing away may have begun, but that does not count as a change.
        let changes = machine.disk.changes();
        assert!(changes >= safe, "a save was lost: {changes} is older than {safe}");
        let Some(model) = self.saves.get(&changes) else {
            panic!("after a power cut it is as at {changes}, which was never saved");
        };
        let model = model.clone();
        compare(machine, &model).expect("after a power cut");
        model
    }

    fn crash(&mut self) -> Result<(), Error> {
        self.tally.crashes += 1;
        self.tally.mended += self.machine.disk.mended as u64;
        if self.random.below(3) == 0 {
            // Only the program stops. What was not flushed is still there, but not safe.
            self.machine.drive.restart();
        } else {
            self.machine.drive.crash();
        }
        if self.plan.faults.any() {
            self.machine.reopen(0);
            if self.machine.disk.state() != State::Ready {
                return Err(self.machine.disk.trouble().unwrap_or(Error::Damaged));
            }
            let changes = self.machine.disk.changes();
            let model = self.saves.get(&changes).expect("a state that was never saved").clone();
            compare(&mut self.machine, &model)?;
            self.model = model;
        } else {
            let mut machine = Machine::new(Drive::new(1, 0));
            std::mem::swap(&mut machine, &mut self.machine);
            self.model = self.check_after_cut(&mut machine, self.promised);
            self.machine = machine;
        }
        self.model.now = self.machine.disk.now;
        self.saves.clear();
        self.remember();
        Ok(())
    }

    // ---- One operation ----

    fn who(&mut self) -> Who {
        match self.random.below(10) {
            0..=1 => Who { user: 1, group: 1 },
            2 => Who { user: 2, group: 1 },
            _ => ADMIN,
        }
    }

    fn name(&mut self) -> &'static [u8] {
        NAMES[self.random.below(NAMES.len() as u64) as usize].as_bytes()
    }

    /// Any id that is or was there. Mostly one that is.
    fn any(&mut self) -> u64 {
        if self.random.happens(100) {
            return 16 + self.random.below(200);
        }
        let at = self.random.below(self.model.nodes.len() as u64) as usize;
        *self.model.nodes.keys().nth(at).unwrap()
    }

    fn any_of(&mut self, kind: u32) -> u64 {
        if self.plan.chain > 0 && kind == FOLDER && self.random.below(2) == 0 {
            return self.model.deepest_folder();
        }
        for _ in 0..20 {
            let id = self.any();
            if self.model.nodes.get(&id).is_some_and(|node| node.kind == kind) {
                return id;
            }
        }
        self.any()
    }

    fn step(&mut self) -> Result<(), Error> {
        self.tally.ops += 1;
        if self.random.happens(self.plan.crashes) {
            return self.crash();
        }
        if self.random.below(4) == 0 {
            self.turn();
        }
        if self.random.below(8) == 0 {
            self.machine.disk.now += 1;
            self.model.now = self.machine.disk.now;
        }
        let who = self.who();
        // With enough files, more is deleted than added.
        let crowd = self.model.nodes.len() > self.plan.files;
        let what = if crowd { 40 + self.random.below(40) } else { self.random.below(100) };
        let id = self.any();
        let its = Id::now(id);
        if self.plan.heavy && !crowd && self.random.below(2) == 0 {
            return self.write(who);
        }
        let result = match what {
            0..=15 => {
                let (folder, name) = (self.any_of(FOLDER), self.name());
                let kind = if self.random.below(3) == 0 { FOLDER } else { FILE };
                let expected = self.model.may_create(who, folder, name);
                let new = self.call(|disk| disk.create(who, Id::now(folder), name, kind));
                let same = self.agree(new.map(|_| ()), expected, "create")?;
                if let (true, Ok(new)) = (same, new) {
                    self.model.create(who, folder, name, kind, new.number);
                }
                return Ok(());
            }
            16..=39 => return self.write(who),
            40..=44 => {
                let id = self.any_of(FILE);
                let old = self.model.nodes.get(&id).map_or(0, |node| node.data.len() as u64);
                let longer = self.random.below(4) == 0;
                let size = if longer {
                    old + self.random.below(self.plan.largest)
                } else {
                    self.random.below(old + 2) * self.random.below(2)
                };
                let result = if longer {
                    self.call(|disk| disk.grow_to(who, Id::now(id), size))
                } else {
                    self.call(|disk| disk.cut_to(who, Id::now(id), size))
                };
                let mut next = self.model.clone();
                (
                    result,
                    next.set_size(who, id, size as usize, longer),
                    next,
                    if longer { "grow" } else { "cut" },
                )
            }
            45..=52 => {
                let result = self.call(|disk| disk.remove(who, its));
                let mut next = self.model.clone();
                (result, next.remove(who, id), next, "remove")
            }
            53..=54 => {
                self.removing = Some(id);
                let mut whole = self.model.clone();
                let expected = whole.remove_tree(who, id);
                let result = self.call(|disk| disk.remove_tree(who, its));
                self.follow_removal(who);
                if let Err(error @ (Error::Damaged | Error::Stopped)) = result {
                    return Err(error);
                }
                if result == Err(Error::DiskFull) && !self.model.snapshots.is_empty() {
                    self.tally.full += 1;
                    return Ok(());
                }
                // Some of it can be gone although the rest has to stay.
                assert_eq!(result, expected, "remove a tree");
                assert_eq!(self.model.nodes, whole.nodes);
                return Ok(());
            }
            55..=64 => {
                let (folder, name) = (self.any_of(FOLDER), self.name());
                let replace = self.random.below(2) == 0;
                let to = Id::now(folder);
                let result = self.call(|disk| disk.move_to(who, its, to, name, replace));
                let mut next = self.model.clone();
                (result, next.move_to(who, id, folder, name, replace), next, "move")
            }
            65..=72 => {
                let result = self.call(|disk| disk.recycle(who, its));
                let mut next = self.model.clone();
                (result, next.recycle(who, id), next, "recycle")
            }
            73..=76 => {
                let mut binned = id;
                for user in 0..3 {
                    if let Some(&id) = self.model.children(Id::BINS + user).first() {
                        binned = id;
                    }
                }
                let mut next = self.model.clone();
                if self.random.below(2) == 0 {
                    let result = self.call(|disk| disk.restore(who, Id::now(binned)));
                    (result, next.restore(who, binned), next, "restore")
                } else {
                    let (folder, name) = (self.any_of(FOLDER), self.name());
                    let to = Id::now(folder);
                    let result = self.call(|disk| disk.restore_to(who, Id::now(binned), to, name));
                    (result, next.restore_to(who, binned, folder, name), next, "restore to")
                }
            }
            77..=79 => return self.snapshots(),
            80..=83 => {
                let mode = [0o755, 0o700, 0o644, 0o777 | STICKY, 0o500, 0o070, 0o7777]
                    [self.random.below(7) as usize];
                let result = self.call(|disk| disk.set_mode(who, its, mode));
                let mut next = self.model.clone();
                (result, next.set_mode(who, id, mode), next, "set mode")
            }
            84..=85 => {
                let owner = self.who();
                let result = self.call(|disk| disk.set_owner(who, its, owner));
                let mut next = self.model.clone();
                (result, next.set_owner(who, id, owner), next, "set owner")
            }
            86..=87 => {
                let result = self.call(|disk| disk.touch(who, its));
                let mut next = self.model.clone();
                (result, next.touch(who, id), next, "touch")
            }
            88..=92 => return self.copy(who, id),
            93..=94 => {
                let result = self.call(|disk| disk.save());
                assert!(
                    result.is_err()
                        || self.machine.disk.safe_changes() == self.machine.disk.changes()
                );
                return result;
            }
            _ => return compare_some(self, id),
        };
        let (result, expected, next, name) = result;
        if self.agree(result, expected, name)? {
            self.model = next;
        }
        Ok(())
    }

    /// True if it worked. A full drive may refuse what the model allows.
    fn agree(
        &mut self,
        result: Result<(), Error>,
        expected: Result<(), Error>,
        what: &str,
    ) -> Result<bool, Error> {
        match result {
            Err(error @ (Error::Damaged | Error::Stopped)) => return Err(error),
            Err(Error::DiskFull) if expected.is_ok() || what == "copy" => {
                // Cleaning up always works, unless snapshots keep everything.
                let cleans = matches!(what, "remove" | "recycle" | "cut");
                assert!(!cleans || !self.model.snapshots.is_empty(), "{what} on a full drive");
                let usage = self.machine.disk.usage();
                let needed = self.plan.largest / 4096 + 600;
                assert!(usage.free < needed, "{what}: full with {usage:?}");
                self.tally.full += 1;
                return Ok(false);
            }
            _ => {}
        }
        assert_eq!(result, expected, "{what} (operation {})", self.tally.ops);
        self.tally.refused += result.is_err() as u64;
        Ok(result.is_ok())
    }

    fn write(&mut self, who: Who) -> Result<(), Error> {
        let id = self.any_of(FILE);
        let size = self.model.nodes.get(&id).map_or(0, |node| node.data.len() as u64);
        let offset = match self.random.below(4) {
            0 => 0,
            1 => size,
            2 => self.random.below(size + 1) / 4096 * 4096,
            _ => self.random.below(size + 2),
        };
        // Small ones mostly, as in real life.
        let small = if self.plan.heavy { self.plan.largest } else { 100 };
        let most = [small, 1000, 5000, self.plan.largest][self.random.below(4) as usize];
        let count = self.random.below(most.min(self.plan.largest) + 1) as usize;
        let mut data = vec![0; count];
        let first = self.random.number();
        for (i, byte) in data.iter_mut().enumerate() {
            *byte = (first >> (i % 8 * 8)) as u8 ^ (i / 8) as u8;
        }
        let result = self.call(|disk| disk.write(who, Id::now(id), offset, &data));
        let mut next = self.model.clone();
        let expected = next.write(who, id, offset as usize, &data);
        if self.agree(result, expected, "write")? {
            self.model = next;
        }
        Ok(())
    }

    fn copy(&mut self, who: Who, id: u64) -> Result<(), Error> {
        let (to, name) = (self.any_of(FOLDER), self.name());
        let mut from = self.model.clone();
        let mut when = 0;
        if !self.model.snapshots.is_empty() && self.random.below(2) == 0 {
            let at = self.random.below(self.model.snapshots.len() as u64) as usize;
            let (number, nodes) = &self.model.snapshots[at];
            (when, from.nodes) = (*number, nodes.clone());
        }
        let expected = self.model.may_copy(&from, when != 0, who, id, to, name);
        let source = Id { number: id, when };
        let result = self.call(|disk| disk.copy_tree(who, source, Id::now(to), name));
        if !self.agree(result.map(|_| ()), expected, "copy")? {
            return Ok(());
        }
        let new = result.unwrap().number;
        let mut model = self.model.clone();
        // A save may begin while looking for the ids.
        self.quiet = true;
        model.copy(&from, who, (id, new), (to, name), &mut |folder, name| {
            self.call(|disk| disk.find(ADMIN, Id::now(folder), name)).unwrap_or(Id::NONE).number
        });
        model.note_copy(to);
        (self.model, self.quiet) = (model, false);
        self.remember();
        if self.model.nodes.values().any(|node| node.name.is_empty() && node.parent != 1) {
            return Err(Error::Damaged);
        }
        Ok(())
    }

    fn snapshots(&mut self) -> Result<(), Error> {
        if !self.plan.snapshots {
            return Ok(());
        }
        let count = self.model.snapshots.len() as u64;
        match self.random.below(10) {
            0..=4 if count < 5 => {
                let number = self.call(|disk| disk.snapshot(ADMIN, b"before the holidays"))?;
                self.model.snapshots.push((number, self.model.nodes.clone()));
            }
            0..=8 if count > 0 => {
                let at = self.random.below(count) as usize;
                let number = self.model.snapshots[at].0;
                match self.call(|disk| disk.delete_snapshot(ADMIN, number)) {
                    Ok(()) => drop(self.model.snapshots.remove(at)),
                    Err(error) => return Err(error),
                }
            }
            9 if count > 0 => {
                let at = self.random.below(count) as usize;
                let (number, nodes) = self.model.snapshots[at].clone();
                let mut after = self.model.clone();
                after.nodes = nodes;
                after.snapshots.truncate(at + 1);
                self.going_back = Some(after);
                self.call(|disk| disk.go_back(ADMIN, number))?;
                assert!(self.going_back.is_none());
            }
            _ => {}
        }
        Ok(())
    }
}

/// Looks at one thing in different ways.
fn compare_some<const F: usize>(runner: &mut Runner<F>, id: u64) -> Result<(), Error> {
    let there = runner.call(|disk| disk.is_there(Id::now(id)))?;
    assert_eq!(there, runner.model.is_live(id));
    if !there {
        return Ok(());
    }
    let mut out = [0; crate::paths::PATH_MAX];
    let its = Id::now(id);
    let len = runner.call(|disk| disk.path(its, crate::paths::Style::Windows, &mut out))?;
    let found = runner.call(|disk| disk.find(ADMIN, Id::TOP, &out[..len]))?;
    assert_eq!(found, its, "{}", String::from_utf8_lossy(&out[..len]));
    Ok(())
}
