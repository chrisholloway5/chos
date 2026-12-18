//! Measures the PC for the desktop: how busy its processor, memory and graphics card are.
//!
//! The figures come from Linux (`/proc`) and from NVIDIA's own library, which only reads
//! here and changes nothing. What cannot be measured is sent as unknown.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use chos_desktop::event::Event;
use chos_desktop::machine::{self, UNKNOWN};

/// Starts to measure, once a second, until nobody listens any more. It has its own thread,
/// because the driver can take a while to answer, and the picture must not wait for that.
pub fn start(card: String) -> Receiver<Event> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let library = Library::open(&card);
        let mut busy = processor_time();
        for event in facts(library.as_ref()) {
            if sender.send(event).is_err() {
                return;
            }
        }
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = processor_time();
            for event in readings(library.as_ref(), busy, now) {
                if sender.send(event).is_err() {
                    return;
                }
            }
            busy = now;
        }
    });
    receiver
}

/// The same once, for pictures. It takes a moment, to see how busy the processor is.
pub fn once(card: &str) -> Vec<Event> {
    let library = Library::open(card);
    let mut events = facts(library.as_ref());
    let before = processor_time();
    std::thread::sleep(Duration::from_millis(200));
    events.extend(readings(library.as_ref(), before, processor_time()));
    events
}

fn number(which: u32, value: Option<u64>) -> Event {
    machine::number_event(which, value.unwrap_or(UNKNOWN))
}

/// What stays the same while chos runs.
fn facts(library: Option<&Library>) -> Vec<Event> {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let processor = value_of(&read("/proc/cpuinfo"), "model name").unwrap_or_default();
    let system = match read("/proc/sys/kernel/osrelease").trim() {
        "" => String::new(),
        version => format!("Linux {version}"),
    };
    let driver = library.and_then(Library::driver).unwrap_or_default();
    let threads = std::thread::available_parallelism().ok().map(|n| n.get() as u64);
    let memory = kib(&read("/proc/meminfo"), "MemTotal");
    let mut events =
        vec![number(machine::THREADS, threads), number(machine::MEMORY, memory)];
    for (which, text) in [
        (machine::PROCESSOR_NAME, processor),
        (machine::SYSTEM_NAME, system),
        (machine::DRIVER, driver),
    ] {
        let piece = |part| machine::text_event(which, text.as_bytes(), part);
        events.extend((0..).map_while(piece));
    }
    events
}

/// What is different every second. `before` and `now` are from [`processor_time`].
fn readings(
    library: Option<&Library>,
    before: Option<[u64; 2]>,
    now: Option<[u64; 2]>,
) -> Vec<Event> {
    let busy = before.zip(now).and_then(|(before, now)| {
        let [busy, all] = [0, 1].map(|i| now[i].saturating_sub(before[i]));
        (busy * 1000).checked_div(all)
    });
    let memory = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let used = kib(&memory, "MemTotal")
        .zip(kib(&memory, "MemAvailable"))
        .map(|(total, free)| total.saturating_sub(free));
    vec![
        number(machine::PROCESSOR_BUSY, busy),
        number(machine::MEMORY_USED, used),
        number(machine::CARD_BUSY, library.and_then(Library::busy)),
        number(machine::CARD_HEAT, library.and_then(Library::heat)),
        number(machine::CARD_POWER, library.and_then(Library::power)),
    ]
}

/// What stands behind a name and a colon in one of the files of Linux.
fn value_of(text: &str, name: &str) -> Option<String> {
    let line = text.lines().find_map(|line| line.strip_prefix(name))?;
    Some(line.trim_start().strip_prefix(':')?.trim().to_owned())
}

fn kib(text: &str, name: &str) -> Option<u64> {
    value_of(text, name)?.strip_suffix(" kB")?.parse().ok()
}

/// How long the processor has worked since the start, and how much time there was in all.
fn processor_time() -> Option<[u64; 2]> {
    let text = std::fs::read_to_string("/proc/stat").ok()?;
    let line = text.lines().next()?.strip_prefix("cpu ")?;
    // user, nice, system, idle, waiting for a drive, interrupts, small interrupts, stolen.
    let times: Vec<u64> = line.split_whitespace().take(8).map_while(|n| n.parse().ok()).collect();
    if times.len() < 8 {
        return None;
    }
    let all: u64 = times.iter().sum();
    Some([all - times[3] - times[4], all])
}

/// NVIDIA's library for measuring cards. It is not there on every PC, so it is looked for
/// while the program runs.
struct Library {
    handle: *mut c_void,
    device: *mut c_void,
}

/// How a call went. Zero is good.
type Answer = c_int;

unsafe extern "C" {
    fn dlopen(name: *const c_char, how: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

impl Library {
    /// `card` is where the card is in the PC, such as `0000:01:00.0`.
    fn open(card: &str) -> Option<Library> {
        const NOW: c_int = 2;
        let card = std::ffi::CString::new(card).ok()?;
        // SAFETY: the names end in zero, and the types are those in NVIDIA's `nvml.h`.
        unsafe {
            let handle = dlopen(c"libnvidia-ml.so.1".as_ptr(), NOW);
            if handle.is_null() {
                return None;
            }
            let mut library = Library { handle, device: std::ptr::null_mut() };
            let start: unsafe extern "C" fn() -> Answer = library.find(c"nvmlInit_v2")?;
            let find: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> Answer =
                library.find(c"nvmlDeviceGetHandleByPciBusId_v2")?;
            if start() != 0 || find(card.as_ptr(), &mut library.device) != 0 {
                return None;
            }
            Some(library)
        }
    }

    /// Looks up a function.
    ///
    /// # Safety
    /// `F` must be the type that the function with this name has.
    unsafe fn find<F: Copy>(&self, name: &CStr) -> Option<F> {
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        // SAFETY: the library stays open, and the caller knows the type.
        unsafe {
            let found = dlsym(self.handle, name.as_ptr());
            if found.is_null() { None } else { Some(std::mem::transmute_copy(&found)) }
        }
    }

    fn driver(&self) -> Option<String> {
        let mut text = [0u8; 80];
        // SAFETY: as in `nvml.h`. It is told how much room there is.
        let failed = unsafe {
            let ask: unsafe extern "C" fn(*mut u8, c_uint) -> Answer =
                self.find(c"nvmlSystemGetDriverVersion")?;
            ask(text.as_mut_ptr(), text.len() as c_uint)
        };
        let text = CStr::from_bytes_until_nul(&text).ok()?;
        if failed == 0 { text.to_str().ok().map(str::to_owned) } else { None }
    }

    /// In thousandths.
    fn busy(&self) -> Option<u64> {
        // How busy the cores and the memory were, in percent.
        let mut percent = [0 as c_uint; 2];
        // SAFETY: as in `nvml.h`, where the two numbers are a struct.
        let failed = unsafe {
            let ask: unsafe extern "C" fn(*mut c_void, *mut [c_uint; 2]) -> Answer =
                self.find(c"nvmlDeviceGetUtilizationRates")?;
            ask(self.device, &mut percent)
        };
        if failed == 0 { Some(percent[0] as u64 * 10) } else { None }
    }

    fn heat(&self) -> Option<u64> {
        const CORES: c_int = 0;
        let mut degrees: c_uint = 0;
        // SAFETY: as in `nvml.h`.
        let failed = unsafe {
            let ask: unsafe extern "C" fn(*mut c_void, c_int, *mut c_uint) -> Answer =
                self.find(c"nvmlDeviceGetTemperature")?;
            ask(self.device, CORES, &mut degrees)
        };
        if failed == 0 { Some(degrees as u64) } else { None }
    }

    /// In thousandths of a watt.
    fn power(&self) -> Option<u64> {
        let mut power: c_uint = 0;
        // SAFETY: as in `nvml.h`.
        let failed = unsafe {
            let ask: unsafe extern "C" fn(*mut c_void, *mut c_uint) -> Answer =
                self.find(c"nvmlDeviceGetPowerUsage")?;
            ask(self.device, &mut power)
        };
        if failed == 0 { Some(power as u64) } else { None }
    }
}
