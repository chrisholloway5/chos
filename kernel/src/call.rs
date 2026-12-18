//! System calls: remembering requests, checking them and doing them.
//!
//! Checks always come in this order: seen before, flags, call number, handle, what
//! the handle is for, its rights, the arguments, room. Arguments a call does not use
//! must be zero, so that they can be given a meaning later.

use chos_abi::call::{Call, Status};
use chos_abi::capability::{Capability, Rights};
use chos_abi::message::{Message, REMEMBERED, WORDS};

use crate::channel::{Ready, far_end};
use crate::group::{Asking, Offer};
use crate::kernel::Kernel;
use crate::program::{ANSWERED, ASKED, NEW, Past, Wait};
use crate::random::Run;
use crate::table::{Kind, Origin, index_of, is_away, is_kind, kind_of, object};
use crate::task::{ENDED, LEVELS};
use crate::{LOG_LINES, MAX_DEPTH, MAX_PAGES, PAGE_BYTES, ROWS, at, link};

/// Why a call has no good answer now.
pub(crate) enum Stop {
    Refused(Status),
    /// It has to wait for something.
    Later,
    /// Another group has been asked, and the request waits for its answer.
    Asked,
}

impl From<Status> for Stop {
    fn from(status: Status) -> Self {
        Stop::Refused(status)
    }
}

type Done = Result<(), Stop>;

/// Can another program notice this call? Then whatever its caller wrote before it must
/// be there when it does. That takes a fence, which is slow, so the others have none.
pub fn reaches_others(code: u32) -> bool {
    !matches!(
        Call::from_u32(code),
        Some(Call::Nop | Call::ClockRead | Call::Log | Call::Random | Call::PageAlloc)
            | Some(Call::HandleNarrow | Call::ChannelReceive | Call::Wait)
    )
}

fn refuse(status: Status) -> Done {
    Err(Stop::Refused(status))
}

/// `==` on whole arrays is not supported on the GPU yet.
fn same_words(a: &[u64; WORDS], b: &[u64; WORDS]) -> bool {
    for (a, b) in a.iter().zip(b) {
        if a != b {
            return false;
        }
    }
    true
}

fn unused(args: &[u64]) -> Result<(), Status> {
    for &arg in args {
        if arg != 0 {
            return Err(Status::BadArgument);
        }
    }
    Ok(())
}

fn rights(bits: u64) -> Result<Rights, Status> {
    if bits > u32::MAX as u64 {
        return Err(Status::BadArgument);
    }
    Rights::from_bits(bits as u32).ok_or(Status::BadArgument)
}

/// Completes a reply, and gives back what to remember of it.
#[inline(always)]
fn result(status: Status, reply: &mut Message) -> (u32, u64, [u64; 3]) {
    reply.code = status as u32;
    if status != Status::Ok {
        reply.handle = 0;
        reply.args = [0; 3];
    }
    (status as u32, reply.handle, reply.args)
}

impl Kernel {
    /// Handles one request. Returns true if there is an answer in `reply`.
    ///
    /// If not, the request is waiting, and its one answer comes later. A program that
    /// has ended gets no answer, and nothing is done for it.
    ///
    /// If [`reaches_others`] says so, there must be a fence before the program can see the
    /// reply. [`Kernel::answer`] says when.
    ///
    /// A GPU thread waits 50 steps for everything it reads, but hardly longer for ten things
    /// at once. So this first reads all it needs, and writes each thing once.
    #[inline(always)]
    pub fn submit(
        &mut self,
        run: &mut Run,
        program: usize,
        request: &Message,
        reply: &mut Message,
    ) -> bool {
        let request = *request;
        let found = &self.programs[program];
        let (seen, last_id) = (found.requests, found.last_id);
        let (waiting, most) = (found.waiting, found.limits.waits);
        if !self.is_running(program) {
            return false;
        }
        *reply = Message::new(request.id, Status::Ok as u32, [0; 3]);
        let words = request.to_words();
        if seen > 0 && request.id <= last_id {
            return self.answer_again(program, &{ words }, reply);
        }
        self.programs[program].requests = seen + 1;
        self.programs[program].last_id = request.id;

        let asking = Asking { program, before: waiting as usize, number: seen, late: false };
        self.made = 0;
        let status = match self.perform(run, &asking, &request, reply) {
            Ok(()) => Status::Ok,
            Err(Stop::Refused(status)) => status,
            Err(Stop::Later) if waiting >= most => Status::NoSpace,
            Err(stop) => {
                *self.past_mut(program, seen) =
                    Past { request: words, code: 0, answered: 0, handle: 0, args: [0; 3] };
                let state = if matches!(stop, Stop::Asked) { ASKED } else { NEW };
                let deadline = self.deadline(request.time_limit_us);
                let object = self.waits_for(program, request.handle);
                let (since, made) = (self.clock, self.made);
                let found = &mut self.programs[program];
                found.waits[waiting as usize] = Wait {
                    request,
                    deadline,
                    since,
                    look_at: u64::MAX,
                    object,
                    number: seen,
                    state,
                    code: 0,
                    args: [0; 3],
                    made,
                };
                found.waiting = waiting + 1;
                self.waiting_programs |= 1 << program;
                if state == NEW {
                    self.rest(program, waiting as usize);
                }
                return false;
            }
        };
        let (code, handle, args) = result(status, reply);
        *self.past_mut(program, seen) = Past { request: words, code, answered: 1, handle, args };
        true
    }

    /// Looks at one waiting request. Returns true if there is now an answer, and then
    /// the requests behind it move up.
    pub(crate) fn poll(
        &mut self,
        run: &mut Run,
        program: usize,
        which: usize,
        reply: &mut Message,
    ) -> bool {
        self.unmark(program, which);
        let wait = self.programs[program].waits[which];
        let Wait { request, deadline, number, .. } = wait;
        if wait.state == ASKED {
            return false; // Not even if its time is up: perhaps it has been done.
        }
        *reply = Message::new(request.id, Status::Ok as u32, [0; 3]);
        let status = if wait.state == ANSWERED {
            reply.args = wait.args;
            if wait.made != 0 {
                reply.handle = self.handle_of(at(wait.made as u32));
            }
            Status::from_u32(wait.code).unwrap_or(Status::Unsupported)
        } else {
            self.made = 0;
            let late = self.clock >= deadline;
            let asking = Asking { program, before: which, number, late };
            match self.perform(run, &asking, &request, reply) {
                Ok(()) => Status::Ok,
                Err(Stop::Refused(status)) => status,
                Err(Stop::Later) if !late => {
                    self.rest(program, which);
                    return false;
                }
                Err(Stop::Later) => Status::TimedOut,
                Err(Stop::Asked) => {
                    self.programs[program].waits[which].state = ASKED;
                    self.programs[program].waits[which].made = self.made;
                    return false;
                }
            }
        };
        self.finish(program, number, status, reply);
        let found = &mut self.programs[program];
        found.waiting -= 1;
        for i in which..found.waiting as usize {
            found.waits[i] = found.waits[i + 1];
        }
        if found.waiting == 0 {
            self.waiting_programs &= !(1 << program);
        }
        self.moved_up(program, which, request.code, wait.object, status == Status::TimedOut);
        true
    }

    /// Writes the result down, both in the reply and for a retry.
    fn finish(&mut self, program: usize, number: u64, status: Status, reply: &mut Message) {
        let (code, handle, args) = result(status, reply);
        // A request that waited long enough may have been pushed out by newer ones.
        if self.programs[program].requests - number > REMEMBERED as u64 {
            return;
        }
        let past = self.past_mut(program, number);
        past.code = code;
        past.answered = 1;
        past.handle = handle;
        past.args = args;
    }

    fn past_of(&self, program: usize, number: u64) -> &Past {
        &self.past[program][number as usize % REMEMBERED]
    }

    fn past_mut(&mut self, program: usize, number: u64) -> &mut Past {
        &mut self.past[program][number as usize % REMEMBERED]
    }

    /// Answers a request whose id is not new, without doing anything.
    fn answer_again(&self, program: usize, words: &[u64; WORDS], reply: &mut Message) -> bool {
        // Ids only go up, so halve the stretch that can hold this one.
        let mut high = self.programs[program].requests - 1;
        let mut low = (high + 1).saturating_sub(REMEMBERED as u64);
        while low < high {
            let middle = (low + high) / 2;
            if self.past_of(program, middle).request[0] < words[0] {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let past = self.past_of(program, low);
        if past.request[0] != words[0] {
            let found = &self.programs[program];
            for wait in &found.waits[..found.waiting as usize] {
                if wait.request.id == words[0] {
                    // Pushed out by newer ones, but still waiting. The answer will come.
                    reply.code = Status::BadArgument as u32;
                    return !same_words(&wait.request.to_words(), words);
                }
            }
            // Too old, or overtaken by a newer one. Either way, it was not done now.
            reply.code = Status::Forgotten as u32;
            return true;
        }
        if !same_words(&past.request, words) {
            reply.code = Status::BadArgument as u32;
            return true;
        }
        if past.answered == 0 {
            return false; // Still waiting. The answer will come.
        }
        reply.code = past.code;
        reply.handle = past.handle;
        reply.args = past.args;
        true
    }

    /// The thing a waiting request is about, or zero for the inbox.
    fn waits_for(&self, program: usize, handle: u64) -> u64 {
        if handle == 0 {
            return 0; // Most often, and the table is far away.
        }
        match self.lookup(program, handle) {
            Ok(row) => self.rows[row].cap.object,
            Err(_) => 0,
        }
    }

    /// Is an earlier request of the same kind still waiting for the same thing?
    fn must_queue(&self, program: usize, before: usize, code: u32, object: u64) -> bool {
        let mut must = false;
        // Looking at all of them is quicker than to stop at the first: see `submit`.
        for wait in &self.programs[program].waits[..before] {
            must |= wait.request.code == code && wait.object == object;
        }
        must
    }

    /// Checks one request and does it.
    ///
    /// The calls that are not inlined get a copy of the request, so that it can stay in the
    /// thread's registers here.
    #[inline(always)]
    fn perform(
        &mut self,
        run: &mut Run,
        asking: &Asking,
        request: &Message,
        reply: &mut Message,
    ) -> Done {
        let &Asking { program, before, .. } = asking;
        if request.flags != 0 {
            return refuse(Status::BadArgument);
        }
        let Some(call) = Call::from_u32(request.code) else {
            return refuse(Status::Unsupported);
        };
        let args = &request.args;
        self.refresh(run, program, request.handle);
        match call {
            Call::Nop => {
                reply.args = *args;
                Ok(())
            }
            Call::PageAlloc => self.page_alloc(program, &{ *request }, reply),
            Call::PageFree => self.page_free(run, program, &{ *request }),
            Call::HandleShare => self.handle_share(run, asking, &{ *request }),
            Call::HandleNarrow => self.handle_narrow(program, &{ *request }, reply),
            Call::HandleRevoke => {
                let row = self.lookup(program, request.handle)?;
                if !self.rows[row].cap.rights.includes(Rights::REVOKE) {
                    return refuse(Status::NotAllowed);
                }
                unused(args)?;
                self.kill(row);
                self.announce(run);
                Ok(())
            }
            Call::HandleClose => {
                // Anyone may let go of what is theirs, without any right.
                let row = self.lookup(program, request.handle)?;
                unused(args)?;
                self.kill(row);
                self.announce(run);
                Ok(())
            }
            Call::TaskStart => self.task_start(program, &{ *request }, reply),
            Call::TaskEnd => {
                let row = self.lookup_as(program, request.handle, Kind::Task, Rights::WRITE)?;
                unused(&args[1..])?;
                if is_away(self.rows[row].cap.object) {
                    return self.ask_home(run, asking, &{ *request }, row);
                }
                self.end_task(index_of(self.rows[row].cap.object), args[0]);
                Ok(())
            }
            Call::Wait => self.wait(run, asking, &{ *request }, reply),
            Call::ChannelOpen => self.channel_open(run, asking, &{ *request }, reply),
            Call::ChannelSend => {
                let row = self.lookup_as(program, request.handle, Kind::Channel, Rights::WRITE)?;
                let channel = self.rows[row].cap.object;
                if self.must_queue(program, before, request.code, channel) {
                    return Err(Stop::Later);
                }
                if is_away(channel) {
                    return self.ask_home(run, asking, &{ *request }, row);
                }
                match self.send(index_of(channel), &{ *args })? {
                    Ready::Yes => Ok(()),
                    Ready::NotYet => Err(Stop::Later),
                }
            }
            Call::ChannelReceive => self.channel_receive(run, asking, &{ *request }, reply),
            Call::ClockRead => {
                unused(&[request.handle])?;
                unused(args)?;
                reply.args[0] = self.clock;
                Ok(())
            }
            Call::Log => {
                unused(&[request.handle])?;
                let time = self.clock;
                let count = self.programs[program].log_count;
                self.log[program][count as usize % LOG_LINES] = [time, args[0], args[1], args[2]];
                self.programs[program].log_count = count + 1;
                Ok(())
            }
            Call::Random => {
                unused(&[request.handle])?;
                unused(args)?;
                let Some(bytes) = self.draw(run) else { return Err(Stop::Later) };
                reply.args = bytes;
                Ok(())
            }
        }
    }

    /// Can this program make one more handle of its own?
    fn has_handle_room(&self, program: usize) -> Result<(), Status> {
        let owner = &self.programs[program];
        if owner.own_rows < owner.limits.handles && self.has_free_row(program) {
            Ok(())
        } else {
            Err(Status::NoSpace)
        }
    }

    /// Argument: how many pages. Answer: how many bytes the new handle covers.
    fn page_alloc(&mut self, program: usize, request: &Message, reply: &mut Message) -> Done {
        unused(&[request.handle])?;
        unused(&request.args[1..])?;
        let pages = request.args[0];
        if pages == 0 {
            return refuse(Status::BadArgument);
        }
        if pages > MAX_PAGES as u64 {
            return refuse(Status::NoSpace);
        }
        self.has_handle_room(program)?;
        let page = self.take_pages(program, pages as u32)?;
        let all = Rights::READ.or(Rights::WRITE).or(Rights::RUN);
        let cap = Capability {
            issuer: self.issuer,
            object: object(Kind::Memory, page),
            start: 0,
            length: pages * PAGE_BYTES,
            generation: 0,
            rights: all.or(Rights::SHARE).or(Rights::REVOKE),
        };
        let row = self.new_row(&Origin::own(program, 0), &cap)?;
        reply.handle = self.handle_of(row);
        reply.args[0] = pages * PAGE_BYTES;
        Ok(())
    }

    /// Only for the handle that came from `PageAlloc`, not for a copy.
    fn page_free(&mut self, run: &Run, program: usize, request: &Message) -> Done {
        let row = self.lookup_as(program, request.handle, Kind::Memory, Rights::REVOKE)?;
        if self.rows[row].depth != 0 {
            return refuse(Status::NotAllowed);
        }
        unused(&request.args)?;
        self.kill(row);
        self.announce(run);
        Ok(())
    }

    /// Arguments: a handle to the program that gets the copy, the rights it gets, and
    /// a label of the sender's choice that the receiver will see.
    #[inline(always)]
    fn handle_share(&mut self, run: &Run, asking: &Asking, request: &Message) -> Done {
        let program = asking.program;
        let [to, wanted, label] = request.args;
        self.refresh(run, program, to);
        let row = self.lookup(program, request.handle)?;
        if !self.rows[row].cap.rights.includes(Rights::SHARE) {
            return refuse(Status::NotAllowed);
        }
        let target_row = self.lookup_as(program, to, Kind::Program, Rights::WRITE)?;
        let away = is_away(self.rows[target_row].cap.object);
        let target = index_of(self.rows[target_row].cap.object);
        if target == program && !away {
            return refuse(Status::BadArgument);
        }
        let wanted = rights(wanted)?;
        let length = self.rows[row].cap.length;
        let copy = self.rows[row].cap.narrow(0, length, wanted)?;
        if away {
            if self.rows[row].depth >= MAX_DEPTH {
                return refuse(Status::NoSpace);
            }
            self.may_ask(run, asking, self.rows[target_row].cap.object)?;
            let offer = Offer { target: target_row, parent: row, cap: copy, label };
            return self.offer(run, asking, &offer);
        }
        let origin = Origin { program: target, giver: link(program), parent: link(row), label };
        self.new_row(&origin, &copy)?;
        Ok(())
    }

    /// Arguments: first byte and length, counted inside this handle, and rights.
    fn handle_narrow(&mut self, program: usize, request: &Message, reply: &mut Message) -> Done {
        let [offset, length, wanted] = request.args;
        let row = self.lookup(program, request.handle)?;
        let wanted = rights(wanted)?;
        let copy = self.rows[row].cap.narrow(offset, length, wanted)?;
        let new = self.new_row(&Origin::own(program, link(row)), &copy)?;
        reply.handle = self.handle_of(new);
        Ok(())
    }

    /// The handle is the memory the code is in. Arguments: where in it to start, a
    /// number for the task itself, and a priority from 0 (least) to 3.
    fn task_start(&mut self, program: usize, request: &Message, reply: &mut Message) -> Done {
        let [offset, argument, priority] = request.args;
        let code = self.lookup_as(program, request.handle, Kind::Memory, Rights::RUN)?;
        if priority >= LEVELS as u64 {
            return refuse(Status::BadArgument);
        }
        let cap = &self.rows[code].cap;
        let position =
            self.place_of_memory(cap.object) + cap.check_access(offset, 1, Rights::RUN)?;
        self.has_handle_room(program)?;
        let task = self.add_task(program, code, position, argument, priority as u32)?;
        let cap = Capability {
            issuer: self.issuer,
            object: object(Kind::Task, task),
            start: 0,
            length: 0,
            generation: 0,
            rights: Rights::READ.or(Rights::WRITE).or(Rights::SHARE).or(Rights::REVOKE),
        };
        let row = self.new_row(&Origin::own(program, 0), &cap)?;
        reply.handle = self.handle_of(row);
        Ok(())
    }

    /// The handle is the other program. Argument: a label that program will see.
    fn channel_open(
        &mut self,
        run: &Run,
        asking: &Asking,
        request: &Message,
        reply: &mut Message,
    ) -> Done {
        let program = asking.program;
        let row = self.lookup_as(program, request.handle, Kind::Program, Rights::WRITE)?;
        let object = self.rows[row].cap.object;
        let to = index_of(object);
        unused(&request.args[1..])?;
        if is_away(object) {
            self.has_channel_room(program)?;
            self.has_handle_room(program)?;
            self.may_ask(run, asking, object)?;
            let near = self.new_channel(program)?;
            let found = self.rows[near].cap;
            // If the other program has no room, this is undone.
            self.made = (found.generation as u64) << 32 | link(near) as u64;
            let (cap, label) = (far_end(&found), request.args[0]);
            return self.offer(run, asking, &Offer { target: row, parent: near, cap, label });
        }
        if to == program {
            return refuse(Status::BadArgument);
        }
        let near = self.open_channel(program, to, request.args[0])?;
        reply.handle = self.handle_of(near);
        Ok(())
    }

    /// Waits until a task has ended, or until a channel (or the inbox, for handle
    /// zero) has something to read. For a task, answers its exit code and the time it
    /// used.
    fn wait(&mut self, run: &Run, asking: &Asking, request: &Message, reply: &mut Message) -> Done {
        let program = asking.program;
        let ready = if request.handle == 0 {
            unused(&request.args)?;
            self.has_unseen(program)
        } else {
            let row = self.lookup(program, request.handle)?;
            let cap = &self.rows[row].cap;
            let (is_task, index) = (is_kind(cap.object, Kind::Task), index_of(cap.object));
            if !is_task && !is_kind(cap.object, Kind::Channel) {
                return refuse(Status::BadArgument);
            }
            if !cap.rights.includes(Rights::READ) {
                return refuse(Status::NotAllowed);
            }
            unused(&request.args)?;
            if is_away(cap.object) {
                return self.ask_home(run, asking, request, row);
            }
            if is_task {
                let task = &self.tasks[index];
                reply.args = [task.exit_code, task.time_used, 0];
                task.state == ENDED
            } else {
                self.can_receive(index)? == Ready::Yes
            }
        };
        if ready { Ok(()) } else { Err(Stop::Later) }
    }

    /// With handle zero, takes a notice from the inbox: a handle that someone gave to
    /// this program, with its label, the giver's number, and the kind of thing.
    #[inline(always)]
    fn channel_receive(
        &mut self,
        run: &Run,
        asking: &Asking,
        request: &Message,
        reply: &mut Message,
    ) -> Done {
        let &Asking { program, before, .. } = asking;
        if request.handle == 0 {
            unused(&request.args)?;
            if !self.has_unseen(program) || self.must_queue(program, before, request.code, 0) {
                return Err(Stop::Later);
            }
            let row = self.take_unseen(program);
            reply.handle = self.handle_of(row);
            let found = &self.rows[row];
            let giver = self.giver_number(program, found.giver);
            reply.args = [found.label, giver, kind_of(found.cap.object)];
            return Ok(());
        }
        let row = self.lookup_as(program, request.handle, Kind::Channel, Rights::READ)?;
        unused(&request.args)?;
        let channel = self.rows[row].cap.object;
        if self.must_queue(program, before, request.code, channel) {
            return Err(Stop::Later);
        }
        if is_away(channel) {
            return self.ask_home(run, asking, request, row);
        }
        if self.can_receive(index_of(channel))? == Ready::NotYet {
            return Err(Stop::Later);
        }
        self.receive(index_of(channel), &mut reply.args);
        Ok(())
    }

    /// Is there a notice in the inbox?
    pub(crate) fn has_unseen(&self, program: usize) -> bool {
        let mut any = 0;
        for &word in &self.programs[program].unseen {
            any |= word;
        }
        any != 0
    }

    /// Takes the next notice. Call only if there is one.
    fn take_unseen(&mut self, program: usize) -> usize {
        let found = &mut self.programs[program];
        // Go round the table, so that no notice waits for ever.
        let mut word = found.unseen_from as usize / 64;
        let mut bits = found.unseen[word] & (u64::MAX << (found.unseen_from % 64));
        while bits == 0 {
            word = (word + 1) % (ROWS / 64);
            bits = found.unseen[word];
        }
        let bit = bits.trailing_zeros() as usize;
        found.unseen[word] &= !(1 << bit);
        let index = word * 64 + bit;
        found.unseen_from = ((index + 1) % ROWS) as u64;
        program * ROWS + index
    }

    /// Checks one access to memory through a handle, as the kernel and its services
    /// must do before every access. Returns the position in the pool, in bytes.
    pub fn check_access(
        &self,
        program: usize,
        handle: u64,
        offset: u64,
        length: u64,
        wanted: Rights,
    ) -> Result<u64, Status> {
        let row = self.lookup_as(program, handle, Kind::Memory, wanted)?;
        let cap = &self.rows[row].cap;
        Ok(self.place_of_memory(cap.object) + cap.check_access(offset, length, wanted)?)
    }
}
