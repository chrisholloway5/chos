//! Where everything lies in the memory shared with the controller. Every queue
//! and every buffer piece stays inside one 4,096-byte page, so nothing here
//! depends on two pages being neighbours from the controller's side.

pub(crate) const PAGE: u32 = 4096;
/// The length of one entry in a queue.
pub(crate) const TRB: u32 = 16;

/// Devices at once on one controller, hubs included.
pub const MAX_DEVICES: usize = 32;
/// Endpoints in use for each device, besides the control endpoint.
pub(crate) const PIPES: usize = 4;
pub(crate) const MAX_STICKS: usize = 4;
pub(crate) const MAX_SPEAKERS: usize = 2;

/// The list of device contexts, one address for each slot.
pub(crate) const CONTEXTS: u32 = 0;
/// The one-entry table that says where the event queue is.
pub(crate) const EVENT_TABLE: u32 = 0x800;
pub(crate) const COMMANDS: u32 = 0xc00;
pub(crate) const EVENTS: u32 = 0x1000;
/// What we ask of the controller when we set a device up.
pub(crate) const INPUT: u32 = 0x2000;
/// The addresses of the pages the controller wants for itself.
pub(crate) const SPARE_LIST: u32 = 0x3000;

const DEVICES: u32 = 0x4000;
const DEVICE_LEN: u32 = 0x7000;
const STICKS: u32 = DEVICES + DEVICE_LEN * MAX_DEVICES as u32;
/// The most a stick moves in one request.
pub const STICK_BUFFER: u32 = 0x1_0000;
const SPEAKERS: u32 = STICKS + STICK_BUFFER * MAX_STICKS as u32;
pub(crate) const SPEAKER_BUFFER: u32 = 0x1_0000;
const SPEAKER_LEN: u32 = PAGE + SPEAKER_BUFFER;
/// Pages for the controller's own use start here.
pub(crate) const SPARE: u32 = SPEAKERS + SPEAKER_LEN * MAX_SPEAKERS as u32;
/// The list of those pages must fit in one page.
pub(crate) const MAX_SPARE: u32 = PAGE / 8;

/// Enough shared memory for any controller this driver accepts. Most need only
/// a few pages more than [`MEMORY_MIN`].
pub const MEMORY_MAX: u32 = SPARE + MAX_SPARE * PAGE;
pub const MEMORY_MIN: u32 = SPARE;

pub(crate) const RING_LEN: u16 = 64;
pub(crate) const SPEAKER_RING_LEN: u16 = 256;
/// Each input endpoint has this many buffers waiting for the device.
pub(crate) const BUFFERS: u16 = 4;
pub(crate) const BUFFER_LEN: u32 = PAGE / BUFFERS as u32;

/// What the controller writes about a device.
pub(crate) const fn context(device: usize) -> u32 {
    DEVICES + device as u32 * DEVICE_LEN
}
pub(crate) const fn control_ring(device: usize) -> u32 {
    context(device) + 0x800
}
pub(crate) const fn control_data(device: usize) -> u32 {
    context(device) + 0x1000
}
pub(crate) const fn pipe_ring(device: usize, pipe: usize) -> u32 {
    context(device) + 0x2000 + pipe as u32 * 0x400
}
pub(crate) const fn pipe_buffers(device: usize, pipe: usize) -> u32 {
    context(device) + 0x3000 + pipe as u32 * PAGE
}
pub(crate) const fn stick_buffer(stick: usize) -> u32 {
    STICKS + stick as u32 * STICK_BUFFER
}
pub(crate) const fn speaker_ring(speaker: usize) -> u32 {
    SPEAKERS + speaker as u32 * SPEAKER_LEN
}
pub(crate) const fn speaker_buffer(speaker: usize) -> u32 {
    speaker_ring(speaker) + PAGE
}
