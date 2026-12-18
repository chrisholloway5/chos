//! One simulated run: programs, a bad connection, a strange clock and many crashes.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use chos_abi::call::Status;
use chos_abi::capability::{Issuer, Rights};
use chos_abi::message::Message;
use chos_abi::ring::SLOTS;
use chos_abi::ring::sealed::{Receiver, Sender};

use super::model::{Model, State};
use super::{
    Chance, Client, OwnKernel, audit, copy_kernel, empty_kernel, empty_pool, fresh, scramble,
};
use crate::kernel::HURRIES;
use crate::{
    BATCH, CLEAN_UNITS, ENOUGH, Fresh, Limits, Outcome, PAGE_BYTES, PAGE_WORDS, PROGRAMS, Port,
    Run, SOURCES, TASKS, WAITS,
};

/// The longest piece a task runs here: far too long, to see what it does to others.
const LONGEST_PIECE: u64 = 60;

/// What happened, to show that a run was not empty.
#[derive(Clone, Copy, Default)]
pub struct Tally {
    pub steps: u64,
    pub requests: u64,
    pub retries: u64,
    /// Replies by `Status` number.
    pub replies: [u64; 10],
    pub pieces: u64,
    pub crashes: u64,
    pub resumes: u64,
    pub accesses: u64,
    pub lost: u64,
}

impl Tally {
    pub fn add(&mut self, other: &Tally) {
        self.steps += other.steps;
        self.requests += other.requests;
        self.retries += other.retries;
        for (mine, other) in self.replies.iter_mut().zip(other.replies) {
            *mine += other;
        }
        self.pieces += other.pieces;
        self.crashes += other.crashes;
        self.resumes += other.resumes;
        self.accesses += other.accesses;
        self.lost += other.lost;
    }
}

/// The outside of one program: the program itself, and its connection.
struct Side {
    client: Client,
    port: Box<Port>,
    /// Sent, but not arrived yet. Messages may be lost, doubled or overtaken here.
    on_the_way: Vec<Message>,
    /// In the queue, as the kernel will see them.
    arrived: VecDeque<Message>,
    sent: u64,
    received: u64,
    /// How many replies the program has read, as far as the kernel can tell.
    read: u64,
    broken: bool,
    /// Turns since it was last served, as long as there was something to do for it.
    unserved: u32,
    /// There was nothing more to do for it after its last turn.
    quiet: bool,
}

struct World {
    chance: Chance,
    kernel: OwnKernel,
    run: Run<'static>,
    /// Which sources of randomness this run has heard from.
    heard: [bool; SOURCES],
    model: Model,
    pool: Vec<AtomicU64>,
    /// Words that programs wrote to, in each page since it was last handed out.
    written: Vec<Vec<usize>>,
    sides: Vec<Option<Side>>,
    now: u64,
    labels: u64,
    few: bool,
    /// Only programs with something to do get a turn, as on the GPU.
    picky: bool,
    /// How many early turns there were since the last regular one.
    early: u16,
    /// Mostly runs tasks, and many of them. In other runs none could ever starve.
    busy: bool,
    /// Programs that ended, with everything they knew.
    ghosts: VecDeque<(usize, Client)>,
    /// Others do the zeroing, as on the GPU. Then this is what they are busy with.
    helpers: bool,
    zeroing: Option<(usize, usize)>,
    /// A word that the running piece wrote to.
    in_use: usize,
    tally: Tally,
}

/// Runs `steps` random steps. An error says what went wrong and when.
pub fn run(seed: u64, steps: u64) -> Result<Tally, String> {
    let mut world = World::new(seed);
    for step in 0..steps {
        let result = world.step().and_then(|()| {
            audit::check(&world.kernel, &mut world.model)?;
            audit::nothing_forgotten(&world.kernel, world.run.has_enough())
        });
        if let Err(why) = result {
            return Err(format!("seed {seed}, step {step}: {why}"));
        }
    }
    world.tally.steps = steps;
    world.close().map_err(|why| format!("seed {seed}, at the end: {why}"))?;
    Ok(world.tally)
}

impl World {
    fn new(seed: u64) -> Self {
        let mut chance = Chance::new(seed);
        let pages = 1 + chance.below(100) as usize;
        let now = chance.any() >> 8;
        let mut kernel = empty_kernel();
        kernel.start(Issuer { machine: 0, boot: 1 + chance.below(9) as u32 }, pages, now);
        if chance.percent(12) {
            kernel.age(u32::MAX - 1 - chance.below(4) as u32);
        }
        let first = some_fresh(&mut chance);
        let mut world = World {
            run: kernel.begin(&first),
            heard: [false; SOURCES],
            kernel,
            model: Model::new(pages, now),
            pool: empty_pool(pages),
            written: vec![Vec::new(); pages],
            sides: (0..PROGRAMS).map(|_| None).collect(),
            now,
            labels: 1,
            few: chance.percent(70),
            picky: chance.percent(50),
            early: 0,
            busy: chance.percent(20),
            ghosts: VecDeque::new(),
            helpers: chance.percent(30),
            zeroing: None,
            in_use: 0,
            tally: Tally::default(),
            chance,
        };
        world.hear(&first);
        world
    }

    /// Notes which sources gave something that can be any good.
    fn hear(&mut self, fresh: &Fresh) {
        self.heard = fresh.seeds.map(|seed| seed.iter().any(|&word| word != seed[0]));
        self.enough();
    }

    fn enough(&mut self) {
        self.model.seeded = self.heard.iter().filter(|&&heard| heard).count() >= ENOUGH as usize;
    }

    /// One source has something new, or is broken.
    fn bring_seed(&mut self) -> Result<(), String> {
        let source = self.chance.below(SOURCES as u64 + 1) as usize;
        let broken = self.chance.percent(30);
        let seed = if broken { [7; 8] } else { fresh(&mut self.chance).seeds[0] };
        let good = !broken && source < SOURCES;
        if self.kernel.seed(&mut self.run, source, &seed) != good {
            return Err(format!("randomness from {source}: taken or not? {good}"));
        }
        if good {
            self.heard[source] = true;
        }
        self.enough();
        Ok(())
    }

    fn step(&mut self) -> Result<(), String> {
        if self.busy && self.chance.percent(70) {
            return self.piece();
        }
        match self.chance.below(1000) {
            0..250 => self.talk(),
            250..480 => self.deliver(),
            480..730 => return self.serve_next(),
            730..790 => self.clean(),
            790..950 => return self.piece(),
            950..960 => return self.arrive(),
            960..962 => self.crash(),
            962..975 => return self.introduce(),
            975..985 => self.resume(),
            985..987 => self.change_clock(),
            987..988 => self.break_queue(),
            988..991 => return self.haunt(),
            991..993 => return self.bring_seed(),
            _ => return self.touch_memory(),
        }
        Ok(())
    }

    fn any(&mut self) -> Option<usize> {
        let running: Vec<_> = (0..PROGRAMS).filter(|&i| self.sides[i].is_some()).collect();
        self.chance.pick(&running).copied()
    }

    /// A program makes a request, or now and then many at once, so that the kernel gets
    /// full batches.
    fn talk(&mut self) {
        let Some(program) = self.any() else { return };
        let count = if self.chance.percent(8) { 2 * BATCH } else { 1 };
        for _ in 0..count {
            self.ask(program);
        }
    }

    /// One new request, or a repeated one.
    fn ask(&mut self, program: usize) {
        let stolen = self.any().and_then(|other| self.sides[other].as_ref()).map(|other| {
            // Something another program holds. It must be useless to this one.
            other.client.any_handle(&mut self.chance)
        });
        let side = self.sides[program].as_mut().expect("running");
        if let Some(stolen) = stolen.filter(|_| self.chance.percent(3)) {
            side.client.overhear(stolen);
        }
        // Give up after a while on answers that were lost.
        let message = if side.client.open.len() > 20 || self.chance.percent(15) {
            self.tally.retries += 1;
            side.client.retry(&mut self.chance)
        } else {
            self.tally.requests += 1;
            Some(side.client.request(&mut self.chance))
        };
        let Some(message) = message else { return };
        match self.chance.below(20) {
            0 => self.tally.lost += 1,
            1 => side.on_the_way.extend([message; 2]),
            _ => side.on_the_way.push(message),
        }
    }

    /// One message, or several, reach the queue.
    fn deliver(&mut self) {
        let Some(program) = self.any() else { return };
        let side = self.sides[program].as_mut().expect("running");
        let count = if self.chance.percent(20) { side.on_the_way.len() } else { 1 };
        for _ in 0..count.min(side.on_the_way.len()) {
            // Mostly in order.
            let first = self.chance.percent(97);
            let which =
                if first { 0 } else { self.chance.below(side.on_the_way.len() as u64) as usize };
            let mut queue = Sender::new(&side.port.requests, side.sent);
            if queue.send(&side.on_the_way[which]).is_err() {
                return; // Full. Try again later.
            }
            side.sent = queue.sent();
            side.arrived.push_back(side.on_the_way.remove(which));
        }
    }

    /// The kernel's own step, for the program whose turn it is.
    fn serve_next(&mut self) -> Result<(), String> {
        self.now = self.now.wrapping_add(self.chance.below(30));
        self.kernel.set_clock(self.now);
        self.model.set_clock(self.now);
        let asks = |program: &usize| {
            let side = self.sides[*program].as_ref();
            side.is_some_and(|side| !self.picky || !side.arrived.is_empty() || side.broken)
        };
        let has_work = |program: &usize| asks(program) || self.kernel.due(*program) != 0;
        let asked: Vec<_> = (0..PROGRAMS).filter(asks).collect();
        let able: Vec<_> = (0..PROGRAMS).filter(has_work).collect();
        let program = if self.picky {
            self.kernel.next_to_serve_of(asked.iter().map(|program| 1 << program).sum())
        } else {
            self.kernel.next_to_serve()
        };
        if able.contains(&program) == able.is_empty() {
            return Err(format!("a turn for {program}, but only {able:?} have something to do"));
        }
        let is_quiet =
            |program: &usize| self.sides[*program].as_ref().is_some_and(|side| side.quiet);
        let quiet = asked.iter().filter(|program| is_quiet(program)).count();
        let is_early = self.early < HURRIES && quiet > 0 && quiet < able.len();
        self.early = if is_early { self.early + 1 } else { 0 };
        if is_early && !(is_quiet(&program) && asked.contains(&program)) {
            return Err(format!("{program} goes before a quiet program"));
        }
        let most = if self.picky { (HURRIES as usize + 1) * PROGRAMS } else { PROGRAMS };
        for other in 0..PROGRAMS {
            let Some(side) = &mut self.sides[other] else { continue };
            let waits = other != program && able.contains(&other);
            side.unserved = if waits { side.unserved + 1 } else { 0 };
            if side.unserved as usize > most {
                return Err(format!("program {other} does not get its turn"));
            }
        }
        if program < PROGRAMS {
            self.serve(program)?;
            if let Some(side) = self.sides[program].as_mut().filter(|_| self.picky) {
                side.quiet = side.arrived.is_empty() && !side.broken;
                self.kernel.served(program, !side.quiet);
            }
        }
        self.clean_up(CLEAN_UNITS);
        Ok(())
    }

    fn serve(&mut self, program: usize) -> Result<(), String> {
        let side = self.sides[program].as_mut().ok_or("the kernel serves a program that ended")?;
        let waiting = self.model.programs[program].as_ref().expect("running").waiting();
        let room = (SLOTS as u64 + side.read - side.received) as usize;
        let expected = side.arrived.len().min(BATCH as usize);
        let mut ends = self.kernel.ends(&side.port, program);
        // Now and then there is only time for a few of the waiting requests.
        let few = self.chance.percent(30);
        let polls = if few { self.chance.below(4) as u32 } else { WAITS as u32 };
        let due = self.kernel.due(program).count_ones();
        let served = self.kernel.serve(&mut self.run, &mut ends, program, polls, BATCH);
        // The kernel looks at the far side of the queue once it has filled it.
        let ended = !self.kernel.is_running(program);
        if ended != side.broken && (ended || side.received >= SLOTS as u64) {
            return Err(format!("program {program}: queue broken {}, ended {ended}", side.broken));
        }
        let enough = !side.broken && waiting + expected <= room;
        // All that wait, or some of those that are due.
        let (least, most) = if polls >= waiting as u32 {
            (waiting as u32, waiting as u32)
        } else {
            (polls.min(due), polls)
        };
        let right = (least..=most).contains(&served.polled) && served.taken == expected as u32;
        if enough && !right {
            return Err(format!("program {program}: {waiting}, {expected} to do, did {served:?}"));
        }

        let mut replies = Receiver::new(&side.port.replies, side.received);
        let mut actual = VecDeque::new();
        while let Some(reply) = replies.receive() {
            self.tally.replies[reply.code as usize % 10] += 1;
            actual.push_back(reply);
        }
        side.received = replies.taken();
        // Some programs are slow to read their replies.
        if self.chance.percent(80) {
            side.read = side.received;
        }
        set_taken(&side.port, if side.broken { u64::MAX } else { side.read });
        let taken: Vec<_> = side.arrived.drain(..served.taken as usize).collect();
        let told = actual.clone();
        self.model.serve(&self.kernel, program, (polls, &served), &taken, &mut actual)?;
        self.look_at_new_memory()?;
        // Before clean-up: a gift may be cancelled in the batch that made it.
        audit::place_gifts(&self.kernel, &mut self.model)?;
        if ended {
            self.gone(program);
            return Ok(());
        }

        for reply in told {
            let side = self.sides[program].as_mut().expect("running");
            if self.chance.percent(5) {
                self.tally.lost += 1; // The program never hears of it.
                continue;
            }
            side.client.learn(&reply);
        }
        Ok(())
    }

    /// New memory must be empty, whoever had it before.
    fn look_at_new_memory(&mut self) -> Result<(), String> {
        for page in std::mem::take(&mut self.model.new_pages) {
            for word in std::mem::take(&mut self.written[page]) {
                if self.pool[word].load(Ordering::Relaxed) != 0 {
                    return Err(format!("page {page} was handed out with old contents"));
                }
            }
        }
        Ok(())
    }

    fn clean(&mut self) {
        // Sometimes a lot, or the pages would nearly always be dirty.
        let most = if self.chance.percent(30) { 2000 } else { 10 };
        let units = self.chance.below(most) as u32;
        self.clean_up(units);
    }

    fn clean_up(&mut self, units: u32) {
        if !self.helpers {
            self.kernel.clean(&self.pool, units);
            return;
        }
        self.kernel.clean(&[], units);
        if let Some((first, words)) = self.zeroing.take() {
            for word in &self.pool[first..first + words] {
                word.store(0, Ordering::Relaxed);
            }
            self.kernel.zeroed(words);
        } else {
            let most = 64 << self.chance.below(12);
            self.zeroing = self.kernel.dirty(most as usize);
        }
    }

    /// Someone still uses the handles of a program that ended, or asks in its name.
    fn haunt(&mut self) -> Result<(), String> {
        let which = self.chance.below(self.ghosts.len().max(1) as u64) as usize;
        let Some((program, client)) = self.ghosts.get_mut(which) else { return Ok(()) };
        let program = *program;
        let handle = client.any_handle(&mut self.chance);
        let found = self.kernel.check_access(program, handle, 0, 1, Rights::NONE);
        let right = match self.model.access(program, handle, 0, 1, 0) {
            Some(expected) => found == expected,
            None => matches!(found, Err(Status::BadHandle | Status::StaleHandle)),
        };
        if !right {
            return Err(format!("program {program} ended, but handle {handle:x} gave {found:?}"));
        }
        if !self.kernel.is_running(program) {
            let request = client.request(&mut self.chance);
            let mut reply = request;
            if self.kernel.submit(&mut self.run, program, &request, &mut reply) {
                return Err(format!("program {program} ended, but got {reply:?}"));
            }
        }
        Ok(())
    }

    /// The scheduler: either a piece starts, or the one that runs ends.
    fn piece(&mut self) -> Result<(), String> {
        if self.model.running.is_some() {
            return self.piece_ends();
        }
        for index in 0..self.model.tasks.len() {
            if !self.model.can_run(index) {
                self.model.tasks[index].passed_over = 0;
            }
        }
        let piece = self.kernel.next_piece();

        // First the changes a scheduler may make on the way: waking and stopping.
        for index in 0..self.model.tasks.len() {
            let task = &self.model.tasks[index];
            if !task.alive {
                continue;
            }
            let found = &self.kernel.tasks[task.slot.expect("a slot")];
            let owner = task.owner;
            if let State::Waiting { handle, deadline } = task.state {
                let due = self.model.would_wake(owner, handle) || self.model.clock >= deadline;
                let woken = found.state != crate::task::WAITING;
                let task = &mut self.model.tasks[index];
                if woken && !due {
                    return Err(format!("a task of {owner} woke up for nothing"));
                }
                task.late = if due && !woken { task.late + 1 } else { 0 };
                if task.late > TASKS as u32 {
                    return Err(format!("a task of {owner} does not wake up"));
                }
                if woken {
                    task.state = State::Ready;
                }
            }
            let ended = found.state == crate::task::ENDED;
            if self.model.tasks[index].state == State::Ready && ended {
                if !self.model.code_is_gone(index) {
                    return Err(format!("a task of {owner} was stopped for no reason"));
                }
                self.model.stopped(index);
            }
        }
        let Some(piece) = piece else {
            // Not even if other tasks had to be stopped first: nobody may lose a turn.
            let missed = (0..self.model.tasks.len()).find(|&index| self.model.can_run(index));
            return missed.map_or(Ok(()), |index| Err(format!("task {index} could run")));
        };
        self.tally.pieces += 1;
        let slot = Some(piece.task as usize);
        let chosen = self.model.tasks.iter().position(|task| task.alive && task.slot == slot);
        let Some(chosen) = chosen else { return Err(format!("{piece:?} does not exist")) };
        let task = &self.model.tasks[chosen];
        if !self.model.can_run(chosen) {
            return Err(format!("{piece:?} may not run: {:?}", task.state));
        }
        let code = &self.model.entries[task.code];
        let position = self.model.access(code.owner, code.raw.expect("known"), task.offset, 1, 4);
        let expected = (task.owner as u32, position, task.argument);
        if (piece.program, Some(Ok(piece.code)), piece.argument) != expected {
            return Err(format!("{piece:?}, expected {expected:?}"));
        }
        // The piece leaves something in its memory, and must find it there at the end.
        let word = (piece.code / 8) as usize;
        self.pool[word].store(self.chance.any() | 1, Ordering::Relaxed);
        self.written[word / PAGE_WORDS].push(word);
        self.in_use = word;
        let task = &mut self.model.tasks[chosen];
        task.state = State::Running;
        task.passed_over = 0;
        self.model.running = Some(chosen);
        Ok(())
    }

    fn piece_ends(&mut self) -> Result<(), String> {
        let index = self.model.running.take().expect("a piece");
        if self.pool[self.in_use].load(Ordering::Relaxed) == 0 {
            return Err("memory was zeroed while a piece was using it".into());
        }
        let used = if self.chance.percent(10) {
            self.chance.below(LONGEST_PIECE + 1)
        } else {
            self.chance.below(21)
        };
        let owner = self.model.tasks[index].owner;
        let outcome = match self.chance.below(if self.busy { 200 } else { 10 }) {
            0 => Outcome::Done(self.chance.below(100)),
            1 | 2 => {
                let handle = match &self.sides[owner] {
                    Some(side) => side.client.any_handle(&mut self.chance),
                    None => 0,
                };
                Outcome::Wait { handle, time_limit_us: self.chance.below(2000) }
            }
            _ => Outcome::More,
        };
        self.kernel.piece_done(used, &outcome);

        let deadline = |limit| match limit {
            0 => u64::MAX,
            limit => self.model.clock + limit,
        };
        let next = match outcome {
            Outcome::More => State::Ready,
            Outcome::Done(code) => State::Ended(code),
            Outcome::Wait { handle, time_limit_us } => {
                State::Waiting { handle, deadline: deadline(time_limit_us) }
            }
        };
        let task = &mut self.model.tasks[index];
        task.used += used;
        task.state = task.stop.map_or(next, State::Ended);
        // Also if the task was cancelled while it ran.
        let charge = self.model.charge(owner, used);
        self.check_fair(charge)
    }

    /// Adds up how long each ready task has been passed over, and compares that with
    /// the longest time that still gives everyone their share.
    fn check_fair(&mut self, used: u64) -> Result<(), String> {
        let model = &mut self.model;
        let weight = |priority: u64| 1u64 << priority;
        let mut all = 0;
        let mut levels = [[0u64; 4]; PROGRAMS];
        for task in model.tasks.iter().filter(|task| task.alive) {
            levels[task.owner][task.level as usize] += 1;
        }
        for (program, levels) in levels.iter().enumerate() {
            if levels.iter().any(|&tasks| tasks > 0)
                && let Some(owner) = &model.programs[program]
            {
                all += weight(owner.limits.priority as u64);
            }
        }
        for task in &mut model.tasks {
            let Some(owner) = model.programs[task.owner].as_ref() else { continue };
            if !task.alive || task.state != State::Ready || owner.used >= owner.limits.time_us {
                task.passed_over = 0;
                continue;
            }
            let mine = &levels[task.owner];
            let in_program: u64 = (0..4).filter(|&i| mine[i] > 0).map(|i| weight(i as u64)).sum();
            let turns = (all / weight(owner.limits.priority as u64) + 1)
                * (in_program / weight(task.level) + 1)
                * (mine[task.level as usize] + 1);
            // Others may have had a piece that was far too long, and things change
            // while it waits, so allow some more.
            let most = 2 * turns * LONGEST_PIECE;
            // Programs come and go, so count which part of the longest time each piece was
            // when it ran.
            task.passed_over += (used << 32) / most;
            if task.passed_over > 1 << 32 {
                return Err(format!("a task of {} waits longer than {most} us", task.owner));
            }
        }
        Ok(())
    }

    /// A new program starts, with limits that are sometimes tiny.
    fn arrive(&mut self) -> Result<(), String> {
        let running = self.sides.iter().flatten().count();
        if self.few && running >= 4 {
            return Ok(());
        }
        let chance = &mut self.chance;
        let large = chance.percent(10);
        let mut limits = Limits {
            handles: if large { 128 } else { chance.below(12) as u32 },
            pages: chance.below(40) as u32,
            tasks: if large { 30 } else { chance.below(4) as u32 },
            channels: if large { 30 } else { chance.below(4) as u32 },
            waits: chance.below(WAITS as u64 + 1) as u32,
            priority: chance.below(4) as u32,
            time_us: if chance.percent(30) { chance.below(500) } else { 100_000 },
        };
        let mut hostile = *chance.pick(&[0, 5, 30, 80]).expect("not empty");
        if self.busy && chance.percent(80) {
            hostile = 0;
            limits = Limits { handles: 20, pages: 8, time_us: 100_000, ..limits };
            limits.tasks = 1 + chance.below(6) as u32;
        }
        let found = self.kernel.start_program(&limits);

        let taken = |of: fn(&Limits) -> u32| -> u32 {
            let programs = self.kernel.programs.iter();
            let held = programs.filter(|program| program.state != crate::program::NONE);
            held.map(|program| of(&program.limits)).sum()
        };
        let Some(number) = found else {
            let full = self.kernel.programs.iter().all(|it| it.state != crate::program::NONE);
            let worn_out = self.model.held.rows_left.contains(&0);
            let too_much = taken(|limits| limits.tasks) + limits.tasks > 64
                || taken(|limits| limits.channels) + limits.channels > 64;
            return if full || worn_out || too_much {
                Ok(())
            } else {
                Err("a program cannot start".into())
            };
        };
        if taken(|limits| limits.tasks) > 64 || taken(|limits| limits.channels) > 64 {
            return Err("programs were promised more than there is".into());
        }
        if self.sides[number].is_some() || self.model.programs[number].is_some() {
            return Err(format!("number {number} was given out twice"));
        }
        self.model.start(number, &limits);
        self.labels += 1;
        let mut client = Client::new(&mut self.chance, self.labels, hostile);
        client.busy = self.busy && hostile == 0;
        self.sides[number] = Some(Side {
            client,
            port: Box::default(),
            on_the_way: Vec::new(),
            arrived: VecDeque::new(),
            sent: 0,
            received: 0,
            read: 0,
            broken: false,
            unserved: 0,
            quiet: false,
        });
        Ok(())
    }

    /// A program stops at any moment, with everything it had still open.
    fn crash(&mut self) {
        if let Some(program) = self.any() {
            self.kernel.end_program(program);
            self.gone(program);
        }
    }

    fn gone(&mut self, program: usize) {
        self.tally.crashes += 1;
        if let Some(side) = self.sides[program].take() {
            self.ghosts.push_back((program, side.client));
        }
        if self.ghosts.len() > 8 {
            self.ghosts.pop_front();
        }
        self.model.end(program);
    }

    fn introduce(&mut self) -> Result<(), String> {
        let (Some(about), Some(to)) = (self.any(), self.any()) else { return Ok(()) };
        if about == to {
            return Ok(());
        }
        self.labels += 1;
        let label = self.labels << 32;
        let expected = self.model.introduce(about, to, label);
        let found = self.kernel.introduce(about, to, label);
        if found == expected { Ok(()) } else { Err(format!("introduction: {found:?}")) }
    }

    /// The kernel stops between two steps and carries on from a copy of its state. What
    /// it did after the copy was made is lost, but it did happen.
    fn resume(&mut self) {
        self.tally.resumes += 1;
        let mut copy = empty_kernel();
        copy_kernel(&self.kernel, &mut copy);
        for _ in 0..self.chance.below(3) {
            let numbers = self.kernel.draw(&mut self.run).into_iter().flatten();
            self.model.drawn.extend(numbers);
        }
        scramble(&mut self.kernel);
        self.kernel = copy;
        if self.chance.percent(80) {
            let fresh = some_fresh(&mut self.chance);
            self.run = self.kernel.begin(&fresh);
            self.hear(&fresh);
        } // Otherwise the helper made a mistake, and goes on with the old run.
    }

    fn change_clock(&mut self) {
        self.now = match self.chance.below(5) {
            0 => self.now.wrapping_sub(self.chance.below(1 << 40)),
            1 => self.now.wrapping_add(self.chance.below(1 << 40)),
            2 => self.chance.any(),
            3 => 0,
            _ => self.now.wrapping_add(self.chance.below(200_000)),
        };
    }

    /// A hostile program writes nonsense into its own queue.
    fn break_queue(&mut self) {
        let Some(program) = self.any() else { return };
        let side = self.sides[program].as_mut().expect("running");
        set_taken(&side.port, u64::MAX);
        side.broken = true;
    }

    /// A program tries to read or write through some handle, and writes if it may.
    fn touch_memory(&mut self) -> Result<(), String> {
        let Some(program) = self.any() else { return Ok(()) };
        let chance = &mut self.chance;
        self.tally.accesses += 1;
        let client = &self.sides[program].as_ref().expect("running").client;
        let handle = client.any_handle(chance);
        let offset = if chance.percent(90) { chance.below(3 * PAGE_BYTES) } else { chance.any() };
        let length = if chance.percent(90) { chance.below(PAGE_BYTES) } else { chance.any() };
        let rights = chance.below(32);
        let wanted = Rights::from_bits(rights as u32).expect("known rights");
        let found = self.kernel.check_access(program, handle, offset, length, wanted);
        let right = match self.model.access(program, handle, offset, length, rights) {
            Some(expected) => found == expected,
            None => matches!(found, Err(Status::BadHandle | Status::StaleHandle)),
        };
        if !right {
            return Err(format!("program {program}, handle {handle:x}: access gave {found:?}"));
        }
        if let Ok(position) = found
            && wanted.includes(Rights::WRITE)
            && length >= 16
        {
            let word = position.div_ceil(8) as usize;
            self.pool[word].store(chance.any(), Ordering::Relaxed);
            self.written[word / PAGE_WORDS].push(word);
        }
        Ok(())
    }

    /// Ends every program. After a limited amount of clean-up nothing may be left.
    fn close(&mut self) -> Result<(), String> {
        if self.model.running.is_some() {
            self.piece_ends()?;
        }
        for program in 0..PROGRAMS {
            if self.sides[program].is_some() {
                self.kernel.end_program(program);
                self.gone(program);
            }
        }
        audit::check(&self.kernel, &mut self.model)?;
        let held = audit::count(&self.kernel)?;
        let rows: u32 = self.kernel.programs.iter().map(|program| program.rows_held).sum();
        let touched: u32 = self.kernel.programs.iter().map(|program| program.rows_touched).sum();
        let pages = held.page_taken.iter().filter(|&&taken| taken).count();
        // Two pieces at most for each row, one to look at each, and the zeroing. The
        // three kinds take turns, so the total can only be a few times larger.
        let words = pages * PAGE_WORDS / crate::ZERO_WORDS;
        let units = 3 * (2 * rows as usize + touched as usize + 2 * PROGRAMS + words);
        if self.helpers {
            // Programs are only finished once their memory is, so go round twice.
            for _ in 0..2 * (pages + 1) {
                self.clean_up(units as u32);
            }
        }
        self.kernel.clean(&self.pool, units as u32);
        audit::check(&self.kernel, &mut self.model)?;
        if !self.kernel.is_clean() {
            return Err(format!("not clean after {units} pieces of work"));
        }
        if self.pool.iter().any(|word| word.load(Ordering::Relaxed) != 0) {
            return Err("free memory has old contents".into());
        }
        Ok(())
    }
}

/// What the helper brings. Its number is always new, but sources can be broken, or say
/// the same as last time.
fn some_fresh(chance: &mut Chance) -> Fresh {
    let mut new = fresh(chance);
    if chance.percent(30) {
        new.seeds = fresh(&mut Chance::new(7)).seeds;
    }
    for seed in &mut new.seeds {
        if chance.percent(25) {
            *seed = [0; 8];
        }
    }
    new
}

/// Writes the first number of the reply queue, which says how much has been read. The
/// queue's own code would not let us lie about it.
pub fn set_taken(port: &Port, taken: u64) {
    let first = (&raw const port.replies).cast::<AtomicU64>();
    // SAFETY: the queue starts with this number, and it is only used as an atomic.
    unsafe { &*first }.store(taken, Ordering::Relaxed);
}
