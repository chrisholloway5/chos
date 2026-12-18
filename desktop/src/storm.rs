//! Random input for tests: a careless owner who never stops.

use chos_shell::text;

use crate::apps::{self, App, COUNT};
use crate::event::{Event, Kind, key};
use crate::geom::Rect;
use crate::place::Action;
use crate::state::{NONE, Popup, State};

/// Longer things to do in a Terminal, which would never happen by pure chance.
const COMMANDS: &[&[u8]] = &[
    b"ls -la /",
    b"echo one two three > note.txt",
    b"cat note.txt",
    b"type note.txt",
    b"mkdir box",
    b"cd box",
    b"cd ..",
    b"cp -r Documents box",
    b"copy note.txt more.txt",
    b"ren more.txt other.txt",
    b"rm -r box",
    b"del other.txt",
    b"tree /",
    b"help",
    b"ps",
    b"kill 5",
    b"taskkill /im calculator",
    b"start note.txt",
    b"open .",
    b"open ~/Pictures",
    b"cat note.txt | sort | wc",
    b"find / -name '*.txt'",
    b"exit",
    b"describe",
    b"notify Tea is ready",
    b"notify '' ; notify A much longer message, which needs more than one line of a small box",
    b"zip box Documents Pictures",
    b"unzip box.zip",
    b"tar czf box.tgz /home",
    b"start box.zip",
    b"start Pictures",
    b"systemctl stop notifications",
    b"systemctl restart search",
    b"sc create echo binpath= \"ls /\" start= auto ; sc start echo",
    b"sc create wrong binpath= \"cat nothing\" depend= search ; net start wrong",
    b"sc delete echo",
    b"sc config alerts start= disabled",
    b"schtasks /create /tn minute /tr \"echo x >> x.txt\" /sc minute /f",
    b"schtasks /run /tn recycle-bin",
    b"schtasks /change /tn minute /sc daily /st 04:00",
    b"schtasks /delete /tn minute /f",
    b"journalctl -f",
    b"journalctl -n 5 | grep e",
    b"useradd anna ; usermod -aG admins anna",
    b"userdel -r anna",
    b"gpasswd -d me admins",
    b"chown anna:users note.txt",
    b"startup add calculator",
    b"startup remove calculator",
    b"reboot",
    b"firewall block files for 1",
    b"firewall allow terminal tcp 443",
    b"firewall network private",
    b"firewall practise terminal 203.0.113.80 443",
    b"ufw deny from 10.0.0.0/8; firewall log",
    b"firewall remove 1",
    b"mkdir .config; echo 'strong-contrast = on' > .config/settings.txt",
];
/// The same for windows that are not a Terminal. Commands also come there now and then.
const WORDS: &[&[u8]] = &[
    b"12.5*4=",
    // Letters that choose a tool in Paint, and change it.
    b"+o",
    b"rx]]",
    b"f",
    b"s",
    b"twords",
    // Something to look for in the Character Map.
    b"arrow",
    b"2001:db8::/32",
    "Grüße, 東京 – ok".as_bytes(),
];
/// Letters that mean something together with Ctrl or the Windows key.
const COMBINED: &[u8] = b"ACVXZYSNOWLEKDIT19+-";

/// The row of a menu that makes a picture the wallpaper. That needs the right file in the
/// right folder, so it is hardly ever on offer, and is then worth a try.
fn hanging(state: &State) -> u32 {
    let mut row = 0;
    while row + 1 < state.menu_count() {
        if matches!(state.menu_list[row as usize], Action::HangPicture) {
            return row;
        }
        row += 1;
    }
    0
}

/// Always gives the same events for the same seed.
pub struct Storm {
    seed: u64,
    ms: u32,
    /// True if the start menu opens before the typing.
    opening: bool,
    /// What is being typed now, and how far that is.
    line: &'static [u8],
    at: usize,
    /// Keys to press after that. Zero for none.
    then: [u32; 3],
}

impl Storm {
    pub const fn new(seed: u64) -> Self {
        Storm { seed, ms: 0, opening: false, line: b"", at: 0, then: [0; 3] }
    }

    /// A number below `end`, from the "splitmix64" recipe.
    pub fn below(&mut self, end: u32) -> u32 {
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 32) as u32 % end
    }

    /// Somewhere on the screen, often at a place where something can happen.
    fn place(&mut self, state: &State) -> [i32; 2] {
        let (w, h) = (state.screen_w, state.screen_h);
        let anywhere = [self.below(w as u32) as i32, self.below(h as u32) as i32];
        let close = self.below(5) as i32;
        let popup = match state.popup {
            Popup::Start if self.below(8) == 0 => state.power(),
            Popup::Start if self.below(6) == 0 => state.start_toggle(),
            Popup::Start => state.start_item(self.below(8)),
            Popup::List => state.list_row(self.below(8)),
            Popup::Notes => match self.below(5) {
                0 => state.notes_clear(),
                1 => state.notes_quiet(),
                _ => state.note_row(self.below(3)),
            },
            Popup::Menu if self.below(4) == 0 => state.menu_row(hanging(state)),
            Popup::Menu => state.menu_row(self.below(state.menu_count())),
            _ => Rect::default(),
        };
        if popup.w > 0 && self.below(3) == 0 {
            return [popup.x + popup.w / 2, popup.y + popup.h / 2];
        }
        let pick = self.below(13);
        if state.count > 0 && (4..7).contains(&pick) {
            let slot = state.order[self.below(state.count) as usize];
            if pick == 6 {
                let button = state.title_button(slot, self.below(5) as i32);
                return [button.x + button.w / 2, button.y + button.h / 2];
            }
            // On or next to an edge or corner of a window.
            let area = state.window(slot).area;
            let across = [area.x, area.x + area.w / 2, area.right()];
            let down = [area.y, area.y + area.h / 2, area.bottom()];
            let [i, j] = [self.below(3) as usize, self.below(3) as usize];
            return [across[i] + close - 2, down[j] + close - 2];
        }
        if state.count > 0 && pick >= 10 {
            // Inside a window, often among the buttons at its top.
            let slot = state.order[state.count as usize - 1];
            let body = state.body(slot);
            let high = if pick == 10 { body.h } else { body.h / 4 + 1 };
            let mut tries = self.below(6);
            loop {
                let x = body.x + self.below(body.w as u32) as i32;
                let y = body.y + self.below(high as u32) as i32;
                // Look around for something to press, but not for ever.
                if tries == 0 || apps::part_at(state, slot, x, y).widget.presses() {
                    return [x, y];
                }
                tries -= 1;
            }
        }
        match pick {
            0 => [close, anywhere[1]],
            1 => [w - 1 - close, anywhere[1]],
            2 => [anywhere[0], close],
            3 => {
                let button = state.bar_place(&state.bar_stop(self.below(state.bar_stops())));
                [button.x + button.w / 2, button.y + button.h / 2]
            }
            // Sometimes a place that does not exist.
            7 => [self.below(8000) as i32 - 2000, self.below(8000) as i32 - 2000],
            _ => anywhere,
        }
    }

    /// The next part of a longer thing, if one is going on.
    fn go_on(&mut self) -> Option<Event> {
        if self.opening {
            self.opening = false;
            return Some(Event::new(Kind::KeyUp, key::SUPER, 0, 0));
        }
        if self.at < self.line.len() {
            let letter = text::decode(&self.line[self.at..]);
            self.at += letter.len as usize;
            return Some(Event::new(Kind::Char, letter.code, 0, 0));
        }
        let [first, second, third] = self.then;
        self.then = [second, third, 0];
        match first {
            0 => None,
            // A key that was held is let go of at the end.
            code if third == 0 && second == 0 && code >= key::CTRL => {
                Some(Event::new(Kind::KeyUp, code, 0, 0))
            }
            code => Some(Event::new(Kind::KeyDown, code, 0, 0)),
        }
    }

    pub fn event(&mut self, state: &State) -> Event {
        if let Some(event) = self.go_on() {
            return event;
        }
        if state.pictures.wants_screen != 0 && self.below(3) == 0 {
            return Event::new(Kind::Captured, 0, 0, 0);
        }
        let [x, y] = self.place(state);
        let button = (self.below(6) == 0) as u32;
        match self.below(100) {
            0..30 => Event::new(Kind::Move, 0, x, y),
            30..48 => Event::new(Kind::Down, button, x, y),
            48..60 => Event::new(Kind::Up, button, x, y),
            // Where the pointer already is, so that clicks and double clicks happen.
            60..70 => Event::new(Kind::Up, button, state.pointer_x, state.pointer_y),
            70..75 => Event::new(Kind::Down, 0, state.pointer_x, state.pointer_y),
            75..84 => Event::new(Kind::KeyDown, key::ESCAPE + self.below(31), 0, 0),
            84..88 => Event::new(Kind::KeyUp, key::CTRL + self.below(4), 0, 0),
            88 => Event::new(Kind::KeyDown, self.below(128), 0, 0),
            89 => Event::new(Kind::Char, self.below(0x2_0000), 0, 0),
            90 => Event::new(Kind::Wheel, 0, 0, self.below(1000) as i32 - 500),
            91..93 => {
                self.at = 0;
                self.then = [key::ENTER, 0, 0];
                self.opening = matches!(state.popup, Popup::None) && self.below(3) == 0;
                if self.opening || matches!(state.popup, Popup::Start) {
                    // Commands do the most different things, so there must often be a Terminal.
                    let app = match self.below(4) {
                        0 => App::Terminal,
                        _ => App::ALL[self.below(COUNT) as usize],
                    };
                    self.line = app.name().bytes();
                } else {
                    let slot = state.active;
                    let commands = slot != NONE && matches!(state.window(slot).app, App::Terminal);
                    let from = if commands || self.below(3) == 0 { COMMANDS } else { WORDS };
                    self.line = from[self.below(from.len() as u32) as usize];
                }
                if self.opening {
                    Event::new(Kind::KeyDown, key::SUPER, 0, 0)
                } else {
                    Event::new(Kind::KeyUp, key::CTRL, 0, 0)
                }
            }
            93 => {
                let held = if self.below(8) == 0 { key::SUPER } else { key::CTRL };
                let letter = COMBINED[self.below(COMBINED.len() as u32) as usize];
                self.then = [letter as u32, held, 0];
                Event::new(Kind::KeyDown, held, 0, 0)
            }
            94..98 => {
                self.ms = self.ms.wrapping_add(self.below(400));
                // Some clocks are not known at first.
                let seconds = if self.ms < 2000 { 0 } else { 1_797_570_652 + self.ms / 1000 };
                Event::new(Kind::Tick, self.ms, seconds as i32, 60)
            }
            98 if button == 1 => {
                let (w, h) = (self.below(4400) as i32, self.below(2600) as i32);
                Event::new(Kind::Screen, 0, w, h)
            }
            98 => Event::new(Kind::Away, 0, 0, 0),
            _ => {
                let junk = [self.below(u32::MAX), self.below(u32::MAX), self.below(u32::MAX)];
                let kind = Kind::ALL[self.below(Kind::ALL.len() as u32) as usize];
                Event::new(kind, junk[0], junk[1] as i32, junk[2] as i32)
            }
        }
    }
}
