//! Reads every table in the kernel and compares it with the model.

use chos_abi::call::Call;
use chos_abi::capability::Handle;
use chos_abi::message::Message;

use super::model::{Dying, Held, Model, State, Thing};
use crate::channel::Ready;
use crate::kernel::{Kernel, LATE_US};
use crate::pages::{DIRTY, OWNED, UNUSED};
use crate::program::{ASKED, ENDING, NEW, NONE, Wait};
use crate::table::{DEAD, FREE, Kind, LIVE, RETIRED, index_of, is_away, is_kind, object};
use crate::{CHANNEL_DEPTH, GIFTS, GUESTS, PROGRAMS, ROWS, TASKS, at, link, task};

macro_rules! check {
    ($right:expr, $($why:tt)+) => { if !$right { return Err(format!($($why)+)); } };
}

impl Kernel {
    /// Where the kernel keeps the thing behind a handle.
    pub(super) fn place_of(&self, program: usize, raw: u64) -> usize {
        let row = Handle::from_u64(raw).index as usize;
        index_of(self.rows[program * ROWS + row].cap.object)
    }

    /// Wears out all unused rows, as if they had been used billions of times.
    pub(super) fn age(&mut self, generation: u32) {
        for row in self.rows.iter_mut().filter(|row| row.state == FREE) {
            row.cap.generation = row.cap.generation.max(generation);
        }
    }
}

/// Counts what is taken, by looking at the tables and not at the kernel's own counts.
pub fn count(kernel: &Kernel) -> Result<Held, String> {
    let pages = kernel.pages.count as usize;
    let mut held = Held { page_taken: vec![false; pages], ..Held::default() };
    let mut dead = 0;
    for program in 0..PROGRAMS {
        let found = &kernel.programs[program];
        held.rows_left[program] = ROWS as u32 - found.rows_touched;
        for row in &kernel.rows[program * ROWS..][..found.rows_touched as usize] {
            match row.state {
                FREE => held.rows_left[program] += 1,
                LIVE | DEAD if row.giver == 0 => held.own[program] += 1,
                LIVE | DEAD => held.gifts[at(row.giver)][program] += 1,
                state => check!(state == RETIRED, "program {program}: a row has state {state}"),
            }
            dead += (row.state == DEAD) as usize;
        }
        let mut free = 0;
        let mut next = found.free_row;
        while next != 0 {
            check!(kernel.rows[at(next)].state == FREE, "row {next} is on the free list");
            check!(at(next) / ROWS == program, "row {next} is on another program's free list");
            free += 1;
            check!(free <= ROWS, "the free rows of {program} go round in a circle");
            next = kernel.rows[at(next)].next;
        }
        let listed = free as u32 + ROWS as u32 - found.rows_touched;
        check!(listed == held.rows_left[program], "program {program} has lost a free row");
    }
    let (mut next, mut listed, mut last) = (kernel.dead, 0, 0);
    while next != 0 {
        check!(kernel.rows[at(next)].state == DEAD, "row {next} is on the dead list");
        listed += 1;
        check!(listed <= dead, "a dead row is listed twice");
        last = next;
        next = kernel.rows[at(next)].next;
    }
    check!(listed == dead, "{dead} dead rows, but {listed} are listed");
    check!(last == kernel.dead_last, "the list of dead rows ends in the wrong place");

    // Blocks must cover the pool exactly, with no gap and no overlap.
    let (mut page, mut free, mut dirty) = (0, 0, 0);
    while page < pages {
        let block = &kernel.pages.pages[page];
        let size = 1 << block.order;
        check!(page % size == 0 && page + size <= pages, "a block at {page} cannot be there");
        match block.state as u32 {
            UNUSED => free += 1,
            state => {
                check!(state == OWNED || state == DIRTY, "page {page} belongs to no block");
                dirty += (state == DIRTY) as usize;
                held.pages[block.owner as usize] += size as u32;
                held.page_taken[page..page + size].fill(true);
            }
        }
        page += size;
    }
    let mut listed = 0;
    let lines = [
        (kernel.pages.dirty_first, kernel.pages.dirty_last),
        (kernel.pages.held_first, kernel.pages.held_last),
    ];
    for (first, end) in lines {
        let (mut next, mut last) = (first, 0);
        while next != 0 {
            let state = kernel.pages.pages[at(next)].state as u32;
            check!(state == DIRTY, "page {next} is not dirty");
            listed += 1;
            check!(listed <= dirty, "a dirty block is listed twice");
            last = next;
            next = kernel.pages.pages[at(next)].next;
        }
        check!(last == end, "a line of dirty blocks ends in the wrong place");
    }
    check!(listed == dirty, "{dirty} dirty blocks, but {listed} are listed");
    let mut listed = 0;
    for order in 0..kernel.pages.free.len() {
        let mut next = kernel.pages.free[order];
        check!((next != 0) == (kernel.pages.sizes >> order & 1 != 0), "size {order} is wrong");
        while next != 0 {
            let block = &kernel.pages.pages[at(next)];
            let fits = block.state == UNUSED as u16 && block.order as usize == order;
            check!(fits, "page {next} is on the wrong free list");
            listed += 1;
            check!(listed <= free, "a free block is listed twice");
            next = block.next;
        }
    }
    check!(listed == free, "{free} free blocks, but {listed} are listed");

    for task in kernel.tasks.iter().filter(|task| task.state != 0) {
        held.tasks[task.program as usize] += 1;
    }
    for channel in kernel.channels.iter().filter(|channel| channel.opener != 0) {
        held.channels[at(channel.opener)] += 1;
    }
    Ok(held)
}

/// Compares everything, after any step.
pub fn check(kernel: &Kernel, model: &mut Model) -> Result<(), String> {
    let held = count(kernel)?;
    check!(kernel.clock == model.clock, "the clock is {}, not {}", kernel.clock, model.clock);

    // The kernel's own counts, and the limits.
    for program in 0..PROGRAMS {
        let found = &kernel.programs[program];
        let limits = &found.limits;
        let gifts: u32 = held.gifts.iter().map(|given| given[program]).sum();
        check!(found.own_rows == held.own[program], "program {program}: wrong count of handles");
        check!(
            found.rows_held == held.own[program] + gifts,
            "program {program}: wrong count of rows"
        );
        check!(found.pages_held == held.pages[program], "program {program}: wrong count of pages");
        check!(found.tasks_held == held.tasks[program], "program {program}: wrong count of tasks");
        check!(
            found.channels_held == held.channels[program],
            "program {program}: wrong count of channels"
        );
        for giver in 0..PROGRAMS + GUESTS {
            let gifts = held.gifts[giver][program];
            check!(kernel.gifts[giver][program] == gifts, "wrong count of gifts");
            check!(gifts <= GIFTS as u32, "too many gifts from {giver} to {program}");
        }
        check!(held.own[program] <= limits.handles, "program {program} has too many handles");
        check!(held.pages[program] <= limits.pages, "program {program} has too many pages");
        check!(held.tasks[program] <= limits.tasks, "program {program} has too many tasks");
        check!(held.channels[program] <= limits.channels, "program {program}: many channels");
        check!(found.waiting <= limits.waits, "program {program} waits for too much");

        let running = model.programs[program].is_some();
        check!(kernel.is_running(program) == running, "is program {program} running?");
        if let Some(expected) = &model.programs[program] {
            check!(found.waiting as usize == expected.waiting(), "wrong count of waiting requests");
            check!(found.time_used == expected.used, "program {program}: wrong time");
            for (age, line) in expected.log.iter().rev().take(crate::LOG_LINES).enumerate() {
                check!(
                    kernel.log_line(program, age) == Some(*line),
                    "program {program}: wrong log"
                );
            }
        } else if found.state == NONE {
            let left = found.rows_held + found.pages_held + found.tasks_held + found.channels_held;
            check!(left == 0, "program {program} left something behind");
        } else {
            check!(found.state == ENDING, "program {program} has state {}", found.state);
        }
    }

    place_gifts(kernel, model)?;
    handles(kernel, model)?;
    things(kernel, model)?;
    in_turn(kernel, model)?;

    // With nothing left to clean up, nothing may be held that nobody has.
    if kernel.is_clean() {
        let alive = model.entries.iter().filter(|entry| entry.alive).count();
        let rows: u32 = kernel.programs.iter().map(|program| program.rows_held).sum();
        check!(alive == rows as usize, "{rows} rows are held for {alive} handles");
        let pages: u64 = memories(model).map(|(_, pages)| pages.next_power_of_two()).sum();
        let taken = held.page_taken.iter().filter(|&&taken| taken).count();
        check!(taken as u64 == pages, "{taken} pages are held, {pages} are in use");
    }
    model.held = held;
    Ok(())
}

/// Memories in use: first page and size.
fn memories(model: &Model) -> impl Iterator<Item = (usize, u64)> {
    model.entries.iter().filter(|entry| entry.alive && entry.parent.is_none()).filter_map(|entry| {
        let Thing::Memory(memory) = entry.thing else { return None };
        Some((model.memories[memory].page?, model.memories[memory].pages))
    })
}

/// Finds out which handle number each new gift got.
pub fn place_gifts(kernel: &Kernel, model: &mut Model) -> Result<(), String> {
    for entry in std::mem::take(&mut model.unplaced) {
        let gift = &model.entries[entry];
        if gift.raw.is_some() || model.programs[gift.owner].is_none() {
            continue;
        }
        let parent = match gift.parent {
            None => 0,
            Some(parent) => {
                let parent = &model.entries[parent];
                let row = parent.raw.expect("a parent with a number") as u32 as usize;
                link(parent.owner * ROWS + row)
            }
        };
        let giver = link(gift.giver.expect("a giver"));
        let first = gift.owner * ROWS;
        let row = (first..first + ROWS).find(|&id| {
            let row = &kernel.rows[id];
            (row.state, row.giver, row.parent, row.label) == (LIVE, giver, parent, gift.label)
                && row.cap.rights.bits() as u64 == gift.rights
                && !model.issued.contains_key(&(gift.owner, kernel.handle_of(id)))
        });
        let Some(row) = row else { return Err("a gift did not arrive".into()) };
        let raw = kernel.handle_of(row);
        model.issued.insert((gift.owner, raw), entry);
        model.entries[entry].raw = Some(raw);
    }
    Ok(())
}

/// A handle works in the kernel exactly if it should.
fn handles(kernel: &Kernel, model: &mut Model) -> Result<(), String> {
    let mut working = 0;
    for (id, row) in kernel.rows.iter().enumerate().filter(|(_, row)| row.state == LIVE) {
        let program = id / ROWS;
        let raw = kernel.handle_of(id);
        let works = kernel.lookup(program, raw).is_ok();
        let known = model.issued.get(&(program, raw)).map(|&entry| (entry, &model.entries[entry]));
        let Some((entry, expected)) = known else {
            return Err(format!("program {program} has handle {raw:x}, which was never issued"));
        };
        check!(works == expected.alive, "program {program}, handle {raw:x}: does it work? {works}");
        let heard = kernel.programs[program].unseen[id % ROWS / 64] >> (id % 64) & 1 == 0;
        if kernel.is_running(program) {
            let expected = !model.unheard[program].contains(&entry);
            check!(heard == expected, "program {program}, handle {raw:x}: is it announced?");
        }
        if !works {
            continue;
        }
        working += 1;
        let place = match expected.thing {
            Thing::Memory(memory) => {
                object(Kind::Memory, model.memories[memory].page.expect("a page"))
            }
            Thing::Task(task) => object(Kind::Task, model.tasks[task].slot.expect("a slot")),
            Thing::Channel(channel, side) => {
                object(Kind::Channel, model.channels[channel].slot.expect("a slot") * 2 + side)
            }
            Thing::Program(program) => object(Kind::Program, program),
        };
        let cap = &row.cap;
        let same = (cap.object, cap.start, cap.length, cap.rights.bits() as u64)
            == (place, expected.start, expected.length, expected.rights);
        check!(same && row.depth == expected.depth, "handle {raw:x} has changed: {cap:?}");
        if let (Thing::Memory(memory), None) = (expected.thing, expected.parent) {
            let found = &kernel.pages.pages[index_of(cap.object)];
            let fits = 1 << found.order == model.memories[memory].pages.next_power_of_two();
            let owned = found.state == OWNED as u16 && found.owner as usize == program;
            check!(fits && owned, "the memory of handle {raw:x} is not its own");
        }
    }
    let alive = model.entries.iter().filter(|entry| entry.alive).count();
    check!(working == alive, "{alive} handles should work, but {working} do");

    // A cancelled gift is no longer announced once it has been cleaned up.
    for program in 0..PROGRAMS {
        let Model { unheard, entries, .. } = model;
        unheard[program].retain(|&entry| {
            let row = entries[entry].raw.expect("a number") as u32 as usize;
            let still = kernel.programs[program].unseen[row / 64] >> (row % 64) & 1 != 0;
            entries[entry].alive || (still && kernel.rows[program * ROWS + row].state == LIVE)
        });
    }
    Ok(())
}

/// Is there a request or a task that could go on, and the kernel does not know? Closing in
/// another group is left out, because the kernel only looks for that now and then.
pub fn nothing_forgotten(kernel: &Kernel, random: bool) -> Result<(), String> {
    // Copies of something that was cancelled hear of it when they are cleaned up.
    let settled = kernel.dead == 0 && kernel.ending_programs == 0;
    let ready = |program: usize, request: &Message, end: Option<u64>| {
        let object = match end {
            _ if request.handle == 0 => {
                let is_random = request.code == Call::Random as u32;
                return if is_random { random } else { kernel.has_unseen(program) };
            }
            Some(object) => object,
            None => return settled, // It was cancelled.
        };
        let index = index_of(object);
        let calls = [Call::Wait as u32, Call::ChannelReceive as u32, Call::ChannelSend as u32];
        if is_away(object) || !calls.contains(&request.code) {
            false // Waits for another group, or for room in the mail to it.
        } else if is_kind(object, Kind::Task) {
            kernel.tasks[index].state == task::ENDED
        } else if !settled || !is_kind(object, Kind::Channel) {
            false
        } else if request.code != Call::ChannelSend as u32 {
            kernel.can_receive(index) != Ok(Ready::NotYet)
        } else {
            let channel = &kernel.channels[index / 2];
            let is_full = channel.count[index % 2] as usize == CHANNEL_DEPTH;
            !is_full
                || index.is_multiple_of(2)
                    && channel.far_away == 0
                    && kernel.far_end_closed(index / 2)
        }
    };
    for program in (0..PROGRAMS).filter(|&program| kernel.is_running(program)) {
        let found = &kernel.programs[program];
        let waits = &found.waits[..found.waiting as usize];
        for (which, wait) in waits.iter().enumerate() {
            let object =
                |handle| kernel.lookup(program, handle).map(|row| kernel.rows[row].cap.object);
            let same = |other: &Wait| {
                (other.request.code, other.object) == (wait.request.code, wait.object)
            };
            let overtakes = wait.request.code != Call::Wait as u32
                && wait.request.code != Call::Random as u32
                && waits[..which].iter().any(same);
            let can_go_on = match wait.state {
                NEW => {
                    kernel.clock >= wait.deadline
                        || !overtakes
                            && ready(program, &wait.request, object(wait.request.handle).ok())
                }
                ASKED => false,
                _ => true,
            };
            let is_marked = found.due >> which & 1 != 0 && kernel.due_programs >> program & 1 != 0;
            // Or its time has come, but that of others as well: one program in each turn.
            let is_late = found.look_at <= kernel.clock && kernel.look_at <= kernel.clock;
            let due = is_marked || is_late && wait.look_at <= kernel.clock;
            check!(
                due || !can_go_on,
                "program {program}: nobody looks at {wait:?} at {}",
                kernel.clock
            );
        }
        check!(found.due >> found.waiting == 0, "program {program}: {:b} due", found.due);
    }
    let puts_off = kernel.clock.saturating_sub(kernel.look_at);
    check!(puts_off < LATE_US, "nobody has looked who is late for {puts_off} us");
    for (index, task) in kernel.tasks.iter().enumerate() {
        if task.state == task::WAITING && kernel.is_running(task.program as usize) {
            let can_go_on = kernel.clock >= task.deadline
                || settled
                    && kernel.can_wake(task.program as usize, task.wait_handle)
                        != Ok(Ready::NotYet);
            let is_late = kernel.clock >= task.deadline && kernel.look_at <= kernel.clock;
            let due = kernel.due_tasks >> index & 1 != 0 || is_late;
            check!(due || !can_go_on, "task {index} sleeps, and nobody looks at it");
        }
    }
    Ok(())
}

/// Cancelled rows are cleaned up in the order they were cancelled, so that nobody can
/// keep others waiting for their memory. Only the copies of a row go before it.
fn in_turn(kernel: &Kernel, model: &mut Model) -> Result<(), String> {
    model.audits += 1;
    let now = model.audits;
    let mut left: Vec<Dying> = Vec::new();
    for dying in std::mem::take(&mut model.dying) {
        let row = &kernel.rows[dying.row];
        if row.state == DEAD && row.cap.generation == dying.generation {
            left.push(dying);
        } else if let Some(older) = left.iter().find(|older| older.since < dying.oldest) {
            return Err(format!("row {} is clean, but not row {}", dying.row, older.row));
        }
    }
    let known: std::collections::HashSet<usize> = left.iter().map(|dying| dying.row).collect();
    for (id, row) in kernel.rows.iter().enumerate() {
        if row.state != DEAD || known.contains(&id) {
            continue;
        }
        let mut oldest = now;
        let mut above = row;
        while above.depth > 0 && above.parent != 0 {
            let parent = at(above.parent);
            let found = left.iter().find(|dying| dying.row == parent);
            oldest = oldest.min(found.map_or(now, |dying| dying.oldest));
            above = &kernel.rows[parent];
        }
        left.push(Dying { row: id, generation: row.cap.generation, since: now, oldest });
    }
    model.dying = left;
    Ok(())
}

fn things(kernel: &Kernel, model: &mut Model) -> Result<(), String> {
    for expected in model.tasks.iter().filter(|task| task.alive) {
        let found = &kernel.tasks[expected.slot.expect("a slot")];
        let same = match expected.state {
            State::Ready => found.state == task::READY,
            State::Running => found.state == task::RUNNING,
            State::Waiting { handle, deadline } => {
                (found.state, found.wait_handle, found.deadline)
                    == (task::WAITING, handle, deadline)
            }
            State::Ended(code) => (found.state, found.exit_code) == (task::ENDED, code),
        };
        check!(same, "a task should be {:?}, not {}", expected.state, found.state);
        check!(found.time_used == expected.used, "a task has the wrong time");
        check!(found.program as usize == expected.owner, "a task has the wrong owner");
    }
    for expected in model.channels.iter().filter(|channel| channel.alive) {
        let found = &kernel.channels[expected.slot.expect("a slot")];
        check!(found.opener == link(expected.opener), "a channel has the wrong owner");
        for side in 0..2 {
            let queue = &expected.queues[side];
            check!(found.count[side] as usize == queue.len(), "a channel lost a message");
            for (i, words) in queue.iter().enumerate() {
                let slot = (found.first[side] as usize + i) % crate::CHANNEL_DEPTH;
                check!(found.words[side][slot] == *words, "a channel changed a message");
            }
        }
    }
    let free = kernel.free_tasks.count_ones() as usize;
    let used = kernel.tasks.iter().filter(|task| task.state != 0).count();
    check!(free + used == TASKS, "a task slot is lost");
    let free = kernel.free_channels.count_ones() as usize;
    let used = kernel.channels.iter().filter(|channel| channel.opener != 0).count();
    check!(free + used == kernel.channels.len(), "a channel slot is lost");
    Ok(())
}
