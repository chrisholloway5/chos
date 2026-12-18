//! One PC's whole life on the network, written down so that the GPU can repeat it.
//!
//! The processor runs the network with a pretend card and writes down everything that the
//! network asks of the card, with the answers. The GPU then runs the same network with
//! nothing but that list. If it ever asks for something else than the processor did, the
//! two disagree, and the number of that line is kept.
//!
//! A unit test of `chos-net` writes the list, and it uses this same file.

use chos_bus::{Bus, BusError};
use chos_firewall::{Firewall, Program};
use chos_net::network::{ANSWERS, Error, Handle, IpAddress, Names, Network, Ping};

/// What was asked, in [`Line::what`].
pub const READ: u32 = 1;
pub const WRITE: u32 = 2;
pub const LOAD: u32 = 3;
pub const STORE: u32 = 4;
pub const BARRIER: u32 = 5;
pub const NOW: u32 = 6;

/// One question to the card, and what came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Line {
    pub what: u32,
    pub window: u32,
    pub offset: u32,
    pub failed: u32,
    /// The value that was written, or the one that came back.
    pub value: u64,
}

/// A card that answers from the list.
pub struct Replay<'a> {
    pub lines: &'a [Line],
    pub at: usize,
    /// The first line where the network did something else, or `usize::MAX`.
    pub wrong: usize,
    pub memory: u32,
}

impl Replay<'_> {
    fn next(&mut self, what: u32, window: u32, offset: u32, written: u64) -> Result<u64, BusError> {
        let mut answer = Err(BusError::OutOfRange);
        if self.at < self.lines.len() && self.wrong == usize::MAX {
            let line = &self.lines[self.at];
            let writes = what == WRITE || what == STORE;
            let same = line.what == what
                && line.window == window
                && line.offset == offset
                && (!writes || line.value == written);
            if !same {
                self.wrong = self.at;
            } else if line.failed == 0 {
                answer = Ok(line.value);
            }
        } else if self.wrong == usize::MAX {
            self.wrong = self.at;
        }
        self.at += 1;
        answer
    }
}

impl Bus for Replay<'_> {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        match self.next(READ, window, offset, 0) {
            Ok(value) => Ok(value as u32),
            Err(error) => Err(error),
        }
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        match self.next(WRITE, window, offset, value as u64) {
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn memory_size(&self) -> u32 {
        self.memory
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        // The pretend card's, which never changes. `self` cannot count this one.
        if offset < self.memory { Ok(BASE + offset as u64) } else { Err(BusError::OutOfRange) }
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        match self.next(LOAD, 0, offset, 0) {
            Ok(value) => Ok(value as u32),
            Err(error) => Err(error),
        }
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match self.next(STORE, 0, offset, value as u64) {
            Ok(_) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn barrier(&mut self) {
        let _ = self.next(BARRIER, 0, 0, 0);
    }

    fn now_us(&mut self) -> u64 {
        self.next(NOW, 0, 0, 0).unwrap_or_default()
    }
}

/// Where the pretend card finds the PC's memory.
pub const BASE: u64 = 0x12_3456_7000;

/// The program that uses the network in the test.
pub const TESTER: Program = Program(20);
pub const PORT: u16 = 7000;
pub const SERVER: IpAddress = IpAddress::v4(10, 77, 0, 11);
const ROUTER: IpAddress = IpAddress::v4(10, 77, 0, 1);

/// What the program has done so far. It only does what follows from what the network
/// says, so it does the same on both. All zero is the beginning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct App {
    /// One asks, and the other serves.
    pub serves: u32,
    /// Bytes to send in each direction.
    pub length: u32,
    pub stage: u32,
    pub handle: [u32; 2],
    pub sent: u32,
    pub got: u32,
    /// A sum over all bytes that arrived, where the order matters.
    pub sum: u64,
    pub pings: u32,
    pub names: u32,
    pub time: u64,
    pub failed: u32,
}

/// The byte at each place of what one side sends.
pub fn byte(serves: u32, at: u32) -> u8 {
    let mixed = (at ^ serves << 20).wrapping_mul(0x9e37_79b1);
    (mixed >> 24) as u8
}

pub fn add(sum: u64, byte: u8) -> u64 {
    (sum.rotate_left(5) ^ byte as u64).wrapping_mul(0x517c_c1b7_2722_0a95)
}

impl App {
    /// One turn of the program, before the network gets one.
    pub fn act(&mut self, net: &mut Network) {
        let handle = Handle::from_parts(self.handle);
        match self.stage {
            0 => {
                if net.lease().is_some() && net.addresses().len() >= 3 {
                    self.stage = 1;
                }
            }
            1 => match net.look_up(TESTER, b"server.chos.test", false) {
                Ok(handle) => (self.handle, self.stage) = (handle.parts(), 2),
                Err(_) => self.failed = 1,
            },
            2 => {
                let mut found = [IpAddress::NONE; ANSWERS];
                match net.names(TESTER, handle, &mut found) {
                    Ok(Names::Waiting) => {}
                    Ok(Names::Found(1)) if found[0] == SERVER => {
                        (self.names, self.stage) = (1, 3);
                        self.check(net.ping(TESTER, ROUTER));
                        self.check(net.ask_time(ROUTER));
                    }
                    _ => self.failed = 2,
                }
            }
            3 => {
                if let Ok(Ping::Answer(_)) = net.ping_result(TESTER)
                    && !net.is_asking_time()
                {
                    (self.pings, self.time) = (1, net.time(0).unwrap_or_default());
                    let handle = if self.serves != 0 {
                        net.listen(TESTER, PORT)
                    } else {
                        net.connect(TESTER, SERVER, PORT)
                    };
                    match handle {
                        Ok(handle) => (self.handle, self.stage) = (handle.parts(), 4),
                        Err(_) => self.failed = 3,
                    }
                }
            }
            4 => {
                self.transfer(net, handle);
                if self.sent == self.length && self.got == self.length {
                    self.check(net.forget(TESTER, handle));
                    self.stage = 5;
                }
            }
            _ => {}
        }
    }

    fn check(&mut self, result: Result<(), Error>) {
        if result.is_err() {
            self.failed = 4;
        }
    }

    fn transfer(&mut self, net: &mut Network, handle: Handle) {
        let mut data = [0; 1000];
        let count = (self.length - self.sent).min(1000);
        for i in 0..count {
            data[i as usize] = byte(self.serves, self.sent + i);
        }
        match net.send(TESTER, handle, &data[..count as usize]) {
            Ok(count) => self.sent += count as u32,
            Err(_) => self.failed = 5,
        }
        match net.receive(TESTER, handle, &mut data) {
            Ok(count) => {
                for byte in &data[..count] {
                    self.sum = add(self.sum, *byte);
                }
                self.got += count as u32;
            }
            Err(_) if self.got < self.length => self.failed = 6,
            Err(_) => {}
        }
    }
}

/// Where a replay is. Between two starts of the GPU, it lives in video memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Place {
    pub at: u64,
    pub wrong: u64,
    pub polls: u64,
}

/// Repeats `polls` turns of the program and the network.
pub fn replay(
    net: &mut Network,
    wall: &mut Firewall,
    app: &mut App,
    lines: &[Line],
    place: &mut Place,
    polls: u32,
) {
    let wrong = if place.wrong == 0 { usize::MAX } else { place.wrong as usize - 1 };
    let mut card = Replay { lines, at: place.at as usize, wrong, memory: chos_net::MEMORY };
    let mut done = 0;
    while done < polls && card.at < lines.len() && card.wrong == usize::MAX {
        app.act(net);
        net.poll(&mut card, wall);
        done += 1;
    }
    place.at = card.at as u64;
    // One more than the line, because zero means that all is well.
    place.wrong = if card.wrong == usize::MAX { 0 } else { card.wrong as u64 + 1 };
    place.polls += done as u64;
}
