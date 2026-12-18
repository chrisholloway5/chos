//! Requests on the control endpoint, which every device has. One at a time.

use crate::device::Life;
use crate::host::{Fault, MOVE_ENDPOINT, RESET_ENDPOINT, STOP_ENDPOINT, Transfer, code};
use crate::layout::{PAGE, RING_LEN, control_data, control_ring};
use crate::ring::{DATA, INSIDE, NONE, SETUP, STATUS, TELL, TELL_IF_SHORT, zero};
use crate::{MAX_DEVICES, MAX_HUBS, Usb};
use chos_bus::Bus;

/// USB lets a device take this long.
const LIMIT_US: u64 = 5_000_000;
/// The same when the device has probably been pulled out.
const GONE_LIMIT_US: u64 = 100_000;
const TOWARDS_PC: u32 = 1 << 16;

#[derive(Clone, Copy)]
pub(crate) struct Request {
    /// Direction, kind and receiver of the request.
    pub to: u8,
    pub what: u8,
    pub value: u16,
    pub index: u16,
    pub length: u16,
}

impl Request {
    /// A request without data.
    pub const fn plain(to: u8, what: u8, value: u16, index: u16) -> Request {
        Request { to, what, value, index, length: 0 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reply {
    Good,
    /// The device says it does not know this request. That is often fine.
    Refused,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    Waiting,
    // After an error the endpoint has to be brought back in order.
    Resetting,
    Stopping,
    Moving,
}

pub(crate) struct Control {
    stage: Stage,
    device: usize,
    /// The entries for the start, the data and the end of the request.
    setup: u16,
    data: u16,
    status: u16,
    asked: u16,
    deadline: u64,
    pub reply: Reply,
    /// Bytes received.
    pub got: usize,
}

impl Control {
    pub const NONE: Control = Control {
        stage: Stage::Idle,
        device: 0,
        setup: NONE,
        data: NONE,
        status: NONE,
        asked: 0,
        deadline: 0,
        reply: Reply::Good,
        got: 0,
    };

    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }
}

impl<B: Bus> Usb<B> {
    /// Sends a request. Data to send must already be in the device's control page,
    /// and data that comes back ends up there.
    pub(crate) fn ask(&mut self, device: usize, request: Request, now: u64) -> Result<(), Fault> {
        let length = request.length.min(PAGE as u16);
        let incoming = request.to & 0x80 != 0;
        let buffer = control_data(device);
        if incoming {
            // So that an answer that is missing cannot look like an old one.
            zero(&mut self.bus, buffer, (length as u32).next_multiple_of(4))?;
        }
        let at = self.bus.device_address(buffer)?;
        let ring = &mut self.devices[device].ring;
        let first = [
            request.to as u32 | (request.what as u32) << 8 | (request.value as u32) << 16,
            request.index as u32 | (length as u32) << 16,
            8,
            SETUP | INSIDE | if length == 0 { 0 } else { 2 << 16 | (incoming as u32) << 16 },
        ];
        let held = ring.push_held(&mut self.bus, first)?;
        let way = if incoming { TOWARDS_PC } else { 0 };
        self.control.data = NONE;
        if length != 0 {
            let last = DATA | TELL_IF_SHORT | way;
            let words = [at as u32, (at >> 32) as u32, length as u32, last];
            self.control.data = ring.push(&mut self.bus, words)?;
        }
        // The device confirms in the other direction.
        let last = STATUS | TELL | if length != 0 && incoming { 0 } else { TOWARDS_PC };
        self.control.status = ring.push(&mut self.bus, [0, 0, 0, last])?;
        ring.release(&mut self.bus, held)?;
        self.host.knock(&mut self.bus, device as u32 + 1, 1)?;

        self.control.stage = Stage::Waiting;
        self.control.device = device;
        self.control.setup = held;
        self.control.asked = length;
        self.control.got = length as usize;
        self.control.deadline = now + LIMIT_US;
        self.control.reply = Reply::Good;
        Ok(())
    }

    pub(crate) fn control_transfer(&mut self, t: Transfer) -> Result<(), Fault> {
        if self.control.stage != Stage::Waiting || t.device != self.control.device {
            return Ok(());
        }
        let at = self.devices[t.device].ring.position(&self.bus, t.pointer)?;
        let control = &self.control;
        let ours = at == control.setup || at == control.data || at == control.status;
        if at == NONE || !ours {
            return Ok(());
        }
        match t.code {
            code::SUCCESS if at != control.status => {}
            code::SUCCESS => self.control.stage = Stage::Idle,
            code::SHORT if at == self.control.data && t.left <= self.control.asked as u32 => {
                // The end of the request is still to come.
                self.control.got = self.control.asked as usize - t.left as usize;
            }
            code::SHORT if at == self.control.status => self.control.stage = Stage::Idle,
            code::STALL => self.clean(Reply::Refused)?,
            _ => self.clean(Reply::Failed)?,
        }
        Ok(())
    }

    /// Starts to bring the endpoint back in order after an error.
    fn clean(&mut self, reply: Reply) -> Result<(), Fault> {
        self.control.reply = reply;
        self.control.got = 0;
        self.control.stage = Stage::Resetting;
        self.endpoint_command(self.control.device, 1, RESET_ENDPOINT)
    }

    /// Commands that take nothing but an endpoint.
    pub(crate) fn endpoint_command(
        &mut self,
        device: usize,
        endpoint: u32,
        command: u32,
    ) -> Result<(), Fault> {
        let now = self.bus.now_us();
        let last = command | (device as u32 + 1) << 24 | endpoint << 16;
        self.host.send(&mut self.bus, now, 0, last)
    }

    /// Has a hub on the way to this device just said that something changed there?
    /// We can only ask that hub what it was once this request is over.
    fn may_be_gone(&self, device: usize) -> bool {
        let mut device = device;
        let mut depth = 0;
        // Right after a reset the hub mentions that, so a new device gets its time.
        while depth <= 5 && self.devices[device].announced {
            let port = self.devices[device].port;
            let hub = port.hub as usize;
            if hub >= MAX_HUBS {
                break;
            }
            if self.hubs[hub].look >> port.number & 1 != 0 {
                return true;
            }
            device = self.hubs[hub].owner as usize % MAX_DEVICES;
            depth += 1;
        }
        false
    }

    pub(crate) fn step_control(&mut self, now: u64) -> Result<(), Fault> {
        let device = self.control.device % MAX_DEVICES;
        match self.control.stage {
            Stage::Idle => {}
            Stage::Waiting => {
                if self.may_be_gone(device) {
                    let soon = now + GONE_LIMIT_US;
                    self.control.deadline = self.control.deadline.min(soon);
                }
                if self.devices[device].life != Life::Live {
                    // Unplugged. Its whole slot goes away soon.
                    self.control.reply = Reply::Failed;
                    self.control.got = 0;
                    self.control.stage = Stage::Idle;
                } else if now >= self.control.deadline {
                    self.clean(Reply::Failed)?;
                }
            }
            _ if !self.host.is_idle() => {}
            // Either of the next two may be refused, depending on whether the
            // endpoint had stopped by itself. After both, it has.
            Stage::Resetting => {
                self.control.stage = Stage::Stopping;
                self.endpoint_command(device, 1, STOP_ENDPOINT)?;
            }
            Stage::Stopping => {
                let ring = &mut self.devices[device].ring;
                ring.reset(&mut self.bus, control_ring(device), RING_LEN)?;
                let start = ring.start(&self.bus)?;
                self.control.stage = Stage::Moving;
                let last = MOVE_ENDPOINT | (device as u32 + 1) << 24 | 1 << 16;
                self.host.send(&mut self.bus, now, start, last)?;
            }
            Stage::Moving => {
                if self.host.code != code::SUCCESS {
                    self.control.reply = Reply::Failed;
                }
                self.control.stage = Stage::Idle;
            }
        }
        Ok(())
    }
}
