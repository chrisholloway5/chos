//! A small server with a copy of itself in every lane. It is here to give the network
//! something to do, and it runs on the GPU and on the processor.

use chos_firewall::{Firewall, Program};
use chos_net::lanes::{Common, Frame, Lane, Marks, sort};
use chos_net::network::{CONNECTIONS, Handle};

pub const SERVER: Program = Program(20);
pub const PORT: u16 = 80;
/// Frames that one lane can send in one go.
pub const OUTPUT: usize = 64;

/// What the visitors want.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Plan {
    /// Bytes that a visitor sends, and bytes that he gets back.
    pub request: u32,
    pub reply: u32,
    pub now: u64,
}

/// All zero is a server that has not begun.
#[repr(C)]
pub struct Server {
    open: [u32; CONNECTIONS],
    handles: [[u32; 2]; CONNECTIONS],
    got: [u32; CONNECTIONS],
    /// A sum over everything that arrived, where the order matters.
    pub sum: u64,
    pub served: u64,
    /// 1 if frames of this batch are left, and the lane needs another turn with it.
    pub unfinished: u64,
}

/// The byte at each place of a reply.
pub fn reply_byte(at: u32) -> u8 {
    (at.wrapping_mul(0x9e37_79b1) >> 24) as u8
}

impl Server {
    /// One turn: look at every connection, and answer whoever has sent everything.
    pub fn act(&mut self, lane: &mut Lane, plan: &Plan) {
        for i in 0..CONNECTIONS {
            if self.open[i] == 0 {
                let Ok(handle) = lane.listen(SERVER, PORT) else { return };
                (self.open[i], self.handles[i], self.got[i]) = (1, handle.parts(), 0);
                continue;
            }
            let handle = Handle::from_parts(self.handles[i]);
            let mut data = [0u8; 1024];
            while let Ok(count) = lane.receive(SERVER, handle, &mut data)
                && count > 0
            {
                for byte in &data[..count] {
                    self.sum = (self.sum.rotate_left(5) ^ *byte as u64).wrapping_mul(0x2722_0a95);
                }
                self.got[i] += count as u32;
            }
            if self.got[i] < plan.request {
                // A visitor who went away early.
                if lane.receive(SERVER, handle, &mut []).is_err() {
                    let _ = lane.forget(SERVER, handle);
                    self.open[i] = 0;
                }
                continue;
            }
            for (at, byte) in data.iter_mut().enumerate() {
                *byte = reply_byte(at as u32);
            }
            let _ = lane.send(SERVER, handle, &data[..plan.reply as usize]);
            let _ = lane.forget(SERVER, handle);
            self.open[i] = 0;
            self.served += 1;
        }
    }
}

/// The work of one lane for one batch of frames. Returns how many it sent.
#[allow(clippy::too_many_arguments)]
pub fn work(
    common: &Common,
    plan: &Plan,
    lane: &mut Lane,
    wall: &mut Firewall,
    server: &mut Server,
    frames: &[Frame],
    marks: &mut Marks,
    output: &mut [Frame],
) -> usize {
    let mut sent = 0;
    lane.begin(common, plan.now);
    server.unfinished = !lane.hear(common, wall, frames, marks, output, &mut sent) as u64;
    server.act(lane, plan);
    lane.finish(common, wall, output, &mut sent);
    sent
}

/// The work for one frame, before all that.
pub fn place(common: &Common, frames: &[Frame], index: usize, marks: &[Marks]) -> bool {
    sort(common, &frames[index], index, marks)
}
