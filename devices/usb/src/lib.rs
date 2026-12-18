//! USB: the xHCI controller that every modern PC has, and drivers for hubs,
//! keyboards, mice, tablets, media buttons, sticks and speakers.
//!
//! One [`Usb`] looks after one controller and everything plugged into it:
//!
//! - Call [`Usb::poll`] again and again. Each call does a little work and returns.
//! - After each call, take all events with [`Usb::next_event`].
//! - Sticks and speakers have their own calls: see `stick.rs` and `speaker.rs`.
//! - Before its memory is used for anything else, call [`Usb::shut_down`] and wait
//!   for [`Usb::memory_is_free`].
//!
//! A device is never trusted. What it sends is copied once, checked, and only then
//! used. A device that keeps failing is started again, then given up on. If the
//! controller itself fails, it is reset and everything comes back, and after
//! too many faults in a row it is switched off for good.
//!
//! Written from the public specifications named in each file. No driver code was
//! copied.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

mod control;
mod describe;
mod device;
mod hid;
mod host;
mod job;
mod layout;
mod news;
mod pipe;
mod ring;
mod setup;
mod speaker;
mod stick;

pub use host::Fault;
pub use layout::{MAX_DEVICES, MEMORY_MAX, MEMORY_MIN, STICK_BUFFER};
pub use news::{Event, IS_HUB, IS_INPUT, IS_SPEAKER, IS_STICK, Id, Press, Trouble};
pub use speaker::{Frame, SpeakerInfo};
pub use stick::{Refusal, SERIAL_LEN, StickInfo};

use chos_bus::Bus;
use control::Control;
use device::{Device, HUB_PORTS, Hub, Life, Port};
use hid::{FREE, Hid};
use host::{Host, News as HostNews, PORT_CONNECT_CHANGED, PORT_CONNECTED, PORT_ENABLE_CHANGED};
use host::{PORT_ENABLED, PORT_POWER, Phase};
use job::Job;
use layout::{CONTEXTS, MAX_SPEAKERS, MAX_STICKS, PAGE};
use news::News;
use speaker::Speaker;
use stick::Stick;

const MAX_HIDS: usize = 16;
const MAX_HUBS: usize = 8;
/// Events from the controller handled in one poll. It is more than can be waiting
/// in ordinary use, also when we are only called once for each picture on screen.
const MAX_EVENTS: u32 = 128;
/// A controller that talks without end for this many polls is broken.
const MAX_FLOOD: u32 = 1_000;
/// A device gets this many chances until it is plugged in again.
const MAX_FAULTS: u8 = 3;
/// The controller gets this many, until it has been well for a while.
const MAX_RESTARTS: u32 = 5;
const WELL_AGAIN_US: u64 = 60_000_000;

// Kinds of light on a keyboard.
pub const NUM_LOCK: u8 = 1;
pub const CAPS_LOCK: u8 = 2;
pub const SCROLL_LOCK: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Running,
    /// Switched off by [`Usb::shut_down`], or about to be.
    Stopped,
    /// Switched off after too many faults. The last one is given.
    Failed(Fault),
}

/// One controller and all its devices. It is large, so keep it in a fixed place.
///
/// It owns the bus, so nobody can reach a device except by asking here.
pub struct Usb<B: Bus> {
    bus: B,
    host: Host,
    devices: [Device; MAX_DEVICES],
    hids: [Hid; MAX_HIDS],
    hubs: [Hub; MAX_HUBS],
    sticks: [Stick; MAX_STICKS],
    speakers: [Speaker; MAX_SPEAKERS],
    news: News,
    job: Job,
    control: Control,
    /// Where bytes from a device are copied before anything looks at them.
    page: [u8; PAGE as usize],
    /// One bit for each socket on the PC with a device that is not set up yet.
    wanted: [u32; 8],
    root_faults: [u8; 256],
    plugged: u32,
    /// The controller was reset, so every device must be forgotten first.
    losing_all: bool,
    lights: u8,
    flood: u32,
    restarts: u32,
    last_fault: Fault,
    last_fault_at: u64,
}

impl<B: Bus> Usb<B> {
    /// `window_len` is the size of the controller's first window (PCI BAR 0). The
    /// bus needs at least [`MEMORY_MIN`] bytes of memory, and a few pages more for
    /// most real controllers.
    pub const fn new(bus: B, window_len: u32) -> Self {
        Usb {
            bus,
            host: Host::new(window_len),
            devices: [Device::NONE; MAX_DEVICES],
            hids: [Hid::EMPTY; MAX_HIDS],
            hubs: [Hub::NONE; MAX_HUBS],
            sticks: [Stick::NONE; MAX_STICKS],
            speakers: [Speaker::NONE; MAX_SPEAKERS],
            news: News::EMPTY,
            job: Job::NONE,
            control: Control::NONE,
            page: [0; PAGE as usize],
            wanted: [0; 8],
            root_faults: [0; 256],
            plugged: 0,
            losing_all: false,
            lights: 0,
            flood: 0,
            restarts: 0,
            last_fault: Fault::Broken,
            last_fault_at: 0,
        }
    }

    /// Does a bounded amount of work. Never waits.
    pub fn poll(&mut self) -> Status {
        let now = self.bus.now_us();
        self.tell_gone();
        let result = match self.host.phase {
            Phase::Failed | Phase::Stopped => Ok(()),
            Phase::Running => self.work(now),
            Phase::Stopping => self.host.advance(&mut self.bus, now),
            _ if self.losing_all => {
                self.forget_one();
                Ok(())
            }
            _ => self.start(now),
        };
        if let Err(fault) = result {
            self.trouble(fault, now);
        }
        match self.host.phase {
            Phase::Failed => {
                self.forget_one();
                Status::Failed(self.last_fault)
            }
            Phase::Stopping | Phase::Stopped => {
                self.forget_one();
                Status::Stopped
            }
            Phase::Running => Status::Running,
            _ => Status::Starting,
        }
    }

    /// Lets go of every device and switches the controller off for good. Keep
    /// calling `poll` until [`Usb::memory_is_free`]. A stick that is being written
    /// is cut off, so wait for `StickDone` and flush it first.
    pub fn shut_down(&mut self) {
        let now = self.bus.now_us();
        if let Err(fault) = self.host.stop(&mut self.bus, now) {
            return self.trouble(fault, now);
        }
        if matches!(self.host.phase, Phase::Stopping | Phase::Stopped) {
            self.drop_everything();
        }
    }

    /// The controller reads and writes its shared memory by itself, at any moment.
    /// Only when this is true has it stopped doing so. After a failure it may never
    /// be: then only switching the device off on its bus helps.
    pub fn memory_is_free(&self) -> bool {
        match self.host.phase {
            Phase::Off | Phase::Stopped => true,
            Phase::Failed => self.last_fault == Fault::Gone,
            _ => false,
        }
    }

    /// The oldest event that nobody has taken yet. Take them all after each poll:
    /// if too many are waiting, the driver stops listening to devices.
    pub fn next_event(&mut self) -> Option<Event> {
        self.news.take()
    }

    /// Sets the lights on every keyboard, now and when one is plugged in.
    pub fn set_lights(&mut self, lights: u8) {
        self.lights = lights & 7;
    }

    fn start(&mut self, now: u64) -> Result<(), Fault> {
        self.host.advance(&mut self.bus, now)?;
        if self.host.phase == Phase::Running {
            let mut port = 1;
            while port <= self.host.ports {
                self.look_at_port(port)?;
                port += 1;
            }
        }
        Ok(())
    }

    fn work(&mut self, now: u64) -> Result<(), Fault> {
        let mut count = 0;
        // Each event leads to at most `MOST` events of our own.
        while count < MAX_EVENTS && self.news.has_room() {
            match self.host.next_news(&mut self.bus)? {
                HostNews::None => break,
                HostNews::Other => {}
                HostNews::Port(port) => self.look_at_port(port)?,
                HostNews::Transfer(transfer) => self.transfer(transfer)?,
            }
            count += 1;
        }
        if count > 0 {
            self.host.finish_news(&mut self.bus)?;
        }
        if !self.news.has_room() {
            return Ok(());
        }
        if count == MAX_EVENTS {
            // There may be more. Time limits only count once we have heard it all.
            self.flood += 1;
            return if self.flood > MAX_FLOOD { Err(Fault::Nonsense) } else { Ok(()) };
        }
        self.flood = 0;
        self.host.check_health(&mut self.bus, now)?;
        self.step_control(now)?;
        self.step_job(now)?;
        let mut i = 0;
        while i < MAX_STICKS {
            self.step_stick(i, now)?;
            i += 1;
        }
        self.step_speakers(now)
    }

    /// The controller had a fault. Reset it, or give up.
    fn trouble(&mut self, fault: Fault, now: u64) {
        if now.saturating_sub(self.last_fault_at) > WELL_AGAIN_US {
            self.restarts = 0;
        }
        self.last_fault = fault;
        self.last_fault_at = now;
        self.restarts += 1;
        let hopeless = match fault {
            Fault::Gone | Fault::BadRegisters | Fault::DriverBug => true,
            Fault::NotEnoughMemory | Fault::CannotReachMemory => true,
            _ => self.restarts > MAX_RESTARTS || self.host.phase == Phase::Stopping,
        };
        // A device can make the controller hang. Find out which one it is.
        if fault == Fault::NoAnswer
            && let Some(port) = self.job_root()
        {
            let faults = &mut self.root_faults[port as usize];
            *faults = faults.saturating_add(1);
            if *faults == MAX_FAULTS {
                self.news.push(Event::GaveUp { port, route: 0, why: Trouble::NotAnswering });
            }
        }
        self.drop_everything();
        if hopeless || self.host.halt(&mut self.bus, now).is_err() {
            self.host.fail(&mut self.bus);
        } else {
            self.news.push(Event::Restarting { why: fault });
        }
    }

    /// Stops all work, and loses every device.
    fn drop_everything(&mut self) {
        self.flood = 0;
        self.job = Job::NONE;
        self.control = Control::NONE;
        self.wanted = [0; 8];
        self.losing_all = true;
        let mut i = 0;
        while i < MAX_DEVICES {
            self.lose(i);
            i += 1;
        }
    }

    /// After a reset the controller knows no devices, so they need no goodbye.
    fn forget_one(&mut self) {
        let mut i = 0;
        while i < MAX_DEVICES {
            if self.devices[i].life != Life::None {
                if self.devices[i].life == Life::Told {
                    self.free_device(i);
                }
                return;
            }
            i += 1;
        }
        self.losing_all = false;
    }

    /// Something happened to a socket on the PC itself.
    fn look_at_port(&mut self, number: u32) -> Result<(), Fault> {
        let state = self.host.take_port(&mut self.bus, number)?;
        if state & PORT_POWER == 0 {
            self.host.set_port(&mut self.bus, number, PORT_POWER)?;
        }
        let port = Port { hub: FREE, number: number as u8 };
        let connected = state & PORT_CONNECTED != 0;
        let switched_off = state & PORT_ENABLE_CHANGED != 0 && state & PORT_ENABLED == 0;
        if !connected || state & PORT_CONNECT_CHANGED != 0 || switched_off {
            self.lose_at(port);
        }
        if connected {
            self.want(port);
        } else {
            self.unwant(port);
            *self.faults(port) = 0;
        }
        Ok(())
    }

    fn faults(&mut self, port: Port) -> &mut u8 {
        let number = port.number as usize;
        if port.hub == FREE {
            &mut self.root_faults[number]
        } else {
            &mut self.hubs[port.hub as usize % MAX_HUBS].faults[number % (HUB_PORTS + 1)]
        }
    }

    /// Notes that a device here waits to be set up, unless we gave up on it.
    fn want(&mut self, port: Port) {
        if *self.faults(port) < MAX_FAULTS {
            let (word, bit) = self.wanted_bit(port);
            *word |= bit;
        }
    }

    fn unwant(&mut self, port: Port) {
        let (word, bit) = self.wanted_bit(port);
        *word &= !bit;
    }

    fn wanted_bit(&mut self, port: Port) -> (&mut u32, u32) {
        let bit = 1 << (port.number % 32);
        if port.hub == FREE {
            (&mut self.wanted[port.number as usize / 32], bit)
        } else {
            (&mut self.hubs[port.hub as usize % MAX_HUBS].wanted, bit)
        }
    }

    /// The device in this socket, or `MAX_DEVICES`. It may be on its way out.
    fn device_at(&self, port: Port) -> usize {
        let mut i = 0;
        while i < MAX_DEVICES {
            if self.devices[i].life != Life::None && self.devices[i].port == port {
                return i;
            }
            i += 1;
        }
        MAX_DEVICES
    }

    fn lose_at(&mut self, port: Port) {
        let device = self.device_at(port);
        if device < MAX_DEVICES {
            self.lose(device);
        }
    }

    /// The device is gone, and with it everything plugged into it.
    fn lose(&mut self, device: usize) {
        if self.devices[device].life != Life::Live {
            return;
        }
        self.devices[device].life = Life::Gone;
        // Hubs are at most five deep, so five rounds reach everything.
        let mut round = 0;
        while round < 5 {
            let mut i = 0;
            while i < MAX_DEVICES {
                let hub = self.devices[i].port.hub as usize;
                if self.devices[i].life == Life::Live && hub < MAX_HUBS {
                    let owner = self.hubs[hub].owner as usize;
                    if owner < MAX_DEVICES && self.devices[owner].life != Life::Live {
                        self.devices[i].life = Life::Gone;
                    }
                }
                i += 1;
            }
            round += 1;
        }
    }

    /// The device keeps making errors. Set it up again from the start, or give up.
    fn fail(&mut self, device: usize, why: Trouble) {
        if self.devices[device].life != Life::Live {
            return;
        }
        let (port, root, route) = {
            let device = &self.devices[device];
            (device.port, device.root, device.route)
        };
        self.lose(device);
        self.fail_port(port, root, route, why);
    }

    fn fail_port(&mut self, port: Port, root: u8, route: u32, why: Trouble) {
        let faults = self.faults(port);
        *faults = faults.saturating_add(1);
        if *faults < MAX_FAULTS {
            self.want(port);
        } else {
            self.unwant(port);
            self.news.push(Event::GaveUp { port: root, route, why });
        }
    }

    /// Tells others that devices are gone, and lets go of their keys. This does not
    /// wait for the controller, so that no key seems stuck.
    fn tell_gone(&mut self) {
        let mut i = 0;
        while i < MAX_DEVICES {
            if self.devices[i].life == Life::Gone {
                let id = self.id(i);
                let mut h = 0;
                while h < MAX_HIDS {
                    if !self.news.has_room() {
                        return;
                    }
                    if self.hids[h].owner as usize == i {
                        self.hids[h].let_go(id, &mut self.news);
                    }
                    h += 1;
                }
                if self.devices[i].announced {
                    self.news.push(Event::Disconnected { id });
                }
                self.devices[i].life = Life::Told;
            }
            i += 1;
        }
    }

    /// The controller no longer uses this device's memory, so others may have it.
    fn free_device(&mut self, device: usize) {
        let owner = device as u8;
        let mut i = 0;
        while i < MAX_HIDS {
            if self.hids[i].owner == owner {
                self.hids[i].clear();
            }
            i += 1;
        }
        i = 0;
        while i < MAX_HUBS {
            if self.hubs[i].owner == owner {
                self.hubs[i] = Hub::NONE;
            }
            i += 1;
        }
        i = 0;
        while i < MAX_STICKS {
            if self.sticks[i].owner == owner {
                self.sticks[i] = Stick::NONE;
            }
            i += 1;
        }
        i = 0;
        while i < MAX_SPEAKERS {
            if self.speakers[i].owner == owner {
                self.speakers[i] = Speaker::NONE;
            }
            i += 1;
        }
        self.devices[device] = Device::NONE;
    }

    fn id(&self, device: usize) -> Id {
        Id(self.devices[device].number << 8 | device as u32)
    }

    /// The device with this number, if it is still there and ready.
    fn find_device(&self, id: Id) -> usize {
        let device = (id.0 & 0xff) as usize;
        let good = device < MAX_DEVICES
            && self.devices[device].life == Life::Live
            && self.devices[device].announced
            && self.id(device) == id;
        if good { device } else { MAX_DEVICES }
    }

    /// Where the controller finds the address of what it writes about a device.
    fn context_entry(device: usize) -> u32 {
        CONTEXTS + (device as u32 + 1) * 8
    }

    /// Copies bytes from a device into `page`.
    fn copy_in(&mut self, offset: u32, len: usize) -> Result<(), Fault> {
        let len = len.min(PAGE as usize);
        let mut at = 0;
        while at < len {
            let word = self.bus.load32(offset + at as u32)?.to_le_bytes();
            let mut i = 0;
            while i < 4 && at + i < len {
                self.page[at + i] = word[i];
                i += 1;
            }
            at += 4;
        }
        Ok(())
    }

    fn copy_out(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Fault> {
        let mut at = 0;
        while at < bytes.len() {
            let mut word = [0; 4];
            let mut i = 0;
            while i < 4 && at + i < bytes.len() {
                word[i] = bytes[at + i];
                i += 1;
            }
            self.bus.store32(offset + at as u32, u32::from_le_bytes(word))?;
            at += 4;
        }
        Ok(())
    }
}

#[cfg(test)]
mod pretend;
#[cfg(test)]
mod tests;
