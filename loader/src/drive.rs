//! NVMe drives. This file only ever reads: there is no code here, or anywhere
//! else in the loader, that writes to a drive.

use crate::firmware::{memory, share};
use alloc::string::String;
use alloc::vec::Vec;
use chos_loader::approved::{Identity, clean_serial};
use chos_loader::gpt::{Partition, Table};
use chos_loader::stop::Stop;
use core::fmt;
use core::time::Duration;
use uefi::boot::{self, PAGE_SIZE, ScopedProtocol};
use uefi::proto::device_path::{DevicePath, DevicePathNode, DeviceSubType, DeviceType};
use uefi::proto::media::block::BlockIO;
use uefi::proto::nvme::pass_thru::NvmePassThru;
use uefi::proto::nvme::{NvmeQueueType, NvmeRequestBuilder};

/// The NVMe command that asks a drive to describe itself. It changes nothing,
/// and it is the only command we send ourselves.
const IDENTIFY: u8 = 0x06;

pub struct Drive {
    io: ScopedProtocol<BlockIO>,
    pub block_len: usize,
    last_block: u64,
    pub identity: Identity,
    table: Option<Table>,
}

/// Finds every NVMe drive that can be read.
pub fn find_all() -> Vec<Drive> {
    let handles = boot::find_handles::<BlockIO>().unwrap_or_default();
    handles.into_iter().filter_map(open).collect()
}

fn open(handle: uefi::Handle) -> Option<Drive> {
    let path = share::<DevicePath>(handle).ok()?;
    // The path of a partition goes one step further than its drive's.
    if !is_nvme(path.node_iter().last()?) {
        return None;
    }
    let io = share::<BlockIO>(handle).ok()?;
    let media = io.media();
    let (block_len, last_block) = (media.block_size() as usize, media.last_block());
    let usable = block_len.is_power_of_two()
        && (512..=4096).contains(&block_len)
        && media.is_media_present()
        && media.io_align() as usize <= PAGE_SIZE;
    if !usable {
        return None;
    }
    let mut drive = Drive { io, block_len, last_block, identity: Identity::default(), table: None };
    drive.table = drive.read_table();
    drive.identity = Identity { serial: serial(&path), disk: drive.table.map(|table| table.disk) };
    Some(drive)
}

fn is_nvme(node: &DevicePathNode) -> bool {
    node.full_type() == (DeviceType::MESSAGING, DeviceSubType::MESSAGING_NVME_NAMESPACE)
}

fn serial(path: &DevicePath) -> Option<String> {
    let mut rest = path;
    let handle = boot::locate_device_path::<NvmePassThru>(&mut rest).ok()?;
    // Only the last step may be left, or this is not the drive's own controller.
    if rest.node_iter().count() != 1 {
        return None;
    }
    let controller = share::<NvmePassThru>(handle).ok()?;
    let request = NvmeRequestBuilder::new(controller.io_align(), IDENTIFY, NvmeQueueType::ADMIN)
        .with_timeout(Duration::from_secs(5))
        .with_cdw10(1) // describe the controller
        .with_transfer_buffer(4096)
        .ok()?
        .build();
    let answer = controller.controller().execute_command(request).ok()?;
    clean_serial(answer.transfer_buffer()?.get(4..24)?)
}

impl Drive {
    fn read_table(&mut self) -> Option<Table> {
        let block = memory(self.block_len).ok()?;
        self.read(1, block).ok()?;
        Table::parse(block, self.last_block)
    }

    pub fn partition(&mut self, wanted: uefi::Guid) -> Result<Partition, Stop> {
        let table = self.table.ok_or(Stop::BadPartitionTable)?;
        let entries = memory(table.entries_len.next_multiple_of(self.block_len))?;
        self.read(table.entries_at, entries)?;
        table.find(&entries[..table.entries_len], wanted)
    }

    /// Reads whole blocks. `out` must come from `memory`, so that it is aligned.
    pub fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), Stop> {
        // Some drives cannot read more than this in one go.
        const STEP: usize = 1 << 20;
        let blocks_per_step = (STEP / self.block_len) as u64;
        let media = self.io.media().media_id();
        for (step, part) in (0u64..).zip(out.chunks_mut(STEP)) {
            let block = first.checked_add(step * blocks_per_step).ok_or(Stop::DriveError)?;
            self.io.read_blocks(media, block, part).map_err(|_| Stop::DriveError)?;
        }
        Ok(())
    }
}

impl fmt::Display for Drive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.identity.serial {
            Some(serial) => write!(f, "serial {serial}, ")?,
            None => f.write_str("unreadable serial, ")?,
        }
        match self.identity.disk {
            Some(disk) => write!(f, "disk {disk}"),
            None => f.write_str("no usable partition table"),
        }
    }
}
