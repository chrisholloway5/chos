//! The file system beside the file tree that the desktop has in memory: whatever happens,
//! both must give the same answers. So Files, the Terminal and the editor can move over.

use chos_shell::files as old;

use crate::error::Error;
use crate::files::{Id, Who};
use crate::names::Name;
use crate::paths::Style;
use crate::sim::{Machine, Random};

struct Pair {
    disk: Machine<512>,
    tree: Box<old::Files>,
    /// The same thing in both. Some of them are deleted.
    ids: Vec<(Id, old::Id)>,
    random: Random,
    /// The last call and its answer, for messages.
    last: String,
}

/// The tree in memory is small. When it is full, the comparison ends.
fn is_full(error: old::Error) -> bool {
    matches!(error, old::Error::TooManyFiles | old::Error::DiskFull | old::Error::PathTooLong)
}

const NAMES: [&[u8]; 24] = [
    b"a",
    b"A",
    b"b",
    b"notes.txt",
    b"Notes.TXT",
    b"home",
    b"Users",
    b"users",
    b"tmp",
    b"c d",
    b"anna",
    b"Desktop",
    b"x.1",
    b"x.2",
    b"Z",
    b"_",
    b"",
    b".",
    b"..",
    b"a/b",
    b"end.",
    b"end ",
    b"q?",
    b"0",
];

impl Pair {
    fn new(seed: u64) -> Self {
        let disk = Machine::formatted(4096, seed);
        let mut tree = crate::sim::zeroed::<old::Files>();
        tree.start(1000);
        let mut pair = Pair {
            disk,
            tree,
            ids: vec![(Id::TOP, old::Id::TOP), (Id::NONE, old::Id::NONE)],
            random: Random::new(seed),
            last: String::new(),
        };
        let anna = Who { user: 1, group: 1 };
        pair.disk.disk.now = 1000;
        let home = pair.disk.call(|disk| disk.add_home(anna, b"anna")).unwrap();
        let other = pair.tree.add_home(old::Who { user: 1, group: 1 }, b"anna").unwrap();
        pair.ids.push((home, other));
        pair.learn();
        pair
    }

    /// Goes through both trees, checks that they look the same, and remembers all ids.
    fn learn(&mut self) {
        let admin = (Who { user: 0, group: 0 }, old::Who { user: 0, group: 0 });
        let (mut id, mut other) = (Id::TOP, old::Id::TOP);
        loop {
            self.same(id, other);
            id = self.disk.call(|disk| disk.walk(admin.0, Id::TOP, id, true)).unwrap();
            other = self.tree.walk(admin.1, old::Id::TOP, other, true).unwrap();
            assert_eq!(id.exists(), other.exists(), "one tree has more");
            if !id.exists() {
                break;
            }
        }
        for user in 0..3 {
            let who = (Who { user, group: user }, old::Who { user, group: user });
            let mut id = self.disk.call(|disk| disk.first_in_bin(who.0)).unwrap();
            let mut other = self.tree.first_in_bin(who.1);
            // For the admin, the order is another one: one person after the other.
            while user != 0 && (id.exists() || other.exists()) {
                self.same(id, other);
                id = self.disk.call(|disk| disk.next_in_bin(who.0, id)).unwrap();
                other = self.tree.next_in_bin(who.1, other);
            }
        }
        self.disk.disk.usage();
    }

    fn same(&mut self, id: Id, other: old::Id) {
        let mut name = Name::new(b"");
        self.disk.call(|disk| disk.name(id, &mut name)).unwrap();
        assert_eq!(name.bytes(), self.tree.name(other));
        self.disk.call(|disk| disk.windows_name(id, &mut name)).unwrap();
        assert_eq!(name.bytes(), self.tree.windows_name(other));
        let info = self.disk.call(|disk| disk.info(id)).unwrap();
        let its = self.tree.info(other).unwrap();
        assert_eq!(
            (info.kind, info.owner, info.group, info.mode, info.size, info.changed),
            (its.kind, its.owner, its.group, its.mode, its.size as u64, its.changed),
            "{} after {}",
            String::from_utf8_lossy(name.bytes()),
            self.last
        );
        let (mut ours, mut theirs) = ([0; 2048], [0; 2048]);
        let admin = (Who { user: 0, group: 0 }, old::Who { user: 0, group: 0 });
        let count = self.disk.call(|disk| disk.read(admin.0, id, 0, &mut ours)).map_err(text);
        let expected = self.tree.read(admin.1, other, 0, &mut theirs).map_err(old_text);
        assert_eq!(count, expected);
        assert_eq!(ours, theirs);
        if !self.ids.contains(&(id, other)) {
            assert!(!self.ids.iter().any(|pair| pair.0 == id || pair.1 == other), "mixed up");
            self.ids.push((id, other));
        }
    }

    fn any(&mut self) -> (Id, old::Id) {
        // New things more often.
        let count = self.ids.len() as u64;
        let from = if self.random.below(3) > 0 { count.saturating_sub(25) } else { 0 };
        self.ids[(from + self.random.below(count - from)) as usize]
    }

    fn path(&mut self) -> Vec<u8> {
        let starts: [&[u8]; 8] = [b"", b"/", b"C:\\", b"c:", b"d:", b"\\\\pc\\", b"./", b"..\\"];
        let mut path = starts[self.random.below(8) as usize].to_vec();
        for _ in 0..self.random.below(4) {
            path.extend(NAMES[self.random.below(24) as usize]);
            path.push(if self.random.below(2) == 0 { b'/' } else { b'\\' });
        }
        if self.random.below(4) > 0 {
            path.pop();
        }
        path
    }

    /// One random call to both. Says 0 when the tree in memory is full.
    fn step(&mut self) -> u32 {
        let now = self.disk.disk.now + self.random.below(3);
        (self.disk.disk.now, self.tree.now) = (now, now);
        let user = self.random.below(3) as u32;
        let (who, whom) = (Who { user, group: user }, old::Who { user, group: user });
        let ((id, its), (to, there)) = (self.any(), self.any());
        let name = NAMES[self.random.below(24) as usize];
        let size = self.random.below(900) as usize;
        let data = vec![self.random.number() as u8; size];
        let number = self.random.below(1500);
        let what = self.random.below(18);
        let (disk, tree) = (&mut self.disk, &mut self.tree);
        let (answer, expected) = match what {
            0..=3 => {
                let kind = 1 + (what & 1) as u32;
                let expected = tree.create(whom, there, name, kind).map(drop);
                (disk.call(|disk| disk.create(who, to, name, kind)).map(drop), expected)
            }
            4 | 5 => {
                let expected = tree.write(whom, its, number as usize, &data);
                (disk.call(|disk| disk.write(who, id, number, &data)), expected)
            }
            6 => {
                let expected = tree.cut_to(whom, its, number as usize);
                (disk.call(|disk| disk.cut_to(who, id, number)), expected)
            }
            7 | 8 => {
                let replace = number % 2 == 0;
                let expected = tree.move_to(whom, its, there, name, replace);
                (disk.call(|disk| disk.move_to(who, id, to, name, replace)), expected)
            }
            9 => {
                let mode = self.random.below(0o1100) as u32;
                let mode = if number % 3 == 0 { mode } else { mode | 0o700 };
                let expected = tree.set_mode(whom, its, mode);
                (disk.call(|disk| disk.set_mode(who, id, mode)), expected)
            }
            10 => {
                let (new, owner) = (Who { user: 1, group: 2 }, old::Who { user: 1, group: 2 });
                let expected = tree.set_owner(whom, its, owner);
                (disk.call(|disk| disk.set_owner(who, id, new)), expected)
            }
            11 => {
                let expected = tree.touch(whom, its);
                (disk.call(|disk| disk.touch(who, id)), expected)
            }
            12 => {
                let expected = tree.copy_tree(whom, its, there, name).map(drop);
                (disk.call(|disk| disk.copy_tree(who, id, to, name)).map(drop), expected)
            }
            13 => {
                let expected = tree.remove(whom, its);
                (disk.call(|disk| disk.remove(who, id)), expected)
            }
            14 => {
                let expected = tree.remove_tree(whom, its);
                (disk.call(|disk| disk.remove_tree(who, id)), expected)
            }
            15 => {
                let expected = tree.recycle(whom, its);
                (disk.call(|disk| disk.recycle(who, id)), expected)
            }
            16 => {
                let expected = tree.restore(whom, its);
                (disk.call(|disk| disk.restore(who, id)), expected)
            }
            _ => {
                let expected = tree.restore_to(whom, its, there, name);
                (disk.call(|disk| disk.restore_to(who, id, to, name)), expected)
            }
        };
        if expected.is_err_and(is_full) {
            return 0;
        }
        self.last = format!("{what} {answer:?}");
        if what == 12 && answer.is_err() {
            // The tree in memory makes a part of the copy and removes it again, which
            // changes the date of the folder. Here, nobody ever sees a part of a copy.
            let admin = (Who { user: 0, group: 0 }, old::Who { user: 0, group: 0 });
            let touched = self.disk.call(|disk| disk.touch(admin.0, to)).is_ok();
            assert_eq!(self.tree.touch(admin.1, there).is_ok(), touched);
        }
        assert_eq!(answer.map_err(text), expected.map_err(old_text), "call {what} {name:?}");
        1
    }

    /// Calls that only look.
    fn look(&mut self) {
        let user = self.random.below(3) as u32;
        let (who, whom) = (Who { user, group: user }, old::Who { user, group: user });
        let ((id, its), (to, there), path) = (self.any(), self.any(), self.path());
        let (disk, tree) = (&mut self.disk, &self.tree);
        let place = disk.call(|disk| disk.locate(who, id, &path)).map_err(text);
        let expected = tree.locate(whom, its, &path).map_err(old_text);
        match (place, expected) {
            (Ok(place), Ok(expected)) => {
                assert_eq!(place.name(&path), expected.name(&path));
                assert_eq!(place.slash, expected.slash);
                for pair in [(place.folder, expected.folder), (place.found, expected.found)] {
                    let found = self.ids.iter().any(|known| *known == pair);
                    assert!(found, "{pair:?} in {:?}", String::from_utf8_lossy(&path));
                }
            }
            (place, expected) => {
                let text = String::from_utf8_lossy(&path);
                assert_eq!(place.map(|_| ()), expected.map(|_| ()), "{text:?}");
            }
        }
        for (style, other) in
            [(Style::Linux, old::Style::Linux), (Style::Windows, old::Style::Windows)]
        {
            let mut out = [0; 600];
            let len = disk.call(|disk| disk.path(id, style, &mut out)).map_err(text);
            let mut words = chos_shell::text::Text::new();
            let expected = tree.path(its, other, &mut words).map_err(old_text);
            assert_eq!(len.as_ref().map(drop), expected.as_ref().map(drop));
            if let Ok(len) = len {
                assert_eq!(&out[..len], words.bytes());
            }
        }
        let want = self.random.below(8) as u32;
        let allowed = disk.call(|disk| disk.allowed(who, id, want)).map_err(text);
        assert_eq!(allowed, tree.allowed(whom, its, want).map_err(old_text));
        assert_eq!(disk.call(|disk| disk.is_there(id)), Ok(tree.is_there(its)));
        assert_eq!(disk.call(|disk| disk.is_folder(id)), Ok(tree.is_folder(its)));
        assert_eq!(disk.call(|disk| disk.is_inside(id, to)), Ok(tree.is_inside(its, there)));
        let first = disk.call(|disk| disk.first(who, id)).map_err(text);
        let expected = tree.first(whom, its).map_err(old_text);
        assert_eq!(first.map(Id::exists), expected.map(old::Id::exists));
    }
}

fn text(error: Error) -> String {
    format!("{error:?}")
}

fn old_text(error: old::Error) -> String {
    format!("{error:?}")
}

#[test]
fn the_same_as_the_tree_in_memory() {
    let mut calls = 0;
    for seed in 0..1500 {
        let mut pair = Pair::new(seed);
        for _ in 0..200 {
            if pair.step() == 0 {
                break;
            }
            pair.learn();
            pair.look();
            calls += 1;
        }
    }
    assert!(calls > 150_000, "only {calls} calls were compared");
}
