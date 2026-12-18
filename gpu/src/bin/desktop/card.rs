//! Keeps the desktop running on the GPU: hands over input, starts the kernels and
//! fetches the finished picture. It knows nothing about windows or buttons.

use std::error::Error;
use std::ffi::CStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chos_abi::ring::{Ring, SendError, Sender};
use chos_desktop::event::{Event, Kind};
use chos_desktop::font;
use chos_desktop::list::{Bin, List, tiles};
use chos_desktop::machine;
use chos_desktop::state::{NAME, SCREEN_MAX, State};
use cuda_core::{CudaContext, CudaStream, DeviceBuffer, LaunchConfig, PinnedHostBuffer, sys};

use crate::kernels::{BLOCK, Desk, Note, kernels};
use crate::translate;

pub struct Card {
    module: kernels::LoadedModule,
    stream: Arc<CudaStream>,
    // In ordinary memory that both sides can reach.
    input: PinnedHostBuffer<u8>,
    note: PinnedHostBuffer<u8>,
    picture: PinnedHostBuffer<u32>,
    // In video memory.
    desk: DeviceBuffer<u8>,
    bins: DeviceBuffer<u8>,
    font: DeviceBuffer<u32>,
    pixels: DeviceBuffer<u32>,
    sent: u64,
    start_size: [i32; 2],
    /// The picture no longer matches the desktop.
    stale: bool,
    /// The longest time one start of the GPU has taken. Windows resets a card that
    /// seems stuck for two seconds, so this must stay far below that.
    pub slowest: Duration,
    /// How long the last start of `step` took.
    pub last: Duration,
    pub name: String,
    pub memory_mib: u32,
    /// Where the card is in the PC, such as `0000:01:00.0`. Empty if that is not known.
    pub place: String,
    /// How many groups of cores it has.
    units: Option<u64>,
}

/// How long the parts of one frame took.
#[derive(Clone, Copy, Debug, Default)]
pub struct Times {
    pub step: Duration,
    pub colour: Duration,
    pub copy: Duration,
}

const ONE: LaunchConfig =
    LaunchConfig { grid_dim: (1, 1, 1), block_dim: (1, 1, 1), shared_mem_bytes: 0 };

impl Card {
    pub fn start(width: i32, height: i32) -> Result<Self, Box<dyn Error>> {
        let context = CudaContext::new(0)?;
        let stream = context.default_stream();
        let module = translate::load(&context)?;
        let [w, h] = SCREEN_MAX;
        let pixels = (w * h) as usize;
        let bins = (tiles(w) * tiles(h)) as usize * size_of::<Bin>();
        let mut bytes = 0;
        // SAFETY: `bytes` is a valid place for the answer.
        let failed = unsafe { sys::cuDeviceTotalMem_v2(&mut bytes, context.cu_device()) };
        let mut place = [0u8; 32];
        // SAFETY: it is told how much room there is for the answer.
        let no_place = unsafe {
            let at = place.as_mut_ptr().cast();
            sys::cuDeviceGetPCIBusId(at, place.len() as i32, context.cu_device())
        };
        let place = CStr::from_bytes_until_nul(&place).ok().filter(|_| no_place == 0);
        let mut units = 0;
        /// `CU_DEVICE_ATTRIBUTE_MULTIPROCESSOR_COUNT` in NVIDIA's `cuda.h`.
        const UNITS: u32 = 16;
        // SAFETY: `units` is a valid place for the answer.
        let no_units = unsafe { sys::cuDeviceGetAttribute(&mut units, UNITS, context.cu_device()) };
        let mut card = Card {
            module,
            input: PinnedHostBuffer::zeroed(&context, size_of::<Ring>())?,
            note: PinnedHostBuffer::zeroed(&context, size_of::<Note>())?,
            picture: PinnedHostBuffer::zeroed(&context, pixels)?,
            desk: DeviceBuffer::zeroed(&stream, size_of::<Desk>())?,
            bins: DeviceBuffer::zeroed(&stream, bins)?,
            font: DeviceBuffer::from_host(&stream, font::file())?,
            pixels: DeviceBuffer::zeroed(&stream, pixels)?,
            stream,
            sent: 0,
            start_size: [width, height],
            stale: true,
            slowest: Duration::ZERO,
            last: Duration::ZERO,
            name: context.device_name()?,
            memory_mib: if failed == 0 { (bytes >> 20) as u32 } else { 0 },
            place: place.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            units: if no_units == 0 { Some(units as u64) } else { None },
        };
        assert!(card.input.as_ptr().cast::<Ring>().is_aligned());
        assert!(card.note.as_ptr().cast::<Note>().is_aligned());
        for event in card.facts() {
            card.send(&event)?;
        }
        Ok(card)
    }

    /// How much of the card's memory is in use now, by every program on this PC.
    pub fn memory(&self) -> Event {
        let (mut free, mut total) = (0, 0);
        // SAFETY: both are valid places for the answer.
        let failed = unsafe { sys::cuMemGetInfo_v2(&mut free, &mut total) };
        let used = if failed == 0 { (total - free) >> 20 } else { 0 };
        Event::new(Kind::CardMemory, self.memory_mib, used as i32, 0)
    }

    /// What the desktop should know about the card. The same every time.
    pub fn facts(&self) -> Vec<Event> {
        let ours = self.desk.len() + self.bins.len() + 4 * (self.font.len() + self.pixels.len());
        let mut events = vec![
            Event::new(Kind::CardMemory, self.memory_mib, 0, 0),
            Event::new(Kind::OurMemory, ours.div_ceil(1024) as u32, 0, 0),
            machine::number_event(machine::UNITS, self.units.unwrap_or(machine::UNKNOWN)),
        ];
        let name = &self.name.as_bytes()[..self.name.len().min(NAME)];
        for (i, part) in name.chunks(8).enumerate() {
            let mut bytes = [0; 8];
            bytes[..part.len()].copy_from_slice(part);
            let [a, b] = [0, 4].map(|at| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()));
            events.push(Event::new(Kind::CardName, i as u32 * 8, a, b));
        }
        events
    }

    /// Puts one event in the queue. If that is full, the GPU first works through it.
    pub fn send(&mut self, event: &Event) -> Result<(), Box<dyn Error>> {
        if self.try_send(event)? {
            return Ok(());
        }
        self.step()?;
        if self.try_send(event)? { Ok(()) } else { Err("the GPU does not take messages".into()) }
    }

    fn try_send(&mut self, event: &Event) -> Result<bool, Box<dyn Error>> {
        // SAFETY: the memory lives as long as `self`, and is only used atomically.
        let ring = unsafe { &*self.input.as_ptr().cast::<Ring>() };
        let mut sender = Sender::new(ring, self.sent);
        match sender.send(&event.to_message(self.sent + 1)) {
            Ok(()) => {
                self.sent = sender.sent();
                Ok(true)
            }
            Err(SendError::Full) => Ok(false),
            Err(SendError::Corrupt) => Err("the GPU reported a corrupt queue".into()),
        }
    }

    /// Lets the GPU handle what is in the queue. If that takes long, it does so in
    /// several short runs.
    pub fn step(&mut self) -> Result<Note, Box<dyn Error>> {
        loop {
            let note = self.step_once()?;
            for number in 0..note.jobs {
                self.work(number, note.threads)?;
            }
            if note.more == 0 {
                return Ok(note);
            }
        }
    }

    fn step_once(&mut self) -> Result<Note, Box<dyn Error>> {
        let [width, height] = self.start_size;
        let start = Instant::now();
        // SAFETY: one thread, as `step` requires. All memory lives as long as
        // `self`, and this waits until the GPU is done with it.
        unsafe {
            self.module.step(
                &self.stream,
                ONE,
                self.input.as_ptr().cast(),
                self.desk.cu_deviceptr() as *mut Desk,
                self.note.as_mut_ptr().cast(),
                &self.font,
                width,
                height,
            )?;
        }
        self.stream.synchronize()?;
        self.last = start.elapsed();
        self.slowest = self.slowest.max(self.last);
        // SAFETY: the GPU has finished, and any bytes are a valid `Note`.
        let note = unsafe { *self.note.as_ptr().cast::<Note>() };
        self.stale |= note.draw != 0;
        Ok(note)
    }

    /// Does something to a whole picture, with one thread for each pixel.
    fn work(&mut self, number: u32, threads: u32) -> Result<(), Box<dyn Error>> {
        let start = Instant::now();
        let desk = self.desk.cu_deviceptr() as *mut Desk;
        let screen = self.pixels.cu_deviceptr() as *const u32;
        // SAFETY: all memory lives as long as `self`, and this waits until the GPU is done.
        unsafe {
            let threads = LaunchConfig::for_num_elems(threads);
            self.module.work(&self.stream, threads, desk, number, screen, &self.font)?;
        }
        self.stream.synchronize()?;
        self.slowest = self.slowest.max(start.elapsed());
        Ok(())
    }

    /// Handles waiting input, then colours and fetches the picture if it changed.
    /// Says whether there is a new one.
    pub fn frame(&mut self, times: &mut Times) -> Result<(Note, bool), Box<dyn Error>> {
        let start = Instant::now();
        let note = self.step()?;
        times.step = start.elapsed();
        if !self.stale {
            return Ok((note, false));
        }
        self.stale = false;

        let start = Instant::now();
        let (w, h) = (note.width, note.height);
        let desk = self.desk.cu_deviceptr() as *const Desk;
        let bins = self.bins.cu_deviceptr() as *mut Bin;
        let squares = LaunchConfig::for_num_elems((tiles(w as i32) * tiles(h as i32)) as u32);
        let threads = LaunchConfig {
            grid_dim: (w.div_ceil(BLOCK[0]), h.div_ceil(BLOCK[1]), 1),
            block_dim: (BLOCK[0], BLOCK[1], 1),
            shared_mem_bytes: 0,
        };
        // SAFETY: the buffers have room for the largest screen, and one stream runs
        // its work in order.
        unsafe {
            self.module.sort(&self.stream, squares, desk, bins)?;
            let pixels = self.pixels.cu_deviceptr() as *mut u32;
            self.module.colour(&self.stream, threads, desk, bins, &self.font, pixels)?;
        }
        self.stream.synchronize()?;
        times.colour = start.elapsed();
        self.slowest = self.slowest.max(times.colour);

        let start = Instant::now();
        let bytes = w as usize * h as usize * 4;
        // SAFETY: both sides have room for the largest screen, and this waits for
        // the copy to end.
        unsafe {
            let (to, from) = (self.picture.as_mut_ptr(), self.pixels.cu_deviceptr());
            cuda_core::memory::memcpy_dtoh_async(to, from, bytes, self.stream.cu_stream())?;
        }
        self.stream.synchronize()?;
        times.copy = start.elapsed();
        Ok((note, true))
    }

    /// The last picture that was fetched.
    pub fn picture(&self, note: &Note) -> &[u32] {
        &self.picture.as_slice()[..(note.width * note.height) as usize]
    }

    /// Copies the first `len` bytes of a part of `Desk` out of video memory. The rest is zero.
    ///
    /// # Safety
    /// `at` must be where a `T` starts in `Desk`, all zero bytes a valid `T`, and `len` not
    /// more than its size.
    unsafe fn fetch<T>(&self, at: usize, len: usize) -> Result<Box<T>, Box<dyn Error>> {
        // SAFETY: the caller promises that this is a `T`, and it has no pointers.
        unsafe {
            let mut copy = Box::<T>::new_zeroed().assume_init();
            self.copy(at, std::slice::from_raw_parts_mut((&raw mut *copy).cast(), len))?;
            Ok(copy)
        }
    }

    fn copy(&self, at: usize, to: &mut [u8]) -> Result<(), Box<dyn Error>> {
        assert!(at + to.len() <= size_of::<Desk>());
        // SAFETY: both sides have this many bytes, and this waits for the copy to end.
        unsafe {
            let from = self.desk.cu_deviceptr() + at as u64;
            let (start, stream) = (to.as_mut_ptr(), self.stream.cu_stream());
            cuda_core::memory::memcpy_dtoh_async(start, from, to.len(), stream)?;
        }
        self.stream.synchronize()?;
        Ok(())
    }

    /// What the desktop on the GPU remembers now, for the tests. The contents of files and
    /// pictures are left out, see [`Card::part`].
    pub fn state(&self) -> Result<Box<State>, Box<dyn Error>> {
        // SAFETY: that is where the state is, and it is longer than that.
        unsafe { self.fetch(std::mem::offset_of!(Desk, state), State::CONTENTS) }
    }

    /// Some bytes of the state, for those.
    pub fn part(&self, at: usize, len: usize) -> Result<Vec<u8>, Box<dyn Error>> {
        let mut bytes = vec![0; len];
        self.copy(std::mem::offset_of!(Desk, state) + at, &mut bytes)?;
        Ok(bytes)
    }

    /// Changes some bytes of the state, for tests with damaged files.
    pub fn change(&self, at: usize, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
        let at = std::mem::offset_of!(Desk, state) + at;
        assert!(at + bytes.len() <= size_of::<Desk>());
        // SAFETY: both sides have this many bytes, and this waits for the copy to end.
        unsafe {
            let (to, stream) = (self.desk.cu_deviceptr() + at as u64, self.stream.cu_stream());
            cuda_core::memory::memcpy_htod_async(to, bytes.as_ptr(), bytes.len(), stream)?;
        }
        self.stream.synchronize()?;
        Ok(())
    }

    /// The shapes and words of the last picture, for scripts.
    pub fn list(&self) -> Result<Box<List>, Box<dyn Error>> {
        // SAFETY: that is where the list is.
        unsafe { self.fetch(std::mem::offset_of!(Desk, list), size_of::<List>()) }
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        // The GPU must be done before the memory goes away.
        if let Err(error) = self.stream.synchronize() {
            eprintln!("warning: the GPU did not finish cleanly: {error:?}");
        }
    }
}
