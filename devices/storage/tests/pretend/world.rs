//! What both pretend drives share: memory, a clock, a disk, and a script that says
//! how to misbehave. The bus here stops the test if the driver asks for anything
//! out of range.

use chos_bus::{Bus, BusError};
use chos_storage::{Drive, Hardware, MEMORY_BYTES, SLOT_BYTES, SLOTS};
use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::rc::Rc;

const PAGE: u32 = 4096;
/// Where the device sees our memory. Its pages are in a scrambled order, so a
/// driver that assumes they follow each other is found out.
const FAR: u64 = 0x12_3456_7000;

pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, limit: u64) -> u64 {
        (self.next() >> 8) % limit
    }

    /// True this many times in 100,000.
    pub fn chance(&mut self, rate: u32) -> bool {
        rate > 0 && self.below(100_000) < rate as u64
    }

    /// Values that tend to find mistakes.
    pub fn nasty(&mut self, honest: u32) -> u32 {
        match self.below(6) {
            0 => 0,
            1 => u32::MAX,
            2 => honest ^ 1 << self.below(32),
            3 => honest.wrapping_add(1),
            4 => honest.wrapping_sub(1),
            _ => self.next() as u32,
        }
    }
}

/// What the device noticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Stopped,
    Read(u64, u32),
    Write(u64, u32),
    Flush,
    /// The drive was told that the power will go off.
    ShutDown,
}

/// How the drive looks and behaves.
pub struct Script {
    pub serial: [u8; 20],
    pub blocks: u64,
    pub block_bytes: u32,
    /// SATA: how many queued commands it takes. Zero for an old drive.
    pub depth: u32,
    pub gone: bool,
    /// Takes commands and never answers.
    pub mute: bool,
    pub never_starts: bool,
    pub never_stops: bool,
    /// SATA: stops only after its link was reset.
    pub stops_after_reset: bool,
    /// Requests that touch this block fail.
    pub bad_block: Option<u64>,
    pub fail_flush: bool,
    /// NVMe: says everything twice.
    pub repeat: bool,
    /// Changes answers to questions about the drive itself.
    pub edit: Option<fn(question: u32, answer: &mut [u8])>,
    /// SATA: cannot say which queued command failed.
    pub no_error_log: bool,
    pub failing: bool,
    /// NVMe: sends one answer with the number 0, which no request ever had.
    pub stray: bool,
    /// SATA: reports an error although the command went well.
    pub false_alarm: bool,
    /// SATA: an old controller that only knows addresses of 32 bits.
    pub narrow: bool,
    /// How often an answer is nonsense, per 100,000.
    pub chaos: u32,
}

impl Default for Script {
    fn default() -> Self {
        Script {
            serial: *b"PRETEND-1           ",
            blocks: 100_000,
            block_bytes: 512,
            depth: 32,
            gone: false,
            mute: false,
            never_starts: false,
            never_stops: false,
            stops_after_reset: false,
            bad_block: None,
            fail_flush: false,
            repeat: false,
            edit: None,
            no_error_log: false,
            failing: false,
            stray: false,
            false_alarm: false,
            narrow: false,
            chaos: 0,
        }
    }
}

/// The parts of the world that a pretend device works with.
pub struct Core {
    pub words: Vec<u32>,
    pub now: u64,
    pub random: Random,
    pub script: Script,
    pub disk: HashMap<u64, Vec<u32>>,
    pub events: Vec<Event>,
    /// The blocks that may be written now. The device itself checks this, apart
    /// from the driver's own gate. Every stop of the device clears it.
    pub allowed: Option<(u64, u64)>,
    /// Everything the device has told the driver: registers, answers and pages.
    pub answers: u64,
    /// Uses of the bus by the driver.
    pub trips: u64,
}

fn scramble(page: u32) -> u32 {
    page * 37 % (MEMORY_BYTES / PAGE)
}

impl Core {
    /// Whether the device plays by the rules, so that the driver must too.
    pub fn honest(&self) -> bool {
        self.script.chaos == 0
    }

    /// Turns an address from a command into a place in memory.
    pub fn place(&self, address: u64) -> u32 {
        let far = address.checked_sub(FAR).expect("an address below our memory");
        assert!(far < MEMORY_BYTES as u64, "an address beyond our memory");
        let page = (0..MEMORY_BYTES / PAGE).find(|&page| scramble(page) == far as u32 / PAGE);
        page.unwrap() * PAGE + far as u32 % PAGE
    }

    pub fn load(&self, address: u64) -> u32 {
        self.words[self.place(address) as usize / 4]
    }

    pub fn store(&mut self, address: u64, value: u32) {
        let place = self.place(address);
        self.words[place as usize / 4] = value;
    }

    /// Data may only go to the slots' buffers, never over the queues.
    pub fn check_buffer(&self, address: u64, bytes: u32) {
        let place = self.place(address);
        let buffers = MEMORY_BYTES - SLOTS as u32 * SLOT_BYTES;
        assert!(place >= buffers, "data would overwrite the driver's own memory");
        assert!(place % PAGE + bytes <= PAGE, "a piece of data crosses into another page");
    }

    /// The check that matters most, made by the device on every read and write.
    pub fn check_blocks(&mut self, write: bool, first: u64, blocks: u32) {
        let end = first.checked_add(blocks as u64).expect("blocks beyond the last number");
        if write {
            let (start, count) = self.allowed.expect("A WRITE ARRIVED WHILE LOCKED");
            assert!(first >= start && end <= start + count, "A WRITE OUTSIDE THE RANGE ARRIVED");
            self.events.push(Event::Write(first, blocks));
        } else {
            self.events.push(Event::Read(first, blocks));
        }
        if self.honest() {
            assert!(blocks > 0 && blocks * self.script.block_bytes <= SLOT_BYTES);
            assert!(end <= self.script.blocks, "a request beyond the end of the drive");
        }
    }

    pub fn is_bad(&self, first: u64, blocks: u32) -> bool {
        self.script.bad_block.is_some_and(|bad| bad >= first && bad - first < blocks as u64)
    }

    /// What a block holds, also if it was never written.
    pub fn block(&self, number: u64) -> Vec<u32> {
        let words = self.script.block_bytes / 4;
        let fresh = || (0..words).map(|i| (number as u32).wrapping_mul(31) ^ i << 16).collect();
        self.disk.get(&number).cloned().unwrap_or_else(fresh)
    }

    /// Moves data between the disk and the pages at these addresses.
    pub fn transfer(&mut self, write: bool, first: u64, blocks: u32, pages: &[u64]) {
        let words = self.script.block_bytes / 4;
        for n in 0..blocks {
            let number = first + n as u64;
            let mut block = if write { vec![0; words as usize] } else { self.block(number) };
            for (i, word) in block.iter_mut().enumerate() {
                let at = (n * words + i as u32) * 4;
                let address = pages[(at / PAGE) as usize] + (at % PAGE) as u64;
                if write {
                    *word = self.load(address);
                } else {
                    self.store(address, *word);
                }
            }
            if write {
                self.disk.insert(number, block);
            }
        }
        self.answers += 1;
    }

    /// Sends a page of answers about the drive, changed as the script says.
    pub fn answer_page(&mut self, question: u32, address: u64, mut bytes: Vec<u8>) {
        if let Some(edit) = self.script.edit {
            edit(question, &mut bytes);
        }
        for _ in 0..4 {
            if self.random.chance(self.script.chaos * 4) {
                let at = self.random.below(bytes.len() as u64) as usize;
                bytes[at] = self.random.next() as u8;
            }
        }
        for (i, word) in bytes.chunks(4).enumerate() {
            let word = u32::from_le_bytes(word.try_into().unwrap());
            self.store(address + 4 * i as u64, word);
        }
        self.answers += 1;
    }

    /// An answer in one word, which may be nonsense.
    pub fn say(&mut self, honest: u32) -> u32 {
        self.answers += 1;
        if self.random.chance(self.script.chaos) { self.random.nasty(honest) } else { honest }
    }
}

pub trait Model: Default + 'static {
    type Hardware: Hardware;
    const WINDOW: u32;
    /// A register that never lies, because this model could not follow the lie.
    const STEADY: u32;

    fn driver(bus: Handle<Self>, limit_us: u64) -> Drive<Handle<Self>, Self::Hardware>;
    fn read(&mut self, core: &Core, offset: u32) -> u32;
    fn write(&mut self, core: &mut Core, offset: u32, value: u32);
    /// The drive was swapped while the PC runs. The controller carries on.
    fn swap(&mut self) {}
    /// Something else reset the controller, which forgets everything.
    fn forget(&mut self) {}
    /// Time has passed: finish some of the open commands.
    fn tick(&mut self, core: &mut Core);
}

pub struct World<M> {
    pub core: Core,
    pub model: M,
}

/// The driver owns one of these, and the test another.
pub struct Handle<M>(Rc<RefCell<World<M>>>);

impl<M> Clone for Handle<M> {
    fn clone(&self) -> Self {
        Handle(self.0.clone())
    }
}

impl<M: Model> Handle<M> {
    pub fn new(script: Script, seed: u64) -> Self {
        let core = Core {
            words: vec![0xdead_beef; MEMORY_BYTES as usize / 4],
            now: 5,
            random: Random(seed * 2 + 1),
            script,
            disk: HashMap::new(),
            events: Vec::new(),
            allowed: None,
            answers: 0,
            trips: 0,
        };
        Handle(Rc::new(RefCell::new(World { core, model: M::default() })))
    }

    pub fn core(&self) -> RefMut<'_, Core> {
        RefMut::map(self.0.borrow_mut(), |world| &mut world.core)
    }

    pub fn look(&self) -> Ref<'_, Core> {
        Ref::map(self.0.borrow(), |world| &world.core)
    }

    /// Another drive takes this one's place, and nobody unlocked that one.
    pub fn swap(&self, serial: &[u8; 20]) {
        let world = &mut *self.0.borrow_mut();
        world.core.script.serial = *serial;
        world.core.allowed = None;
        world.model.swap();
    }

    pub fn forget(&self) {
        self.0.borrow_mut().model.forget();
    }

    pub fn pass(&self, us: u64) {
        let world = &mut *self.0.borrow_mut();
        world.core.now += us;
        world.model.tick(&mut world.core);
    }
}

impl<M: Model> Bus for Handle<M> {
    fn read32(&mut self, window: u32, offset: u32) -> Result<u32, BusError> {
        let world = &mut *self.0.borrow_mut();
        check_register(window == M::WINDOW, offset);
        world.core.trips += 1;
        if world.core.script.gone {
            return Ok(u32::MAX);
        }
        let honest = world.model.read(&world.core, offset);
        Ok(if offset == M::STEADY { honest } else { world.core.say(honest) })
    }

    fn write32(&mut self, window: u32, offset: u32, value: u32) -> Result<(), BusError> {
        let world = &mut *self.0.borrow_mut();
        check_register(window == M::WINDOW, offset);
        world.core.trips += 1;
        if !world.core.script.gone {
            world.model.write(&mut world.core, offset, value);
        }
        Ok(())
    }

    fn memory_size(&self) -> u32 {
        MEMORY_BYTES
    }

    fn device_address(&self, offset: u32) -> Result<u64, BusError> {
        assert!(offset < MEMORY_BYTES, "asked for an address out of range");
        Ok(FAR + (scramble(offset / PAGE) * PAGE + offset % PAGE) as u64)
    }

    fn load32(&mut self, offset: u32) -> Result<u32, BusError> {
        check_memory(offset);
        let mut core = self.core();
        core.trips += 1;
        Ok(core.words[offset as usize / 4])
    }

    fn store32(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        check_memory(offset);
        let mut core = self.core();
        core.trips += 1;
        core.words[offset as usize / 4] = value;
        Ok(())
    }

    fn barrier(&mut self) {}

    fn now_us(&mut self) -> u64 {
        self.look().now
    }
}

pub fn check_register(right_window: bool, offset: u32) {
    assert!(right_window, "the wrong window");
    // The largest register area that either kind of controller can need.
    assert!(offset.is_multiple_of(4) && offset < 0x10_0000, "register {offset:#x} out of range");
}

pub fn check_memory(offset: u32) {
    let good = offset.is_multiple_of(4) && offset < MEMORY_BYTES;
    assert!(good, "memory offset {offset:#x} out of range");
}
