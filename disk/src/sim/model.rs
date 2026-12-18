//! The same file tree in the simplest way that can be right: a table in memory, with no
//! thought for speed or power cuts. The real one must always give the same answers.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::Machine;
use crate::error::Error;
use crate::files::{ADMIN, CALL_MAX, DEPTH_MAX, FILE, FOLDER, Id, PASS, READ, STICKY, WRITE, Who};
use crate::names::{Name, check_name, order, same_name};

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: u32,
    pub name: Vec<u8>,
    /// Its folder, or [`Id::BINS`] plus the user whose bin it is in.
    pub parent: u64,
    /// For things in the bin with the same name.
    pub place: u64,
    pub owner: u32,
    pub group: u32,
    pub mode: u32,
    pub data: Rc<Vec<u8>>,
    pub created: u64,
    pub changed: u64,
    pub old_parent: u64,
    pub deleted_by: u32,
    pub deleted_at: u64,
}

#[derive(Clone, Default)]
pub struct Model {
    pub now: u64,
    pub nodes: Rc<BTreeMap<u64, Node>>,
    pub snapshots: Vec<(u64, Rc<BTreeMap<u64, Node>>)>,
    places: u64,
}

type Answer<T> = Result<T, Error>;
const TOP: u64 = 1;

fn may(node: &Node, who: Who, want: u32) -> bool {
    let shift = if who.user == node.owner {
        6
    } else if who.group == node.group {
        3
    } else {
        0
    };
    who.user == ADMIN || node.mode >> shift & want == want
}

fn real_name(folder: u64, name: &[u8]) -> &[u8] {
    if folder == TOP && same_name(name, b"users") { b"home" } else { name }
}

fn new_node(kind: u32, who: Who, parent: u64, name: &[u8], now: u64) -> Node {
    Node {
        kind,
        name: name.to_vec(),
        parent,
        place: 0,
        owner: who.user,
        group: who.group,
        mode: if kind == FOLDER { 0o755 } else { 0o644 },
        data: Rc::default(),
        created: now,
        changed: now,
        old_parent: 0,
        deleted_by: 0,
        deleted_at: 0,
    }
}

impl Model {
    pub fn new(now: u64) -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert(TOP, new_node(FOLDER, Who { user: 0, group: 0 }, TOP, b"", now));
        Model { now, nodes: Rc::new(nodes), snapshots: Vec::new(), places: 0 }
    }

    fn edit(&mut self) -> &mut BTreeMap<u64, Node> {
        Rc::make_mut(&mut self.nodes)
    }

    fn node(&self, id: u64) -> Answer<&Node> {
        self.nodes.get(&id).ok_or(Error::Gone)
    }

    fn inside(&self, id: u64, top: u64) -> bool {
        let mut at = id;
        loop {
            if at == top {
                return true;
            }
            if at == TOP || at >= Id::BINS {
                return false;
            }
            at = self.nodes[&at].parent;
        }
    }

    /// How many levels `id` is below `top`, or nothing if it is somewhere else.
    fn depth(&self, id: u64, top: u64) -> Option<u32> {
        let (mut at, mut depth) = (id, 0);
        while at != top {
            if at == TOP || at >= Id::BINS {
                return None;
            }
            (at, depth) = (self.nodes[&at].parent, depth + 1);
        }
        Some(depth)
    }

    pub fn deepest_folder(&self) -> u64 {
        let folders = self.nodes.iter().filter(|(_, node)| node.kind == FOLDER);
        let deepest = folders.max_by_key(|&(&id, _)| self.depth(id, TOP));
        *deepest.expect("the top is always there").0
    }

    /// Nothing may be too many folders deep, also not what is in `id`. That comes `from`
    /// this model or from a snapshot.
    fn check_depth(&self, from: &Model, id: u64, folder: u64) -> Answer<()> {
        let depth = self.depth(folder, TOP).expect("the folder is there") + 1;
        let below = from.nodes.keys().filter_map(|&other| from.depth(other, id)).max();
        if depth + below.unwrap_or(0) > DEPTH_MAX { Err(Error::PathTooLong) } else { Ok(()) }
    }

    pub fn is_live(&self, id: u64) -> bool {
        self.nodes.contains_key(&id) && self.inside(id, TOP)
    }

    fn live_folder(&self, id: u64) -> Answer<&Node> {
        let node = self.node(id)?;
        if node.kind != FOLDER {
            return Err(Error::NotFolder);
        }
        if self.is_live(id) { Ok(node) } else { Err(Error::Gone) }
    }

    /// What is in a folder, in order.
    pub fn children(&self, folder: u64) -> Vec<u64> {
        let mut found: Vec<(&Node, u64)> = Vec::new();
        for (&id, node) in self.nodes.iter() {
            if node.parent == folder && id != TOP {
                found.push((node, id));
            }
        }
        found.sort_by(|(a, _), (b, _)| match order(&a.name, &b.name) {
            0 => a.place.cmp(&b.place),
            less if less < 0 => Ordering::Less,
            _ => Ordering::Greater,
        });
        found.into_iter().map(|(_, id)| id).collect()
    }

    fn lookup(&self, folder: u64, name: &[u8]) -> u64 {
        let name = real_name(folder, name);
        for (&id, node) in self.nodes.iter() {
            if id != TOP && node.parent == folder && same_name(&node.name, name) {
                return id;
            }
        }
        0
    }

    fn note_folder(&mut self, id: u64) {
        let now = self.now;
        if let Some(node) = self.edit().get_mut(&id) {
            node.changed = now;
        }
    }

    /// Checks what `create` needs. The new id comes from the real file system.
    pub fn may_create(&self, who: Who, folder: u64, name: &[u8]) -> Answer<()> {
        let parent = self.live_folder(folder)?;
        check_name(name)?;
        if !may(parent, who, WRITE | PASS) {
            return Err(Error::NotAllowed);
        }
        if self.lookup(folder, name) != 0 {
            return Err(Error::Exists);
        }
        if self.depth(folder, TOP) < Some(DEPTH_MAX) { Ok(()) } else { Err(Error::PathTooLong) }
    }

    pub fn create(&mut self, who: Who, folder: u64, name: &[u8], kind: u32, id: u64) {
        let node = new_node(kind, who, folder, real_name(folder, name), self.now);
        assert!(self.edit().insert(id, node).is_none(), "an id was used twice");
        self.note_folder(folder);
    }

    fn writable(&self, who: Who, id: u64) -> Answer<&Node> {
        let node = self.node(id)?;
        if node.kind != FILE {
            return Err(Error::IsFolder);
        }
        if !self.is_live(id) {
            return Err(Error::Gone);
        }
        if may(node, who, WRITE) { Ok(node) } else { Err(Error::NotAllowed) }
    }

    pub fn write(&mut self, who: Who, id: u64, offset: usize, data: &[u8]) -> Answer<()> {
        let node = self.writable(who, id)?;
        if offset > node.data.len() {
            return Err(Error::BadOffset);
        }
        let now = self.now;
        let node = self.edit().get_mut(&id).unwrap();
        let contents = Rc::make_mut(&mut node.data);
        contents.resize(contents.len().max(offset + data.len()), 0);
        contents[offset..offset + data.len()].copy_from_slice(data);
        node.changed = now;
        Ok(())
    }

    /// Cuts a file, or makes it longer with zeros.
    pub fn set_size(&mut self, who: Who, id: u64, size: usize, longer: bool) -> Answer<()> {
        let old = self.writable(who, id)?.data.len();
        if (longer && size < old) || (!longer && size > old) {
            return Err(Error::BadOffset);
        }
        let now = self.now;
        let node = self.edit().get_mut(&id).unwrap();
        Rc::make_mut(&mut node.data).resize(size, 0);
        node.changed = now;
        Ok(())
    }

    fn check_takeable(&self, who: Who, id: u64) -> Answer<()> {
        if id == TOP {
            return Err(Error::NotAllowed);
        }
        let node = self.node(id)?;
        if who.user == ADMIN {
            return Ok(());
        }
        let allowed = if node.parent >= Id::BINS {
            who.user == node.deleted_by
        } else {
            let folder = self.node(node.parent)?;
            let sticky = folder.mode & STICKY != 0;
            let owns = who.user == node.owner || who.user == folder.owner;
            may(folder, who, WRITE | PASS) && (!sticky || owns)
        };
        if allowed { Ok(()) } else { Err(Error::NotAllowed) }
    }

    pub fn remove(&mut self, who: Who, id: u64) -> Answer<()> {
        self.node(id)?;
        self.check_takeable(who, id)?;
        if !self.children(id).is_empty() {
            return Err(Error::NotEmpty);
        }
        let parent = self.nodes[&id].parent;
        self.edit().remove(&id);
        self.note_folder(parent);
        Ok(())
    }

    pub fn remove_tree(&mut self, who: Who, id: u64) -> Answer<()> {
        while self.remove_deepest(who, id)? != id {}
        Ok(())
    }

    /// Deletes the first thing in a folder that has nothing in it.
    pub fn remove_deepest(&mut self, who: Who, id: u64) -> Answer<u64> {
        self.node(id)?;
        let mut deepest = id;
        while let Some(&child) = self.children(deepest).first() {
            deepest = child;
        }
        self.remove(who, deepest)?;
        Ok(deepest)
    }

    pub fn move_to(
        &mut self,
        who: Who,
        id: u64,
        folder: u64,
        name: &[u8],
        replace: bool,
    ) -> Answer<()> {
        self.node(id)?;
        if !self.is_live(id) {
            return Err(Error::Gone);
        }
        self.place(who, id, folder, name, replace)
    }

    fn place(&mut self, who: Who, id: u64, folder: u64, name: &[u8], replace: bool) -> Answer<()> {
        let parent = self.live_folder(folder)?;
        check_name(name)?;
        self.check_takeable(who, id)?;
        if !may(parent, who, WRITE | PASS) {
            return Err(Error::NotAllowed);
        }
        if self.inside(folder, id) {
            return Err(Error::IntoItself);
        }
        let node = self.node(id)?;
        let is_folder = node.kind == FOLDER;
        let moves = folder != node.parent && node.parent < Id::BINS;
        if is_folder && moves && !may(node, who, WRITE) {
            return Err(Error::NotAllowed);
        }
        let found = self.lookup(folder, name);
        if found != 0 && found != id {
            if !replace {
                return Err(Error::Exists);
            }
            if self.node(found)?.kind == FOLDER {
                return Err(Error::IsFolder);
            }
            if is_folder {
                return Err(Error::NotFolder);
            }
            self.check_takeable(who, found)?;
        }
        self.check_depth(self, id, folder)?;
        if found != 0 && found != id {
            self.edit().remove(&found);
        }
        let old = self.node(id)?.parent;
        self.note_folder(old);
        let node = self.edit().get_mut(&id).unwrap();
        (node.parent, node.place) = (folder, 0);
        node.name = real_name(folder, name).to_vec();
        self.note_folder(folder);
        Ok(())
    }

    pub fn set_mode(&mut self, who: Who, id: u64, mode: u32) -> Answer<()> {
        let node = self.node(id)?;
        if mode > STICKY | 0o777 {
            return Err(Error::BadMode);
        }
        if who.user != ADMIN && who.user != node.owner {
            return Err(Error::NotAllowed);
        }
        self.edit().get_mut(&id).unwrap().mode = mode;
        Ok(())
    }

    pub fn set_owner(&mut self, who: Who, id: u64, owner: Who) -> Answer<()> {
        self.node(id)?;
        if who.user != ADMIN {
            return Err(Error::NotAllowed);
        }
        let node = self.edit().get_mut(&id).unwrap();
        (node.owner, node.group) = (owner.user, owner.group);
        Ok(())
    }

    pub fn touch(&mut self, who: Who, id: u64) -> Answer<()> {
        let node = self.node(id)?;
        if who.user != node.owner && !may(node, who, WRITE) {
            return Err(Error::NotAllowed);
        }
        let now = self.now;
        self.edit().get_mut(&id).unwrap().changed = now;
        Ok(())
    }

    pub fn recycle(&mut self, who: Who, id: u64) -> Answer<()> {
        self.node(id)?;
        if !self.is_live(id) {
            return Err(Error::Gone);
        }
        self.check_takeable(who, id)?;
        let node = self.node(id)?;
        if node.kind == FOLDER && !may(node, who, WRITE) {
            return Err(Error::NotAllowed);
        }
        let (parent, now) = (node.parent, self.now);
        self.places += 1;
        let place = self.places;
        let node = self.edit().get_mut(&id).unwrap();
        (node.old_parent, node.parent) = (parent, Id::BINS + who.user as u64);
        (node.place, node.deleted_by, node.deleted_at) = (place, who.user, now);
        self.note_folder(parent);
        Ok(())
    }

    pub fn restore(&mut self, who: Who, id: u64) -> Answer<()> {
        let node = self.node(id)?;
        if node.parent < Id::BINS {
            return Err(Error::NotFound);
        }
        let (old, name) = (node.old_parent, node.name.clone());
        if self.live_folder(old).is_err() {
            return Err(Error::OldFolderGone);
        }
        self.place(who, id, old, &name, false)
    }

    pub fn restore_to(&mut self, who: Who, id: u64, folder: u64, name: &[u8]) -> Answer<()> {
        if self.node(id)?.parent < Id::BINS {
            return Err(Error::NotFound);
        }
        self.place(who, id, folder, name, false)
    }

    /// Checks what copying needs, in the order in which the real one comes across it.
    /// `from` is this model, or what was in a snapshot.
    pub fn may_copy(
        &self,
        from: &Model,
        old: bool,
        who: Who,
        id: u64,
        to: u64,
        name: &[u8],
    ) -> Answer<()> {
        let readable = |node: &Node| {
            let want = if node.kind == FOLDER { READ | PASS } else { READ };
            if may(node, who, want) { Ok(()) } else { Err(Error::NotAllowed) }
        };
        let there = self.nodes.contains_key(&to) && self.nodes.contains_key(&id);
        if !old && there && self.inside(to, id) {
            return Err(Error::IntoItself);
        }
        readable(from.node(id)?)?;
        self.may_create(who, to, name)?;
        self.check_depth(from, id, to)?;
        let mut waiting = vec![id];
        while let Some(next) = waiting.pop() {
            readable(from.node(next)?)?;
            waiting.extend(from.children(next));
        }
        Ok(())
    }

    /// Writes down a copy that the real file system has made. `find` gives its ids.
    pub fn copy(
        &mut self,
        from: &Model,
        who: Who,
        (id, new): (u64, u64),
        (to, name): (u64, &[u8]),
        find: &mut impl FnMut(u64, &[u8]) -> u64,
    ) {
        let old = from.nodes[&id].clone();
        let mut node = new_node(old.kind, who, to, real_name(to, name), self.now);
        node.mode = if old.kind == FOLDER { old.mode | 0o700 } else { old.mode };
        node.data = old.data.clone();
        assert!(self.edit().insert(new, node).is_none(), "an id was used twice");
        for child in from.children(id) {
            let name = from.nodes[&child].name.clone();
            let copy = find(new, &name);
            self.copy(from, who, (child, copy), (new, &name), find);
        }
    }

    /// A copy gets its dates while it is made, and the folder when it is done.
    pub fn note_copy(&mut self, to: u64) {
        self.note_folder(to);
    }
}

/// Compares everything that can be seen with the model. `Damaged` is not a difference, but
/// wrong contents are.
pub fn compare<const F: usize>(machine: &mut Machine<F>, model: &Model) -> Answer<()> {
    compare_tree(machine, &model.nodes, 0)?;
    let admin = Who { user: 0, group: 0 };
    // What is in the bins.
    let mut there = Vec::new();
    let mut id = machine.call(|disk| disk.first_in_bin(admin))?;
    while id.exists() {
        there.push(id.number);
        id = machine.call(|disk| disk.next_in_bin(admin, id))?;
    }
    let mut expected = Vec::new();
    for user in 0..8 {
        expected.extend(model.children(Id::BINS + user));
    }
    assert_eq!(there, expected, "the bins are different");
    for id in there {
        compare_node(machine, &model.nodes, Id::now(id))?;
        compare_children(machine, model, Id::now(id))?;
    }
    for (number, nodes) in &model.snapshots {
        compare_tree(machine, nodes, *number)?;
    }
    let mut numbers = Vec::new();
    let mut after = 0;
    while let Some(next) = machine.call(|disk| disk.next_snapshot(after))? {
        numbers.push(next.number);
        after = next.number;
    }
    let expected: Vec<u64> = model.snapshots.iter().map(|snapshot| snapshot.0).collect();
    assert_eq!(numbers, expected, "the snapshots are different");
    assert_eq!(machine.disk.usage().entries, model.nodes.len() as u64, "files are miscounted");
    Ok(())
}

fn compare_tree<const F: usize>(
    machine: &mut Machine<F>,
    nodes: &Rc<BTreeMap<u64, Node>>,
    when: u64,
) -> Answer<()> {
    let model = Model { nodes: nodes.clone(), ..Model::default() };
    let top = Id { number: TOP, when };
    compare_node(machine, nodes, top)?;
    compare_children(machine, &model, top)
}

fn compare_children<const F: usize>(
    machine: &mut Machine<F>,
    model: &Model,
    folder: Id,
) -> Answer<()> {
    if model.nodes[&folder.number].kind != FOLDER {
        return Ok(());
    }
    let admin = Who { user: 0, group: 0 };
    let mut there = Vec::new();
    let mut id = machine.call(|disk| disk.first(admin, folder))?;
    while id.exists() {
        there.push(id.number);
        id = machine.call(|disk| disk.next(id))?;
    }
    assert_eq!(there, model.children(folder.number), "folder {folder:?} is different");
    for number in there {
        let id = Id { number, ..folder };
        compare_node(machine, &model.nodes, id)?;
        compare_children(machine, model, id)?;
    }
    Ok(())
}

fn compare_node<const F: usize>(
    machine: &mut Machine<F>,
    nodes: &BTreeMap<u64, Node>,
    id: Id,
) -> Answer<()> {
    let admin = Who { user: 0, group: 0 };
    let node = &nodes[&id.number];
    let info = machine.call(|disk| disk.info(id))?;
    let mut name = Name::new(b"");
    machine.call(|disk| disk.name(id, &mut name))?;
    assert_eq!(name.bytes(), node.name, "the name of {id:?}");
    let its = (info.kind, info.mode, info.owner, info.group, info.size, info.changed, info.created);
    let expected = (
        node.kind,
        node.mode,
        node.owner,
        node.group,
        node.data.len() as u64,
        node.changed,
        node.created,
    );
    assert_eq!(its, expected, "{id:?}, {}", String::from_utf8_lossy(&node.name));
    if node.parent >= Id::BINS {
        assert_eq!((info.deleted_at, info.old_parent.number), (node.deleted_at, node.old_parent));
    }
    if node.kind == FILE {
        let mut out = vec![0xaa; CALL_MAX];
        let mut at = 0;
        loop {
            let count = machine.call(|disk| disk.read(admin, id, at as u64, &mut out))?;
            if count == 0 {
                break;
            }
            let expected = &node.data[at..at + count];
            if out[..count] != *expected {
                let i = (0..count).find(|&i| out[i] != expected[i]).unwrap();
                panic!(
                    "{id:?} has {:x}, not {:x} at {} of {}",
                    out[i],
                    expected[i],
                    at + i,
                    node.data.len()
                );
            }
            at += count;
        }
        assert_eq!(at, node.data.len(), "{id:?} ends too early");
    }
    Ok(())
}
