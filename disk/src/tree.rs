//! The trees: sorted items that are found, added and removed in a few steps.
//!
//! A changed node never overwrites the old one. It gets a new place on the drive, so the
//! nodes above it change too, up to the head. Until the head is written, the old tree is
//! whole.
//!
//! Reading something that is not in memory fails as `Later`. So every change has two
//! halves: first [`Disk::look`] for each key, which may fail, and then the changes, which
//! must not. Nothing that was looked at is forgotten during one call.

use crate::cache::{Frame, Kind, NONE, Phase, list};
use crate::disk::{Disk, Release};
use crate::error::Error;
use crate::hash::same;
pub(crate) use crate::head::{BOOKS, FILES, LEFT};
use crate::node::{BRANCH_MAX, HEADER, Item, Key, LEVELS, Pointer, room};

/// A node that uses less than this is joined with the one beside it, if that is in memory
/// and both together leave some room.
fn sparse() -> usize {
    room() / 3
}

fn joined() -> usize {
    room() * 4 / 5
}

/// With so few items in it, a leaf may be gone at the end of most calls.
const FEW: usize = 4;

/// The way from the root to an item: the frame of each node, and the place in it.
#[derive(Clone, Copy)]
pub(crate) struct Path {
    pub depth: usize,
    pub frame: [u32; LEVELS],
    pub slot: [usize; LEVELS],
}

impl Path {
    pub const EMPTY: Path = Path { depth: 0, frame: [0; LEVELS], slot: [0; LEVELS] };

    /// The leaf, and the place in it.
    pub fn leaf(&self) -> (u32, usize) {
        (self.frame[self.depth - 1], self.slot[self.depth - 1])
    }
}

/// Where an item is in memory.
#[derive(Clone, Copy)]
pub(crate) struct Found {
    pub frame: u32,
    pub item: Item,
}

impl<const F: usize> Disk<F> {
    // ---- Finding ----

    /// The frame with a node.
    pub(crate) fn node(&mut self, pointer: &Pointer) -> Result<u32, Error> {
        let mut frame = self.lookup(Kind::Node, pointer.addr[0], 0);
        if frame == NONE {
            let key = (pointer.addr[0], 0);
            let Pointer { addr, check, level, birth, .. } = *pointer;
            if birth >= self.epoch {
                // Those are still in memory, so this one lies. It could never be forgotten.
                return Err(Error::Damaged);
            }
            frame = self.read_in(Kind::Node, key, addr, check, level)?;
            self.frames[frame as usize].birth = birth;
        }
        self.ready(frame)?;
        // Two pointers to one place, and only one of them can be right.
        let this = &self.frames[frame as usize];
        let old = this.phase == Phase::Clean && this.birth != self.epoch;
        if this.level != pointer.level || (old && !same(&this.check, &pointer.check)) {
            return Err(Error::Damaged);
        }
        Ok(frame)
    }

    /// Goes down to the first item that is not lower than the key. It may be just after the
    /// end of the leaf.
    pub(crate) fn descend(&mut self, root: &Pointer, key: &Key) -> Result<Path, Error> {
        let mut path = Path::EMPTY;
        let mut pointer = *root;
        if pointer.level as usize >= LEVELS {
            return Err(Error::Damaged);
        }
        loop {
            let frame = self.node(&pointer)?;
            let block = &self.blocks[frame as usize];
            let slot = if pointer.level == 0 { block.find(key) } else { block.find_child(key) };
            path.frame[path.depth] = frame;
            path.slot[path.depth] = slot;
            path.depth += 1;
            if pointer.level == 0 {
                return Ok(path);
            }
            // Levels go down by one each time, which was checked when the node was read.
            pointer = Pointer::load(block, block.item(slot).value);
        }
    }

    fn found(&self, path: &Path) -> Found {
        let (frame, slot) = path.leaf();
        Found { frame, item: self.blocks[frame as usize].item(slot) }
    }

    /// Finds exactly this key.
    pub(crate) fn get_in(&mut self, root: &Pointer, key: &Key) -> Result<Option<Found>, Error> {
        let path = self.descend(root, key)?;
        let (frame, slot) = path.leaf();
        let there = self.blocks[frame as usize].is_at(slot, key);
        Ok(if there { Some(self.found(&path)) } else { None })
    }

    pub(crate) fn get(&mut self, tree: usize, key: &Key) -> Result<Option<Found>, Error> {
        let root = self.head.roots[tree];
        self.get_in(&root, key)
    }

    /// The first item that is not lower than the key.
    pub(crate) fn seek(&mut self, root: &Pointer, key: &Key) -> Result<Option<Found>, Error> {
        let mut path = self.descend(root, key)?;
        let (frame, slot) = path.leaf();
        if slot < self.blocks[frame as usize].count() {
            return Ok(Some(self.found(&path)));
        }
        // It is the first one of the next leaf.
        let mut up = path.depth - 1;
        while up > 0 {
            up -= 1;
            if path.slot[up] + 1 < self.blocks[path.frame[up] as usize].count() {
                path.slot[up] += 1;
                self.go_down(&mut path, up, 0)?;
                if !self.is_before(path.leaf().0, key) {
                    return Err(Error::Damaged);
                }
                return Ok(Some(self.found(&path)));
            }
        }
        Ok(None)
    }

    /// The last item that is lower than the key.
    pub(crate) fn seek_back(&mut self, root: &Pointer, key: &Key) -> Result<Option<Found>, Error> {
        let mut path = self.descend(root, key)?;
        let mut up = path.depth;
        while up > 0 {
            up -= 1;
            if path.slot[up] > 0 {
                path.slot[up] -= 1;
                self.go_down(&mut path, up, usize::MAX)?;
                let leaf = &self.blocks[path.leaf().0 as usize];
                if up + 1 < path.depth && leaf.find(key) != leaf.count() {
                    return Err(Error::Damaged);
                }
                return Ok(Some(self.found(&path)));
            }
        }
        Ok(None)
    }

    /// Follows the first (0) or last pointer from this step of the path to a leaf.
    fn go_down(&mut self, path: &mut Path, from: usize, end: usize) -> Result<(), Error> {
        for step in from..path.depth - 1 {
            let block = &self.blocks[path.frame[step] as usize];
            let pointer = Pointer::load(block, block.item(path.slot[step]).value);
            let frame = self.node(&pointer)?;
            let count = self.blocks[frame as usize].count();
            if count == 0 {
                // Only a root may be empty, and that has nothing beside it.
                return Err(Error::Damaged);
            }
            let last = count - 1;
            path.frame[step + 1] = frame;
            path.slot[step + 1] = if end < last { end } else { last };
        }
        Ok(())
    }

    /// Brings everything into memory that a change of this key needs.
    pub(crate) fn look(&mut self, tree: usize, key: &Key) -> Result<(), Error> {
        self.look_wide(tree, key, FEW)
    }

    /// The same, for a call that may remove so many items.
    pub(crate) fn look_wide(&mut self, tree: usize, key: &Key, few: usize) -> Result<(), Error> {
        let root = self.head.roots[tree];
        let path = self.descend(&root, key)?;
        if path.depth > 1 && self.blocks[path.leaf().0 as usize].count() <= few {
            // If nothing is left in it, one of the leaves beside it takes its place.
            self.leaf_beside(&path, 0)?;
            self.leaf_beside(&path, usize::MAX)?;
        }
        Ok(())
    }

    /// Brings the next leaf (0) or the one before into memory, if there is one.
    fn leaf_beside(&mut self, path: &Path, end: usize) -> Result<(), Error> {
        let mut path = *path;
        let mut up = path.depth - 1;
        while up > 0 {
            up -= 1;
            let next = if end == 0 { path.slot[up] + 1 } else { path.slot[up].wrapping_sub(1) };
            if next < self.blocks[path.frame[up] as usize].count() {
                path.slot[up] = next;
                return self.go_down(&mut path, up, end);
            }
        }
        Ok(())
    }

    /// Asks for the leaves after the one with this key, so that reading on does not have to
    /// wait for each of them.
    pub(crate) fn leaves_ahead(&mut self, root: &Pointer, key: &Key) -> Result<(), Error> {
        const LEAVES: usize = 32;
        const NODES: usize = 3;
        let path = self.descend(root, key)?;
        if path.depth < 2 {
            return Ok(());
        }
        let step = path.depth - 2;
        let wanted = self.ask_below(path.frame[step], path.slot[step] + 1, LEAVES)?;
        if wanted == 0 || step == 0 {
            return Ok(());
        }
        // It goes on below the next nodes, which have to be there first.
        let (above, slot) = (path.frame[step - 1], path.slot[step - 1]);
        self.ask_below(above, slot + 1, NODES)?;
        let mut left = wanted;
        for next in slot + 1..self.blocks[above as usize].count().min(slot + 1 + NODES) {
            let block = &self.blocks[above as usize];
            let pointer = Pointer::load(block, block.item(next).value);
            match self.node(&pointer) {
                Ok(frame) => left = self.ask_below(frame, 0, left)?,
                Err(Error::Later) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Asks for so many nodes below this one. Says how many it did not have.
    fn ask_below(&mut self, above: u32, from: usize, wanted: usize) -> Result<usize, Error> {
        let end = self.blocks[above as usize].count().min(from + wanted);
        // If the last one is there, so are the others.
        for slot in (from..end).rev() {
            let block = &self.blocks[above as usize];
            let pointer = Pointer::load(block, block.item(slot).value);
            if self.lookup(Kind::Node, pointer.addr[0], 0) != NONE {
                break;
            }
            match self.node(&pointer) {
                Ok(_) | Err(Error::Later) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(wanted - end.saturating_sub(from))
    }

    // ---- Changing ----

    /// A number that was never used before, also not by a save that was cut off.
    fn unique(&mut self) -> u64 {
        self.next_unique += 1;
        self.next_unique - 1
    }

    /// Takes `count` such numbers in a row, and gives the first.
    pub(crate) fn uniques(&mut self, count: u32) -> u64 {
        self.next_unique += count as u64;
        self.next_unique - count as u64
    }

    /// A place for a new node. There is one, because the call began with enough.
    fn new_pointer(&mut self, level: u32) -> Result<Pointer, Error> {
        let mut addr = [0; 2];
        for copy in 0..2 {
            let stock = &mut self.stock[copy];
            if stock.count == 0 {
                return Err(Error::Stopped);
            }
            stock.count -= 1;
            addr[copy] = stock.addr[stock.count as usize];
        }
        let unique = self.unique();
        Ok(Pointer { addr, birth: self.epoch, unique, salt: self.salt, level, ..Pointer::NONE })
    }

    /// A new, empty node, marked as changed.
    fn new_node(&mut self, tree: usize, level: u32) -> Result<(u32, Pointer), Error> {
        let pointer = self.new_pointer(level)?;
        let frame = self.grab()?;
        self.blocks[frame as usize].start_node(level);
        self.adopt(frame, tree, &pointer);
        Ok((frame, pointer))
    }

    /// Says where a frame will be written, and that it has changed.
    fn adopt(&mut self, frame: u32, tree: usize, pointer: &Pointer) {
        self.unlist(frame);
        self.set_key(frame, Kind::Node, pointer.addr[0], 0);
        let this = &mut self.frames[frame as usize];
        (this.addr, this.birth, this.level) = (pointer.addr, pointer.birth, pointer.level);
        (this.phase, this.tree, this.wrong) = (Phase::Dirty, tree as u32, 0);
        self.changed += 1;
        self.push(list::NODES + 8 * tree as u32 + pointer.level, frame);
    }

    /// Gives up a node and its place on the drive.
    pub(crate) fn drop_node(&mut self, tree: usize, frame: u32) {
        let Frame { addr, birth, phase, .. } = self.frames[frame as usize];
        if phase == Phase::Dirty {
            self.changed -= 1;
        }
        self.let_go(frame);
        self.release_node(tree, addr, birth);
    }

    /// The old place of a node is not needed any more, at least not by this tree.
    pub(crate) fn release_node(&mut self, tree: usize, addr: [u64; 2], birth: u64) {
        if tree == LEFT && birth <= self.head.left_birth {
            return; // It belongs to a snapshot.
        }
        let own = (tree != FILES) as u32;
        self.release(Release { a: addr[0], b: addr[1], birth, count: 1, own });
    }

    /// Makes sure that all nodes on the way have a new place, so that they can change.
    pub(crate) fn own(&mut self, tree: usize, path: &Path) -> Result<(), Error> {
        for step in 0..path.depth {
            let frame = path.frame[step];
            let Frame { phase, addr, birth, level, .. } = self.frames[frame as usize];
            if phase == Phase::Dirty {
                continue;
            }
            if phase != Phase::Clean {
                return Err(Error::Stopped);
            }
            let pointer = self.new_pointer(level)?;
            self.adopt(frame, tree, &pointer);
            self.release_node(tree, addr, birth);
            self.point(tree, path, step, &pointer);
        }
        Ok(())
    }

    /// Writes the pointer to the node at this step into the node above it.
    fn point(&mut self, tree: usize, path: &Path, step: usize, pointer: &Pointer) {
        if step == 0 {
            self.head.roots[tree] = *pointer;
        } else {
            let above = &mut self.blocks[path.frame[step - 1] as usize];
            let at = above.item(path.slot[step - 1]).value;
            pointer.store(above, at);
        }
    }

    /// Adds an item, or takes the place of the one with the same key. Says in which frame
    /// and from which word on the value goes. The value is whatever was there, or zeros.
    pub(crate) fn put(
        &mut self,
        tree: usize,
        key: &Key,
        value_words: usize,
    ) -> Result<(u32, usize), Error> {
        let root = self.head.roots[tree];
        let mut path = self.descend(&root, key)?;
        self.own(tree, &path)?;
        let (frame, slot) = path.leaf();
        if self.blocks[frame as usize].is_at(slot, key) {
            let item = self.blocks[frame as usize].item(slot);
            if item.value_words == value_words {
                return Ok((frame, item.value));
            }
            self.blocks[frame as usize].remove_item(slot);
        }
        // From the top down, so that there is always room above.
        let mut step = 0;
        while step < path.depth {
            let last = step + 1 == path.depth;
            let words = if last { key.words(value_words) } else { BRANCH_MAX };
            if !self.blocks[path.frame[step] as usize].fits(words) {
                if step == 0 {
                    self.grow(tree, &mut path)?;
                    step += 1;
                }
                self.split(tree, &mut path, step, key)?;
            }
            step += 1;
        }
        let (frame, slot) = path.leaf();
        let at = self.blocks[frame as usize].add_item(slot, key, value_words, &mut self.table);
        Ok((frame, at))
    }

    /// Puts a new root above the old one.
    fn grow(&mut self, tree: usize, path: &mut Path) -> Result<(), Error> {
        let old = self.head.roots[tree];
        if path.depth == LEVELS {
            return Err(Error::Stopped);
        }
        let (frame, pointer) = self.new_node(tree, old.level + 1)?;
        let least = Key::new(0, 0, 0);
        let at = self.blocks[frame as usize].add_item(0, &least, Pointer::WORDS, &mut self.table);
        old.store(&mut self.blocks[frame as usize], at);
        self.head.roots[tree] = pointer;
        let mut step = path.depth;
        while step > 0 {
            path.frame[step] = path.frame[step - 1];
            path.slot[step] = path.slot[step - 1];
            step -= 1;
        }
        (path.frame[0], path.slot[0]) = (frame, 0);
        path.depth += 1;
        Ok(())
    }

    /// Moves half of a node into a new one beside it. The path follows the key.
    fn split(&mut self, tree: usize, path: &mut Path, step: usize, key: &Key) -> Result<(), Error> {
        let old = path.frame[step];
        let (level, count) = (self.blocks[old as usize].level(), self.blocks[old as usize].count());
        let (new, pointer) = self.new_node(tree, level)?;
        // Things are often added at the end. Then the old node stays full.
        let at_end = level == 0 && path.slot[step] == count;
        let mut keep = count;
        if !at_end {
            let half = self.blocks[old as usize].used() / 2;
            let mut used = 0;
            keep = 0;
            while keep + 1 < count {
                let words = (self.blocks[old as usize].words[HEADER + keep] >> 16) as usize + 1;
                if keep > 0 && used + words / 2 >= half {
                    break;
                }
                used += words;
                keep += 1;
            }
            for slot in keep..count {
                let (from, to) = two(&mut self.blocks, old, new);
                from.append_to(slot, to, &mut self.table);
            }
            for slot in (keep..count).rev() {
                self.blocks[old as usize].remove_item(slot);
            }
        }
        let above = path.frame[step - 1] as usize;
        let place = path.slot[step - 1] + 1;
        let at = if at_end {
            self.blocks[above].add_item(place, key, Pointer::WORDS, &mut self.table)
        } else {
            let item = self.blocks[new as usize].item(0);
            let (from, to) = two(&mut self.blocks, new, above as u32);
            to.add_item(place, &from.item_key(&item), Pointer::WORDS, &mut self.table)
        };
        pointer.store(&mut self.blocks[above], at);
        // The key belongs to the new node if it is not lower than its first one.
        let moves = if at_end {
            true
        } else if level > 0 {
            path.slot[step] >= keep
        } else {
            path.slot[step] > keep || (path.slot[step] == keep && !self.is_before(new, key))
        };
        if moves {
            path.frame[step] = new;
            path.slot[step] -= keep;
            path.slot[step - 1] += 1;
        }
        Ok(())
    }

    /// True if the key is lower than everything in this node.
    fn is_before(&self, frame: u32, key: &Key) -> bool {
        let block = &self.blocks[frame as usize];
        block.find(key) == 0 && !block.is_at(0, key)
    }

    /// Removes an item. It has to be there, and the call must have looked for it with
    /// [`Disk::look`].
    pub(crate) fn take_out(&mut self, tree: usize, key: &Key) -> Result<(), Error> {
        let root = self.head.roots[tree];
        let path = self.descend(&root, key)?;
        let (frame, slot) = path.leaf();
        if !self.blocks[frame as usize].is_at(slot, key) {
            return Err(Error::Stopped);
        }
        // Tests fail here even when the leaves happen to be in memory for another reason.
        #[cfg(any(test, feature = "sim"))]
        if path.depth > 1 && self.blocks[frame as usize].count() <= 1 {
            let ready = self.leaf_beside(&path, 0).and(self.leaf_beside(&path, usize::MAX));
            assert!(ready.is_ok(), "the call has not looked at what it removes");
        }
        self.own(tree, &path)?;
        self.blocks[frame as usize].remove_item(slot);
        self.mend_path(tree, &path)
    }

    /// After something was removed: drops empty nodes, and joins those with little in them.
    pub(crate) fn mend_path(&mut self, tree: usize, path: &Path) -> Result<(), Error> {
        let mut step = path.depth - 1;
        while step > 0 {
            let frame = path.frame[step];
            let (above, slot) = (path.frame[step - 1], path.slot[step - 1]);
            let used = self.blocks[frame as usize].used();
            if self.blocks[frame as usize].count() == 0 {
                self.drop_node(tree, frame);
                self.blocks[above as usize].remove_item(slot);
            } else if used >= sparse() || tree == LEFT || self.join(tree, above, slot)? == 0 {
                break;
            }
            step -= 1;
        }
        // A root with only one node below it is not needed.
        loop {
            let root = self.head.roots[tree];
            let frame = self.lookup(Kind::Node, root.addr[0], 0);
            if root.level == 0 || frame == NONE || self.blocks[frame as usize].count() > 1 {
                return Ok(());
            }
            if self.blocks[frame as usize].count() == 0 {
                self.drop_node(tree, frame);
                self.head.roots[tree] = Pointer::NONE;
                // The other trees always have at least a leaf.
                return if tree == LEFT { Ok(()) } else { Err(Error::Damaged) };
            }
            let block = &self.blocks[frame as usize];
            self.head.roots[tree] = Pointer::load(block, block.item(0).value);
            self.drop_node(tree, frame);
        }
    }

    /// Joins the node below this pointer with the next or the one before. Says 1 if it
    /// did.
    fn join(&mut self, tree: usize, above: u32, slot: usize) -> Result<u32, Error> {
        for left in [slot, slot.wrapping_sub(1)] {
            let block = &self.blocks[above as usize];
            if left >= block.count() || left + 1 >= block.count() {
                continue;
            }
            let first = Pointer::load(block, block.item(left).value);
            let second = Pointer::load(block, block.item(left + 1).value);
            let (a, b) = (self.beside(&first), self.beside(&second));
            if a == NONE || b == NONE {
                continue;
            }
            let both = self.blocks[a as usize].used() + self.blocks[b as usize].used();
            if both > joined() {
                continue;
            }
            if self.frames[a as usize].phase == Phase::Clean {
                // It was not on the path, so it needs a new place first.
                let mut path = Path { depth: 2, ..Path::EMPTY };
                (path.frame[0], path.slot[0], path.frame[1]) = (above, left, a);
                self.own_below(tree, &path)?;
            }
            let mut next = 0;
            if first.level > 0 {
                // The first key of a node counts as lower than everything, so it may be too
                // high. The node above knows better.
                let block = &self.blocks[b as usize];
                let pointer = Pointer::load(block, block.item(0).value);
                let (from, to) = two(&mut self.blocks, above, a);
                let item = from.item(left + 1);
                let (count, key) = (to.count(), from.item_key(&item));
                let at = to.add_item(count, &key, Pointer::WORDS, &mut self.table);
                pointer.store(to, at);
                next = 1;
            }
            for slot in next..self.blocks[b as usize].count() {
                let (from, to) = two(&mut self.blocks, b, a);
                from.append_to(slot, to, &mut self.table);
            }
            self.drop_node(tree, b);
            self.blocks[above as usize].remove_item(left + 1);
            return Ok(1);
        }
        Ok(0)
    }

    /// Like `own`, for the node at step 1 of a path whose step 0 is not the root.
    fn own_below(&mut self, tree: usize, path: &Path) -> Result<(), Error> {
        let frame = path.frame[1];
        let Frame { addr, birth, level, .. } = self.frames[frame as usize];
        let pointer = self.new_pointer(level)?;
        self.adopt(frame, tree, &pointer);
        self.release_node(tree, addr, birth);
        self.point(tree, path, 1, &pointer);
        Ok(())
    }

    /// The frame of a node, if it is in memory and nothing is going on with it.
    fn beside(&mut self, pointer: &Pointer) -> u32 {
        let frame = self.lookup(Kind::Node, pointer.addr[0], 0);
        if frame == NONE {
            return NONE;
        }
        let this = &mut self.frames[frame as usize];
        let idle = matches!(this.phase, Phase::Clean | Phase::Dirty) && this.busy == 0;
        if !idle || this.level != pointer.level {
            return NONE;
        }
        this.used_at = self.step;
        frame
    }

    /// For a new file system: trees with nothing in them.
    pub(crate) fn make_empty_trees(&mut self) -> Result<(), Error> {
        for tree in [FILES, BOOKS] {
            let (_, pointer) = self.new_node(tree, 0)?;
            self.head.roots[tree] = pointer;
        }
        Ok(())
    }
}

/// Two different blocks at the same time.
fn two(
    blocks: &mut [crate::block::Block],
    from: u32,
    to: u32,
) -> (&crate::block::Block, &mut crate::block::Block) {
    let (from, to) = (from as usize, to as usize);
    if from < to {
        let (low, high) = blocks.split_at_mut(to);
        (&low[from], &mut high[0])
    } else {
        let (low, high) = blocks.split_at_mut(from);
        (&high[0], &mut low[to])
    }
}
