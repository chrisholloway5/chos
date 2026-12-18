//! Reads a whole drive from the outside, and checks that everything on it fits together. It
//! shares the layout of a block with the file system, but nothing that decides.
//!
//! The main question is who uses each block. The answer, counted from the trees, must be
//! exactly what the space map and the books say.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use super::drive::Drive;
use crate::block::Block;
use crate::files::{Body, FILE, FOLDER, Id, REMOVE, Record, TRIM};
use crate::hash;
use crate::head::{
    BOOKS, FAN, FILES, Fields, HEADS, Head, LEFT, MAGIC, MapEntry, REGION, SUM_AT, Shape,
};
use crate::names::same_name;
use crate::node::{INLINE, Pointer, kind};

/// What was found on a drive that is sound.
pub struct Summary {
    pub head: Head,
    pub snapshots: Vec<u64>,
    pub nodes: u64,
    pub contents: u64,
}

type Check<T> = Result<T, String>;

struct Snap {
    number: u64,
    root: Pointer,
    dead_from: u64,
    going: bool,
}

struct Inspector<'a> {
    drive: &'a Drive,
    shape: Shape,
    /// For each block that is used: how many times. Nodes count once.
    users: HashMap<u64, u64>,
    /// Addresses of nodes that were seen, so that shared parts are read only once.
    seen: HashSet<u64>,
    nodes: u64,
}

macro_rules! ensure {
    ($good:expr, $($why:tt)*) => {
        if !$good {
            return Err(format!($($why)*));
        }
    };
}

/// The last save that was finished, as far as the drive shows.
pub fn newest_head(drive: &Drive) -> Check<Head> {
    let mut best = Head::empty();
    for place in 0..HEADS {
        for block in [place, drive.blocks - 1 - place] {
            let Some(data) = drive.now.get(&block) else { continue };
            let mut data = Block { words: data.words };
            let mut sum = [0; 4];
            sum.copy_from_slice(&data.words[SUM_AT..]);
            data.words[SUM_AT..].fill(0);
            if data.words[0] != MAGIC[0] || data.words[1] != MAGIC[1] || hash::sum(&data) != sum {
                continue;
            }
            let mut head = Head::empty();
            head.pass(&mut Fields::reading(&data, 4));
            if head.commit > best.commit {
                best = head;
            }
        }
    }
    ensure!(best.commit > 0, "there is no good head");
    Ok(best)
}

/// Checks everything that a save has promised. Both copies of everything have to be good.
pub fn inspect(drive: &Drive) -> Check<Summary> {
    let head = newest_head(drive)?;
    let shape = Shape::new(head.blocks);
    let mut this =
        Inspector { drive, shape, users: HashMap::new(), seen: HashSet::new(), nodes: 0 };

    // The books: snapshots, shared blocks, and dead ones.
    let mut snaps = Vec::new();
    let mut shares = BTreeMap::new();
    let mut dead = Vec::new();
    this.walk(&head.roots[BOOKS], 0, &mut |block, slot| {
        let item = block.item(slot);
        let at = item.value;
        match item.kind {
            kind::SNAP => snaps.push(Snap {
                number: item.at,
                root: Pointer::load(block, at),
                dead_from: block.long(at + 18),
                going: block.words[at + 20] != 0,
            }),
            kind::SHARE => {
                shares.insert(item.at, (block.long(at), block.long(at + 2)));
            }
            kind::DEAD => {
                let (a, b, birth) = (block.long(at), block.long(at + 2), block.long(at + 4));
                dead.push((item.id, item.at, a, b, birth, block.words[at + 6]));
            }
            other => return Err(format!("an item of kind {other} in the books")),
        }
        Ok(())
    })?;
    let was_left = |number: u64| number > head.left_after && number <= head.left_until;
    let newest = snaps.iter().filter(|snap| !was_left(snap.number)).map(|snap| snap.number).max();
    ensure!(
        newest.unwrap_or(0) == head.newest,
        "the newest snapshot is {newest:?}, not {}",
        head.newest
    );

    // The files as they are now.
    let mut tree = Tree::default();
    this.walk(&head.roots[FILES], 0, &mut |block, slot| tree.take(block, slot))?;
    tree.check(&head)?;
    for body in &tree.bodies {
        ensure!(body.1.birth <= head.commit, "contents from the future");
        this.use_run(&body.1);
    }
    let contents = tree.bodies.iter().map(|body| body.1.count as u64).sum();

    // What only snapshots still have.
    for (snapshot, serial, a, b, birth, count) in dead {
        let Some(snap) = snaps.iter().find(|snap| snap.number == snapshot) else {
            return Err(format!("dead blocks of snapshot {snapshot}, which is not there"));
        };
        if serial < snap.dead_from || was_left(snapshot) {
            continue;
        }
        ensure!(birth <= snapshot, "block {a} died in snapshot {snapshot} before it was born");
        for i in 0..count as u64 {
            *this.users.entry(a + i).or_default() += 1;
            if b != 0 {
                *this.users.entry(b + i).or_default() += 1;
            }
        }
    }

    // What is left of a tree that we went back from.
    let mut before = 0;
    for snap in &snaps {
        if was_left(snap.number) {
            this.use_left(&snap.root, before.max(head.left_after))?;
        }
        before = snap.number;
    }
    this.use_left(&head.roots[LEFT], head.left_birth)?;

    // All of these blocks must be in use, and whole.
    for snap in &snaps {
        if !snap.going && !was_left(snap.number) {
            let mut old = Tree::default();
            let mut reader =
                Inspector { drive, users: HashMap::new(), seen: HashSet::new(), ..this };
            reader.walk(&snap.root, 0, &mut |block, slot| old.take(block, slot))?;
            for (id, body) in &old.bodies {
                reader.use_run(body);
                ensure!(body.birth <= snap.number, "file {id} in a snapshot has newer contents");
            }
            for addr in reader.users.keys() {
                ensure!(
                    this.users.contains_key(addr),
                    "block {addr} of snapshot {} is not in use",
                    snap.number
                );
            }
            this.check_contents(&old)?;
        }
    }
    this.check_contents(&tree)?;

    // More than one user has to be in the books, and nothing else.
    let mut extra = HashMap::new();
    for (&addr, &(blocks, users)) in &shares {
        ensure!(users > 0 && blocks > 0, "an empty share");
        for block in addr..addr + blocks {
            ensure!(extra.insert(block, users).is_none(), "block {block} is shared twice");
        }
    }
    for (addr, users) in &this.users {
        let known = extra.remove(addr).unwrap_or(0) + 1;
        ensure!(known == *users, "block {addr} has {users} users, not {known}");
    }
    ensure!(extra.is_empty(), "{} shared blocks have no users", extra.len());

    this.check_map(&head)?;
    let snapshots =
        snaps.iter().filter(|s| !s.going && !was_left(s.number)).map(|s| s.number).collect();
    Ok(Summary { head, snapshots, nodes: this.nodes, contents })
}

impl Inspector<'_> {
    fn read(&self, addr: u64, check: &hash::Sum, what: &str) -> Check<Rc<Block>> {
        let Some(data) = self.drive.now.get(&addr) else {
            return Err(format!("{what} at {addr} was never written"));
        };
        ensure!(hash::sum(data) == *check, "{what} at {addr} is damaged");
        Ok(data.clone())
    }

    /// Reads a tree, and calls `each` for every item. Skips what is not younger than
    /// `after`.
    fn walk(
        &mut self,
        pointer: &Pointer,
        after: u64,
        each: &mut impl FnMut(&Block, usize) -> Check<()>,
    ) -> Check<()> {
        if pointer.addr[0] == 0 || pointer.birth <= after {
            return Ok(());
        }
        ensure!(pointer.addr[0] != pointer.addr[1], "both copies of a node in one place");
        let node = self.read(pointer.addr[0], &pointer.check, "a node")?;
        self.read(pointer.addr[1], &pointer.check, "the second copy of a node")?;
        ensure!(
            node.is_node(pointer.level, self.shape.blocks),
            "the node at {} makes no sense",
            pointer.addr[0]
        );
        ensure!(self.seen.insert(pointer.addr[0]), "a node with two parents");
        self.nodes += 1;
        for addr in pointer.addr {
            *self.users.entry(addr).or_default() += 1;
        }
        for slot in 0..node.count() {
            if pointer.level == 0 {
                each(&node, slot)?;
            } else {
                let item = node.item(slot);
                let below = Pointer::load(&node, item.value);
                ensure!(below.birth <= pointer.birth, "a node is younger than the one above it");
                if below.birth > after {
                    let child = self.read(below.addr[0], &below.check, "a node")?;
                    ensure!(child.count() > 0, "an empty node");
                    // All keys below a pointer are from its own key up to the next one.
                    if slot > 0 {
                        let key = node.item_key(&item);
                        let first = child.find(&key);
                        ensure!(first == 0, "a node holds lower keys than it should");
                    }
                    if slot + 1 < node.count() {
                        let next = node.item(slot + 1);
                        let end = child.find(&node.item_key(&next));
                        ensure!(end == child.count(), "a node holds higher keys than it should");
                    }
                }
                self.walk(&below, after, each)?;
            }
        }
        Ok(())
    }

    fn use_run(&mut self, body: &Body) {
        for i in 0..body.count as u64 {
            *self.users.entry(body.addr + i).or_default() += 1;
        }
    }

    /// A tree that is being cleared away still uses what no snapshot has.
    fn use_left(&mut self, root: &Pointer, after: u64) -> Check<()> {
        let mut bodies = Vec::new();
        self.walk(root, after, &mut |block, slot| {
            let item = block.item(slot);
            if item.kind == kind::BODY && block.words[item.value] & 0xff != 0 {
                bodies.push(Body::load(block, item.value));
            }
            Ok(())
        })?;
        for body in &bodies {
            if body.birth > after {
                self.use_run(body);
            }
        }
        Ok(())
    }

    fn check_contents(&self, tree: &Tree) -> Check<()> {
        for (index, (id, body)) in tree.bodies.iter().enumerate() {
            for (i, check) in tree.checks[index].iter().enumerate() {
                self.read(body.addr + i as u64, check, &format!("a block of file {id}"))?;
            }
        }
        Ok(())
    }

    fn check_map(&self, head: &Head) -> Check<()> {
        let mut free = 0;
        let mut entries = vec![head.map];
        let mut level = self.shape.top;
        // From the top down, with both copies of each part.
        while level > 0 {
            let mut next = Vec::new();
            for (number, entry) in entries.iter().enumerate() {
                let blocks = self.map_block(level, number as u64, entry)?;
                for i in 0..FAN {
                    let child = number as u64 * FAN + i;
                    if child < self.shape.parts[level as usize - 1] {
                        next.push(match &blocks {
                            Some(block) => MapEntry::load(block, i as usize),
                            None => MapEntry { check: [0; 4], birth: 0, free: 0, place: 0 },
                        });
                    }
                }
            }
            entries = next;
            level -= 1;
        }
        let mut in_use = 0;
        for (number, entry) in entries.iter().enumerate() {
            let region = number as u64;
            let first = region * REGION;
            let block = self.map_block(0, region, entry)?;
            let end = (first + REGION).min(self.shape.blocks);
            let mut here = 0;
            for addr in first..end {
                let marked = match &block {
                    Some(block) => {
                        let word = block.words[(addr % REGION / 32) as usize];
                        word >> (addr % 32) & 1 != 0
                    }
                    None => self.shape.is_fixed(addr),
                };
                let users = self.users.get(&addr).copied().unwrap_or(0);
                let fixed = self.shape.is_fixed(addr);
                ensure!(!(fixed && users > 0), "block {addr} is not for files");
                ensure!(
                    marked == (fixed || users > 0),
                    "block {addr}: marked {marked}, {users} users"
                );
                here += !marked as u64;
                in_use += (users > 0) as u64;
            }
            if let Some(block) = &block {
                for addr in end..first + REGION {
                    let word = block.words[(addr % REGION / 32) as usize];
                    ensure!(word >> (addr % 32) & 1 != 0, "block {addr} is outside the drive");
                }
                ensure!(
                    here == entry.free as u64,
                    "part {region}: {here} free, not {}",
                    entry.free
                );
            }
            free += here;
        }
        ensure!(in_use == self.users.len() as u64, "blocks outside the drive are in use");
        ensure!(free == head.free, "{free} blocks are free, not {}", head.free);
        Ok(())
    }

    fn map_block(&self, level: u32, number: u64, entry: &MapEntry) -> Check<Option<Rc<Block>>> {
        if entry.birth == 0 {
            return Ok(None);
        }
        let addr = self.shape.map(level, number, entry.place);
        self.read(addr[1], &entry.check, "the second copy of the space map")?;
        Ok(Some(self.read(addr[0], &entry.check, "the space map")?))
    }
}

/// What is in a tree of files.
#[derive(Default)]
struct Tree {
    records: HashMap<u64, (Record, Vec<u8>)>,
    /// Folder, name, place, id, kind.
    entries: Vec<(u64, Vec<u8>, u64, u64, u32)>,
    bodies: Vec<(u64, Body)>,
    checks: Vec<Vec<hash::Sum>>,
    /// File, first block, blocks, and bytes if it is in the tree.
    parts: Vec<(u64, u64, u64, usize)>,
}

impl Tree {
    fn take(&mut self, block: &Block, slot: usize) -> Check<()> {
        let item = block.item(slot);
        let at = item.value;
        match item.kind {
            kind::RECORD => {
                let record = Record::load(block, at);
                let from = 4 * (at + crate::files::RECORD_WORDS);
                let name = block.bytes()[from..from + record.name_len as usize].to_vec();
                self.records.insert(item.id, (record, name));
            }
            kind::ENTRY => {
                let name = block.item_name(&item).to_vec();
                let (id, its) = (block.long(at), block.words[at + 2]);
                self.entries.push((item.id, name, item.at, id, its));
            }
            kind::BODY if block.words[at] & 0xff == 0 => {
                let bytes = (block.words[at] >> 8) as usize;
                self.parts.push((item.id, item.at, 1, bytes));
            }
            kind::BODY => {
                let body = Body::load(block, at);
                let mut checks = Vec::new();
                for i in 0..body.count as usize {
                    let mut sum = [0; 4];
                    let from = at + Body::WORDS + 4 * i;
                    sum.copy_from_slice(&block.words[from..from + 4]);
                    checks.push(sum);
                }
                self.parts.push((item.id, item.at, body.count as u64, 0));
                self.bodies.push((item.id, body));
                self.checks.push(checks);
            }
            other => return Err(format!("an item of kind {other} among the files")),
        }
        Ok(())
    }

    fn check(&self, head: &Head) -> Check<()> {
        let mut named = HashSet::new();
        let mut trims = HashSet::new();
        for (folder, name, place, id, its) in &self.entries {
            let Some((record, own)) = self.records.get(id) else {
                return Err(format!("{:?} has no record", String::from_utf8_lossy(name)));
            };
            if *folder == Id::DOOMED && *its == TRIM {
                trims.insert(*id);
                continue;
            }
            ensure!(named.insert(*id), "file {id} is in two places");
            ensure!(record.parent == *folder, "file {id} does not know its folder");
            ensure!(record.place == *place, "file {id} does not know its place");
            ensure!(own == name, "file {id} has two names");
            let expected = if *folder == Id::DOOMED { REMOVE } else { record.kind };
            ensure!(*its == expected, "file {id} is of two kinds");
            if *folder < Id::BINS && *folder != Id::DOOMED {
                let above = self.records.get(folder).map(|(above, _)| above.kind);
                ensure!(above == Some(FOLDER), "file {id} is in something that is no folder");
            }
        }
        let mut wanted = 0;
        // Deleted, or a copy that is not complete yet.
        let mut unwanted = HashSet::new();
        for (id, (record, name)) in &self.records {
            ensure!(*id < head.next_id, "file {id} has an id from the future");
            if *id == Id::TOP.number {
                wanted += 1;
                continue;
            }
            ensure!(named.contains(id), "file {id} ({name:?}) is in no folder");
            // The way up, and how deep it is below each folder on it.
            let (mut at, mut deep, mut hidden) = (record, 1, false);
            loop {
                if at.parent >= Id::BINS {
                    break;
                }
                if at.parent == Id::DOOMED {
                    hidden = true;
                    break;
                }
                let Some((above, _)) = self.records.get(&at.parent) else {
                    return Err(format!("file {id} hangs in the air"));
                };
                ensure!(above.below >= deep, "a folder does not know how deep it is");
                ensure!(deep <= 64, "file {id} goes round in circles");
                if at.parent == Id::TOP.number {
                    break;
                }
                (at, deep) = (above, deep + 1);
            }
            wanted += !hidden as u64;
            if hidden {
                unwanted.insert(*id);
            }
        }
        ensure!(wanted == head.entries, "there are {wanted} files, not {}", head.entries);

        let mut last = (0, 0);
        for &(id, first, count, bytes) in &self.parts {
            let Some((record, _)) = self.records.get(&id) else {
                return Err(format!("contents of file {id}, which is not there"));
            };
            ensure!(record.kind == FILE, "folder {id} has contents");
            ensure!(id != last.0 || first >= last.1, "contents of file {id} overlap");
            last = (id, first + count);
            let pages = record.size.div_ceil(4096);
            let trimmed = trims.contains(&id) || unwanted.contains(&id);
            ensure!(
                trimmed || first + count <= pages,
                "file {id} has contents after its end: {first} {count} of {pages}"
            );
            if bytes > 0 && first + 1 == pages && !unwanted.contains(&id) {
                let end = (record.size - first * 4096) as usize;
                ensure!(bytes <= INLINE && bytes <= end, "file {id} has the wrong end");
            }
            ensure!(trimmed || record.trail == 0, "file {id} has forgotten to trim");
        }
        for (a, b) in self.entries.iter().zip(self.entries.iter().skip(1)) {
            let twice = a.0 == b.0 && a.0 < Id::BINS && a.0 != Id::DOOMED && same_name(&a.1, &b.1);
            ensure!(!twice, "a name is there twice");
        }
        Ok(())
    }
}
