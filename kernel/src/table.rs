//! Handles: one table for each program, over the shared `Capability`.
//!
//! Every copy remembers the row it was made from. A handle works only if that whole
//! chain is still alive, so cancelling one row stops every copy at once. Freeing
//! the rows of those copies comes later, a few at a time.

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Handle, Rights, next_generation};

use crate::kernel::Kernel;
use crate::{GIFTS, Link, MAX_DEPTH, ROWS, at, link};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Kind {
    Memory = 1,
    Task = 2,
    Channel = 3,
    Program = 4,
}

pub(crate) const fn object(kind: Kind, index: usize) -> u64 {
    (kind as u64) << 32 | index as u64
}

pub(crate) const fn is_kind(object: u64, kind: Kind) -> bool {
    kind_of(object) == kind as u64
}

pub(crate) const fn kind_of(object: u64) -> u64 {
    object >> 32 & 0xff
}

pub(crate) const fn index_of(object: u64) -> usize {
    object as u32 as usize
}

/// Where the group of a thing is written, plus one, if it is not our own.
const HOME: u32 = 40;

/// Does another group look after this thing?
pub(crate) const fn is_away(object: u64) -> bool {
    object >> HOME != 0
}

/// Which group does. Only for a thing that is away.
pub(crate) const fn home_of(object: u64) -> usize {
    (object >> HOME) as usize - 1
}

/// The name of one of `group`'s own things, for use in other groups.
pub(crate) const fn away(object: u64, group: u32) -> u64 {
    if is_away(object) { object } else { object | (group as u64 + 1) << HOME }
}

/// The other way round: what `group` itself calls a thing.
pub(crate) const fn local(object: u64, group: u32) -> u64 {
    if object >> HOME == group as u64 + 1 { object & ((1 << HOME) - 1) } else { object }
}

pub(crate) const FREE: u32 = 0;
pub(crate) const LIVE: u32 = 1;
/// Cancelled, waiting for clean-up.
pub(crate) const DEAD: u32 = 2;
/// Out of generation numbers. Never used again.
pub(crate) const RETIRED: u32 = 3;

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Row {
    pub cap: Capability,
    /// Chosen by whoever gave this handle, so the receiver knows what it is for.
    pub label: u64,
    pub state: u32,
    /// The program that gave this handle. Zero if the owner made it. Above `PROGRAMS`,
    /// a guest from another group.
    pub giver: Link,
    /// The row this is a copy of, and the generation that row had.
    pub parent: Link,
    pub parent_generation: u32,
    pub depth: u32,
    /// The newest copy made from this row.
    pub child: Link,
    /// Other copies of the same parent, or other rows with a parent in another group.
    /// `next` also links free and dead rows.
    pub next: Link,
    pub prev: Link,
    /// The row in another group that this is a copy of, or zero. Then `parent` is zero.
    pub away: u64,
    /// Whether other groups may know this row: see `group.rs`.
    pub lent: u32,
    _pad: u32,
}

/// Who a new row is for, and where it comes from.
pub(crate) struct Origin {
    pub program: usize,
    pub giver: Link,
    pub parent: Link,
    pub label: u64,
}

impl Origin {
    pub fn own(program: usize, parent: Link) -> Self {
        Origin { program, giver: 0, parent, label: 0 }
    }
}

impl Kernel {
    pub(crate) fn handle_of(&self, row: usize) -> u64 {
        let generation = self.rows[row].cap.generation;
        Handle { index: (row % ROWS) as u32, generation }.to_u64()
    }

    /// Is this row, as it was at `generation`, still in use?
    pub(crate) fn row_is_live(&self, row: Link, generation: u32) -> bool {
        if row == 0 {
            return false;
        }
        let found = &self.rows[at(row)];
        found.state == LIVE && found.cap.generation == generation && self.is_running(at(row) / ROWS)
    }

    /// Finds the row behind a handle, if the handle and everything it was copied
    /// from are still alive.
    pub(crate) fn lookup(&self, program: usize, handle: u64) -> Result<usize, Status> {
        let handle = Handle::from_u64(handle);
        let index = handle.index as usize;
        if index >= ROWS {
            return Err(Status::BadHandle);
        }
        let id = program * ROWS + index;
        let row = &self.rows[id];
        if row.cap.generation == 0 {
            return Err(Status::BadHandle); // Never used.
        }
        row.cap.check_current(handle, self.issuer)?;
        if row.state != LIVE {
            return Err(Status::BadHandle); // A guess at the number that comes next.
        }
        if self.chain_is_live(id) { Ok(id) } else { Err(Status::StaleHandle) }
    }

    /// Checks a row's owner and everything it was copied from.
    pub(crate) fn chain_is_live(&self, id: usize) -> bool {
        if !self.is_running(id / ROWS) {
            return false;
        }
        let mut row = &self.rows[id];
        // Depth goes down by one each time, so this ends. If the last one is a copy from
        // another group, `refresh` has just looked there.
        while row.parent != 0 {
            if !self.row_is_live(row.parent, row.parent_generation) {
                return false;
            }
            row = &self.rows[at(row.parent)];
        }
        true
    }

    /// Like `lookup`, and also checks what the handle is for and what it allows.
    pub(crate) fn lookup_as(
        &self,
        program: usize,
        handle: u64,
        kind: Kind,
        rights: Rights,
    ) -> Result<usize, Status> {
        let id = self.lookup(program, handle)?;
        let cap = &self.rows[id].cap;
        if !is_kind(cap.object, kind) {
            return Err(Status::BadArgument);
        }
        if cap.rights.includes(rights) { Ok(id) } else { Err(Status::NotAllowed) }
    }

    /// Puts a capability in a table. The row gets its own generation.
    pub(crate) fn new_row(&mut self, origin: &Origin, cap: &Capability) -> Result<usize, Status> {
        self.new_row_from(origin, cap, 0, 0)
    }

    /// Like `new_row`, also for a copy of row `away` in another group. `depth` is how deep
    /// that copy is.
    pub(crate) fn new_row_from(
        &mut self,
        origin: &Origin,
        cap: &Capability,
        away: u64,
        mut depth: u32,
    ) -> Result<usize, Status> {
        let Origin { program, giver, parent, label } = *origin;
        if giver == 0 {
            let owner = &self.programs[program];
            if owner.own_rows >= owner.limits.handles {
                return Err(Status::NoSpace);
            }
        } else if self.gifts[at(giver)][program] >= GIFTS as u32 {
            return Err(Status::NoSpace);
        }
        let mut parent_generation = 0;
        let mut next = if away != 0 { self.away_first } else { 0 };
        if parent != 0 {
            let from = &self.rows[at(parent)];
            depth = from.depth + 1;
            parent_generation = from.cap.generation;
            next = from.child;
        }
        if depth > MAX_DEPTH {
            return Err(Status::NoSpace);
        }
        let id = self.take_free_row(program)?;

        let generation = self.rows[id].cap.generation.max(1);
        self.rows[id] = Row {
            cap: Capability { issuer: self.issuer, generation, ..*cap },
            label,
            state: LIVE,
            giver,
            parent,
            parent_generation,
            depth,
            child: 0,
            next,
            prev: 0,
            away,
            lent: 0,
            _pad: 0,
        };
        if next != 0 {
            self.rows[at(next)].prev = link(id);
        }
        if parent != 0 {
            self.rows[at(parent)].child = link(id);
        } else if away != 0 {
            self.away_first = link(id);
        }
        let owner = &mut self.programs[program];
        if giver == 0 {
            owner.own_rows += 1;
        } else {
            self.gifts[at(giver)][program] += 1;
            let index = id % ROWS;
            owner.unseen[index / 64] |= 1 << (index % 64);
            self.tell_inbox(program);
        }
        Ok(id)
    }

    /// Only false if rows have been retired: the limits are below the table's size.
    pub(crate) fn has_free_row(&self, program: usize) -> bool {
        let owner = &self.programs[program];
        owner.free_row != 0 || (owner.rows_touched as usize) < ROWS
    }

    fn take_free_row(&mut self, program: usize) -> Result<usize, Status> {
        let owner = &mut self.programs[program];
        let id = if owner.free_row != 0 {
            let id = at(owner.free_row);
            owner.free_row = self.rows[id].next;
            id
        } else if (owner.rows_touched as usize) < ROWS {
            owner.rows_touched += 1;
            program * ROWS + owner.rows_touched as usize - 1
        } else {
            return Err(Status::NoSpace); // Only if rows have been retired.
        };
        owner.rows_held += 1;
        Ok(id)
    }

    /// Cancels one row. Every copy made from it stops working at the same moment.
    pub(crate) fn kill(&mut self, id: usize) {
        if self.rows[id].state != LIVE {
            return;
        }
        self.cancel(id);
        if self.dead_last != 0 {
            self.rows[at(self.dead_last)].next = link(id);
        } else {
            self.dead = link(id);
        }
        self.dead_last = link(id);
        self.look_at_tasks();
    }

    /// Cancels one row that is live. The caller puts it on the list of dead rows.
    fn cancel(&mut self, id: usize) {
        let row = &mut self.rows[id];
        row.state = DEAD;
        // Old handles stop matching. The very last number is never handed out: a row
        // that gets there is retired.
        row.cap.generation = next_generation(row.cap.generation).unwrap_or(u32::MAX);
        let Row { next, prev, parent, depth, away, .. } = *row;
        let object = row.cap.object;
        row.prev = 0;
        row.next = 0;

        if next != 0 {
            self.rows[at(next)].prev = prev;
        }
        if prev != 0 {
            self.rows[at(prev)].next = next;
        } else if parent != 0 {
            self.rows[at(parent)].child = next;
        } else if away != 0 {
            self.away_first = next;
        }
        if self.sweep_from == link(id) {
            self.sweep_from = next;
        }
        let index = id % ROWS;
        self.programs[id / ROWS].unseen[index / 64] &= !(1 << (index % 64));
        // A task must not run once nobody can end it any more.
        if depth == 0 && is_kind(object, Kind::Task) {
            self.end_task(index_of(object), 0);
        }
        self.tell_cancelled(id, object);
    }

    /// One small piece of clean-up: cancel one copy of a dead row, or free the row
    /// if no copies are left.
    pub(crate) fn clean_row(&mut self) {
        let id = at(self.dead);
        let row = &self.rows[id];
        if row.child != 0 {
            // Goes in front, because a row must outlast its copies.
            let child = at(row.child);
            self.cancel(child);
            self.rows[child].next = self.dead;
            self.dead = link(child);
            return;
        }
        let Row { depth, giver, next, lent, .. } = *row;
        let object = row.cap.object;
        let worn_out = row.cap.generation == u32::MAX;
        self.dead = next;
        if next == 0 {
            self.dead_last = 0;
        }
        if depth == 0 {
            self.destroy(object, lent != 0);
        }
        let program = id / ROWS;
        let owner = &mut self.programs[program];
        owner.rows_held -= 1;
        if giver == 0 {
            owner.own_rows -= 1;
        } else {
            self.gifts[at(giver)][program] -= 1;
        }
        let row = &mut self.rows[id];
        row.depth = 0;
        row.parent = 0;
        row.away = 0;
        row.lent = 0;
        if worn_out {
            owner.rows_retired += 1;
            row.state = RETIRED;
            row.next = 0;
        } else {
            row.state = FREE;
            row.next = owner.free_row;
            owner.free_row = link(id);
        }
    }

    /// Nobody can reach this thing any more, so give back what it used. If it was `lent`
    /// to other groups, they may not have finished with it.
    fn destroy(&mut self, object: u64, lent: bool) {
        let index = index_of(object);
        if is_kind(object, Kind::Memory) {
            self.throw_away(index, lent);
        } else if is_kind(object, Kind::Task) {
            self.free_task(index);
        } else if is_kind(object, Kind::Channel) {
            self.free_channel(index / 2);
        }
    }
}
