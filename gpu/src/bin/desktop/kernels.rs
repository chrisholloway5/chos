//! The half of the program that runs on the GPU.

use chos_abi::ring::{Receiver, Ring, SLOTS};
use chos_desktop::apps::is_busy;
use chos_desktop::behave::event;
use chos_desktop::event::Event;
use chos_desktop::font::Font;
use chos_desktop::layout::{Progress, layout_part};
use chos_desktop::list::{Bin, List, TILE, tiles};
use chos_desktop::pictures;
use chos_desktop::shade::shade;
use chos_desktop::state::State;
use cuda_device::debug::globaltimer;
use cuda_device::{cuda_module, kernel, thread};

/// What the desktop is and what it shows. It stays in video memory.
#[repr(C)]
pub struct Desk {
    /// How many messages were taken from the queue.
    taken: u64,
    started: u64,
    pub state: State,
    pub list: List,
    /// 1 while `list` is being made. Nothing may change `state` until it is ready.
    drawing: u32,
    progress: Progress,
}

/// What the GPU tells the processor after each step.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Note {
    /// 1 if there is a new picture to colour and show.
    pub draw: u32,
    pub width: u32,
    pub height: u32,
    /// 1 if the owner asked to shut down.
    pub quit: u32,
    /// Messages that made no sense, in total.
    pub refused: u32,
    /// Shapes or letters that did not fit in the last picture.
    pub lost: u32,
    /// 1 if there is more to do, so this step must be started again at once: messages
    /// are still waiting, or the new picture is not ready.
    pub more: u32,
    /// 1 if a command is running in a terminal, so time should pass soon.
    pub busy: u32,
    /// How many jobs about whole pictures there are, and how many threads they need. They
    /// must be done before the next step. See [`chos_desktop::pictures`].
    pub jobs: u32,
    pub threads: u32,
    /// 1 if the picture that was just made is wanted as a file. Then [`Kind::Captured`] must
    /// follow.
    ///
    /// [`Kind::Captured`]: chos_desktop::event::Kind::Captured
    pub capture: u32,
}

/// After this long, the rest of the messages, or of the picture, waits for the next
/// start. Windows resets a card that seems stuck, and one message or window can be a lot
/// of work. In billionths of a second.
const ENOUGH: u64 = 4_000_000;

/// Threads in one block while colouring, across and down.
pub const BLOCK: [u32; 2] = [32, 8];
const _: () = assert!(TILE % BLOCK[0] as i32 == 0);

#[cuda_module]
pub mod kernels {
    use super::*;

    /// Handles the waiting messages, at most one queue full, and lists the shapes
    /// of the new picture. Launch with exactly one thread, again until `more` is 0.
    #[kernel]
    pub fn step(
        input: *const Ring,
        desk: *mut Desk,
        note: *mut Note,
        font: &[u32],
        width: i32,
        height: i32,
    ) {
        // SAFETY: the launcher keeps all three alive, and nothing else touches
        // `desk` and `note` until this ends. Zero bytes are a valid `Desk`.
        let (input, desk, note) = unsafe { (&*input, &mut *desk, &mut *note) };
        if desk.started == 0 {
            desk.started = 1;
            desk.state.start(width, height, &Font::new(font));
        }
        if desk.state.pictures.count > 0 {
            // The launcher did these since the last step.
            desk.state.jobs_done();
        }
        let begin = globaltimer();
        let mut messages = Receiver::new(input, desk.taken);
        // An unfinished picture comes first, because it must be of one moment.
        let mut left = if desk.drawing != 0 { 0 } else { SLOTS };
        note.more = 0;
        if desk.state.pictures.count > 0 {
            // What follows from those must be done before anything else happens.
            note.more = 1;
            left = 0;
        }
        while left > 0 {
            if globaltimer().wrapping_sub(begin) > ENOUGH {
                note.more = 1;
                break;
            }
            let Some(message) = messages.receive() else { break };
            match Event::from_message(&message) {
                Some(e) => event(&mut desk.state, &e),
                None => note.refused += 1,
            }
            left -= 1;
            if desk.state.pictures.count > 0 {
                note.more = 1;
                break;
            }
        }
        desk.taken = messages.taken();

        note.jobs = desk.state.pictures.count;
        note.threads = desk.state.job_size();
        note.capture = desk.state.pictures.wants_screen;
        note.quit = desk.state.quit;
        note.busy = is_busy(&desk.state) as u32;
        note.draw = 0;
        if desk.state.changed != 0 && note.more == 0 {
            desk.state.changed = 0;
            desk.drawing = 1;
        }
        while desk.drawing != 0 {
            if globaltimer().wrapping_sub(begin) > ENOUGH {
                note.more = 1;
                break;
            }
            let font = Font::new(font);
            if layout_part(&desk.state, &font, &mut desk.list, &mut desk.progress) {
                desk.drawing = 0;
                note.draw = 1;
                note.width = desk.list.width as u32;
                note.height = desk.list.height as u32;
                note.lost = desk.list.lost;
            }
        }
    }

    /// Does job `number` about whole pictures. One thread for each pixel; more do no harm.
    #[kernel]
    pub fn work(desk: *mut Desk, number: u32, screen: *const u32, font: &[u32]) {
        let i = thread::index_1d().get() as u32;
        // SAFETY: the launcher keeps both alive and waits for the end. `index_1d` is
        // different for each thread. `screen` has the last picture, which was made just
        // before the event that asks to copy it.
        unsafe { pictures::work(&raw mut (*desk).state, number, i, screen, font) };
    }

    /// Sorts the shapes into squares. One thread for each square; more do no harm.
    #[kernel]
    pub fn sort(desk: *const Desk, bins: *mut Bin) {
        // SAFETY: the launcher keeps both alive, with room for every square of the
        // largest screen. Each thread writes only its own square.
        let list = unsafe { &(*desk).list };
        let number = thread::index_1d().get() as i32;
        let columns = tiles(list.width);
        if number < columns * tiles(list.height) {
            let bin = unsafe { &mut *bins.add(number as usize) };
            bin.fill(list, number % columns, number / columns);
        }
    }

    /// Colours the picture. One thread for each pixel.
    #[kernel]
    pub fn colour(desk: *const Desk, bins: *const Bin, font: &[u32], picture: *mut u32) {
        // SAFETY: the launcher keeps everything alive, `sort` has filled the bins,
        // and `picture` has room for the largest screen.
        let (list, pictures) = unsafe { (&(*desk).list, &(*desk).state.pixels) };
        let count = (tiles(list.width) * tiles(list.height)) as usize;
        let bins = unsafe { core::slice::from_raw_parts(bins, count) };
        let x = (thread::blockIdx_x() * BLOCK[0] + thread::threadIdx_x()) as i32;
        let y = (thread::blockIdx_y() * BLOCK[1] + thread::threadIdx_y()) as i32;
        if x < list.width && y < list.height {
            let colour = shade(list, pictures, bins, &Font::new(font), x, y);
            // SAFETY: each thread writes only its own pixel.
            unsafe { picture.add((y * list.width + x) as usize).write(colour) };
        }
    }
}
