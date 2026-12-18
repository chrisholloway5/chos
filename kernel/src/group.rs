//! Many kernels that work as one. Each serves its own group of programs, on its own GPU
//! threads and with its own tables, and nobody else ever writes in those.
//!
//! Two things cross between groups:
//!
//! - **Boards**, for what is true now. Every group has one. It writes there which of the
//!   rows it lent out are still alive, and everybody may read it. A copy that was given to
//!   another group is checked against these boards at every use. So cancelling needs no
//!   message: one write, and the next use anywhere is refused.
//! - **Mail**, for what has to happen in another group's tables. A group that needs
//!   something done asks, and the request waits for the answer. Whoever does the work
//!   checks the handle again at that moment.
//!
//! A cancelled thing may still be in use by a group that checked it a moment ago. Memory
//! is therefore not zeroed before every group has finished the turn it was in.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use chos_abi::call::{Call, Status};
use chos_abi::capability::{Capability, Rights};
use chos_abi::message::Message;

use crate::call::Stop;
use crate::channel::Ready;
use crate::kernel::Kernel;
use crate::program::{ANSWERED, NEW};
use crate::random::Run;
use crate::table::{Kind, Origin, away, home_of, index_of, is_away, is_kind, local, object};
use crate::task::{ENDED, Piece};
use crate::{GUESTS, Link, MAX_DEPTH, PROGRAMS, ROWS, at, link};

/// The most groups there can be.
pub const GROUPS: usize = 1024;
const BELLS: usize = GROUPS / 64;
/// What one group may have asked of another and not had an answer to.
pub const ASKS: u64 = 8;
/// So many that this queue can never be full: the asks one way, and the answers to the
/// asks the other way.
pub const MAILS: usize = 2 * ASKS as usize;

/// Names a row in any group: its generation, its group and its place there.
pub(crate) type Ref = u64;

const fn refer(group: u32, row: usize, generation: u32) -> Ref {
    (generation as u64) << 32 | (group as u64) << 16 | row as u64
}
const _: () = assert!(PROGRAMS * ROWS <= 1 << 16 && GROUPS <= 1 << 16);

/// One row as others see it.
#[repr(C)]
pub(crate) struct Posted {
    /// The generation that is alive, or zero.
    pub(crate) alive: AtomicU64,
    /// What it is a copy of, or zero.
    parent: AtomicU64,
}

/// What one group says about itself. Only that group writes here, apart from the bells.
/// All zeros is a valid start.
#[repr(C, align(64))]
pub struct Board {
    /// Everything this group was doing when `epoch` got the number before this one is
    /// over. Zero if this group is not running, and so uses nothing.
    passed: AtomicU64,
    /// Used only on the first board. Goes up each time a group wants to know that
    /// everybody has moved on.
    epoch: AtomicU64,
    /// The run that ended last, or zero while one goes on.
    left: AtomicU64,
    _pad: [u64; 5],
    /// For each program, how often it has started and ended: odd while it is running.
    runs: [AtomicU64; PROGRAMS],
    /// One bit for each group that has sent mail.
    pub(crate) bells: [AtomicU64; BELLS],
    pub(crate) rows: [Posted; PROGRAMS * ROWS],
}

/// A letter from one group to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Mail {
    kind: u32,
    /// Which call. In an answer, the status, or [`NOT_YET`].
    pub code: u32,
    /// Who is waiting for the answer: a program and the number of its request.
    token: u64,
    /// The handle that was used, to be checked again. In an answer, the new row.
    by: Ref,
    /// For a gift: what it is a copy of, how deep, and what it allows.
    parent: Ref,
    object: u64,
    start: u64,
    length: u64,
    rights: u32,
    depth: u32,
    label: u64,
    /// The program that gives, and the one that gets.
    giver: u32,
    to: u32,
    args: [u64; 3],
}

impl Board {
    /// For a group that did not [`Kernel::leave`], because it crashed. Only if it is certain
    /// that none of its threads runs any more. Then the others no longer wait for it
    /// before they use memory again that it had borrowed.
    pub fn stopped(&self) {
        fence(Ordering::Release);
        self.passed.store(0, Ordering::Relaxed);
    }
}

const ASK: u32 = 1;
const GIFT: u32 = 2;
const ANSWER: u32 = 3;
const NOT_YET: u32 = u32::MAX;

const MAIL_WORDS: usize = size_of::<Mail>() / 8;
const _: () = assert!(size_of::<Mail>() == 13 * 8);

const NOTHING: Mail = Mail {
    kind: 0,
    code: 0,
    token: 0,
    by: 0,
    parent: 0,
    object: 0,
    start: 0,
    length: 0,
    rights: 0,
    depth: 0,
    label: 0,
    giver: 0,
    to: 0,
    args: [0; 3],
};

/// The mail from one group to one other. All zeros is empty.
#[repr(C, align(64))]
pub struct Post {
    /// Used only by the sender: letters sent, and asks without an answer.
    pub(crate) sent: AtomicU64,
    pub(crate) open: AtomicU64,
    /// Also only for the sender: which request gets the next free place for a question,
    /// since when it could have taken one, and which program tried last.
    line: AtomicU64,
    free_since: AtomicU64,
    tried: AtomicU64,
    /// As on the board.
    pub(crate) left: AtomicU64,
    _pad: [u64; 2],
    /// Used only by the receiver.
    pub(crate) taken: AtomicU64,
    _pad2: [u64; 7],
    pub(crate) slots: [[AtomicU64; 16]; MAILS],
}

/// Where in a slot the number of the letter is, plus one, and the sum over its words.
const NUMBER: usize = 14;
const SUM: usize = 15;

/// Nobody is kept waiting for longer than this by a request that has the next place for a
/// question but does not come for it, because its program does not read its replies.
const PATIENCE_US: u64 = 1000;

/// The number of a letter is written last and read first, with a fence in between. So
/// whoever sees it also sees the whole letter, and the board as it was when the letter
/// was written. The sum is there in case that ever goes wrong. It would not be enough by
/// itself: programs choose some of the words, so they could choose ones that make half a
/// letter look right.
fn seal(position: u64, words: &[u64; MAIL_WORDS]) -> u64 {
    let mut sum = position + 1;
    for word in words {
        sum = (sum ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    }
    sum | 1
}

impl Post {
    /// Puts a letter in. There is always room: see [`MAILS`].
    fn put(&self, mail: &Mail) {
        // SAFETY: a letter is plain numbers without padding, and just this many.
        let words = unsafe { core::ptr::from_ref(mail).cast::<[u64; MAIL_WORDS]>().read() };
        let sent = self.sent.load(Ordering::Relaxed);
        let slot = &self.slots[sent as usize % MAILS];
        for (to, word) in slot.iter().zip(words) {
            to.store(word, Ordering::Relaxed);
        }
        slot[SUM].store(seal(sent, &words), Ordering::Relaxed);
        fence(Ordering::Release);
        slot[NUMBER].store(sent + 1, Ordering::Relaxed);
        self.sent.store(sent + 1, Ordering::Relaxed);
    }

    fn take(&self) -> Option<Mail> {
        let taken = self.taken.load(Ordering::Relaxed);
        let slot = &self.slots[taken as usize % MAILS];
        if slot[NUMBER].load(Ordering::Relaxed) != taken + 1 {
            return None;
        }
        fence(Ordering::Acquire);
        let mut words = [0; MAIL_WORDS];
        for (word, from) in words.iter_mut().zip(slot) {
            *word = from.load(Ordering::Relaxed);
        }
        if slot[SUM].load(Ordering::Relaxed) != seal(taken, &words) {
            return None;
        }
        self.taken.store(taken + 1, Ordering::Relaxed);
        // SAFETY: as in `put`. Every field is a number, and any number is valid.
        Some(unsafe { core::ptr::from_ref(&words).cast::<Mail>().read() })
    }
}

/// What all groups share. `outgoing` and `incoming` are the same memory, except in the
/// simulator, which delays the mail. The letters from group `a` to group `b` are at
/// `a * groups + b`.
#[derive(Clone, Copy)]
pub struct World<'a> {
    pub boards: &'a [Board],
    pub outgoing: &'a [Post],
    pub incoming: &'a [Post],
}

/// An empty list. The GPU compiler cannot translate one whose address it knows, so this
/// takes the address of anything.
fn none<T>(anything: usize) -> &'static [T] {
    let start = (anything | (align_of::<T>() - 1)) + 1;
    // SAFETY: an empty list may start anywhere that is aligned and not zero.
    unsafe { core::slice::from_raw_parts(core::ptr::without_provenance(start), 0) }
}

impl World<'static> {
    /// One kernel and no groups.
    pub(crate) fn alone(anything: usize) -> Self {
        World { boards: none(anything), outgoing: none(anything), incoming: none(anything) }
    }
}

impl World<'_> {
    /// Is this row alive, and everything it was copied from, in whatever group?
    ///
    /// A row only ever goes from alive to dead, each time with its own generation, and
    /// so does each run of a program. So it is enough to see all of them alive, and then
    /// to see again that none has changed: all were alive when the second look began.
    /// Because of the fence, that look also sees everything that happened before whatever
    /// made us look.
    fn is_alive(&self, row: Ref) -> bool {
        let mut seen = [(0, 0); MAX_DEPTH as usize + 1];
        let mut count = 0;
        let mut next = row;
        while next != 0 {
            if count == seen.len() {
                return false;
            }
            let Some(run) = self.look(next) else { return false };
            seen[count] = (next, run);
            count += 1;
            next = self.posted(next).parent.load(Ordering::Relaxed);
        }
        fence(Ordering::Acquire);
        for &(row, run) in &seen[..count] {
            if self.look(row) != Some(run) {
                return false;
            }
        }
        count > 0
    }

    /// One look at one row. If it is alive, returns which run of its program that is. A
    /// "no" is final; a "yes" may be old.
    fn look(&self, row: Ref) -> Option<u64> {
        let run =
            self.board(row).runs[(row as u16) as usize / ROWS % PROGRAMS].load(Ordering::Relaxed);
        let alive = self.posted(row).alive.load(Ordering::Relaxed) == row >> 32;
        if alive && run % 2 == 1 { Some(run) } else { None }
    }

    fn posted(&self, row: Ref) -> &Posted {
        &self.board(row).rows[((row as u16) as usize).min(PROGRAMS * ROWS - 1)]
    }

    fn board(&self, row: Ref) -> &Board {
        &self.boards[((row >> 16) as u16 as usize).min(self.boards.len() - 1)]
    }
}

/// Must this group look after its mail or its turn soon? For somebody who has nothing else
/// to do, so that the kernel itself need not look so often. `epoch` is what this saw last.
pub fn has_news(boards: &[Board], group: usize, epoch: &mut u64) -> bool {
    let now = boards[0].epoch.load(Ordering::Relaxed);
    let mut rings = now != *epoch;
    *epoch = now;
    for bell in boards[group].bells.iter().take(boards.len().div_ceil(64)) {
        rings |= bell.load(Ordering::Relaxed) != 0;
    }
    rings
}

/// Are these the states of all groups after one and the same run? Only then do they fit
/// together, and may be saved, or carry on from a copy. The run's number says which.
pub fn saved_together<'a>(
    kernels: impl Iterator<Item = &'a Kernel>,
    boards: &[Board],
    posts: &[Post],
) -> Option<u64> {
    let run = boards.first()?.left.load(Ordering::Relaxed);
    let mut together = run != 0 && posts.len() == boards.len() * boards.len();
    for board in boards {
        together &= board.left.load(Ordering::Relaxed) == run;
    }
    let mut groups = 0;
    for kernel in kernels {
        together &= kernel.left == run && kernel.group == groups;
        groups += 1;
    }
    together &= groups as usize == boards.len();
    for post in posts {
        together &= post.left.load(Ordering::Relaxed) == run;
    }
    if together { Some(run) } else { None }
}

impl Kernel {
    /// This group begins to run. From here on, the others wait for it.
    pub(crate) fn come_back(&mut self, run: &Run) {
        let boards = run.world.boards;
        if boards.is_empty() {
            return;
        }
        let board = &boards[self.group as usize];
        board.left.store(0, Ordering::Relaxed);
        self.passed = boards[0].epoch.load(Ordering::Relaxed) + 1;
        board.passed.store(self.passed, Ordering::Relaxed);
        // Either whoever gives up memory now sees that we run, or we see that it was given
        // up. The same fence is in `move_on`.
        fence(Ordering::SeqCst);
    }

    /// The end of a run. This group uses nothing of the others any more, and they need not
    /// wait for it until it begins again. Not while a piece runs: then it returns false.
    ///
    /// Once all groups have done this, a copy of all kernels, boards, posts and the pool
    /// is a working copy: see [`saved_together`].
    pub fn leave(&mut self, run: &Run) -> bool {
        if self.piece != 0 {
            return false;
        }
        self.left = run.number;
        let boards = run.world.boards;
        if boards.is_empty() {
            return true;
        }
        self.announce_programs(run);
        self.passed = 0;
        let first = self.group as usize * boards.len();
        for post in &run.world.outgoing[first..first + boards.len()] {
            post.left.store(run.number, Ordering::Relaxed);
        }
        fence(Ordering::Release);
        boards[self.group as usize].passed.store(0, Ordering::Relaxed);
        boards[self.group as usize].left.store(run.number, Ordering::Relaxed);
        true
    }

    /// The number of one of this group's programs among all programs.
    pub fn number_of(&self, program: usize) -> usize {
        self.group as usize * PROGRAMS + program
    }

    // Handles that cross.

    /// Looks at the boards if this handle depends on another group, and cancels it here
    /// if it was cancelled there. Comes before every use of a handle.
    #[inline(always)]
    pub(crate) fn refresh(&mut self, run: &Run, program: usize, handle: u64) {
        // Most groups have nothing that depends on another.
        if self.away_first != 0 || self.far_channels != 0 {
            self.refresh_handle(run, program, handle);
        }
    }

    fn refresh_handle(&mut self, run: &Run, program: usize, handle: u64) {
        let Ok(row) = self.lookup(program, handle) else { return };
        self.refresh_row(run, row);
        let object = self.rows[row].cap.object;
        if is_kind(object, Kind::Channel) && !is_away(object) {
            self.refresh_channel(run, index_of(object) / 2);
        }
    }

    fn refresh_row(&mut self, run: &Run, row: usize) {
        let mut top = row;
        while self.rows[top].parent != 0 {
            top = at(self.rows[top].parent);
        }
        let away = self.rows[top].away;
        if away != 0 && !run.world.is_alive(away) {
            self.kill(top);
            self.announce(run);
        }
    }

    /// Notices that the far end of a channel, in another group, was given up.
    fn refresh_channel(&mut self, run: &Run, index: usize) {
        let far = self.channels[index].far_away;
        if far != 0 && !run.world.is_alive(far) {
            self.channels[index].far_away = 0;
            self.far_channels &= !(1 << index);
            self.tell(object(Kind::Channel, 2 * index));
            self.tell(object(Kind::Channel, 2 * index + 1));
            self.look_at_tasks();
        }
    }

    /// Writes the newest cancelled row on the board. Nobody may see it alive any more
    /// once the program that cancelled it has its answer.
    pub(crate) fn announce(&mut self, run: &Run) {
        // A row goes to one end of the list of dead rows when it is cancelled.
        for dead in [self.dead, self.dead_last] {
            if dead != 0 && self.rows[at(dead)].lent == LENT {
                self.rows[at(dead)].lent = WAS_LENT;
                let board = &run.world.boards[self.group as usize];
                board.rows[at(dead)].alive.store(0, Ordering::Relaxed);
            }
        }
    }

    /// Writes on the board which programs are running, if that has changed.
    pub(crate) fn announce_programs(&mut self, run: &Run) {
        if self.announced == self.running_programs || run.world.boards.is_empty() {
            return;
        }
        // Its old rows must be seen dead before a program's number runs again.
        fence(Ordering::Release);
        let runs = &run.world.boards[self.group as usize].runs;
        for (program, count) in runs.iter().enumerate() {
            if (self.announced ^ self.running_programs) >> program & 1 != 0 {
                count.store(count.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
            }
        }
        self.announced = self.running_programs;
    }

    /// Ends a program. Whatever it gave away is refused in every group from here on.
    pub fn end_program_in(&mut self, run: &Run, program: usize) {
        self.end_program(program);
        self.announce_programs(run);
        fence(Ordering::Release);
    }

    /// Puts a row and everything it depends on on the board, so that others can check it.
    fn lend(&mut self, run: &Run, row: usize) -> Ref {
        let board = &run.world.boards[self.group as usize];
        if self.rows[row].lent != LENT {
            // Whoever still reads what was here before must find out that it is gone.
            fence(Ordering::Release);
        }
        let mut next = row;
        while self.rows[next].lent != LENT {
            let found = &mut self.rows[next];
            found.lent = LENT;
            let parent = match found.parent {
                0 => found.away,
                parent => refer(self.group, at(parent), found.parent_generation),
            };
            board.rows[next].parent.store(parent, Ordering::Relaxed);
            board.rows[next].alive.store(found.cap.generation as u64, Ordering::Relaxed);
            if found.parent == 0 {
                break;
            }
            next = at(found.parent);
        }
        refer(self.group, row, self.rows[row].cap.generation)
    }

    // Asking.

    /// Posts a letter and rings the bell.
    fn post(&self, run: &Run, to: usize, mail: &Mail) {
        let groups = run.world.boards.len();
        run.world.outgoing[self.group as usize * groups + to].put(mail);
        // Everything above must be there before the bell is heard.
        fence(Ordering::Release);
        let bit = 1 << (self.group % 64);
        run.world.boards[to].bells[self.group as usize / 64].fetch_or(bit, Ordering::Relaxed);
    }

    /// Takes one of the few places for questions to this group, if there is one. `token`
    /// says for which request, or is zero for an introduction.
    ///
    /// Without a line, a program that always asks first could take every place each time
    /// that some get free. So the first request that finds none gets the next one.
    fn take_place(&self, run: &Run, group: usize, token: u64) -> bool {
        let groups = run.world.boards.len();
        let post = &run.world.outgoing[self.group as usize * groups + group];
        let count = post.open.load(Ordering::Relaxed);
        let is_free = count < ASKS;
        if token != 0 {
            let program = token >> 56;
            let tried = post.tried.load(Ordering::Relaxed);
            post.tried.store(program, Ordering::Relaxed);
            let first = post.line.load(Ordering::Relaxed);
            if first != 0 && first != token && self.is_in_line(first) {
                if !is_free {
                    return false;
                }
                let since = post.free_since.load(Ordering::Relaxed);
                if since == 0 {
                    post.free_since.store(self.clock + 1, Ordering::Relaxed);
                }
                if since == 0 || self.clock + 1 - since < PATIENCE_US {
                    return false;
                }
            }
            if is_free {
                post.line.store(0, Ordering::Relaxed);
            } else if first != token && tried != program {
                // Not straight after another request of the same program, or it would
                // always be next itself.
                post.line.store(token, Ordering::Relaxed);
                post.free_since.store(0, Ordering::Relaxed);
            }
        }
        if is_free {
            post.open.store(count + 1, Ordering::Relaxed);
        }
        is_free
    }

    /// Does this request still wait for a place? If not, it was answered or its time was
    /// up, or its program has ended.
    fn is_in_line(&self, token: u64) -> bool {
        self.find_in_line(token).is_some()
    }

    fn find_in_line(&self, token: u64) -> Option<(usize, usize)> {
        let program = (token >> 56) as usize - 1;
        if !self.is_running(program) {
            return None;
        }
        let found = &self.programs[program];
        for (which, wait) in found.waits[..found.waiting as usize].iter().enumerate() {
            if wait.number == token << 8 >> 8 {
                return if wait.state == NEW { Some((program, which)) } else { None };
            }
        }
        None
    }

    /// There is a free place for a question to this group.
    fn tell_first_in_line(&mut self, run: &Run, group: usize) {
        let groups = run.world.boards.len();
        let post = &run.world.outgoing[self.group as usize * groups + group];
        let first = post.line.load(Ordering::Relaxed);
        if first != 0
            && let Some((program, which)) = self.find_in_line(first)
        {
            self.mark(program, which);
        }
    }

    /// Makes sure that a request can be asked elsewhere and can wait for the answer.
    /// After this, it must be asked.
    pub(crate) fn may_ask(&self, run: &Run, asking: &Asking, object: u64) -> Result<(), Stop> {
        if asking.before >= self.programs[asking.program].limits.waits as usize {
            Err(Stop::Refused(Status::NoSpace)) // Nowhere to wait.
        } else if asking.late || !self.take_place(run, home_of(object), asking.token()) {
            Err(Stop::Later)
        } else {
            Ok(())
        }
    }

    /// Asks the group that has the thing behind `row` to do this call with it.
    pub(crate) fn ask_home(
        &mut self,
        run: &Run,
        asking: &Asking,
        request: &Message,
        row: usize,
    ) -> Result<(), Stop> {
        let object = self.rows[row].cap.object;
        self.may_ask(run, asking, object)?;
        let mail = Mail {
            kind: ASK,
            code: request.code,
            token: asking.token(),
            by: self.lend(run, row),
            object,
            args: request.args,
            ..NOTHING
        };
        self.programs[asking.program].asked += 1;
        self.post(run, home_of(object), &mail);
        Err(Stop::Asked)
    }

    /// Offers a handle to a program in another group. Call after `may_ask`.
    pub(crate) fn offer(&mut self, run: &Run, asking: &Asking, offer: &Offer) -> Result<(), Stop> {
        let to = self.rows[offer.target].cap.object;
        let mut mail = self.gift(run, asking.program, offer);
        mail.token = asking.token();
        mail.by = self.lend(run, offer.target);
        mail.to = index_of(to) as u32;
        self.programs[asking.program].asked += 1;
        self.post(run, home_of(to), &mail);
        Err(Stop::Asked)
    }

    fn gift(&mut self, run: &Run, program: usize, offer: &Offer) -> Mail {
        let cap = &offer.cap;
        Mail {
            kind: GIFT,
            parent: self.lend(run, offer.parent),
            object: away(cap.object, self.group),
            start: cap.start,
            length: cap.length,
            rights: cap.rights.bits(),
            depth: self.rows[offer.parent].depth + 1,
            label: offer.label,
            giver: self.number_of(program) as u32,
            ..NOTHING
        }
    }

    /// Like `introduce`, to the program of another group with this name: see
    /// [`Kernel::name_of`]. It gets the handle if it still runs and has room. Returns false
    /// if the letter could not be sent: try again, best straight after `look_after`.
    pub fn introduce_away(&mut self, run: &Run, about: usize, to: u64, label: u64) -> bool {
        let group = to as u32 as usize / PROGRAMS;
        let owner = &self.programs[about];
        let (itself, generation) = (owner.itself, owner.itself_generation);
        if group >= run.world.boards.len()
            || group == self.group as usize
            || !self.row_is_live(itself, generation)
            || !self.take_place(run, group, 0)
        {
            return false;
        }
        self.announce_programs(run);
        let cap = self.rows[at(itself)].cap;
        let offer = Offer { target: 0, parent: at(itself), cap, label };
        let mut mail = self.gift(run, about, &offer);
        mail.to = to as u32 % PROGRAMS as u32;
        mail.args[0] = to >> 32;
        self.post(run, group, &mail);
        true
    }

    // Answering.

    /// Deals with the mail of one group, if there is any. Returns how many letters.
    pub fn take_mail(&mut self, run: &Run) -> u32 {
        let groups = run.world.boards.len();
        let bells = &run.world.boards[self.group as usize].bells;
        for (word, bell) in bells.iter().enumerate().take(groups.div_ceil(64)) {
            if bell.load(Ordering::Relaxed) != 0 {
                self.rung[word] |= bell.swap(0, Ordering::Relaxed);
            }
        }
        let Some(from) = self.next_rung(groups) else { return 0 };
        // The letters that the bell rang for can be seen from here on.
        fence(Ordering::Acquire);
        self.rung[from / 64] &= !(1 << (from % 64));
        let mut count = 0;
        // The other side cannot have more than this on the way.
        while count < MAILS as u32 {
            let post = &run.world.incoming[from * groups + self.group as usize];
            let Some(mail) = post.take() else { break };
            count += 1;
            if mail.kind == ANSWER {
                let open = &run.world.outgoing[self.group as usize * groups + from].open;
                open.store(open.load(Ordering::Relaxed) - 1, Ordering::Relaxed);
                self.hear(run, &mail);
                self.tell_first_in_line(run, from);
                continue;
            }
            let mut answer = Mail { kind: ANSWER, token: mail.token, ..NOTHING };
            if mail.kind == ASK {
                answer.code = self.do_for(run, &mail, &mut answer.args);
            } else {
                match self.accept(run, &mail) {
                    Ok(row) => answer.by = self.lend(run, row),
                    Err(status) => answer.code = status as u32,
                }
            }
            self.post(run, from, &answer);
        }
        count
    }

    /// The next group whose bell rang, going round so that none has to wait for long.
    fn next_rung(&mut self, groups: usize) -> Option<usize> {
        let words = groups.div_ceil(64);
        let first = self.mail_from as usize;
        for i in 0..=words {
            let mut word = first / 64 + i;
            if word >= words {
                word -= words;
            }
            let mut bits = self.rung[word];
            if i == 0 {
                bits &= u64::MAX << (first % 64);
            }
            if bits != 0 {
                let from = word * 64 + bits.trailing_zeros() as usize;
                self.mail_from = if from + 1 == groups { 0 } else { from as u32 + 1 };
                return Some(from);
            }
        }
        None
    }

    /// Does a call for a program in another group, with something that lives here.
    fn do_for(&mut self, run: &Run, mail: &Mail, args: &mut [u64; 3]) -> u32 {
        // That group has checked the handle, but it may have been cancelled since.
        if !run.world.is_alive(mail.by) {
            return Status::StaleHandle as u32;
        }
        let index = index_of(mail.object);
        let is_channel = is_kind(mail.object, Kind::Channel);
        if is_channel {
            self.refresh_channel(run, index / 2);
        }
        let done = match Call::from_u32(mail.code) {
            Some(Call::ChannelSend) => self.send(index, &mail.args),
            Some(Call::ChannelReceive) => match self.can_receive(index) {
                Ok(Ready::Yes) => {
                    self.receive(index, args);
                    Ok(Ready::Yes)
                }
                other => other,
            },
            Some(Call::TaskEnd) => {
                self.end_task(index, mail.args[0]);
                Ok(Ready::Yes)
            }
            Some(Call::Wait) if is_channel => self.can_receive(index),
            Some(Call::Wait) if self.tasks[index].state == ENDED => {
                *args = [self.tasks[index].exit_code, self.tasks[index].time_used, 0];
                Ok(Ready::Yes)
            }
            Some(Call::Wait) => Ok(Ready::NotYet),
            _ => Err(Status::Unsupported),
        };
        match done {
            Ok(Ready::Yes) => Status::Ok as u32,
            Ok(Ready::NotYet) => NOT_YET,
            Err(status) => status as u32,
        }
    }

    /// Puts a handle from another group in the table of one of our programs.
    fn accept(&mut self, run: &Run, mail: &Mail) -> Result<usize, Status> {
        let program = mail.to as usize % PROGRAMS;
        let known = if mail.by == 0 {
            mail.args[0] == self.programs[program].starts as u64
        } else {
            run.world.is_alive(mail.by)
        };
        if !known || !self.is_running(program) || !run.world.is_alive(mail.parent) {
            return Err(Status::StaleHandle);
        }
        let cap = Capability {
            issuer: self.issuer,
            object: local(mail.object, self.group),
            start: mail.start,
            length: mail.length,
            generation: 0,
            rights: Rights::from_bits(mail.rights).unwrap_or(Rights::NONE),
        };
        let giver = self.guest(program, mail.giver)?;
        let origin = Origin { program, giver, parent: 0, label: mail.label };
        self.new_row_from(&origin, &cap, mail.parent, mail.depth)
    }

    /// The place where gifts from this program of another group are counted. Only a few
    /// such programs can have gifts here at one time.
    fn guest(&mut self, program: usize, giver: u32) -> Result<Link, Status> {
        let mut free = GUESTS;
        for guest in 0..GUESTS {
            if self.gifts[PROGRAMS + guest][program] == 0 {
                free = guest;
            } else if self.programs[program].guests[guest] == giver {
                return Ok(link(PROGRAMS + guest));
            }
        }
        if free == GUESTS {
            return Err(Status::NoSpace);
        }
        self.programs[program].guests[free] = giver;
        Ok(link(PROGRAMS + free))
    }

    /// The number, among all programs, of whoever gave a handle.
    pub(crate) fn giver_number(&self, program: usize, giver: Link) -> u64 {
        let giver = at(giver);
        if giver < PROGRAMS {
            self.number_of(giver) as u64
        } else {
            self.programs[program].guests[giver - PROGRAMS] as u64
        }
    }

    /// Takes in an answer. The request gets it at its program's next turn.
    fn hear(&mut self, run: &Run, mail: &Mail) {
        if mail.token == 0 {
            return; // An introduction.
        }
        let program = (mail.token >> 56) as usize - 1;
        let number = mail.token << 8 >> 8;
        self.programs[program].asked -= 1;
        // If the program has ended, its requests went with it.
        for which in 0..self.programs[program].waiting as usize {
            let wait = &mut self.programs[program].waits[which];
            if wait.number != number {
                continue;
            }
            if mail.code == NOT_YET {
                wait.state = NEW;
                let handle = wait.request.handle;
                if self.lookup(program, handle).is_ok() {
                    self.rest(program, which);
                } else {
                    // Cancelled while the question was out. Nobody will tell us that again.
                    self.mark(program, which);
                }
                return;
            }
            wait.state = ANSWERED;
            wait.code = mail.code;
            wait.args = mail.args;
            let made = wait.made;
            if made != 0 && !self.finish_channel(run, made, mail) {
                let wait = &mut self.programs[program].waits[which];
                wait.code = if mail.code == 0 { Status::StaleHandle as u32 } else { mail.code };
            }
            self.mark(program, which);
            return;
        }
    }

    /// The far end of a new channel has arrived, or not. Returns false if there is no
    /// channel now.
    fn finish_channel(&mut self, run: &Run, near: u64, mail: &Mail) -> bool {
        let row = near as u32;
        if !self.row_is_live(row, (near >> 32) as u32) {
            return false; // Its program cancelled it, by a lucky guess.
        }
        if mail.code != Status::Ok as u32 {
            self.kill(at(row));
            self.announce(run);
            return false;
        }
        let index = index_of(self.rows[at(row)].cap.object) / 2;
        self.channels[index].far_away = mail.by;
        self.far_channels |= 1 << index;
        true
    }

    // Looking after things.

    /// What a kernel in a group does in every turn besides serving its programs.
    pub fn look_after(&mut self, run: &Run) {
        if run.world.boards.is_empty() {
            return;
        }
        self.announce_programs(run);
        self.move_on(run);
        self.take_mail(run);
        self.sweep(run);
    }

    /// Is there more mail that this kernel knows about?
    pub fn has_mail(&self) -> bool {
        for &word in &self.rung {
            if word != 0 {
                return true;
            }
        }
        false
    }

    /// Does memory wait here until all groups have moved on?
    pub fn waits_for_others(&self) -> bool {
        self.pages.held_first != 0
    }

    /// Looks at one handle that came from another group, a different one each time, and
    /// frees its row if it was cancelled there.
    fn sweep(&mut self, run: &Run) {
        if self.sweep_from == 0 {
            self.sweep_from = self.away_first;
        }
        if self.sweep_from == 0 {
            return;
        }
        let row = at(self.sweep_from);
        self.sweep_from = self.rows[row].next;
        if run.world.look(self.rows[row].away).is_none() {
            self.kill(row);
            self.announce(run);
        }
    }

    /// Tells the others that this group is in a new turn, and finds out whether they all
    /// are, if memory is waiting for that.
    fn move_on(&mut self, run: &Run) {
        if self.piece != 0 {
            return; // It may be using memory of another group.
        }
        let boards = run.world.boards;
        let epoch = &boards[0].epoch;
        let now = epoch.load(Ordering::Relaxed) + 1;
        if now != self.passed {
            self.passed = now;
            // After everything this group did, and before everything it does next.
            fence(Ordering::AcqRel);
            boards[self.group as usize].passed.store(now, Ordering::Relaxed);
        }
        if self.pages.held_first == 0 {
            return;
        }
        if self.grace == 0 {
            self.pages.held_until = self.pages.held_last;
            self.grace = epoch.fetch_add(1, Ordering::AcqRel) + 1;
            self.grace_from = 0;
            fence(Ordering::SeqCst); // See `come_back`.
        }
        for _ in 0..8 {
            let Some(board) = boards.get(self.grace_from as usize) else {
                fence(Ordering::Acquire);
                self.grace = 0;
                self.pages.release();
                return;
            };
            let passed = board.passed.load(Ordering::Relaxed);
            if passed != 0 && passed <= self.grace {
                return;
            }
            self.grace_from += 1;
        }
    }

    /// Like `clean`, and keeps the board right. Does not zero any memory: see `dirty`.
    /// Stops early when all that is left waits for others.
    pub fn clean_in(&mut self, run: &Run, units: u32) {
        for _ in 0..units {
            let swept = self.ending_programs != 0 && self.clean_program();
            self.announce(run);
            if self.dead != 0 {
                self.clean_row();
                self.announce(run);
            } else if !swept {
                return;
            }
        }
    }

    /// Like `next_piece`, for a kernel in a group.
    pub fn next_piece_in(&mut self, run: &Run) -> Option<Piece> {
        loop {
            if let Some(index) = self.next_to_wake() {
                // What it waits for may have been cancelled or closed in another group.
                self.wake_from = index as u32; // Even if others are found to be due.
                let task = &self.tasks[index];
                self.refresh(run, task.program as usize, task.wait_handle);
            }
            let piece = self.next_piece()?;
            let task = &self.tasks[piece.task as usize];
            let (code, generation) = (task.code_row, task.code_generation);
            self.refresh_row(run, at(code));
            if self.row_is_live(code, generation) && self.chain_is_live(at(code)) {
                return Some(piece);
            }
            self.put_back(); // It ends when it is chosen again.
        }
    }

    /// Like `check_access`, for a kernel in a group. The position is good until the next
    /// turn of this group.
    pub fn check_access_in(
        &mut self,
        run: &Run,
        program: usize,
        handle: u64,
        offset: u64,
        length: u64,
        wanted: Rights,
    ) -> Result<u64, Status> {
        self.refresh(run, program, handle);
        self.check_access(program, handle, offset, length, wanted)
    }
}

/// In `Row::lent`: on the board and alive, or once there and now cancelled.
pub(crate) const LENT: u32 = 1;
pub(crate) const WAS_LENT: u32 = 2;

/// The request that something is asked for: whose it is, how many of its program's
/// requests were waiting before it, and its number.
pub(crate) struct Asking {
    pub program: usize,
    pub before: usize,
    pub number: u64,
    /// Its time is up, so it must not start anything new elsewhere.
    pub late: bool,
}

impl Asking {
    fn token(&self) -> u64 {
        (self.program as u64 + 1) << 56 | self.number
    }
}

/// A handle for someone in another group: the row of the handle to that program, the row
/// it is a copy of, and what it allows.
pub(crate) struct Offer {
    pub target: usize,
    pub parent: usize,
    pub cap: Capability,
    pub label: u64,
}
