//! Setting up a new device: giving it an address, asking what it is, and starting
//! each part of it that we have a driver for.

use crate::control::{Reply, Request};
use crate::describe::{self, CLASS_HUB, CLASS_INPUT, CLASS_STORAGE};
use crate::device::*;
use crate::hid::{FREE, Layout, SIMPLE_KEYBOARD, SIMPLE_MOUSE};
use crate::host::*;
use crate::job::*;
use crate::layout::*;
use crate::news::{Event, IS_HUB, IS_INPUT, IS_SPEAKER, IS_STICK, Trouble};
use crate::pipe::can_listen;
use crate::{MAX_DEVICES, MAX_FAULTS, MAX_HIDS, MAX_HUBS, Usb};
use chos_bus::Bus;

/// A device may rest this long after getting its address.
const ADDRESS_REST_US: u64 = 10 * MS;
const MAX_DEPTH: u8 = 5;
/// Interfaces of one kind that we look at.
const MAX_PARTS: u32 = 8;

const GET_DESCRIPTOR: u8 = 6;
const SET_CONFIGURATION: u8 = 9;
const FROM_DEVICE: u8 = 0x80;
const FROM_INTERFACE: u8 = 0x81;
const FROM_HUB: u8 = 0xa0;
const HUB_POWER: u16 = 8;

impl<B: Bus> Usb<B> {
    /// Gives a new device its place and its address.
    pub(crate) fn welcome(&mut self, device: usize) -> Result<(), Fault> {
        let port = self.job.port;
        self.plugged = (self.plugged + 1) & 0xff_ffff;
        let mut new = Device::NONE;
        new.life = Life::Live;
        new.number = self.plugged;
        new.port = port;
        new.root = port.number;
        new.speed = self.speed(port, self.job.seen);
        let owner = if port.hub == FREE { MAX_DEVICES } else { self.hub_owner(port.hub as usize) };
        if owner < MAX_DEVICES {
            let hub = &self.devices[owner];
            new.root = hub.root;
            new.depth = hub.depth + 1;
            new.route = longer_route(hub, port.number);
            if new.speed < HIGH_SPEED {
                let here = [owner as u8 + 1, port.number];
                new.translator = if hub.speed == HIGH_SPEED { here } else { hub.translator };
            }
        }
        // The first guess, always allowed. The device says later what it can do.
        new.packet = match new.speed {
            HIGH_SPEED => 64,
            SUPER_SPEED.. => 512,
            _ => 8,
        };
        self.devices[device] = new;
        self.job.device = device as u8;
        if new.depth > MAX_DEPTH {
            self.devices[device].life = Life::Told;
            *self.faults(port) = MAX_FAULTS;
            let why = Trouble::TooManyHubs;
            self.news.push(Event::GaveUp { port: new.root, route: new.route, why });
            self.done();
            return Ok(());
        }
        let context = context(device);
        crate::ring::zero(&mut self.bus, context, 0x800)?;
        self.devices[device].ring.reset(&mut self.bus, control_ring(device), RING_LEN)?;
        let at = self.bus.device_address(context)?;
        self.bus.store64(Self::context_entry(device), at)?;
        self.describe(device, 3, 0)?;
        self.job.step = Step::Addressed;
        self.command(device, ADDRESS_DEVICE)
    }

    pub(crate) fn advance_setup(&mut self, now: u64) -> Result<(), Fault> {
        let device = self.job.device as usize % MAX_DEVICES;
        match self.job.step {
            Step::Addressed
            | Step::AddressRested
            | Step::StartRead
            | Step::PacketSet
            | Step::DeviceRead
            | Step::ConfigurationStart => self.advance_questions(device, now),
            Step::ConfigurationRead | Step::PipesMade | Step::Configured => {
                self.advance_pipes(device, now)
            }
            Step::HubRead | Step::HubMade | Step::HubPowerOn | Step::HubPowered => {
                self.advance_new_hub(device, now)
            }
            Step::NextPart | Step::LayoutRead | Step::ProtocolSet | Step::RepeatSet => {
                self.advance_input(device, now)
            }
            _ => self.advance_others(device, now),
        }
    }

    fn give_up(&mut self, why: Trouble) -> Result<(), Fault> {
        self.setup_failed(why);
        Ok(())
    }

    /// Which of the two went wrong: no answer, or an answer that is no good.
    fn blame(&self) -> Trouble {
        let answered = self.control.reply == Reply::Good;
        if answered { Trouble::BadDescription } else { Trouble::NotAnswering }
    }

    /// Asks the device what it is.
    fn advance_questions(&mut self, device: usize, now: u64) -> Result<(), Fault> {
        match self.job.step {
            Step::Addressed => {
                if self.host.code != code::SUCCESS {
                    return self.give_up(Trouble::NotAnswering);
                }
                self.job.step = Step::AddressRested;
                self.job.wait = Wait::Until(now + ADDRESS_REST_US);
            }
            Step::AddressRested => {
                self.job.step = Step::StartRead;
                self.ask_for(device, descriptor(1, 8), now)?;
            }
            Step::StartRead => {
                let got = self.control.got.min(8);
                self.copy_in(control_data(device), got)?;
                let speed = self.devices[device].speed;
                let packet = describe::control_packet(&self.page[..got], speed);
                if packet == 0 {
                    return self.give_up(self.blame());
                }
                self.job.step = Step::PacketSet;
                if packet != self.devices[device].packet {
                    self.devices[device].packet = packet;
                    self.describe(device, 2, 0)?;
                    self.command(device, EVALUATE)?;
                }
            }
            Step::PacketSet => {
                if self.host.code != code::SUCCESS {
                    return self.give_up(Trouble::NotAnswering);
                }
                self.job.step = Step::DeviceRead;
                self.ask_for(device, descriptor(1, 18), now)?;
            }
            Step::DeviceRead => {
                let got = self.control.got.min(18);
                self.copy_in(control_data(device), got)?;
                let Some(about) = describe::device(&self.page[..got]) else {
                    return self.give_up(self.blame());
                };
                let d = &mut self.devices[device];
                (d.class, d.vendor, d.product, d.serial_text) = about;
                self.job.step = Step::ConfigurationStart;
                self.ask_for(device, descriptor(2, 9), now)?;
            }
            _ => {
                let got = self.control.got.min(9);
                self.copy_in(control_data(device), got)?;
                let Some((len, number)) = describe::configuration(&self.page[..got]) else {
                    return self.give_up(self.blame());
                };
                self.devices[device].configuration = number;
                self.job.step = Step::ConfigurationRead;
                // If it is longer than our buffer, the part that fits is still useful.
                self.ask_for(device, descriptor(2, len.min(PAGE as u16)), now)?;
            }
        }
        Ok(())
    }

    /// Takes the endpoints we need into use, and switches the device on.
    fn advance_pipes(&mut self, device: usize, now: u64) -> Result<(), Fault> {
        match self.job.step {
            Step::ConfigurationRead => {
                if self.control.reply != Reply::Good {
                    return self.give_up(Trouble::NotAnswering);
                }
                let got = self.control.got.min(PAGE as usize);
                self.copy_in(control_data(device), got)?;
                self.claim(device, got);
                let mut add = 1;
                let mut pipe = 0;
                while pipe < PIPES {
                    if self.devices[device].pipes[pipe].state != PipeState::Unused {
                        self.reset_pipe(device, pipe)?;
                        add |= 1 << self.devices[device].pipes[pipe].end.index();
                    }
                    pipe += 1;
                }
                if add == 1 {
                    // Nothing here for us, so leave the device switched off.
                    self.announce(device);
                    return Ok(());
                }
                self.describe(device, add, 0)?;
                self.job.step = Step::PipesMade;
                self.command(device, CONFIGURE)?;
            }
            Step::PipesMade => {
                if self.host.code != code::SUCCESS {
                    return self.give_up(Trouble::NoRoom);
                }
                let number = self.devices[device].configuration as u16;
                self.job.step = Step::Configured;
                self.ask_for(device, Request::plain(0, SET_CONFIGURATION, number, 0), now)?;
            }
            _ => {
                if self.control.reply != Reply::Good {
                    return self.give_up(Trouble::NotAnswering);
                }
                self.job.item = 0;
                self.job.step = Step::NextPart;
            }
        }
        Ok(())
    }

    /// Sees what the device can do, and takes a place for each part we can use.
    fn claim(&mut self, device: usize, len: usize) {
        let speed = self.devices[device].speed;
        let owner = device as u8;
        if self.devices[device].class == CLASS_HUB {
            let text = &self.page[..len];
            let found = describe::find(text, speed, CLASS_HUB, describe::INTERRUPT, 0);
            let Some(found) = found else { return };
            let mut i = 0;
            while i < MAX_HUBS && self.hubs[i].owner != FREE {
                i += 1;
            }
            if i < MAX_HUBS
                && can_listen(&found.input)
                && self.add_pipe(device, found.input, User::Hub(i as u8)) < PIPES
            {
                self.hubs[i] = Hub { owner, ..Hub::NONE };
            }
            return;
        }

        let mut skip = 0;
        while skip < MAX_PARTS {
            let text = &self.page[..len];
            let found = describe::find(text, speed, CLASS_STORAGE, describe::BULK, skip);
            let Some(found) = found else { break };
            if self.claim_stick(device, &found) {
                break;
            }
            skip += 1;
        }
        if let Some(sound) = describe::find_sound(&self.page[..len], speed) {
            self.claim_speaker(device, sound);
        }
        skip = 0;
        while skip < MAX_PARTS {
            let text = &self.page[..len];
            let found = describe::find(text, speed, CLASS_INPUT, describe::INTERRUPT, skip);
            let Some(found) = found else { break };
            skip += 1;
            let mut i = 0;
            while i < MAX_HIDS && self.hids[i].owner != FREE {
                i += 1;
            }
            if i == MAX_HIDS || found.text_len == 0 || !can_listen(&found.input) {
                continue;
            }
            if self.add_pipe(device, found.input, User::Input(i as u8)) < PIPES {
                let hid = &mut self.hids[i];
                hid.owner = owner;
                hid.interface = found.number;
                hid.description_len = found.text_len.min(PAGE as u16);
                hid.simple = if found.subclass == 1 { found.protocol } else { 0 };
            }
        }
    }

    /// Everything is ready. From now on others can use the device.
    fn announce(&mut self, device: usize) {
        let owner = device as u8;
        let mut kinds = 0;
        let mut i = 0;
        while i < MAX_HIDS {
            if self.hids[i].owner == owner {
                kinds |= IS_INPUT;
            }
            if i < MAX_HUBS && self.hubs[i].owner == owner {
                kinds |= IS_HUB;
            }
            if i < MAX_STICKS && self.sticks[i].owner == owner {
                kinds |= IS_STICK;
            }
            if i < MAX_SPEAKERS && self.speakers[i].owner == owner {
                kinds |= IS_SPEAKER;
            }
            i += 1;
        }
        self.devices[device].announced = true;
        let d = &self.devices[device];
        let (vendor, product) = (d.vendor, d.product);
        self.news.push(Event::Connected { id: self.id(device), kinds, vendor, product });
        self.done();
    }

    /// Starts keyboards, mice and the like, one after the other.
    fn advance_input(&mut self, device: usize, now: u64) -> Result<(), Fault> {
        let item = self.job.item % MAX_HIDS;
        let index = self.hids[item].interface as u16;
        match self.job.step {
            Step::NextPart => {
                while self.job.item < MAX_HIDS {
                    let hid = &self.hids[self.job.item];
                    if hid.owner as usize == device {
                        let request = Request {
                            to: FROM_INTERFACE,
                            what: GET_DESCRIPTOR,
                            value: 0x22 << 8,
                            index: hid.interface as u16,
                            length: hid.description_len,
                        };
                        self.job.step = Step::LayoutRead;
                        return self.ask_for(device, request, now);
                    }
                    self.job.item += 1;
                }
                return self.start_others(device, now);
            }
            Step::LayoutRead => {
                let got = self.control.got.min(PAGE as usize);
                self.copy_in(control_data(device), got)?;
                let hid = &mut self.hids[item];
                let mut full = 1;
                if hid.learn(&self.page[..got]) != Layout::Good || hid.longest() > BUFFER_LEN {
                    // Fall back on the simple layout, if the device has one.
                    full = 0;
                    let simple: &[u8] = match hid.simple {
                        1 => &SIMPLE_KEYBOARD[..],
                        2 => &SIMPLE_MOUSE[..],
                        _ => &[],
                    };
                    if hid.learn(simple) != Layout::Good {
                        // Leave this part alone. Others may still be useful.
                        hid.clear();
                        self.job.item += 1;
                        self.job.step = Step::NextPart;
                        return Ok(());
                    }
                }
                self.job.step = Step::ProtocolSet;
                if hid.simple != 0 {
                    let request = Request::plain(TO_INTERFACE, 0x0b, full, index);
                    self.ask_for(device, request, now)?;
                }
            }
            Step::ProtocolSet => {
                // "Speak only when something changes." Many mice refuse this, which
                // does no harm, and so does refusing the request before it.
                self.job.step = Step::RepeatSet;
                self.ask_for(device, Request::plain(TO_INTERFACE, 0x0a, 0, index), now)?;
            }
            _ => {
                if self.control.reply == Reply::Failed {
                    return self.give_up(Trouble::NotAnswering);
                }
                let length = self.hids[item].longest();
                self.start_listening(device, User::Input(item as u8), length)?;
                self.job.item += 1;
                self.job.step = Step::NextPart;
            }
        }
        Ok(())
    }

    /// The parts of which a device has at most one.
    fn start_others(&mut self, device: usize, now: u64) -> Result<(), Fault> {
        let mut i = 0;
        while i < MAX_HUBS {
            if self.hubs[i].owner as usize == device {
                self.job.item = i;
                self.job.step = Step::HubRead;
                let usb3 = self.devices[device].speed >= SUPER_SPEED;
                let request = Request {
                    to: FROM_HUB,
                    what: GET_DESCRIPTOR,
                    value: if usb3 { 0x2a00 } else { 0x2900 },
                    index: 0,
                    length: if usb3 { 12 } else { 15 },
                };
                return self.ask_for(device, request, now);
            }
            i += 1;
        }
        i = 0;
        while i < MAX_STICKS {
            if self.sticks[i].owner as usize == device {
                self.job.item = i;
                let text = self.devices[device].serial_text as u16;
                if text == 0 {
                    self.start_stick(device, i);
                    break;
                }
                self.job.step = Step::SerialRead;
                let request = Request {
                    to: FROM_DEVICE,
                    what: GET_DESCRIPTOR,
                    value: 3 << 8 | text,
                    index: 0x0409, // in English
                    length: 255,
                };
                return self.ask_for(device, request, now);
            }
            i += 1;
        }
        self.start_sound(device, now)
    }

    fn advance_new_hub(&mut self, device: usize, now: u64) -> Result<(), Fault> {
        let item = self.job.item % MAX_HUBS;
        match self.job.step {
            Step::HubRead => {
                let got = self.control.got.min(16);
                self.copy_in(control_data(device), got)?;
                let ports = self.page[2].min(HUB_PORTS as u8);
                if got < 7 || ports == 0 {
                    return self.give_up(self.blame());
                }
                // The time its power needs, in steps of 2 ms, and some to spare.
                self.job.limit = (100 + self.page[5] as u64 * 2) * MS;
                self.hubs[item].ports = ports;
                // Tell the controller that this is a hub, and how big.
                self.describe(device, 1, 0)?;
                self.job.step = Step::HubMade;
                self.command(device, CONFIGURE)?;
            }
            Step::HubMade => {
                if self.host.code != code::SUCCESS {
                    return self.give_up(Trouble::NoRoom);
                }
                self.job.seen = 1;
                self.job.step = Step::HubPowerOn;
                let d = &self.devices[device];
                if d.speed >= SUPER_SPEED {
                    let depth = Request::plain(TO_HUB, 12, d.depth as u16, 0);
                    self.ask_for(device, depth, now)?;
                }
            }
            Step::HubPowerOn => {
                let port = self.job.seen;
                if port <= self.hubs[item].ports as u32 {
                    self.job.seen += 1;
                    let power = Request::plain(TO_HUB_PORT, SET_FEATURE, HUB_POWER, port as u16);
                    self.ask_for(device, power, now)?;
                } else {
                    self.job.step = Step::HubPowered;
                    self.job.wait = Wait::Until(now + self.job.limit);
                }
            }
            _ => {
                let hub = &mut self.hubs[item];
                hub.look = (2 << hub.ports) - 2;
                let length = (hub.ports as u32 + 8) / 8;
                self.start_listening(device, User::Hub(item as u8), length)?;
                self.announce(device);
            }
        }
        Ok(())
    }

    fn start_stick(&mut self, device: usize, stick: usize) {
        let mut pipe = 0;
        while pipe < PIPES {
            let p = &mut self.devices[device].pipes[pipe];
            if p.state == PipeState::Ready && matches!(p.user, User::StickIn(_) | User::StickOut(_))
            {
                p.state = PipeState::Running;
            }
            pipe += 1;
        }
        self.sticks[stick].begin();
    }

    fn start_sound(&mut self, device: usize, now: u64) -> Result<(), Fault> {
        let mut i = 0;
        while i < MAX_SPEAKERS {
            let speaker = &self.speakers[i];
            if speaker.owner as usize == device
                && let Some((request, rate)) = speaker.clock_request()
            {
                self.job.item = i;
                self.job.step = Step::SoundRateSet;
                self.bus.store32(control_data(device), rate)?;
                return self.ask_for(device, request, now);
            }
            i += 1;
        }
        self.announce(device);
        Ok(())
    }

    fn advance_others(&mut self, device: usize, now: u64) -> Result<(), Fault> {
        match self.job.step {
            Step::SerialRead => {
                let got = self.control.got.min(255);
                self.copy_in(control_data(device), got)?;
                let stick = self.job.item % MAX_STICKS;
                self.sticks[stick].set_serial(&self.page[..got]);
                self.start_stick(device, stick);
                self.start_sound(device, now)?;
            }
            Step::SoundRateSet => {
                // It may not have listened, so ask what the rate is now.
                self.job.step = Step::SoundRateRead;
                let request = self.speakers[self.job.item % MAX_SPEAKERS].clock_question();
                self.ask_for(device, request, now)?;
            }
            _ => {
                if self.control.reply == Reply::Good && self.control.got >= 4 {
                    let rate = self.bus.load32(control_data(device))?;
                    self.speakers[self.job.item % MAX_SPEAKERS].set_rate(rate);
                }
                self.announce(device);
            }
        }
        Ok(())
    }
}

fn descriptor(kind: u16, length: u16) -> Request {
    Request { to: FROM_DEVICE, what: GET_DESCRIPTOR, value: kind << 8, index: 0, length }
}
