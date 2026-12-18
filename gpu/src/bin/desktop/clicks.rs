//! Finds clicks that the window does not tell about. `minifb` only says which buttons are down
//! when it is asked, so a press and a release between two looks are lost. A touch pad does
//! that. This listens to the mouse on a connection of its own and counts.

use std::os::raw::c_int;
use std::ptr;

use x11_dl::{xinput2 as xi, xlib};

/// Counts the presses of one button that were heard, and those that the window told about.
#[derive(Default)]
pub struct Count {
    heard: u32,
    told: u32,
    is_down: bool,
    looks: u32,
}

impl Count {
    /// The window may tell a little later than the mouse, but not this many looks.
    const PATIENCE: u32 = 3;

    pub fn hear(&mut self, down: bool) {
        self.heard += down as u32;
        self.is_down = down;
    }

    pub fn tell(&mut self) {
        self.told += 1;
    }

    /// How many clicks were lost. Ask once for each look at the window.
    pub fn lost(&mut self) -> u32 {
        if self.is_down {
            return 0;
        }
        if self.heard > self.told && self.looks < Self::PATIENCE {
            self.looks += 1;
            return 0;
        }
        let lost = self.heard.saturating_sub(self.told);
        *self = Count::default();
        lost
    }
}

pub struct Listener {
    x: xlib::Xlib,
    display: *mut xlib::Display,
    /// The number of the extension that the events come from.
    extension: c_int,
}

impl Listener {
    /// `None` if this X server cannot do it. Then very short clicks stay lost.
    pub fn start() -> Option<Listener> {
        let x = xlib::Xlib::open().ok()?;
        let input = xi::XInput2::open().ok()?;
        // SAFETY: plain calls into Xlib with places for the answers that live long enough.
        unsafe {
            let display = (x.XOpenDisplay)(ptr::null());
            if display.is_null() {
                return None;
            }
            let mut listener = Listener { x, display, extension: 0 };
            let (mut event, mut error) = (0, 0);
            let name = c"XInputExtension".as_ptr();
            let x = &listener.x;
            if (x.XQueryExtension)(display, name, &mut listener.extension, &mut event, &mut error)
                == 0
            {
                return None;
            }
            let (mut major, mut minor) = (2, 1);
            if (input.XIQueryVersion)(display, &mut major, &mut minor) != 0 {
                return None;
            }
            let mut wanted = [0; 4];
            xi::XISetMask(&mut wanted, xi::XI_RawButtonPress);
            xi::XISetMask(&mut wanted, xi::XI_RawButtonRelease);
            let mut mask = xi::XIEventMask {
                deviceid: xi::XIAllMasterDevices,
                mask_len: wanted.len() as c_int,
                mask: wanted.as_mut_ptr(),
            };
            let root = (x.XDefaultRootWindow)(display);
            (input.XISelectEvents)(display, root, &mut mask, 1);
            (x.XFlush)(display);
            Some(listener)
        }
    }

    /// Passes on what happened since the last time: the number of the button, 0 for the left
    /// one and 1 for the right one, and whether it went down.
    pub fn listen(&mut self, mut hear: impl FnMut(usize, bool)) {
        // SAFETY: the display is open, and each event is freed once.
        unsafe {
            while (self.x.XPending)(self.display) > 0 {
                let mut event: xlib::XEvent = std::mem::zeroed();
                (self.x.XNextEvent)(self.display, &mut event);
                let mut cookie: xlib::XGenericEventCookie = event.generic_event_cookie;
                if cookie.type_ != xlib::GenericEvent || cookie.extension != self.extension {
                    continue;
                }
                if (self.x.XGetEventData)(self.display, &mut cookie) == 0 {
                    continue;
                }
                let detail = (*cookie.data.cast::<xi::XIRawEvent>()).detail;
                (self.x.XFreeEventData)(self.display, &mut cookie);
                let down = cookie.evtype == xi::XI_RawButtonPress;
                match detail {
                    1 => hear(0, down),
                    3 => hear(1, down),
                    _ => {}
                }
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: it was opened by `start`, and nothing uses it after this.
        unsafe {
            (self.x.XCloseDisplay)(self.display);
        }
    }
}

/// What `desktop test` checks of this, because a window is needed for the rest.
pub fn check() -> Result<(), &'static str> {
    // A click that the window tells about, at once or one look later, is not lost.
    let mut count = Count::default();
    count.hear(true);
    count.tell();
    count.hear(false);
    let mut lost = count.lost();
    count.hear(true);
    count.hear(false);
    lost += count.lost();
    count.tell();
    for _ in 0..9 {
        lost += count.lost();
    }
    if lost != 0 {
        return Err("a click counted twice");
    }
    // One that it never tells about comes once, and not while the button is down.
    count.hear(true);
    lost += (0..9).map(|_| count.lost()).sum::<u32>();
    if lost != 0 {
        return Err("a click counted before the button came up");
    }
    count.hear(false);
    lost += (0..9).map(|_| count.lost()).sum::<u32>();
    if lost != 1 { Err("a short click was lost") } else { Ok(()) }
}
