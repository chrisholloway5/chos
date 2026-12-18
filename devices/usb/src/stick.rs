//! USB sticks and drives.
//!
//! Every stick starts read-only. Writing needs [`Usb::stick_unlock`] with the
//! stick's serial number and the blocks to be written, and everything outside
//! those blocks is refused. Unplugging it, or changing the card in it, locks it
//! again. There is no code here to format or erase a stick.
//!
//! - To read: `stick_read`, wait for `StickDone`, then `stick_get`.
//! - To write: `stick_put`, then `stick_write`, and wait for `StickDone`. After
//!   `StickFailed`, some of the blocks may have been written. The buffer still
//!   holds what was put there, so `stick_write` can simply be called again.
//! - To make writes survive unplugging: `stick_flush` after the last one.
//!
//! Written from the public specifications "USB Mass Storage Class, Bulk-Only
//! Transport", revision 1.0, and the SCSI command sets SPC-4 and SBC-3.

use crate::describe::{Endpoint, Found};
use crate::device::{Device, Life, PipeState, User};
use crate::hid::FREE;
use crate::host::{Fault, Transfer, code};
use crate::layout::*;
use crate::news::{Event, Id, Trouble};
use crate::pipe::REPAIR_AFTER_US;
use crate::ring::NONE;
use crate::{MAX_DEVICES, Usb};
use chos_bus::Bus;

/// A disk that is asleep needs about ten seconds to start turning.
const LIMIT_US: u64 = 30_000_000;
/// Once everything that was asked for has arrived, the status needs no time. QEMU's
/// own stick forgets it once in many thousand times.
const STATUS_LIMIT_US: u64 = 5_000_000;
const ASK_AGAIN_US: u64 = 500_000;
/// Chances for one command before the device is set up again from the start.
const MAX_TRIES: u8 = 3;
const SEND_LEN: u32 = 31;
const STATUS_LEN: u32 = 13;
/// Where answers about the stick itself go, in the page of its input. They must
/// not overwrite what the caller has put in the buffer to be written.
const ANSWER: u32 = 512;
const SEND_MARK: u32 = 0x4342_5355;
const STATUS_MARK: u32 = 0x5342_5355;

pub const SERIAL_LEN: usize = 64;

/// Why a request was not even started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Refusal {
    /// There is no such device, or it is something else.
    NotThere = 1,
    /// It is still working on the last request.
    Busy = 2,
    /// Not ready yet, or there is no card in it.
    NotReady = 3,
    /// No blocks, too many, or outside the stick or the buffer.
    BadRange = 4,
    /// These blocks have not been unlocked.
    ReadOnly = 5,
    /// The stick has a different serial number, or none at all.
    WrongSerial = 6,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickInfo {
    pub blocks: u64,
    pub block_len: u32,
    pub serial: [u8; SERIAL_LEN],
    pub serial_len: usize,
}

/// What we want from the stick.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Task {
    None,
    WhatAreYou,
    AreYouReady,
    /// Why the last command failed.
    WhatWasWrong,
    HowBig,
    HowBigLong,
    Read,
    Write,
    Flush,
}

/// How far the current command has come. Each has three parts: the command
/// itself, the data, and a status.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    Sending,
    Data,
    /// The stick cut the data short. That is allowed, but stops the endpoint.
    DataCut,
    Status,
    /// The same for the status, which may be asked for once more.
    StatusCut,
    StatusAgain,
    /// Everything went wrong. Waiting for a job to reset the stick.
    Wipe,
    /// Reset. Waiting for both endpoints to work again.
    Healing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Good,
    /// The stick answered that it could not do it.
    Failed,
    /// We have lost track of each other.
    Lost,
}

pub(crate) struct Stick {
    /// Device number, or `FREE`.
    pub owner: u8,
    pub interface: u8,
    input: usize,
    output: usize,
    task: Task,
    /// What to go back to after `WhatWasWrong`.
    before: Task,
    stage: Stage,
    tag: u32,
    /// Bytes of data in this command, and how many have arrived.
    length: u32,
    got: u32,
    not_before: u64,
    deadline: u64,
    tries: u8,
    first: u64,
    count: u32,
    /// How much of the buffer holds what was asked for.
    filled: u32,
    blocks: u64,
    block_len: u32,
    serial: [u8; SERIAL_LEN],
    serial_len: usize,
    /// The blocks that may be written. No blocks means locked.
    open_first: u64,
    open_blocks: u64,
}

impl Stick {
    pub const NONE: Stick = Stick {
        owner: FREE,
        interface: 0,
        input: 0,
        output: 0,
        task: Task::None,
        before: Task::None,
        stage: Stage::Idle,
        tag: 0,
        length: 0,
        got: 0,
        not_before: 0,
        deadline: 0,
        tries: 0,
        first: 0,
        count: 0,
        filled: 0,
        blocks: 0,
        block_len: 0,
        serial: [0; SERIAL_LEN],
        serial_len: 0,
        open_first: 0,
        open_blocks: 0,
    };

    /// Waits until its endpoints are repaired, in case it was pulled out.
    pub fn needs_wipe(&self, device: &Device) -> bool {
        self.stage == Stage::Wipe
            && device.pipes[self.input % PIPES].state != PipeState::Broken
            && device.pipes[self.output % PIPES].state != PipeState::Broken
    }

    /// Starts asking what it is.
    pub fn begin(&mut self) {
        self.task = Task::WhatAreYou;
    }

    /// Keeps the serial number, from a text in the form USB uses. One with signs
    /// we cannot compare with certainty counts as having none.
    pub fn set_serial(&mut self, text: &[u8]) {
        self.serial_len = 0;
        if text.len() < 2 || text[1] != 3 {
            return;
        }
        let len = (text[0] as usize).min(text.len()).saturating_sub(2) / 2;
        if len > SERIAL_LEN {
            return;
        }
        let mut i = 0;
        while i < len {
            let letter = text[2 + i * 2];
            if text[3 + i * 2] != 0 || !letter.is_ascii_graphic() && letter != b' ' {
                return;
            }
            self.serial[i] = letter;
            i += 1;
        }
        self.serial_len = len;
    }

    fn lock(&mut self) {
        self.open_first = 0;
        self.open_blocks = 0;
    }

    /// Compares byte by byte, because NVIDIA's compiler cannot compare slices.
    fn is_called(&self, serial: &[u8]) -> bool {
        if serial.is_empty() || serial.len() != self.serial_len || serial.len() > SERIAL_LEN {
            return false;
        }
        let mut i = 0;
        while i < serial.len() {
            if serial[i] != self.serial[i] {
                return false;
            }
            i += 1;
        }
        true
    }

    /// Where the data of the current command goes, or comes from.
    fn data_at(&self, stick: usize) -> u32 {
        match self.task {
            Task::Read | Task::Write | Task::Flush => stick_buffer(stick),
            _ => pipe_buffers(self.owner as usize % MAX_DEVICES, self.input % PIPES) + ANSWER,
        }
    }

    fn may_write(&self) -> bool {
        inside(self.first, self.count as u64, self.open_first, self.open_blocks)
    }

    /// The command for the current task, its length, and how much data it moves.
    fn command(&self) -> ([u8; 16], u8, u32) {
        let mut c = [0; 16];
        match self.task {
            Task::None | Task::AreYouReady => (c, 6, 0),
            Task::WhatAreYou | Task::WhatWasWrong => {
                let (what, len) = if self.task == Task::WhatAreYou { (0x12, 36) } else { (3, 18) };
                c[0] = what;
                c[4] = len;
                (c, 6, len as u32)
            }
            Task::HowBig => {
                c[0] = 0x25;
                (c, 10, 8)
            }
            Task::HowBigLong => {
                c[0] = 0x9e;
                c[1] = 0x10;
                c[13] = 32;
                (c, 16, 32)
            }
            Task::Flush => {
                c[0] = 0x35;
                (c, 10, 0)
            }
            Task::Read | Task::Write => {
                let write = self.task == Task::Write;
                let first = self.first.to_be_bytes();
                let count = self.count.to_be_bytes();
                let bytes = self.count * self.block_len;
                if self.first >> 32 == 0 {
                    c[0] = if write { 0x2a } else { 0x28 };
                    c[2..6].copy_from_slice(&first[4..]);
                    c[7..9].copy_from_slice(&count[2..]);
                    (c, 10, bytes)
                } else {
                    c[0] = if write { 0x8a } else { 0x88 };
                    c[2..10].copy_from_slice(&first);
                    c[10..14].copy_from_slice(&count);
                    (c, 16, bytes)
                }
            }
        }
    }
}

/// Whether some blocks, at least one, all lie inside a range. Written without
/// additions, so that no number can overflow it.
fn inside(first: u64, blocks: u64, range_first: u64, range_blocks: u64) -> bool {
    blocks > 0
        && blocks <= range_blocks
        && first >= range_first
        && first - range_first <= range_blocks - blocks
}

impl<B: Bus> Usb<B> {
    /// The size and serial number of a stick, once it is ready.
    pub fn stick(&self, id: Id) -> Option<StickInfo> {
        let s = &self.sticks[self.find_stick(id).ok()?];
        if s.blocks == 0 {
            return None;
        }
        let (blocks, block_len, serial_len) = (s.blocks, s.block_len, s.serial_len);
        Some(StickInfo { blocks, block_len, serial: s.serial, serial_len })
    }

    /// Allows writes to these blocks and no others. `serial` must be the serial
    /// number of this stick. A refused request leaves the stick locked.
    pub fn stick_unlock(
        &mut self,
        id: Id,
        serial: &[u8],
        first: u64,
        blocks: u64,
    ) -> Result<(), Refusal> {
        let stick = self.find_stick(id)?;
        let s = &mut self.sticks[stick];
        s.lock();
        if !s.is_called(serial) {
            return Err(Refusal::WrongSerial);
        }
        if !inside(first, blocks, 0, s.blocks) {
            return Err(Refusal::BadRange);
        }
        s.open_first = first;
        s.open_blocks = blocks;
        Ok(())
    }

    pub fn stick_lock(&mut self, id: Id) {
        if let Ok(stick) = self.find_stick(id) {
            self.sticks[stick].lock();
        }
    }

    /// Reads up to [`STICK_BUFFER`] bytes.
    pub fn stick_read(&mut self, id: Id, first: u64, count: u32) -> Result<(), Refusal> {
        self.stick_request(id, Task::Read, first, count)
    }

    /// Writes what `stick_put` has put in the buffer.
    pub fn stick_write(&mut self, id: Id, first: u64, count: u32) -> Result<(), Refusal> {
        self.stick_request(id, Task::Write, first, count)
    }

    /// Asks the stick to keep everything that was written, even without power.
    pub fn stick_flush(&mut self, id: Id) -> Result<(), Refusal> {
        self.stick_request(id, Task::Flush, 0, 1)
    }

    /// Four bytes of what was read, numbered from 0.
    pub fn stick_get(&mut self, id: Id, word: u32) -> Result<u32, Refusal> {
        let stick = self.find_stick(id)?;
        let s = &self.sticks[stick];
        if s.task != Task::None {
            return Err(Refusal::Busy);
        }
        if word >= s.filled / 4 {
            return Err(Refusal::BadRange);
        }
        self.bus.load32(stick_buffer(stick) + word * 4).map_err(|_| Refusal::NotThere)
    }

    /// Puts four bytes in the buffer, to be written later.
    pub fn stick_put(&mut self, id: Id, word: u32, value: u32) -> Result<(), Refusal> {
        let stick = self.find_stick(id)?;
        if self.sticks[stick].task != Task::None {
            return Err(Refusal::Busy);
        }
        if word >= STICK_BUFFER / 4 {
            return Err(Refusal::BadRange);
        }
        self.sticks[stick].filled = 0;
        self.bus.store32(stick_buffer(stick) + word * 4, value).map_err(|_| Refusal::NotThere)
    }

    fn find_stick(&self, id: Id) -> Result<usize, Refusal> {
        let device = self.find_device(id);
        let mut i = 0;
        while i < MAX_STICKS {
            if device < MAX_DEVICES && self.sticks[i].owner as usize == device {
                return Ok(i);
            }
            i += 1;
        }
        Err(Refusal::NotThere)
    }

    fn stick_request(&mut self, id: Id, task: Task, first: u64, count: u32) -> Result<(), Refusal> {
        let stick = self.find_stick(id)?;
        let s = &mut self.sticks[stick];
        if s.blocks == 0 {
            return Err(Refusal::NotReady);
        }
        if s.task != Task::None {
            return Err(Refusal::Busy);
        }
        if !inside(first, count as u64, 0, s.blocks) || count > STICK_BUFFER / s.block_len {
            return Err(Refusal::BadRange);
        }
        s.first = first;
        s.count = count;
        if task == Task::Write && !s.may_write() {
            return Err(Refusal::ReadOnly);
        }
        s.filled = 0;
        s.tries = 0;
        s.task = task;
        Ok(())
    }

    /// Takes the interface if it is a stick we can talk to: SCSI commands (6) sent
    /// the simple way (0x50).
    pub(crate) fn claim_stick(&mut self, device: usize, found: &Found) -> bool {
        let simple = found.subclass == 6 && found.protocol == 0x50;
        if !simple || found.input == Endpoint::NONE || found.output == Endpoint::NONE {
            return false;
        }
        let mut i = 0;
        while i < MAX_STICKS && self.sticks[i].owner != FREE {
            i += 1;
        }
        if i == MAX_STICKS || self.pipe_count(device) + 2 > PIPES {
            return false;
        }
        let input = self.add_pipe(device, found.input, User::StickIn(i as u8));
        let output = self.add_pipe(device, found.output, User::StickOut(i as u8));
        if input == PIPES || output == PIPES {
            return false;
        }
        let interface = found.number;
        self.sticks[i] = Stick { owner: device as u8, interface, input, output, ..Stick::NONE };
        true
    }

    /// Both endpoints are in working order and have nothing to do.
    fn stick_is_clear(&self, device: usize, stick: usize) -> bool {
        let s = &self.sticks[stick];
        let pipes = &self.devices[device].pipes;
        let (input, output) = (&pipes[s.input % PIPES], &pipes[s.output % PIPES]);
        input.state == PipeState::Running
            && output.state == PipeState::Running
            && input.waiting == 0
            && output.waiting == 0
    }

    pub(crate) fn step_stick(&mut self, stick: usize, now: u64) -> Result<(), Fault> {
        let device = self.sticks[stick].owner as usize;
        if device >= MAX_DEVICES
            || self.devices[device].life != Life::Live
            || self.sticks[stick].task == Task::None
        {
            return Ok(());
        }
        let s = &mut self.sticks[stick];
        match s.stage {
            Stage::Wipe => Ok(()),
            Stage::Idle if now < s.not_before => Ok(()),
            Stage::Idle => self.stick_send(device, stick, now),
            Stage::DataCut | Stage::StatusCut | Stage::Healing => {
                if !self.stick_is_clear(device, stick) {
                    return Ok(());
                }
                let s = &mut self.sticks[stick];
                match s.stage {
                    Stage::DataCut => s.stage = Stage::Status,
                    Stage::StatusCut => s.stage = Stage::StatusAgain,
                    _ => {
                        self.stick_ended(device, stick, End::Lost, now);
                        return Ok(());
                    }
                }
                self.stick_ask_status(device, stick)
            }
            _ => {
                if now >= s.deadline {
                    self.stick_lost(device, stick);
                }
                Ok(())
            }
        }
    }

    fn stick_send(&mut self, device: usize, stick: usize, now: u64) -> Result<(), Fault> {
        let s = &mut self.sticks[stick];
        if s.task == Task::Write && !s.may_write() {
            // Locked since it was asked for.
            s.task = Task::None;
            let id = self.id(device);
            self.news.push(Event::StickFailed { id, why: Trouble::WriteProtected });
            return Ok(());
        }
        let (command, command_len, length) = s.command();
        s.tag = s.tag.wrapping_add(1);
        s.length = length;
        s.got = 0;
        s.stage = Stage::Sending;
        s.deadline = now + LIMIT_US;

        let incoming = s.task != Task::Write && length != 0;
        let mut bytes = [0; SEND_LEN as usize + 1];
        bytes[0..4].copy_from_slice(&SEND_MARK.to_le_bytes());
        bytes[4..8].copy_from_slice(&s.tag.to_le_bytes());
        bytes[8..12].copy_from_slice(&length.to_le_bytes());
        bytes[12] = (incoming as u8) << 7;
        bytes[14] = command_len;
        bytes[15..31].copy_from_slice(&command);
        let output = s.output;
        let buffer = pipe_buffers(device, output);
        self.copy_out(buffer, &bytes)?;
        self.move_block(device, output, buffer, SEND_LEN)
    }

    fn stick_ask_status(&mut self, device: usize, stick: usize) -> Result<(), Fault> {
        let input = self.sticks[stick].input;
        self.move_block(device, input, pipe_buffers(device, input), STATUS_LEN)
    }

    /// We have lost track. The stick must be reset before it listens again.
    fn stick_lost(&mut self, device: usize, stick: usize) {
        let s = &mut self.sticks[stick];
        s.stage = Stage::Wipe;
        let pipes = &mut self.devices[device].pipes;
        // Whatever is still on its way no longer counts.
        pipes[s.input % PIPES].waiting = 0;
        pipes[s.output % PIPES].waiting = 0;
    }

    /// The stick has been reset. Now both endpoints start afresh as well.
    pub(crate) fn stick_wiped(&mut self, stick: usize) {
        let s = &mut self.sticks[stick];
        let pipes = &mut self.devices[s.owner as usize % MAX_DEVICES].pipes;
        s.stage = Stage::Healing;
        pipes[s.input % PIPES].state = PipeState::Broken;
        pipes[s.output % PIPES].state = PipeState::Broken;
    }

    /// A block has been moved, or not.
    pub(crate) fn stick_transfer(
        &mut self,
        stick: usize,
        pipe: usize,
        t: Transfer,
    ) -> Result<(), Fault> {
        let p = &mut self.devices[t.device].pipes[pipe];
        let at = p.ring.position(&self.bus, t.pointer)?;
        if p.waiting == 0 || at == NONE {
            return Ok(()); // some controllers report the end of a short block twice
        }
        // Find which piece of the block this is about.
        let pieces = p.length.div_ceil(PAGE);
        let mut entry = p.oldest;
        let mut piece = 0;
        while piece < pieces && entry != at {
            entry = p.ring.after(entry);
            piece += 1;
        }
        if piece == pieces {
            return Ok(());
        }
        let asked = (p.length - piece * PAGE).min(PAGE);
        let complete = t.code == code::SHORT || (t.code == code::SUCCESS && piece + 1 == pieces);
        if t.code == code::SUCCESS && !complete {
            return Ok(());
        }
        p.waiting = 0;
        if !complete || t.left > asked {
            p.state = PipeState::Broken;
            if t.code != code::STALL {
                p.repair_at = self.bus.now_us() + REPAIR_AFTER_US;
            }
            self.stick_stopped(stick, t);
            return Ok(());
        }
        let moved = piece * PAGE + asked - t.left;
        self.stick_moved(stick, t.device, moved)
    }

    /// The endpoint stopped. In two places that is part of the rules.
    fn stick_stopped(&mut self, stick: usize, t: Transfer) {
        let s = &mut self.sticks[stick];
        s.stage = match s.stage {
            Stage::Data if t.code == code::STALL => Stage::DataCut,
            Stage::Status if t.code == code::STALL => Stage::StatusCut,
            _ => return self.stick_lost(t.device, stick),
        };
    }

    fn stick_moved(&mut self, stick: usize, device: usize, moved: u32) -> Result<(), Fault> {
        let s = &mut self.sticks[stick];
        match s.stage {
            Stage::Sending if moved == SEND_LEN && s.length != 0 => {
                s.stage = Stage::Data;
                let pipe = if s.task == Task::Write { s.output } else { s.input };
                let (at, length) = (s.data_at(stick), s.length);
                self.move_block(device, pipe, at, length)
            }
            Stage::Sending if moved == SEND_LEN => {
                s.stage = Stage::Status;
                self.stick_ask_status(device, stick)
            }
            Stage::Data => {
                s.got = moved;
                s.stage = Stage::Status;
                if s.task != Task::Write {
                    s.deadline = s.deadline.min(self.bus.now_us() + STATUS_LIMIT_US);
                }
                self.stick_ask_status(device, stick)
            }
            Stage::Status | Stage::StatusAgain if moved == STATUS_LEN => {
                self.stick_status(device, stick)
            }
            _ => {
                self.stick_lost(device, stick);
                Ok(())
            }
        }
    }

    fn stick_status(&mut self, device: usize, stick: usize) -> Result<(), Fault> {
        let buffer = pipe_buffers(device, self.sticks[stick].input);
        let mark = self.bus.load32(buffer)?;
        let tag = self.bus.load32(buffer + 4)?;
        let missing = self.bus.load32(buffer + 8)?;
        let status = self.bus.load32(buffer + 12)? & 0xff;
        let s = &mut self.sticks[stick];
        if mark != STATUS_MARK || tag != s.tag || missing > s.length || status > 1 {
            self.stick_lost(device, stick);
            return Ok(());
        }
        s.stage = Stage::Idle;
        s.got = s.got.min(s.length - missing);
        let now = self.bus.now_us();
        self.stick_ended(device, stick, if status == 0 { End::Good } else { End::Failed }, now);
        Ok(())
    }

    /// A command is over. Decides what comes next.
    fn stick_ended(&mut self, device: usize, stick: usize, end: End, now: u64) {
        let id = self.id(device);
        let s = &mut self.sticks[stick];
        s.stage = Stage::Idle;
        let wanted = matches!(s.task, Task::Read | Task::Write | Task::Flush);
        if end == End::Lost {
            s.tries += 1;
            if s.tries >= MAX_TRIES {
                s.task = Task::None;
                if wanted {
                    self.news.push(Event::StickFailed { id, why: Trouble::NotAnswering });
                }
                self.fail(device, Trouble::NotAnswering);
            }
            return;
        }
        let good = end == End::Good;
        s.tries = 0;
        let answer = s.data_at(stick);
        let mut bytes = [0u8; 20];
        let mut i = 0;
        while i < 5 && !wanted {
            // The buffer is our own, so this cannot fail.
            let word = self.bus.load32(answer + i as u32 * 4).unwrap_or(0);
            bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
            i += 1;
        }
        let big = |at: usize| {
            u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };

        if !good && s.task != Task::WhatWasWrong {
            s.before = s.task;
            s.task = Task::WhatWasWrong;
            return;
        }
        match s.task {
            Task::WhatAreYou => {
                // Only disks: no DVD players or tape drives.
                let disk = s.got > 0 && bytes[0] & 0x1f == 0;
                s.task = if disk { Task::AreYouReady } else { Task::None };
                if !disk {
                    self.news.push(Event::StickFailed { id, why: Trouble::Refused });
                }
            }
            Task::AreYouReady => s.task = Task::HowBig,
            Task::HowBig if s.got >= 8 && big(0) == u32::MAX => s.task = Task::HowBigLong,
            Task::HowBig | Task::HowBigLong => {
                let long = s.task == Task::HowBigLong;
                let (last, len, enough) = if long {
                    ((big(0) as u64) << 32 | big(4) as u64, big(8), s.got >= 12)
                } else {
                    (big(0) as u64, big(4), s.got >= 8)
                };
                s.task = Task::None;
                if enough && matches!(len, 512 | 1024 | 2048 | 4096) && last != u64::MAX {
                    s.blocks = last + 1;
                    s.block_len = len;
                    self.news.push(Event::StickReady { id });
                } else {
                    self.news.push(Event::StickFailed { id, why: Trouble::BadDescription });
                }
            }
            Task::Read | Task::Write if s.got != s.length => {
                // It says all is well, but did not send or take everything.
                s.task = Task::None;
                self.news.push(Event::StickFailed { id, why: Trouble::BadBlock });
            }
            Task::Read | Task::Write | Task::Flush => {
                if s.task == Task::Read {
                    s.filled = s.length;
                }
                s.task = Task::None;
                self.news.push(Event::StickDone { id });
            }
            Task::WhatWasWrong | Task::None => {
                let clear = good && s.got >= 3 && bytes[0] & 0x7e == 0x70;
                let key = if clear { bytes[2] & 15 } else { 0 };
                self.stick_explained(device, stick, key, now);
            }
        }
    }

    /// The stick has told why a command failed.
    fn stick_explained(&mut self, device: usize, stick: usize, key: u8, now: u64) {
        let id = self.id(device);
        let s = &mut self.sticks[stick];
        let before = s.before;
        s.task = Task::None;
        let why = match key {
            // With 0 it does not know either, so it may well be another card.
            0 | 2 | 6 => Trouble::NotReady,
            3 | 4 => Trouble::BadBlock,
            7 => Trouble::WriteProtected,
            _ => Trouble::Refused,
        };
        if why == Trouble::NotReady || !matches!(before, Task::Read | Task::Write | Task::Flush) {
            // There may be another card in it now. Find out from the start, and
            // never write to the new one because of the old one.
            s.lock();
            s.blocks = 0;
            s.task = if before == Task::WhatAreYou { before } else { Task::AreYouReady };
            s.not_before = now + ASK_AGAIN_US;
        }
        match before {
            // Many sticks do not know this command, and keep everything at once.
            Task::Flush if key == 5 => self.news.push(Event::StickDone { id }),
            Task::Read | Task::Write | Task::Flush => {
                self.news.push(Event::StickFailed { id, why });
            }
            _ => {}
        }
    }
}
