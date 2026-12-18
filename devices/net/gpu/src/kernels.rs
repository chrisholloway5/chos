//! The half that runs on the GPU. Every start ends well within 100 ms, because Windows
//! resets a GPU that looks stuck for two seconds.

use chos_firewall::Firewall;
use chos_net::Network;
use chos_net::lanes::{Common, Frame, Lane, Marks};
use cuda_device::{cuda_module, kernel, thread};

use crate::replay::{App, Line, Place, replay};
use crate::server::{OUTPUT, Plan, Server, place, work};

#[cuda_module]
pub mod gpu {
    use super::*;

    /// One thread repeats `polls` turns of one PC.
    ///
    /// # Safety
    /// All pointers are valid, and nobody else uses them at the same time.
    #[kernel]
    pub unsafe fn repeat(
        net: *mut Network,
        wall: *mut Firewall,
        app: *mut App,
        lines: *const Line,
        count: u64,
        place: *mut Place,
        polls: u32,
    ) {
        // SAFETY: the caller promises it.
        let (net, wall, app, lines, place) = unsafe {
            let lines = core::slice::from_raw_parts(lines, count as usize);
            (&mut *net, &mut *wall, &mut *app, lines, &mut *place)
        };
        replay(net, wall, app, lines, place, polls);
    }

    /// Each thread finds the lane of one frame.
    ///
    /// # Safety
    /// All pointers are valid, and nobody changes what they point to, except for the
    /// marks, which only this changes.
    #[kernel]
    pub unsafe fn sort(
        common: *const Common,
        frames: *const Frame,
        count: u32,
        marks: *const Marks,
        lanes: u32,
    ) {
        let index = thread::index_1d().get();
        if index >= count as usize {
            return;
        }
        // SAFETY: the caller promises it. The marks are atomic.
        let (common, frames, marks) = unsafe {
            let frames = core::slice::from_raw_parts(frames, count as usize);
            (&*common, frames, core::slice::from_raw_parts(marks, lanes as usize))
        };
        place(common, frames, index, marks);
    }

    /// Each thread does all the work of one lane.
    ///
    /// # Safety
    /// There is room for every thread behind all the pointers with `mut`, and nobody else
    /// uses them at the same time.
    #[allow(clippy::too_many_arguments)]
    #[kernel]
    pub unsafe fn run(
        common: *const Common,
        plan: *const Plan,
        lanes: *mut Lane,
        walls: *mut Firewall,
        servers: *mut Server,
        frames: *const Frame,
        count: u32,
        marks: *mut Marks,
        output: *mut Frame,
        sent: *mut u32,
    ) {
        let i = thread::index_1d().get();
        // SAFETY: the caller promises it, and every thread has its own part.
        unsafe {
            let frames = core::slice::from_raw_parts(frames, count as usize);
            let output = core::slice::from_raw_parts_mut(output.add(i * OUTPUT), OUTPUT);
            *sent.add(i) = work(
                &*common,
                &*plan,
                &mut *lanes.add(i),
                &mut *walls.add(i),
                &mut *servers.add(i),
                frames,
                &mut *marks.add(i),
                output,
            ) as u32;
        }
    }
}
