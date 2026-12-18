//! Channels: two small queues between two programs.
//!
//! The program that opens a channel owns it. Its end is the original handle, and the
//! other end is a copy, so closing the first closes both.

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Rights};

use crate::kernel::Kernel;
use crate::table::{Kind, Origin, index_of, object};
use crate::{CHANNEL_DEPTH, CHANNELS, GIFTS, Link, at, link};

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct Channel {
    /// The program that opened it. Zero if this slot is free.
    pub opener: Link,
    /// The far end's handle.
    pub far_row: Link,
    pub far_generation: u32,
    _pad: u32,
    /// The same if it is in another group, or zero.
    pub far_away: u64,
    /// For messages sent by the near (0) and the far (1) end.
    pub first: [u32; 2],
    pub count: [u32; 2],
    pub words: [[[u64; 3]; CHANNEL_DEPTH]; 2],
}

pub(crate) const ALL_CHANNELS: u64 = u64::MAX >> (64 - CHANNELS);

/// The other end of a new channel.
pub(crate) fn far_end(near: &Capability) -> Capability {
    Capability { object: near.object + 1, ..*near }
}

const ENDS: Rights = Rights::READ.or(Rights::WRITE).or(Rights::SHARE).or(Rights::REVOKE);

impl Kernel {
    pub(crate) fn has_channel_room(&self, program: usize) -> Result<(), Status> {
        let owner = &self.programs[program];
        if owner.channels_held >= owner.limits.channels || self.free_channels == 0 {
            return Err(Status::NoSpace);
        }
        Ok(())
    }

    /// Makes a channel from `program` to another program here. Returns the near end's
    /// row. The far end arrives there as a gift.
    pub(crate) fn open_channel(
        &mut self,
        program: usize,
        to: usize,
        label: u64,
    ) -> Result<usize, Status> {
        self.has_channel_room(program)?;
        // Look before making anything, so that there is nothing to undo.
        if self.gifts[program][to] >= GIFTS as u32 || !self.has_free_row(to) {
            return Err(Status::NoSpace);
        }
        let near_row = self.new_channel(program)?;
        let near = self.rows[near_row].cap;
        let index = index_of(near.object) / 2;
        let origin = Origin { program: to, giver: link(program), parent: link(near_row), label };
        let far_row = self.new_row(&origin, &far_end(&near))?;
        self.channels[index].far_generation = self.rows[far_row].cap.generation;
        self.channels[index].far_row = link(far_row);
        Ok(near_row)
    }

    /// Makes a channel with only a near end, for which there must be room.
    pub(crate) fn new_channel(&mut self, program: usize) -> Result<usize, Status> {
        let index = self.free_channels.trailing_zeros() as usize;
        let near = Capability {
            issuer: self.issuer,
            object: object(Kind::Channel, index * 2),
            start: 0,
            length: 0,
            generation: 0,
            rights: ENDS,
        };
        let near_row = self.new_row(&Origin::own(program, 0), &near)?;
        self.free_channels &= !(1 << index);
        self.programs[program].channels_held += 1;
        let channel = &mut self.channels[index];
        channel.opener = link(program);
        channel.far_row = 0;
        channel.far_generation = 0;
        channel.far_away = 0;
        channel.first = [0; 2];
        channel.count = [0; 2];
        Ok(near_row)
    }

    pub(crate) fn free_channel(&mut self, index: usize) {
        let opener = at(self.channels[index].opener);
        self.channels[index].opener = 0;
        self.free_channels |= 1 << index;
        self.far_channels &= !(1 << index);
        self.programs[opener].channels_held -= 1;
    }

    /// Has the far end been given up? The near end cannot be, because everyone who
    /// gets this far holds a handle that depends on it.
    pub(crate) fn far_end_closed(&self, index: usize) -> bool {
        let channel = &self.channels[index];
        channel.far_away == 0 && !self.row_is_live(channel.far_row, channel.far_generation)
    }

    /// Sends from one end. Says no if there is no room yet.
    pub(crate) fn send(&mut self, end: usize, words: &[u64; 3]) -> Result<Ready, Status> {
        let (index, side) = (end / 2, end % 2);
        if side == 0 && self.far_end_closed(index) {
            return Err(Status::StaleHandle);
        }
        let channel = &mut self.channels[index];
        let count = channel.count[side];
        if count as usize >= CHANNEL_DEPTH {
            return Ok(Ready::NotYet);
        }
        channel.words[side][(channel.first[side] + count) as usize % CHANNEL_DEPTH] = *words;
        channel.count[side] = count + 1;
        self.tell(object(Kind::Channel, end ^ 1));
        self.look_at_tasks();
        Ok(Ready::Yes)
    }

    /// Is there something to read at this end?
    pub(crate) fn can_receive(&self, end: usize) -> Result<Ready, Status> {
        let (index, side) = (end / 2, end % 2);
        if self.channels[index].count[1 - side] > 0 {
            return Ok(Ready::Yes);
        }
        // What was sent before closing can still be read.
        if side == 0 && self.far_end_closed(index) {
            return Err(Status::StaleHandle);
        }
        Ok(Ready::NotYet)
    }

    /// Takes the oldest message for this end. Call only if `can_receive` said yes.
    pub(crate) fn receive(&mut self, end: usize, words: &mut [u64; 3]) {
        let (index, from) = (end / 2, 1 - end % 2);
        let channel = &mut self.channels[index];
        let first = channel.first[from] as usize;
        *words = channel.words[from][first];
        channel.first[from] = ((first + 1) % CHANNEL_DEPTH) as u32;
        channel.count[from] -= 1;
        self.tell(object(Kind::Channel, end ^ 1)); // There is room again.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ready {
    Yes,
    NotYet,
}
