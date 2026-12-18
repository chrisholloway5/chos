//! What the two kinds of controller have in common.

use crate::gate::Permit;
use chos_bus::{Bus, BusError};

pub const PAGE: u32 = 4096;
/// Requests a caller can have open at once.
pub const SLOTS: usize = 16;
/// The largest request, and the size of each slot's own buffer.
pub const SLOT_BYTES: u32 = 8 * PAGE;
/// The first pages are for the controller. The slots' buffers follow.
const BUFFERS_AT: u32 = 8 * PAGE;
/// The shared memory a driver needs.
pub const MEMORY_BYTES: u32 = BUFFERS_AT + SLOTS as u32 * SLOT_BYTES;

/// Both kinds of drive report their health in this many bytes.
pub const HEALTH_BYTES: u32 = 512;

/// Why something did not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Error {
    // The request was wrong, and nothing was sent to the drive.
    /// The drive is not ready for requests: see `Drive::state`.
    NotReady = 1,
    /// All slots are in use, or this one still belongs to the drive.
    Busy = 2,
    /// This slot was released, or is not at the right stage for this.
    BadSlot = 3,
    /// Not whole blocks, too many at once, or beyond the end.
    BadRange = 4,
    /// The safety gate refused: these blocks are not unlocked for writing.
    ReadOnly = 5,
    /// The serial number is not this drive's.
    WrongSerial = 6,

    // The drive answered, but not with success.
    /// The drive could not read or write these blocks.
    Damaged = 7,
    /// The drive refused the request for another reason.
    Refused = 8,
    /// The drive never gave its answer. A write may have happened, or half of it.
    Lost = 9,

    // The drive itself is in trouble. Restarting it may help.
    TimedOut = 10,
    /// It answered something that makes no sense.
    BadAnswer = 11,
    /// It reported a fault of its own.
    Broken = 12,

    // Restarting will not help.
    /// Unplugged, or never there.
    NoDrive = 13,
    /// This driver cannot use this kind of drive or controller.
    Unsupported = 14,
    /// A different drive answered after a restart.
    Changed = 15,
    /// The bus refused: the driver has a bug, or was given too little memory.
    Bus = 16,
}

impl Error {
    pub fn is_final(self) -> bool {
        matches!(self, Error::NoDrive | Error::Unsupported | Error::Changed | Error::Bus)
    }
}

impl From<BusError> for Error {
    fn from(error: BusError) -> Self {
        match error {
            BusError::Gone => Error::NoDrive,
            BusError::OutOfRange => Error::Bus,
        }
    }
}

/// What the drive says about itself.
#[derive(Clone, Copy, Debug)]
pub struct Identity {
    /// Padded with spaces. Compare and show it with [`trim`].
    pub serial: [u8; 20],
    pub model: [u8; 40],
    pub firmware: [u8; 8],
    pub blocks: u64,
    /// 512 or 4,096.
    pub block_bytes: u32,
    /// The most blocks in one request.
    pub max_blocks: u32,
    /// How many requests the drive works on at the same time.
    pub at_once: u32,
    /// Whether finished writes may be lost in a power cut until a flush.
    pub write_cache: bool,
    pub has_health: bool,
    /// Divided into several parts (NVMe namespaces). We use the first, read-only.
    pub divided: bool,
}

impl Identity {
    /// Whether this is still the same drive, with nothing about it changed.
    pub(crate) fn is(&self, other: &Identity) -> bool {
        same(&self.serial, &other.serial)
            && same(&self.model, &other.model)
            && same(&self.firmware, &other.firmware)
            && self.blocks == other.blocks
            && self.block_bytes == other.block_bytes
            && self.max_blocks == other.max_blocks
            && self.at_once == other.at_once
            && self.divided == other.divided
    }

    pub const fn unknown() -> Self {
        Identity {
            serial: [b' '; 20],
            model: [b' '; 40],
            firmware: [b' '; 8],
            blocks: 0,
            block_bytes: 512,
            max_blocks: 0,
            at_once: 0,
            write_cache: true,
            has_health: false,
            divided: false,
        }
    }
}

/// The drive's own view of its condition. `None` where it does not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Health {
    /// The drive itself warns that it is failing. Copy the files off it.
    pub failing: bool,
    pub celsius: Option<i32>,
    /// Wear so far, where 100 is the expected lifetime. It can go above 100.
    pub used_percent: Option<u32>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub bytes_written: Option<u64>,
    /// NVMe: errors that lost data. SATA: blocks replaced, waiting to be, or lost.
    pub bad_blocks: Option<u64>,
}

/// A name from a drive without the padding around it.
pub fn trim(name: &[u8]) -> &[u8] {
    let blank = |byte: u8| byte == b' ' || byte == 0;
    let (mut start, mut end) = (0, name.len());
    while start < end && blank(name[start]) {
        start += 1;
    }
    while start < end && blank(name[end - 1]) {
        end -= 1;
    }
    &name[start..end]
}

/// Whether two names are equal. NVIDIA's compiler cannot do `==` on slices yet.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether a piece of work is finished, or needs another call.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Step {
    Again = 0,
    Done = 1,
}

/// What to ask the drive for. A write needs the gate's permit.
pub enum Command {
    Read { first: u64, blocks: u32 },
    Write(Permit),
    Flush,
    Health,
}

/// How a command ended.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Good,
    Bad(Error),
    /// The drive dropped it because of another command's error. Send it again.
    Dropped,
}

pub struct Finished {
    /// The slot. Always less than `SLOTS`, except for a driver's own commands.
    pub index: u32,
    pub ending: Ending,
}

/// One kind of controller, for code that works with both kinds of `Drive`. Only
/// `Drive` can use it: nobody outside this crate can make a controller or a write
/// command.
///
/// Every function does a bounded amount of work, and an
/// error from any of them means that the drive needs a restart.
pub trait Hardware {
    /// Stops the controller. Once `Done`, it no longer touches the shared memory.
    fn stop<B: Bus>(&mut self, bus: &mut B) -> Result<Step, Error>;
    /// Starts a stopped controller and fills in the drive's identity.
    fn start<B: Bus>(
        &mut self,
        bus: &mut B,
        limit_us: u64,
        found: &mut Identity,
    ) -> Result<Step, Error>;
    /// Sends a command for a slot. `Again` means not now: wait for others to end.
    fn send<B: Bus>(
        &mut self,
        bus: &mut B,
        index: u32,
        command: &Command,
        bytes: u32,
    ) -> Result<Step, Error>;
    /// Takes one finished command, if there is one.
    fn collect<B: Bus>(&mut self, bus: &mut B) -> Result<Option<Finished>, Error>;
    /// Asks the drive to save everything and prepare for power off. `unsaved` says
    /// that there are finished writes, so a failure to save them matters.
    fn shut_down<B: Bus>(
        &mut self,
        bus: &mut B,
        unsaved: bool,
        limit_us: u64,
    ) -> Result<Step, Error>;
    /// Explains the answer to `Command::Health`, which is in this slot's buffer.
    fn health<B: Bus>(&self, bus: &mut B, index: u32) -> Result<Health, Error>;
}

pub fn buffer_at(index: u32) -> u32 {
    BUFFERS_AT + index * SLOT_BYTES
}

pub fn zero<B: Bus>(bus: &mut B, at: u32, bytes: u32) -> Result<(), Error> {
    let mut offset = 0;
    while offset < bytes {
        bus.store32(at + offset, 0)?;
        offset += 4;
    }
    Ok(())
}

/// One byte. The bus only reads whole words.
pub fn load8<B: Bus>(bus: &mut B, at: u32) -> Result<u32, Error> {
    Ok(bus.load32(at & !3)? >> (8 * (at & 3)) & 0xff)
}

/// Two bytes, at an even offset.
pub fn load16<B: Bus>(bus: &mut B, at: u32) -> Result<u32, Error> {
    Ok(bus.load32(at & !3)? >> (8 * (at & 2)) & 0xffff)
}

#[cfg(test)]
mod tests {
    use super::trim;

    #[test]
    fn names_lose_only_their_padding() {
        assert_eq!(trim(b"  A B \0 "), b"A B");
        assert_eq!(trim(b"A"), b"A");
        assert_eq!(trim(b" \0 "), b"");
        assert_eq!(trim(b""), b"");
    }
}
