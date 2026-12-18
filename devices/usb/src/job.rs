//! Longer pieces of work that take many polls: finding out what is in a socket,
//! setting up a device (`setup.rs`), putting an endpoint right, saying goodbye.
//!
//! There is one job at a time, and it waits for one thing at a time. That keeps
//! every sequence easy to follow, and USB allows only one new device at a time
//! anyway. Keys, sticks and sound do not go through here, so they never wait.

use crate::control::{Reply, Request};
use crate::describe::TIMED;
use crate::device::*;
use crate::hid::{FREE, MAX_LIGHT_REPORT};
use crate::host::*;
use crate::layout::*;
use crate::news::Trouble;
use crate::{MAX_DEVICES, MAX_HIDS, MAX_HUBS, Usb};
use chos_bus::Bus;

pub(crate) const MS: u64 = 1_000;
/// A plug may bounce while it goes in.
const SETTLE_US: u64 = 100 * MS;
const RESET_LIMIT_US: u64 = 800 * MS;
const RESET_LOOK_US: u64 = 10 * MS;
/// A device may rest this long after a reset.
const REST_US: u64 = 30 * MS;

// Standard requests.
pub(crate) const CLEAR_FEATURE: u8 = 1;
pub(crate) const SET_FEATURE: u8 = 3;
// Who a request is for, and which way its data goes.
const FROM_HUB_PORT: u8 = 0xa3;
const TO_ENDPOINT: u8 = 0x02;
pub(crate) const TO_HUB: u8 = 0x20;
pub(crate) const TO_HUB_PORT: u8 = 0x23;
pub(crate) const TO_INTERFACE: u8 = 0x21;

// Features of a hub's socket.
const HUB_RESET: u16 = 4;
const HUB_WARM_RESET: u16 = 28;
const HUB_CONNECT_CHANGED: u32 = 1 << 16;
/// For each change a hub can report, the feature that clears it.
const CLEAR_USB2: [u16; 8] = [16, 17, 18, 19, 20, 0, 0, 0];
const CLEAR_USB3: [u16; 8] = [16, 0, 0, 19, 20, 29, 25, 26];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    Nothing,
    Until(u64),
    Command,
    Control,
}

/// What to do once the wait is over.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Idle,

    // Something new in a socket.
    Settled,
    Reset,
    ResetLook,
    ResetSeen,
    Rested,
    SlotGiven,

    // Setting up a device: see `setup.rs`.
    Addressed,
    AddressRested,
    StartRead,
    PacketSet,
    DeviceRead,
    ConfigurationStart,
    ConfigurationRead,
    PipesMade,
    Configured,
    NextPart,
    LayoutRead,
    ProtocolSet,
    RepeatSet,
    HubRead,
    HubMade,
    HubPowerOn,
    HubPowered,
    SerialRead,
    SoundRateSet,
    SoundRateRead,

    // A hub reports a change.
    HubSeen,
    HubClear,

    // An endpoint in trouble.
    PipeReset,
    PipeStopped,
    PipeMade,
    PipeCleared,

    // Others.
    LightsSet,
    StickWiped,
    SoundNext,
    SoundAnswered,
    SoundEnded,
    SlotFreed,
}

pub(crate) struct Job {
    pub step: Step,
    pub wait: Wait,
    /// The device this is about, or `FREE` if there is none yet.
    pub device: u8,
    pub port: Port,
    pub item: usize,
    pub pipe: usize,
    /// What the socket said.
    pub seen: u32,
    pub limit: u64,
    /// The kind of job to look for first, so that none is kept waiting.
    turn: u8,
    /// The socket that had its turn last. The next one goes first, so that a bad
    /// cable that comes and goes does not keep other new devices waiting.
    socket: u32,
}

impl Job {
    pub const NONE: Job = Job {
        step: Step::Idle,
        wait: Wait::Nothing,
        device: FREE,
        port: Port { hub: FREE, number: 0 },
        item: 0,
        pipe: 0,
        seen: 0,
        limit: 0,
        turn: 0,
        socket: 0,
    };
}

impl<B: Bus> Usb<B> {
    /// The socket on the PC that the current job has to do with.
    pub(crate) fn job_root(&self) -> Option<u8> {
        if self.job.step == Step::Idle {
            return None;
        }
        let mut device = self.job.device as usize;
        if device >= MAX_DEVICES {
            if self.job.port.hub == FREE {
                return Some(self.job.port.number);
            }
            device = self.hubs[self.job.port.hub as usize % MAX_HUBS].owner as usize;
        }
        if device < MAX_DEVICES { Some(self.devices[device].root) } else { None }
    }

    pub(crate) fn step_job(&mut self, now: u64) -> Result<(), Fault> {
        let ready = match self.job.wait {
            Wait::Nothing => true,
            Wait::Until(time) => now >= time,
            Wait::Command => self.host.is_idle(),
            Wait::Control => self.control.is_idle(),
        };
        if !ready {
            return Ok(());
        }
        self.job.wait = Wait::Nothing;
        let device = self.job.device as usize;
        if device < MAX_DEVICES
            && self.devices[device].life != Life::Live
            && self.job.step != Step::SlotFreed
        {
            self.done();
        }
        let hub = self.job.port.hub as usize;
        if hub < MAX_HUBS && self.hub_owner(hub) == MAX_DEVICES {
            if self.job.step == Step::SlotGiven {
                self.return_slot()?;
            }
            self.done();
        }
        if self.job.step == Step::Idle { self.choose(now) } else { self.advance(now) }
    }

    pub(crate) fn done(&mut self) {
        self.job = Job { turn: self.job.turn, socket: self.job.socket, ..Job::NONE };
    }

    /// The device that is this hub, or `MAX_DEVICES` if it is not working.
    pub(crate) fn hub_owner(&self, hub: usize) -> usize {
        let owner = self.hubs[hub % MAX_HUBS].owner as usize;
        if owner < MAX_DEVICES && self.devices[owner].life == Life::Live {
            owner
        } else {
            MAX_DEVICES
        }
    }

    pub(crate) fn ask_for(
        &mut self,
        device: usize,
        request: Request,
        now: u64,
    ) -> Result<(), Fault> {
        self.job.wait = Wait::Control;
        self.ask(device, request, now)
    }

    pub(crate) fn command(&mut self, device: usize, command: u32) -> Result<(), Fault> {
        self.job.wait = Wait::Command;
        self.send_input(device, command)
    }

    /// Looks for something to do.
    fn choose(&mut self, now: u64) -> Result<(), Fault> {
        let mut tries = 0;
        while tries < 5 && self.job.step == Step::Idle {
            let turn = self.job.turn;
            self.job.turn = (turn + 1) % 5;
            match turn {
                0 => self.choose_goodbye()?,
                1 => self.choose_pipe(now),
                2 => self.choose_new(now),
                3 => self.choose_hub(now)?,
                _ => self.choose_request(now)?,
            }
            tries += 1;
        }
        Ok(())
    }

    fn choose_goodbye(&mut self) -> Result<(), Fault> {
        let mut i = 0;
        while i < MAX_DEVICES {
            if self.devices[i].life == Life::Told {
                self.job.device = i as u8;
                self.job.step = Step::SlotFreed;
                self.job.wait = Wait::Command;
                return self.endpoint_command(i, 0, DISABLE_SLOT);
            }
            i += 1;
        }
        Ok(())
    }

    fn choose_pipe(&mut self, now: u64) {
        let mut i = 0;
        while i < MAX_DEVICES * PIPES {
            let (device, pipe) = (i / PIPES, i % PIPES);
            let d = &self.devices[device];
            let p = &d.pipes[pipe];
            if d.life == Life::Live && p.state == PipeState::Broken && now >= p.repair_at {
                self.job.device = device as u8;
                self.job.pipe = pipe;
                self.job.step = Step::PipeReset;
                return;
            }
            i += 1;
        }
    }

    fn choose_new(&mut self, now: u64) {
        // All sockets in one row: 8 words for the PC, then one for each hub.
        const WORDS: usize = 8 + MAX_HUBS;
        let start = self.job.socket + 1;
        let mut i = 0;
        // The first word comes twice: first its later sockets, at last the others.
        while i <= WORDS {
            let word = (start as usize / 32 + i) % WORDS;
            let mut bits = match word {
                0..8 => self.wanted[word],
                _ if self.hub_owner(word - 8) < MAX_DEVICES => self.hubs[word - 8].wanted,
                _ => 0,
            };
            if i == 0 {
                bits &= u32::MAX << (start % 32);
            }
            if bits != 0 {
                let bit = bits.trailing_zeros();
                self.job.socket = word as u32 * 32 + bit;
                let port = match word {
                    0..8 => Port { hub: FREE, number: self.job.socket as u8 },
                    _ => Port { hub: (word - 8) as u8, number: bit as u8 },
                };
                return self.begin(port, now);
            }
            i += 1;
        }
    }

    fn begin(&mut self, port: Port, now: u64) {
        let old = self.device_at(port);
        if old < MAX_DEVICES {
            // If it is on its way out, try again once it has gone.
            if self.devices[old].life == Life::Live {
                self.unwant(port);
            }
            return;
        }
        self.unwant(port);
        self.job.port = port;
        self.job.step = Step::Settled;
        self.job.wait = Wait::Until(now + SETTLE_US);
    }

    fn choose_hub(&mut self, now: u64) -> Result<(), Fault> {
        let mut hub = 0;
        while hub < MAX_HUBS {
            let owner = self.hub_owner(hub);
            if owner < MAX_DEVICES && self.devices[owner].announced && self.hubs[hub].look != 0 {
                let number = self.hubs[hub].look.trailing_zeros() as u8;
                self.hubs[hub].look &= !(1 << number);
                self.job.port = Port { hub: hub as u8, number };
                if number == 0 {
                    // The hub itself: its power came or went. Nothing to do but
                    // clear it, or it would keep telling us.
                    self.job.step = Step::HubClear;
                    self.job.item = 8;
                    let clear = Request::plain(TO_HUB, CLEAR_FEATURE, 0, 0);
                    return self.ask_for(owner, clear, now);
                }
                self.job.step = Step::HubSeen;
                return self.look(now);
            }
            hub += 1;
        }
        Ok(())
    }

    fn choose_request(&mut self, now: u64) -> Result<(), Fault> {
        let mut i = 0;
        while i < MAX_HIDS {
            let owner = self.hids[i].owner as usize;
            if self.is_ready(owner) && self.hids[i].has_lights() && self.hids[i].lit != self.lights
            {
                self.hids[i].lit = self.lights;
                let mut bytes = [0; MAX_LIGHT_REPORT];
                let (number, len) = self.hids[i].light_report(self.lights, &mut bytes);
                if len == 0 {
                    return Ok(());
                }
                self.copy_out(control_data(owner), &bytes[..len])?;
                self.job.device = owner as u8;
                self.job.step = Step::LightsSet;
                let request = Request {
                    to: TO_INTERFACE,
                    what: 9,
                    value: 2 << 8 | number as u16,
                    index: self.hids[i].interface as u16,
                    length: len as u16,
                };
                return self.ask_for(owner, request, now);
            }
            i += 1;
        }
        i = 0;
        while i < MAX_STICKS {
            let owner = self.sticks[i].owner as usize;
            if self.is_ready(owner) && self.sticks[i].needs_wipe(&self.devices[owner]) {
                self.job.device = owner as u8;
                self.job.step = Step::StickWiped;
                self.job.item = i;
                let index = self.sticks[i].interface as u16;
                return self.ask_for(owner, Request::plain(TO_INTERFACE, 0xff, 0, index), now);
            }
            i += 1;
        }
        i = 0;
        while i < MAX_SPEAKERS {
            let owner = self.speakers[i].owner as usize;
            if self.is_ready(owner) && self.speakers[i].wants_start() {
                self.job.device = owner as u8;
                self.job.pipe = i;
                self.job.item = 0;
                self.job.step = Step::SoundNext;
                return Ok(());
            }
            if self.is_ready(owner) && self.speakers[i].wants_end() {
                self.job.device = owner as u8;
                self.job.pipe = i;
                self.job.step = Step::SoundEnded;
                let request = self.speakers[i].end_request();
                return self.ask_for(owner, request, now);
            }
            i += 1;
        }
        Ok(())
    }

    fn is_ready(&self, device: usize) -> bool {
        device < MAX_DEVICES
            && self.devices[device].life == Life::Live
            && self.devices[device].announced
    }

    /// Asks how the job's socket is doing. `view` gives the answer.
    fn look(&mut self, now: u64) -> Result<(), Fault> {
        let Port { hub, number } = self.job.port;
        if hub == FREE {
            return Ok(());
        }
        let owner = self.hub_owner(hub as usize);
        if owner == MAX_DEVICES {
            return Ok(());
        }
        let request =
            Request { to: FROM_HUB_PORT, what: 0, value: 0, index: number as u16, length: 4 };
        self.ask_for(owner, request, now)
    }

    /// The socket's state. For a hub: its state in the lower half and what has
    /// changed in the upper half, or 0 if the hub did not answer.
    fn view(&mut self) -> Result<u32, Fault> {
        let Port { hub, number } = self.job.port;
        if hub == FREE {
            return self.host.port(&mut self.bus, number as u32);
        }
        let owner = self.hub_owner(hub as usize);
        if owner == MAX_DEVICES || self.control.reply != Reply::Good || self.control.got < 4 {
            return Ok(0);
        }
        Ok(self.bus.load32(control_data(owner))?)
    }

    fn port_is_usb3(&self, port: Port) -> bool {
        if port.hub == FREE {
            return self.host.is_usb3(port.number as u32);
        }
        let owner = self.hub_owner(port.hub as usize);
        owner < MAX_DEVICES && self.devices[owner].speed >= SUPER_SPEED
    }

    /// The speed of what is plugged in, or 0 if it makes no sense.
    pub(crate) fn speed(&self, port: Port, seen: u32) -> u8 {
        if port.hub == FREE {
            let speed = (seen >> 10 & 15) as u8;
            let usb3 = self.port_is_usb3(port);
            let good = speed != 0 && speed <= FASTEST && (speed >= SUPER_SPEED) == usb3;
            return if good { speed } else { 0 };
        }
        let owner = self.hub_owner(port.hub as usize);
        if owner == MAX_DEVICES {
            return 0;
        }
        let hub_speed = self.devices[owner].speed;
        if hub_speed >= SUPER_SPEED {
            hub_speed
        } else if seen & 1 << 9 != 0 {
            LOW_SPEED
        } else if seen & 1 << 10 != 0 && hub_speed == HIGH_SPEED {
            HIGH_SPEED
        } else {
            FULL_SPEED
        }
    }

    /// The new device does not work. Try again later, or give up.
    pub(crate) fn setup_failed(&mut self, why: Trouble) {
        let (port, device) = (self.job.port, self.job.device as usize);
        if device < MAX_DEVICES {
            self.fail(device, why);
        } else if port.hub == FREE {
            self.fail_port(port, port.number, 0, why);
        } else {
            let owner = self.hub_owner(port.hub as usize);
            if owner < MAX_DEVICES {
                let hub = &self.devices[owner];
                let (root, route) = (hub.root, longer_route(hub, port.number));
                self.fail_port(port, root, route, why);
            }
        }
        self.done();
    }

    fn advance(&mut self, now: u64) -> Result<(), Fault> {
        match self.job.step {
            Step::Idle => Ok(()),
            Step::Settled
            | Step::Reset
            | Step::ResetLook
            | Step::ResetSeen
            | Step::Rested
            | Step::SlotGiven => self.advance_port(now),
            Step::HubSeen | Step::HubClear => self.advance_hub(now),
            Step::PipeReset | Step::PipeStopped | Step::PipeMade | Step::PipeCleared => {
                self.advance_pipe(now)
            }
            Step::LightsSet | Step::StickWiped | Step::SlotFreed => self.advance_other(),
            Step::SoundNext | Step::SoundAnswered | Step::SoundEnded => self.advance_sound(now),
            _ => self.advance_setup(now),
        }
    }

    /// From a plug in a socket to a place with the controller.
    fn advance_port(&mut self, now: u64) -> Result<(), Fault> {
        let port = self.job.port;
        match self.job.step {
            Step::Settled => {
                self.job.step = Step::Reset;
                self.look(now)?;
            }
            Step::Reset => {
                let seen = self.view()?;
                if seen & PORT_CONNECTED == 0 {
                    // It did not stay.
                    *self.faults(port) = 0;
                    self.done();
                    return Ok(());
                }
                self.job.limit = now + RESET_LIMIT_US;
                self.job.step = Step::ResetLook;
                self.reset_port(seen, now)?;
            }
            Step::ResetLook => {
                self.job.step = Step::ResetSeen;
                self.look(now)?;
            }
            Step::ResetSeen => {
                let seen = self.view()?;
                if seen & PORT_ENABLED != 0 && seen & PORT_RESET == 0 {
                    self.job.seen = seen;
                    self.job.step = Step::Rested;
                    self.job.wait = Wait::Until(now + REST_US);
                } else if now >= self.job.limit {
                    self.setup_failed(Trouble::NotAnswering);
                } else {
                    self.job.step = Step::ResetLook;
                    self.job.wait = Wait::Until(now + RESET_LOOK_US);
                }
            }
            Step::Rested => {
                if self.speed(port, self.job.seen) == 0 {
                    self.setup_failed(Trouble::BadDescription);
                } else {
                    self.job.step = Step::SlotGiven;
                    self.job.wait = Wait::Command;
                    self.host.send(&mut self.bus, now, 0, ENABLE_SLOT)?;
                }
            }
            _ => {
                if self.host.code == code::SUCCESS {
                    let device = self.given_slot()?;
                    self.welcome(device)?;
                } else {
                    self.setup_failed(Trouble::NoRoom);
                }
            }
        }
        Ok(())
    }

    /// A device always starts with a reset, even if the firmware has used it.
    fn reset_port(&mut self, seen: u32, now: u64) -> Result<(), Fault> {
        let port = self.job.port;
        // A USB 3 link that did not come up by itself needs the stronger kind.
        let stuck = self.port_is_usb3(port) && seen & PORT_ENABLED == 0;
        if port.hub == FREE {
            let bits = if stuck { PORT_WARM_RESET } else { PORT_RESET };
            self.job.wait = Wait::Until(now + RESET_LOOK_US);
            return self.host.set_port(&mut self.bus, port.number as u32, bits);
        }
        let owner = self.hub_owner(port.hub as usize);
        if owner == MAX_DEVICES {
            return Ok(());
        }
        let feature = if stuck { HUB_WARM_RESET } else { HUB_RESET };
        let request = Request::plain(TO_HUB_PORT, SET_FEATURE, feature, port.number as u16);
        self.ask_for(owner, request, now)
    }

    /// The place the controller has just given to a new device.
    fn given_slot(&self) -> Result<usize, Fault> {
        let device = self.host.slot.wrapping_sub(1) as usize;
        if device < self.host.slots as usize && self.devices[device].life == Life::None {
            Ok(device)
        } else {
            Err(Fault::Nonsense)
        }
    }

    /// Nobody needs the new place any more, so let a goodbye give it back.
    pub(crate) fn return_slot(&mut self) -> Result<(), Fault> {
        if self.host.code == code::SUCCESS {
            let device = self.given_slot()?;
            self.devices[device].life = Life::Told;
        }
        Ok(())
    }

    /// A hub says something happened in one of its sockets.
    fn advance_hub(&mut self, now: u64) -> Result<(), Fault> {
        let port = self.job.port;
        let owner = self.hub_owner(port.hub as usize);
        if owner == MAX_DEVICES {
            self.done();
            return Ok(());
        }
        if self.job.step == Step::HubSeen {
            if self.control.reply == Reply::Failed {
                // The hub itself is in trouble.
                self.fail(owner, Trouble::NotAnswering);
                self.done();
                return Ok(());
            }
            self.job.seen = self.view()?;
            self.job.item = 0;
            self.job.step = Step::HubClear;
            return Ok(());
        }

        // Mark each change as seen.
        let usb3 = self.devices[owner].speed >= SUPER_SPEED;
        while self.job.item < 8 {
            let feature = if usb3 { CLEAR_USB3 } else { CLEAR_USB2 }[self.job.item];
            let changed = self.job.seen >> (16 + self.job.item) & 1 != 0;
            self.job.item += 1;
            if changed && feature != 0 {
                let number = port.number as u16;
                let clear = Request::plain(TO_HUB_PORT, CLEAR_FEATURE, feature, number);
                return self.ask_for(owner, clear, now);
            }
        }
        if port.number == 0 {
            // The second of the two things a hub can say about itself.
            if self.job.item == 8 {
                self.job.item = 9;
                return self.ask_for(owner, Request::plain(TO_HUB, CLEAR_FEATURE, 1, 0), now);
            }
            self.done();
            return Ok(());
        }
        let seen = self.job.seen;
        let connected = seen & PORT_CONNECTED != 0;
        if !connected || seen & HUB_CONNECT_CHANGED != 0 || seen & PORT_ENABLED == 0 {
            self.lose_at(port);
        }
        if connected {
            self.want(port);
        } else {
            self.unwant(port);
            *self.faults(port) = 0;
        }
        self.done();
        Ok(())
    }

    /// Brings an endpoint back after an error, on both sides.
    fn advance_pipe(&mut self, now: u64) -> Result<(), Fault> {
        let device = self.job.device as usize % MAX_DEVICES;
        let pipe = self.job.pipe % PIPES;
        let end = self.devices[device].pipes[pipe].end;
        match self.job.step {
            // Either of the first two may be refused, depending on whether the
            // endpoint had stopped by itself. After both, it has.
            Step::PipeReset => {
                self.job.step = Step::PipeStopped;
                self.job.wait = Wait::Command;
                self.job.item = 0;
                self.endpoint_command(device, end.index(), RESET_ENDPOINT)?;
            }
            Step::PipeStopped if self.job.item == 0 => {
                self.job.item = 1;
                self.job.wait = Wait::Command;
                self.endpoint_command(device, end.index(), STOP_ENDPOINT)?;
            }
            Step::PipeStopped => {
                // Dropping and adding the endpoint also makes the controller count
                // packets from the start, as the device will after `PipeCleared`.
                self.reset_pipe(device, pipe)?;
                self.describe(device, 1 | 1 << end.index(), 1 << end.index())?;
                self.job.step = Step::PipeMade;
                self.command(device, CONFIGURE)?;
            }
            Step::PipeMade => {
                if self.host.code != code::SUCCESS {
                    self.fail(device, Trouble::NotAnswering);
                    self.done();
                    return Ok(());
                }
                self.job.step = Step::PipeCleared;
                self.control.reply = Reply::Good;
                if end.kind() != TIMED {
                    let clear = Request::plain(TO_ENDPOINT, CLEAR_FEATURE, 0, end.address as u16);
                    self.ask_for(device, clear, now)?;
                }
            }
            _ => {
                if self.control.reply == Reply::Good {
                    let p = &mut self.devices[device].pipes[pipe];
                    p.state = PipeState::Running;
                    if matches!(p.user, User::Input(_) | User::Hub(_) | User::Feedback(_)) {
                        self.listen(device, pipe)?;
                    }
                } else {
                    self.fail(device, Trouble::NotAnswering);
                }
                self.done();
            }
        }
        Ok(())
    }

    fn advance_other(&mut self) -> Result<(), Fault> {
        let device = self.job.device as usize % MAX_DEVICES;
        match self.job.step {
            Step::StickWiped => {
                if self.control.reply == Reply::Good {
                    self.stick_wiped(self.job.item % MAX_STICKS);
                } else {
                    self.fail(device, Trouble::NotAnswering);
                }
            }
            Step::SlotFreed => {
                if !matches!(self.host.code, code::SUCCESS | code::SLOT_NOT_ENABLED) {
                    return Err(Fault::Nonsense);
                }
                self.bus.store64(Self::context_entry(device), 0)?;
                self.free_device(device);
            }
            _ => {} // a keyboard that refuses to show its lights is still useful
        }
        self.done();
        Ok(())
    }

    /// Starts or ends playing.
    fn advance_sound(&mut self, now: u64) -> Result<(), Fault> {
        let device = self.job.device as usize % MAX_DEVICES;
        let speaker = self.job.pipe % MAX_SPEAKERS;
        if self.job.step == Step::SoundEnded {
            self.sound_ended(device, speaker);
            self.done();
            return Ok(());
        }
        if self.job.step == Step::SoundAnswered {
            if self.job.item == 0 && self.control.reply != Reply::Good {
                // Without this first request there is no sound at all.
                self.fail(device, Trouble::NotAnswering);
                self.done();
                return Ok(());
            }
            let got = self.control.got.min(8);
            self.copy_in(control_data(device), got)?;
            if self.control.reply == Reply::Good {
                self.speakers[speaker].learn(self.job.item, &self.page[..got]);
            } else {
                self.speakers[speaker].refused(self.job.item);
            }
            self.job.item += 1;
        }
        // Skip the requests that this speaker does not need.
        while self.job.item < crate::speaker::START_STEPS {
            if let Some((request, data)) = self.speakers[speaker].start_request(self.job.item) {
                if request.to & 0x80 == 0 {
                    self.bus.store32(control_data(device), data)?;
                }
                self.job.step = Step::SoundAnswered;
                return self.ask_for(device, request, now);
            }
            self.job.item += 1;
        }
        self.sound_started(device, speaker)?;
        self.done();
        Ok(())
    }
}

/// The path to a device behind this hub: one digit for each hub on the way.
pub(crate) fn longer_route(hub: &Device, port: u8) -> u32 {
    let digit = if hub.depth < 5 { port as u32 & 15 } else { 0 };
    hub.route | digit << (4 * (hub.depth as u32).min(4))
}
