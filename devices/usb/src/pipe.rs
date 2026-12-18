//! Endpoints that carry data, and what we tell the controller about devices.

use crate::describe::{BULK, Endpoint, INTERRUPT, TIMED};
use crate::device::{Life, Pipe, PipeState, User};
use crate::host::{Fault, Transfer, code};
use crate::layout::*;
use crate::news::Trouble;
use crate::ring::{CHAIN, NONE, NORMAL, TELL, TELL_IF_SHORT, zero};
use crate::{MAX_DEVICES, Usb};
use chos_bus::Bus;

/// Errors in a row before a device is set up again from the start.
const MAX_FAILURES: u8 = 3;
/// An error often means that the device was just pulled out, and its hub tells us
/// up to a quarter of a second later. Asking a device that is gone takes longer.
pub(crate) const REPAIR_AFTER_US: u64 = 300_000;
/// For timed transfers: at the first chance.
pub(crate) const SOON: u32 = 1 << 31;

impl<B: Bus> Usb<B> {
    /// Takes an endpoint into use. Gives its place, or `PIPES` if there is no room.
    pub(crate) fn add_pipe(&mut self, device: usize, end: Endpoint, user: User) -> usize {
        let pipes = &mut self.devices[device].pipes;
        let mut free = PIPES;
        let mut i = 0;
        while i < PIPES {
            if pipes[i].state == PipeState::Unused {
                if free == PIPES {
                    free = i;
                }
            } else if pipes[i].end.index() == end.index() {
                return PIPES; // a device cannot have the same endpoint twice
            }
            i += 1;
        }
        if free < PIPES && end != Endpoint::NONE {
            pipes[free] = Pipe { state: PipeState::Ready, user, end, ..Pipe::UNUSED };
            return free;
        }
        PIPES
    }

    pub(crate) fn pipe_count(&self, device: usize) -> usize {
        let mut count = 0;
        let mut i = 0;
        while i < PIPES {
            count += (self.devices[device].pipes[i].state != PipeState::Unused) as usize;
            i += 1;
        }
        count
    }

    /// Gives a pipe a new, empty queue. The controller must not be using the old one.
    pub(crate) fn reset_pipe(&mut self, device: usize, pipe: usize) -> Result<(), Fault> {
        let p = &mut self.devices[device].pipes[pipe];
        p.oldest = 0;
        p.waiting = 0;
        p.next_buffer = 0;
        p.oldest_buffer = 0;
        match p.user {
            User::Speaker(s) => {
                p.ring.reset(&mut self.bus, speaker_ring(s as usize), SPEAKER_RING_LEN)?
            }
            _ => p.ring.reset(&mut self.bus, pipe_ring(device, pipe), RING_LEN)?,
        }
        Ok(())
    }

    /// Writes what we want the controller to know, for the next command. `add` and
    /// `drop` have one bit for each part: 0 the device, 1 the control endpoint, and
    /// the others by their number.
    pub(crate) fn describe(&mut self, device: usize, add: u32, drop: u32) -> Result<(), Fault> {
        let size = self.host.context_len;
        zero(&mut self.bus, INPUT, size * 33)?;
        self.bus.store32(INPUT, drop)?;
        self.bus.store32(INPUT + 4, add)?;

        let d = &self.devices[device];
        let mut last = 1;
        let mut i = 0;
        while i < PIPES {
            if d.pipes[i].state != PipeState::Unused {
                last = d.pipes[i].end.index().max(last);
            }
            i += 1;
        }
        let mut hub_bits = [0; 2];
        let mut h = 0;
        while h < self.hubs.len() {
            if self.hubs[h].owner as usize == device {
                hub_bits = [1 << 26, (self.hubs[h].ports as u32) << 24];
            }
            h += 1;
        }
        let at = INPUT + size;
        let first = d.route | (d.speed as u32) << 20 | hub_bits[0] | last << 27;
        self.bus.store32(at, first)?;
        self.bus.store32(at + 4, (d.root as u32) << 16 | hub_bits[1])?;
        let translator = d.translator[0] as u32 | (d.translator[1] as u32) << 8;
        self.bus.store32(at + 8, translator)?;

        if add & 2 != 0 {
            let start = self.devices[device].ring.start(&self.bus)?;
            // Type 4 is the control endpoint. Three tries before it is an error.
            let word = 3 << 1 | 4 << 3 | (self.devices[device].packet as u32) << 16;
            self.describe_endpoint(1, [0, word, 8], start)?;
        }
        i = 0;
        while i < PIPES {
            let p = self.devices[device].pipes[i];
            i += 1;
            if p.state == PipeState::Unused || add >> p.end.index() & 1 == 0 {
                continue;
            }
            let end = p.end;
            let timed = end.kind() == TIMED;
            let kind = end.kind() as u32 + if end.is_input() { 4 } else { 0 };
            let tries = if timed { 0 } else { 3 };
            let room = if end.kind() == BULK { 0 } else { end.room() };
            let words = [
                (end.rows as u32) << 8 | (end.interval as u32) << 16,
                tries << 1 | kind << 3 | (end.burst as u32) << 8 | (end.packet as u32) << 16,
                room << 16 | if room == 0 { 1024 } else { room },
            ];
            let start = p.ring.start(&self.bus)?;
            self.describe_endpoint(end.index(), words, start)?;
        }
        Ok(())
    }

    fn describe_endpoint(&mut self, index: u32, w: [u32; 3], start: u64) -> Result<(), Fault> {
        let at = INPUT + self.host.context_len * (1 + index);
        self.bus.store32(at, w[0])?;
        self.bus.store32(at + 4, w[1])?;
        self.bus.store64(at + 8, start)?;
        Ok(self.bus.store32(at + 16, w[2])?)
    }

    /// Gives the controller a command about the device, with what `describe` wrote.
    pub(crate) fn send_input(&mut self, device: usize, command: u32) -> Result<(), Fault> {
        let now = self.bus.now_us();
        let at = self.bus.device_address(INPUT)?;
        self.host.send(&mut self.bus, now, at, command | (device as u32 + 1) << 24)
    }

    /// Keeps all buffers of an input pipe waiting for the device to say something.
    pub(crate) fn listen(&mut self, device: usize, pipe: usize) -> Result<(), Fault> {
        let p = &mut self.devices[device].pipes[pipe];
        if p.state != PipeState::Running || p.length == 0 {
            return Ok(());
        }
        let timed = p.end.kind() == TIMED;
        let kind = if timed { crate::ring::TIMED | SOON } else { NORMAL };
        while p.waiting < BUFFERS {
            let buffer = pipe_buffers(device, pipe) + p.next_buffer as u32 * BUFFER_LEN;
            let at = self.bus.device_address(buffer)?;
            let last = kind | TELL | TELL_IF_SHORT;
            p.ring.push(&mut self.bus, [at as u32, (at >> 32) as u32, p.length, last])?;
            p.next_buffer = (p.next_buffer + 1) % BUFFERS;
            p.waiting += 1;
        }
        let index = p.end.index();
        self.host.knock(&mut self.bus, device as u32 + 1, index)
    }

    /// Sends or receives one block on a stick's pipe. It lies in one page, or
    /// starts at the beginning of one.
    pub(crate) fn move_block(
        &mut self,
        device: usize,
        pipe: usize,
        offset: u32,
        length: u32,
    ) -> Result<(), Fault> {
        let p = &mut self.devices[device].pipes[pipe];
        let packet = p.end.packet as u32;
        let mut done = 0;
        let mut first = NONE;
        while done < length {
            let at = self.bus.device_address(offset + done)?;
            let part = (length - done).min(PAGE);
            let left = (length - done - part).div_ceil(packet.max(1)).min(31);
            let more = if done + part < length { CHAIN } else { TELL };
            let words = [
                at as u32,
                (at >> 32) as u32,
                part | left << 17,
                NORMAL | more | if p.end.is_input() { TELL_IF_SHORT } else { 0 },
            ];
            if first == NONE {
                first = p.ring.push_held(&mut self.bus, words)?;
            } else {
                p.ring.push(&mut self.bus, words)?;
            }
            done += part;
        }
        if first == NONE {
            return Err(Fault::DriverBug);
        }
        p.ring.release(&mut self.bus, first)?;
        p.oldest = first;
        p.waiting = 1;
        p.length = length;
        let index = p.end.index();
        self.host.knock(&mut self.bus, device as u32 + 1, index)
    }

    /// The controller says that a transfer has ended.
    pub(crate) fn transfer(&mut self, t: Transfer) -> Result<(), Fault> {
        // Late news about a device that has left is normal.
        if t.device >= MAX_DEVICES || self.devices[t.device].life != Life::Live {
            return Ok(());
        }
        if t.endpoint == 1 {
            return self.control_transfer(t);
        }
        let mut pipe = 0;
        while pipe < PIPES {
            let p = &self.devices[t.device].pipes[pipe];
            if p.state == PipeState::Running && p.end.index() == t.endpoint {
                break;
            }
            pipe += 1;
        }
        if pipe == PIPES {
            return Ok(());
        }
        // Without this copy, NVIDIA's compiler puts all devices on the stack here.
        let user = self.devices[t.device].pipes[pipe].user;
        match user {
            User::StickIn(s) | User::StickOut(s) => self.stick_transfer(s as usize, pipe, t),
            User::Speaker(s) => self.speaker_transfer(s as usize, pipe, t),
            User::Input(_) | User::Hub(_) | User::Feedback(_) => self.input_transfer(pipe, t),
        }
    }

    /// A keyboard, hub or other device has said something.
    fn input_transfer(&mut self, pipe: usize, t: Transfer) -> Result<(), Fault> {
        let id = self.id(t.device);
        let p = &mut self.devices[t.device].pipes[pipe];
        let timed = p.end.kind() == TIMED;
        if timed && matches!(t.code, code::UNDERRUN | code::OVERRUN) {
            return Ok(()); // there was simply no buffer ready
        }
        let at = p.ring.position(&self.bus, t.pointer)?;
        let good = matches!(t.code, code::SUCCESS | code::SHORT) && t.left <= p.length;
        if p.waiting == 0 || at != p.oldest || (!good && !timed) {
            return self.pipe_failed(t.device, pipe);
        }
        let buffer = pipe_buffers(t.device, pipe) + p.oldest_buffer as u32 * BUFFER_LEN;
        let got = if good { (p.length - t.left) as usize } else { 0 };
        let user = p.user;
        p.oldest = p.ring.after(p.oldest);
        p.oldest_buffer = (p.oldest_buffer + 1) % BUFFERS;
        p.waiting -= 1;
        p.failures = 0;

        self.copy_in(buffer, got)?;
        let bytes = &self.page[..got.min(PAGE as usize)];
        match user {
            User::Input(h) => self.hids[h as usize].report(bytes, id, &mut self.news),
            User::Hub(h) => {
                let mut bits = 0;
                let mut i = 0;
                while i < bytes.len() && i < 2 {
                    bits |= (bytes[i] as u32) << (8 * i);
                    i += 1;
                }
                let hub = &mut self.hubs[h as usize];
                hub.look |= bits & ((2 << hub.ports) - 1);
            }
            User::Feedback(s) => self.speakers[s as usize].adjust(bytes),
            _ => {}
        }
        // A speaker that has stopped needs no more feedback.
        match user {
            User::Feedback(s) if !self.speakers[s as usize].is_playing() => Ok(()),
            _ => self.listen(t.device, pipe),
        }
    }

    /// Stops using a pipe until a job has put it right.
    pub(crate) fn pipe_failed(&mut self, device: usize, pipe: usize) -> Result<(), Fault> {
        let now = self.bus.now_us();
        let p = &mut self.devices[device].pipes[pipe];
        p.state = PipeState::Broken;
        p.repair_at = now + REPAIR_AFTER_US;
        p.waiting = 0;
        p.failures = p.failures.saturating_add(1);
        if p.failures >= MAX_FAILURES {
            self.fail(device, Trouble::NotAnswering);
        }
        Ok(())
    }

    /// The place of the pipe that has this user, or `PIPES`.
    pub(crate) fn find_pipe(&self, device: usize, user: User) -> usize {
        let mut i = 0;
        while i < PIPES {
            let p = &self.devices[device].pipes[i];
            if p.state != PipeState::Unused && p.user == user {
                break;
            }
            i += 1;
        }
        i
    }

    /// Starts a pipe that listens, with transfers of at least `length` bytes.
    ///
    /// The length is rounded up to whole packets. A device that sends more than it
    /// promised then causes no error, and a report still ends the transfer.
    pub(crate) fn start_listening(
        &mut self,
        device: usize,
        user: User,
        length: u32,
    ) -> Result<(), Fault> {
        let pipe = self.find_pipe(device, user);
        if pipe == PIPES {
            return Ok(());
        }
        let p = &mut self.devices[device].pipes[pipe];
        let packet = p.end.packet as u32;
        p.length = length.max(1).next_multiple_of(packet).min(BUFFER_LEN);
        p.state = PipeState::Running;
        self.listen(device, pipe)
    }
}

/// Checks that an endpoint is an interrupt endpoint that can be listened to.
pub(crate) fn can_listen(end: &Endpoint) -> bool {
    *end != Endpoint::NONE && end.is_input() && end.kind() == INTERRUPT
}
