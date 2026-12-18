//! Pretend programs that run on the GPU.

use chos_abi::call::{Call, Status};
use chos_abi::message::Message;
use chos_abi::ring::sealed::{Receiver, Sender};
use chos_kernel::Port;
use cuda_device::debug::globaltimer;

use crate::desk::get;
use crate::layout::{Caller, MOST_HELD, MOST_TIMES, RUN_NS, RunEnd, SPARE_NS};

/// Keeps `window` requests open and checks every answer. With one at a time, it writes
/// down in `times`, if it has such a list, how long each took. If this run is `closing`, it
/// only waits for what is still open.
pub fn call(port: &Port, me: &mut Caller, times: *mut u32, end: &RunEnd, closing: bool) {
    let start = globaltimer();
    let mut requests = Sender::new(&port.requests, me.sent);
    let mut replies = Receiver::new(&port.replies, me.received);
    let mut asked_at = start;
    let mut heard_at = start;
    // What waits must be over before the run is.
    let spare = SPARE_NS + me.habit.waits_us * 1000;
    loop {
        let now = globaltimer();
        let late = closing || now.wrapping_sub(start) > RUN_NS - spare;
        if late && me.open == 0 {
            return; // With nothing open, so that no time includes a pause.
        }
        if now.wrapping_sub(start) > RUN_NS {
            // If others use the GPU as well, the kernel may have started some ms earlier, and
            // then it has ended already. The next run answers. But after half a run without
            // any answer, one was lost.
            if now.wrapping_sub(heard_at) > RUN_NS / 2 && get(&end.stop) == 0 {
                me.stalled += 1;
            }
            return;
        }
        let number = me.sent;
        let bit = 1 << (number % 64);
        if !late && number - me.received < me.habit.window && me.open & bit == 0 {
            let mut request = Message::new(number + 1, Call::Nop as u32, [number, !number, 7]);
            let gives_back = me.habit.takes_memory != 0 && me.holds > 0;
            if me.habit.waits_us != 0 {
                request = Message::new(number + 1, Call::ChannelReceive as u32, [0; 3]);
                request.time_limit_us = me.habit.waits_us;
            } else if gives_back {
                request = Message::new(number + 1, Call::PageFree as u32, [0; 3]);
                request.handle = me.held[(me.holds - 1) as usize % MOST_HELD];
            } else if me.habit.takes_memory != 0 {
                request = Message::new(number + 1, Call::PageAlloc as u32, [1, 0, 0]);
            }
            asked_at = globaltimer();
            if requests.send_alone(&request).is_ok() {
                me.open |= bit;
                me.sent += 1;
                me.holds -= gives_back as u64;
                me.gives_back = me.gives_back & !bit | if gives_back { bit } else { 0 };
            }
        }
        if let Some(reply) = replies.receive_alone() {
            heard_at = globaltimer();
            let took = heard_at.wrapping_sub(asked_at);
            me.wrong += !is_right(me, &reply) as u64;
            me.open &= !(1 << (reply.id.wrapping_sub(1) % 64));
            me.received += 1;
            if !times.is_null() && me.habit.window == 1 && me.timed < MOST_TIMES as u64 {
                // SAFETY: the list is that long, and only this program has it.
                unsafe { *times.add(me.timed as usize) = took as u32 };
                me.timed += 1;
            }
        }
    }
}

/// Is this the one answer to a request that is open?
fn is_right(me: &mut Caller, reply: &Message) -> bool {
    let number = reply.id.wrapping_sub(1);
    if number >= me.sent || me.sent - number > 64 || me.open >> (number % 64) & 1 == 0 {
        return false;
    }
    if me.habit.takes_memory != 0 {
        if me.gives_back >> (number % 64) & 1 != 0 {
            return reply.code == Status::Ok as u32;
        }
        if reply.code == Status::NoSpace as u32 {
            return true; // What it gave back is still being zeroed.
        }
        if reply.code != Status::Ok as u32 || reply.handle == 0 || me.holds >= MOST_HELD as u64 {
            return false;
        }
        me.held[me.holds as usize % MOST_HELD] = reply.handle;
        me.holds += 1;
        return true;
    }
    if me.habit.waits_us != 0 {
        // First come the notices about itself and its friends.
        return reply.code == Status::TimedOut as u32
            || reply.code == Status::Ok as u32 && reply.handle != 0;
    }
    reply.code == Status::Ok as u32
        && reply.args[0] == number
        && reply.args[1] == !number
        && reply.args[2] == 7
}
