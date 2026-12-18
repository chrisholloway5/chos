//! Programs on the PC that deal with programs of other groups, through their real queues.
//! What each of them must see does not depend on who is quicker, so every reply is checked.

use std::error::Error;
use std::time::Duration;

use chos_abi::call::{Call, Status};
use chos_abi::capability::Rights;
use chos_abi::message::Message;
use chos_kernel::Limits;

use crate::card::{Card, Setup};
use crate::live::{Live, Work};
use crate::orders::group_of;
use crate::show;

const MEMORY: u64 = 1;
const CHANNEL: u64 = 3;
const PROGRAM: u64 = 4;

type Answer = Result<Message, Box<dyn Error>>;

struct Pair<'a> {
    live: &'a mut Live,
    times: Vec<Duration>,
}

impl Pair<'_> {
    fn ask(&mut self, program: usize, call: Call, handle: u64, args: [u64; 3]) -> Answer {
        let (reply, time) = self.live.ask(program, call, handle, args)?;
        self.times.push(time);
        Ok(reply)
    }

    /// The same, and it must work.
    fn get(&mut self, program: usize, call: Call, handle: u64, args: [u64; 3]) -> Answer {
        let reply = self.ask(program, call, handle, args)?;
        if reply.code != Status::Ok as u32 {
            return Err(format!("program {program}, {call:?} {args:x?}: {reply:?}").into());
        }
        Ok(reply)
    }

    /// The next notice in the inbox must have this label and be of this kind.
    fn gift(&mut self, program: usize, label: u64, kind: u64) -> Result<u64, Box<dyn Error>> {
        let notice = self.get(program, Call::ChannelReceive, 0, [0; 3])?;
        if notice.args[0] != label || notice.args[2] != kind {
            return Err(format!("not {label:x}, {kind}: {notice:?}").into());
        }
        Ok(notice.handle)
    }

    /// One round: `a` opens a channel to `b` and both use it, then `a` lends memory and
    /// takes it back.
    fn round(&mut self, a: usize, b: usize, to_b: u64, label: u64) -> Result<(), Box<dyn Error>> {
        let near = self.get(a, Call::ChannelOpen, to_b, [label, 0, 0])?.handle;
        let far = self.gift(b, label, CHANNEL)?;
        for i in 0..3 {
            for (from, with, to, at) in [(a, near, b, far), (b, far, a, near)] {
                let words = [label, i, !label];
                self.get(from, Call::ChannelSend, with, words)?;
                let heard = self.get(to, Call::ChannelReceive, at, [0; 3])?;
                if heard.args != words {
                    return Err(format!("sent {words:x?}, received {heard:x?}").into());
                }
            }
        }
        let all = Rights::READ.or(Rights::WRITE).or(Rights::SHARE).bits() as u64;
        let memory = self.get(a, Call::PageAlloc, 0, [1, 0, 0])?.handle;
        self.get(a, Call::HandleShare, memory, [to_b, all, label])?;
        let lent = self.gift(b, label, MEMORY)?;
        let read = Rights::READ.bits() as u64;
        self.get(b, Call::HandleNarrow, lent, [0, 8, read])?;
        self.get(a, Call::HandleRevoke, memory, [0; 3])?;
        // From this moment on, in every group.
        for (handle, what) in [(lent, "lent memory"), (far, "a closed channel")] {
            if what == "a closed channel" {
                self.get(a, Call::HandleClose, near, [0; 3])?;
            }
            let call = if handle == lent { Call::HandleNarrow } else { Call::ChannelReceive };
            let args = if handle == lent { [0, 8, read] } else { [0; 3] };
            let reply = self.ask(b, call, handle, args)?;
            if reply.code != Status::StaleHandle as u32 {
                return Err(format!("{what} still works: {reply:?}").into());
            }
        }
        Ok(())
    }
}

/// Eight programs in four groups. Each deals with the next one, which is in another group.
pub fn run(limits: &Limits) -> Result<(), Box<dyn Error>> {
    const PROGRAMS: usize = 8;
    const ROUNDS: u64 = 500;
    let setup = Setup { groups: 4, pages: 256, callers: 8, events: false };
    let mut live = Live::new(Card::start(setup)?, 5);
    live.add(limits, PROGRAMS)?;
    live.introduce(true)?;
    // Others are busy at the same time.
    live.card.add_callers(limits, &[(4, 0); 8])?;
    let mut pair = Pair { live: &mut live, times: vec![] };
    let mut friends = vec![];
    for program in 0..PROGRAMS {
        // First comes the notice about itself, then one from each of the others.
        pair.gift(program, 0, PROGRAM)?;
        let mut next = 0;
        for _ in 1..PROGRAMS {
            let notice = pair.get(program, Call::ChannelReceive, 0, [0; 3])?;
            if notice.args[0] == pair.live.name((program + 1) % PROGRAMS) {
                next = notice.handle;
            }
        }
        friends.push(next);
    }
    pair.times.clear();
    for round in 1..=ROUNDS {
        for (program, &friend) in friends.iter().enumerate() {
            let next = (program + 1) % PROGRAMS;
            pair.round(program, next, friend, round << 8 | program as u64)?;
        }
    }
    let times = std::mem::take(&mut pair.times);
    let names: Vec<_> = (0..PROGRAMS).map(|program| group_of(live.name(program))).collect();
    if (0..PROGRAMS).any(|program| names[program] == names[(program + 1) % PROGRAMS]) {
        return Err(format!("neighbours in the same group: {names:?}").into());
    }
    println!("programs in groups {names:?} deal with their neighbours, {ROUNDS} rounds each");
    show(
        "one request, many of them to another group",
        times.iter().map(|t| t.as_nanos() as u64).collect(),
    );
    live.run(Work::Same(Call::Nop), 10_000, 8)?;
    live.end_all()?;
    live.finish()?;
    println!("  8 busy programs on the GPU had {} right answers", live.card.check_callers()?);
    Ok(())
}
