//! What the loader wants to have done between two runs of the GPU: start a program,
//! introduce it to another, end it. The GPU decides where each program goes.

use chos_kernel::{Fresh, Homes, Limits, PROGRAMS, Port, World, find_place};

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Order {
    /// [`START`], [`INTRODUCE`] or [`END`].
    pub kind: u64,
    /// To start: not zero if it runs on the PC. Otherwise the name of a program.
    pub about: u64,
    /// For an introduction: the name of whoever gets the handle.
    pub to: u64,
    /// Zero if it was not done. To start: the name of the new program, plus one.
    pub answer: u64,
    pub limits: Limits,
}

impl Order {
    pub const fn new(kind: u64, about: u64, to: u64) -> Self {
        let (handles, pages, tasks, channels, waits) = (0, 0, 0, 0, 0);
        let limits = Limits { handles, pages, tasks, channels, waits, priority: 0, time_us: 0 };
        Order { kind, about, to, answer: 0, limits }
    }
}

pub const START: u64 = 1;
pub const INTRODUCE: u64 = 2;
pub const END: u64 = 3;
/// More could take too long in one run.
pub const MOST_ORDERS: usize = 32;

/// Where a program with this name lives, and its number there.
pub const fn group_of(name: u64) -> usize {
    name as u32 as usize / PROGRAMS
}

pub const fn program_of(name: u64) -> usize {
    name as usize % PROGRAMS
}

/// Carries out one order, while no group has a turn. `port` says where the queues of a
/// program are, by its place among all and whether it is on the PC. The processor does the
/// same with its own copies.
pub fn carry_out(
    kernels: &mut Homes,
    world: World,
    fresh: &Fresh,
    order: &mut Order,
    port: impl Fn(usize, bool) -> *const Port,
) {
    order.answer = match order.kind {
        START => start(kernels, world, fresh, order, port),
        INTRODUCE => introduce(kernels, world, fresh, order) as u64,
        END => end(kernels, world, fresh, order.about) as u64,
        _ => 0,
    };
}

fn start(
    kernels: &mut Homes,
    world: World,
    fresh: &Fresh,
    order: &Order,
    port: impl Fn(usize, bool) -> *const Port,
) -> u64 {
    let Some(group) = find_place(kernels.iter(), &order.limits) else { return 0 };
    let kernel = &mut kernels[group];
    let mut run = kernel.begin_in(world, fresh);
    let mut answer = 0;
    if let Some(program) = kernel.start_program(&order.limits) {
        // SAFETY: the caller says where there is room for the queues, and nobody else uses
        // them now.
        let port = unsafe { &*port(kernel.number_of(program), order.about != 0) };
        if kernel.open(&mut run, program, port) {
            answer = kernel.name_of(program) + 1;
        } else {
            kernel.end_program_in(&run, program);
        }
    }
    kernel.leave(&run);
    answer
}

/// Does this name belong to a program that runs?
fn runs(kernels: &Homes, name: u64) -> bool {
    let (group, program) = (group_of(name), program_of(name));
    group < kernels.len()
        && kernels[group].is_running(program)
        && kernels[group].name_of(program) == name
}

fn introduce(kernels: &mut Homes, world: World, fresh: &Fresh, order: &Order) -> bool {
    let (about, to) = (order.about, order.to);
    if !runs(kernels, about) || !runs(kernels, to) {
        return false;
    }
    let (group, far) = (group_of(about), group_of(to));
    if group == far {
        return kernels[group].introduce(program_of(about), program_of(to), about).is_ok();
    }
    let run = kernels[group].begin_in(world, fresh);
    let done = kernels[group].introduce_away(&run, program_of(about), to, about);
    if done {
        // Nobody else runs now, so bring the letter and the answer at once.
        let far_run = kernels[far].begin_in(world, fresh);
        while kernels[far].take_mail(&far_run) > 0 {}
        kernels[far].leave(&far_run);
        while kernels[group].take_mail(&run) > 0 {}
    }
    kernels[group].leave(&run);
    done
}

fn end(kernels: &mut Homes, world: World, fresh: &Fresh, name: u64) -> bool {
    if !runs(kernels, name) {
        return false;
    }
    let kernel = &mut kernels[group_of(name)];
    let run = kernel.begin_in(world, fresh);
    kernel.end_program_in(&run, program_of(name));
    kernel.leave(&run);
    true
}
