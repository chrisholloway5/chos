//! Every setting there is, in one table: what it is called, what it can be, and what it is
//! normally. Settings and the Settings Editor both show this table, and one plain text file
//! holds it, with one `name = value` on each line.
//!
//! The values themselves are in [`Look`](crate::theme::Look) and
//! [`Habits`](crate::state::Habits), where the rest of the desktop reads them. [`sync`] runs
//! after every event and compares. So it makes no difference who changed something: a
//! program, a button on the taskbar, or an editor that saved the file.
//!
//! The firewall is not in here. Any program of the owner can write the file, and that must
//! never be enough to let something through. See `guard.rs`.

use chos_shell::files::{FILE, FOLDER, Files, Id};
use chos_shell::text::{Text, find_byte, is_space, parse_number, same_word};

use crate::apps::ME;
use crate::control::{Label, ON, Part, Ui};
use crate::dates;
use crate::geom::{SCALES, limit};
use crate::state::{DATE_FORMS, DOUBLE_MS, Hold, State, TOAST_SECONDS};
use crate::theme::{ACCENTS, TINTS};
use crate::words;
use crate::words::Words;
use crate::zones::{self, CITIES};

pub const FOLDER_NAME: Words = words!(".config");
pub const FILE_NAME: Words = words!("settings.txt");

/// One setting. The number is also its place in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Pref {
    Theme = 0,
    Accent = 1,
    Size = 2,
    Wallpaper = 3,
    DoubleClick = 4,
    SwapButtons = 5,
    WheelSpeed = 6,
    WheelBack = 7,
    DateForm = 8,
    HalfDays = 9,
    Zone = 10,
    Notices = 11,
    NoticeTime = 12,
    Contrast = 13,
    Pointer = 14,
    Still = 15,
    FindFiles = 16,
}

pub const COUNT: usize = Pref::ALL.len();

/// Time zones without a city, in minutes ahead of UTC. For the places that `zones.rs` has not.
const FIXED: [i16; 38] = [
    -720, -660, -600, -570, -540, -480, -420, -360, -300, -240, -210, -180, -120, -60, 0, 60, 120,
    180, 210, 240, 270, 300, 330, 345, 360, 390, 420, 480, 525, 540, 570, 600, 630, 660, 720, 765,
    780, 840,
];

/// The choices for the time zone: the PC's own, the cities, and the fixed ones.
const CITY: i32 = 1;
const FIRST_FIXED: i32 = CITY + CITIES.len() as i32;

/// How many minutes ahead of UTC the clock is in the chosen zone. `None` for the PC's own.
pub fn ahead(zone: u32, now: u64) -> Option<i32> {
    let zone = zone as i32;
    if zone >= FIRST_FIXED {
        Some(FIXED[(zone - FIRST_FIXED) as usize % FIXED.len()] as i32)
    } else if zone >= CITY {
        Some(zones::ahead((zone - CITY) as u32, now))
    } else {
        None
    }
}

/// The limits of how far the wheel scrolls, in percent.
pub const WHEEL: [i32; 2] = [25, 300];

/// How large the mouse pointer can be, in percent.
pub const POINTERS: [i32; 3] = [100, 150, 200];

/// What a setting can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Form {
    /// 0 or 1.
    Switch = 0,
    /// One of a few that have names.
    Choice = 1,
    Number = 2,
}

impl Pref {
    pub const ALL: [Pref; 17] = [
        Pref::Theme,
        Pref::Accent,
        Pref::Size,
        Pref::Wallpaper,
        Pref::DoubleClick,
        Pref::SwapButtons,
        Pref::WheelSpeed,
        Pref::WheelBack,
        Pref::DateForm,
        Pref::HalfDays,
        Pref::Zone,
        Pref::Notices,
        Pref::NoticeTime,
        Pref::Contrast,
        Pref::Pointer,
        Pref::Still,
        Pref::FindFiles,
    ];

    /// What people read.
    pub const fn name(self) -> Words {
        match self {
            Pref::Theme => words!("Theme"),
            Pref::Accent => words!("Accent colour"),
            Pref::Size => words!("Size of everything"),
            Pref::Wallpaper => words!("Wallpaper"),
            Pref::DoubleClick => words!("Time for a double click"),
            Pref::SwapButtons => words!("Swap the mouse buttons"),
            Pref::WheelSpeed => words!("Speed of the wheel"),
            Pref::WheelBack => words!("Turn the wheel the other way"),
            Pref::DateForm => words!("Date on the taskbar"),
            Pref::HalfDays => words!("Show am and pm"),
            Pref::Zone => words!("Time zone"),
            Pref::Notices => words!("Show notifications"),
            Pref::NoticeTime => words!("Time on the screen"),
            Pref::Contrast => words!("Strong contrast"),
            Pref::Pointer => words!("Mouse pointer"),
            Pref::Still => words!("Less movement"),
            Pref::FindFiles => words!("Find files in the start menu"),
        }
    }

    /// What it does, in one sentence.
    pub const fn about(self) -> Words {
        match self {
            Pref::Theme => words!("Light or dark windows, menus and taskbar."),
            Pref::Accent => words!("The colour of buttons and of everything that is chosen."),
            Pref::Size => words!("Text, buttons and windows, all together."),
            Pref::Wallpaper => words!("The picture behind the windows."),
            Pref::DoubleClick => words!("How soon the second click must follow the first."),
            Pref::SwapButtons => {
                words!("Click with the right button, and open menus with the left.")
            }
            Pref::WheelSpeed => words!("How far the page moves for each step of the wheel."),
            Pref::WheelBack => words!("The page follows your finger, as on a phone."),
            Pref::DateForm => words!("How the clock on the taskbar writes the date."),
            Pref::HalfDays => words!("2:05 pm instead of 14:05."),
            Pref::Zone => words!("Cities follow summer time. Those with a number do not."),
            Pref::Notices => words!("If off, they go straight to the list behind the clock."),
            Pref::NoticeTime => words!("How long a notification stays before it goes to the list."),
            Pref::Contrast => words!("Black on white or white on black, with clear edges."),
            Pref::Pointer => words!("How large the arrow of the mouse is."),
            Pref::Still => {
                words!("The typing mark stands still. Nothing else here moves by itself.")
            }
            Pref::FindFiles => {
                words!("If off, only programs are found, and no names of files show.")
            }
        }
    }

    /// Its name in the file.
    pub const fn key(self) -> Words {
        match self {
            Pref::Theme => words!("theme"),
            Pref::Accent => words!("accent"),
            Pref::Size => words!("size"),
            Pref::Wallpaper => words!("wallpaper"),
            Pref::DoubleClick => words!("double-click-ms"),
            Pref::SwapButtons => words!("swap-mouse-buttons"),
            Pref::WheelSpeed => words!("wheel-speed"),
            Pref::WheelBack => words!("wheel-backwards"),
            Pref::DateForm => words!("date-form"),
            Pref::HalfDays => words!("am-and-pm"),
            Pref::Zone => words!("time-zone"),
            Pref::Notices => words!("notifications"),
            Pref::NoticeTime => words!("notification-seconds"),
            Pref::Contrast => words!("strong-contrast"),
            Pref::Pointer => words!("pointer"),
            Pref::Still => words!("less-movement"),
            Pref::FindFiles => words!("find-files"),
        }
    }

    pub const fn form(self) -> Form {
        match self {
            Pref::Theme
            | Pref::Accent
            | Pref::Size
            | Pref::Wallpaper
            | Pref::DateForm
            | Pref::Zone
            | Pref::Pointer => Form::Choice,
            Pref::DoubleClick | Pref::WheelSpeed | Pref::NoticeTime => Form::Number,
            _ => Form::Switch,
        }
    }

    /// The smallest, the largest, and one step.
    pub const fn range(self) -> [i32; 3] {
        match self {
            Pref::Accent => [0, ACCENTS.len() as i32 - 1, 1],
            Pref::Size => [0, SCALES.len() as i32 - 1, 1],
            Pref::Wallpaper => [0, TINTS.len() as i32 - 1, 1],
            Pref::DoubleClick => [DOUBLE_MS[0], DOUBLE_MS[1], 50],
            Pref::WheelSpeed => [WHEEL[0], WHEEL[1], 25],
            Pref::DateForm => [0, DATE_FORMS as i32 - 1, 1],
            // The first one follows the PC that chos runs on.
            Pref::Zone => [0, FIRST_FIXED + FIXED.len() as i32 - 1, 1],
            Pref::NoticeTime => [TOAST_SECONDS[0], TOAST_SECONDS[1], 1],
            Pref::Pointer => [0, POINTERS.len() as i32 - 1, 1],
            _ => [0, 1, 1],
        }
    }

    /// What it is until somebody changes it.
    pub const fn normal(self) -> i32 {
        match self {
            Pref::DoubleClick => 500,
            Pref::WheelSpeed => 100,
            Pref::Notices | Pref::FindFiles => 1,
            Pref::NoticeTime => 5,
            _ => 0,
        }
    }

    pub fn get(self, state: &State) -> i32 {
        let (look, habits) = (&state.look, &state.habits);
        let value = match self {
            Pref::Theme => look.dark,
            Pref::Accent => look.accent,
            Pref::Size => look.scale,
            Pref::Wallpaper => look.tint,
            Pref::DoubleClick => habits.double_ms,
            Pref::SwapButtons => habits.swap_buttons,
            Pref::WheelSpeed => habits.wheel_speed,
            Pref::WheelBack => habits.wheel_back,
            Pref::DateForm => habits.date_form,
            Pref::HalfDays => habits.half_days,
            Pref::Zone => habits.zone,
            Pref::Notices => (habits.quiet == 0) as u32,
            Pref::NoticeTime => habits.toast_seconds,
            Pref::Contrast => look.contrast,
            Pref::Pointer => habits.pointer,
            Pref::Still => habits.still,
            Pref::FindFiles => (habits.hide_files == 0) as u32,
        };
        value as i32
    }

    /// Anything outside the limits becomes the nearest value inside.
    pub fn set(self, state: &mut State, value: i32) {
        let [low, high, _] = self.range();
        let value = limit(value, low, high) as u32;
        let (look, habits) = (&mut state.look, &mut state.habits);
        match self {
            Pref::Theme => look.dark = value,
            Pref::Accent => look.accent = value,
            Pref::Size => state.set_scale(value),
            Pref::Wallpaper => {
                look.tint = value;
                state.drop_wallpaper();
            }
            Pref::DoubleClick => habits.double_ms = value,
            Pref::SwapButtons => habits.swap_buttons = value,
            Pref::WheelSpeed => habits.wheel_speed = value,
            Pref::WheelBack => habits.wheel_back = value,
            Pref::DateForm => habits.date_form = value,
            Pref::HalfDays => habits.half_days = value,
            Pref::Zone => habits.zone = value,
            Pref::Notices => habits.quiet = 1 - value,
            Pref::NoticeTime => habits.toast_seconds = value,
            Pref::Contrast => look.contrast = value,
            Pref::Pointer => habits.pointer = value,
            Pref::Still => habits.still = value,
            Pref::FindFiles => {
                habits.hide_files = 1 - value;
                state.search_files();
            }
        }
        state.changed = 1;
    }

    /// A value in words, the same in the file as on the screen but for capital letters.
    pub fn say(self, value: i32, out: &mut Label) {
        match self {
            Pref::Theme => out.add(if value == 0 { b"Light".as_slice() } else { b"Dark" }),
            Pref::Accent => out.add(ACCENTS[value as usize].name.bytes()),
            Pref::Wallpaper => out.add(TINTS[value as usize].name.bytes()),
            Pref::Size | Pref::WheelSpeed => {
                let size = matches!(self, Pref::Size);
                out.number(if size { SCALES[value as usize] } else { value } as u64);
                out.push(b'%');
            }
            Pref::DoubleClick => {
                out.number(value as u64);
                out.add(b" ms");
            }
            Pref::NoticeTime => {
                out.number(value as u64);
                out.add(b" seconds");
            }
            Pref::DateForm => out.add(match value {
                0 => b"Day and month".as_slice(),
                1 => b"Day/month/year",
                _ => b"Year-month-day",
            }),
            Pref::Zone if value == 0 => out.add(b"As on this PC"),
            Pref::Zone if value < FIRST_FIXED => {
                out.add(CITIES[(value - CITY) as usize].name.bytes());
            }
            Pref::Zone => zone_name(FIXED[(value - FIRST_FIXED) as usize] as i32, out),
            Pref::Pointer => out.add(match value {
                0 => b"Normal".as_slice(),
                1 => b"Large",
                _ => b"Largest",
            }),
            _ => out.add(if value == 0 { b"Off".as_slice() } else { b"On" }),
        }
    }

    /// The value that some words from the file mean.
    fn parse(self, text: &[u8]) -> Option<i32> {
        let [low, high, step] = self.range();
        if matches!(self.form(), Form::Number) {
            // The unit may be there or not.
            let mut end = 0;
            while end < text.len() && text[end].is_ascii_digit() {
                end += 1;
            }
            let value = parse_number(&text[..end])?;
            let fits = value >= low as u64 && value <= high as u64;
            return if fits { Some(value as i32) } else { None };
        }
        let mut value = low;
        while value <= high {
            let mut word = Label::new();
            self.say(value, &mut word);
            if same_word(word.bytes(), text) {
                return Some(value);
            }
            value += step;
        }
        None
    }

    fn with_key(key: &[u8]) -> Option<Pref> {
        let mut i = 0;
        while i < COUNT {
            if same_word(Pref::ALL[i].key().bytes(), key) {
                return Some(Pref::ALL[i]);
            }
            i += 1;
        }
        None
    }
}

/// Such as `UTC+05:30`.
fn zone_name(minutes: i32, out: &mut Label) {
    out.add(b"UTC");
    out.push(if minutes < 0 { b'-' } else { b'+' });
    let minutes = minutes.unsigned_abs() as u64;
    out.number_right(minutes / 60, 2, b'0');
    out.push(b':');
    out.number_right(minutes % 60, 2, b'0');
}

/// A value as people choose it. For the form of the date that is today's date, which says more
/// than the name of the form. Any day will do while the date is not known.
pub fn say_choice(state: &State, pref: Pref, value: i32, out: &mut Label) {
    if matches!(pref, Pref::DateForm) {
        let minutes = if state.minutes > 0 { state.minutes } else { 20_805 * 24 * 60 };
        dates::short(minutes, value as u32, out);
    } else {
        pref.say(value, out);
    }
}

/// Adds one of the usual controls, set to what a setting is now.
pub fn part(state: &State, pref: Pref, part: Part, ui: &mut Ui) {
    let now = pref.get(state);
    if matches!(pref.form(), Form::Switch) {
        ui.add(part.when(now != 0, ON), pref.name());
        return;
    }
    let [low, high, step] = pref.range();
    let mut text = Label::new();
    if ui.reads() {
        say_choice(state, pref, now, &mut text);
    }
    ui.add_with(part.value(now, low, high, step), pref.name().bytes(), text.bytes());
}

impl State {
    /// How large the owner wants the mouse pointer, in percent.
    pub fn pointer_size(&self) -> i32 {
        POINTERS[self.habits.pointer as usize]
    }
}

// ---- Undo ----

/// The most changes that can be undone.
const STEPS: usize = 48;

#[derive(Clone, Copy)]
#[repr(C)]
struct Step {
    /// Changes that were made together have the same number, and are undone together.
    batch: u32,
    pref: u32,
    old: i32,
}

// What went wrong with the file.
pub const FINE: u32 = 0;
/// It cannot be made or written to.
pub const NOT_SAVED: u32 = 1;
/// It is longer than [`ROOM`]. It is left as it is.
pub const TOO_LONG: u32 = 2;

const ROOM: usize = 4096;

#[repr(C)]
pub struct Memory {
    /// What the settings were when [`sync`] last looked.
    seen: [i32; COUNT],
    steps: [Step; STEPS],
    step_count: u32,
    batch: u32,
    pub trouble: u32,
    /// The first line of the file that makes no sense, counted from 1, or zero.
    pub bad_line: u32,
    /// The file, once there is one.
    pub file: Id,
    /// What [`Files`] said about it when it was last read or written.
    version: u64,
    looked: u64,
    old_text: Text<ROOM>,
    new_text: Text<ROOM>,
}

/// Called once, when chos starts and all settings have their normal value.
pub fn start(state: &mut State) {
    let mut i = 0;
    while i < COUNT {
        state.prefs.seen[i] = Pref::ALL[i].get(state);
        i += 1;
    }
}

/// Keeps the file and the settings the same, whichever of them changed.
pub fn sync(state: &mut State) {
    // A slider passes many values on its way. Only the last one counts.
    if !matches!(state.drag.hold, Hold::None) {
        return;
    }
    let mut taken = false;
    if state.prefs.looked != state.apps.files.changes {
        taken = read(state);
        state.prefs.looked = state.apps.files.changes;
    }
    // What somebody just wrote stays as it is, so that a mistake in it can be found.
    if note_changes(state) && !taken {
        write(state);
        state.prefs.looked = state.apps.files.changes;
    }
}

/// Remembers the old values of what changed, so that it can be undone.
fn note_changes(state: &mut State) -> bool {
    let batch = state.prefs.batch + 1;
    let mut any = false;
    let mut i = 0;
    while i < COUNT {
        let now = Pref::ALL[i].get(state);
        let prefs = &mut state.prefs;
        if now != prefs.seen[i] {
            if prefs.step_count as usize == STEPS {
                let mut at = 1;
                while at < STEPS {
                    prefs.steps[at - 1] = prefs.steps[at];
                    at += 1;
                }
                prefs.step_count -= 1;
            }
            let step = Step { batch, pref: i as u32, old: prefs.seen[i] };
            prefs.steps[prefs.step_count as usize] = step;
            prefs.step_count += 1;
            prefs.seen[i] = now;
            prefs.batch = batch;
            any = true;
        }
        i += 1;
    }
    any
}

pub fn can_undo(state: &State) -> bool {
    state.prefs.step_count > 0
}

/// What [`undo`] would change, if it is a single setting.
pub fn last_change(state: &State) -> Option<Pref> {
    let count = state.prefs.step_count as usize;
    if count == 0 {
        return None;
    }
    let last = state.prefs.steps[count - 1];
    if count > 1 && state.prefs.steps[count - 2].batch == last.batch {
        return None;
    }
    Some(Pref::ALL[last.pref as usize])
}

/// Takes back the last change, or the last few if they were made together.
pub fn undo(state: &mut State) {
    if !can_undo(state) {
        return;
    }
    let batch = state.prefs.steps[state.prefs.step_count as usize - 1].batch;
    while state.prefs.step_count > 0 {
        let step = state.prefs.steps[state.prefs.step_count as usize - 1];
        if step.batch != batch {
            break;
        }
        state.prefs.step_count -= 1;
        Pref::ALL[step.pref as usize].set(state, step.old);
        // Taking it back is not a change of its own.
        state.prefs.seen[step.pref as usize] = step.old;
    }
    write(state);
    state.prefs.looked = state.apps.files.changes;
}

/// Gives every setting its normal value. Undo takes all of it back at once.
pub fn all_normal(state: &mut State) {
    let mut i = 0;
    while i < COUNT {
        let pref = Pref::ALL[i];
        if pref.get(state) != pref.normal() {
            pref.set(state, pref.normal());
        }
        i += 1;
    }
}

pub fn is_all_normal(state: &State) -> bool {
    let mut i = 0;
    while i < COUNT {
        if Pref::ALL[i].get(state) != Pref::ALL[i].normal() {
            return false;
        }
        i += 1;
    }
    true
}

// ---- The file ----

/// A line without its name, and without spaces around it.
fn trim(text: &[u8]) -> &[u8] {
    let (mut from, mut to) = (0, text.len());
    while from < to && is_space(text[from]) {
        from += 1;
    }
    while to > from && is_space(text[to - 1]) {
        to -= 1;
    }
    &text[from..to]
}

/// The name on a line and what comes after the `=`. A note or an empty line has neither.
fn split(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let line = trim(line);
    if line.is_empty() || line[0] == b'#' {
        return None;
    }
    let at = find_byte(line, b'=');
    if at >= line.len() {
        Some((line, &line[..0]))
    } else {
        Some((trim(&line[..at]), trim(&line[at + 1..])))
    }
}

/// Where the line that starts at `from` ends.
fn line_end(text: &[u8], from: usize) -> usize {
    from + find_byte(&text[from..], b'\n')
}

fn find_file(files: &Files, home: Id) -> Id {
    let mut path = Text::<32>::new();
    path.add(FOLDER_NAME.bytes());
    path.push(b'/');
    path.add(FILE_NAME.bytes());
    match files.find(ME, home, path.bytes()) {
        Ok(id) if !files.is_folder(id) => id,
        _ => Id::NONE,
    }
}

/// Gets the text of the file. Returns false if there is none to use.
fn load(state: &mut State) -> bool {
    let (files, prefs) = (&state.apps.files, &mut state.prefs);
    prefs.old_text.clear();
    prefs.file = find_file(files, state.apps.home);
    prefs.trouble = FINE;
    let Ok(info) = files.info(prefs.file) else { return false };
    prefs.version = info.version;
    if info.size as usize > ROOM {
        prefs.trouble = TOO_LONG;
        return false;
    }
    prefs.old_text.resize(info.size as usize);
    let can = files.read(ME, prefs.file, 0, prefs.old_text.bytes_mut()).is_ok();
    if !can {
        // Writing it now would lose lines that we cannot see.
        prefs.trouble = NOT_SAVED;
    }
    can
}

/// Takes over what somebody else wrote in the file. Returns false if there is nothing new.
fn read(state: &mut State) -> bool {
    let file = find_file(&state.apps.files, state.apps.home);
    let version = match state.apps.files.info(file) {
        Ok(info) => info.version,
        Err(_) => 0,
    };
    if file == state.prefs.file && version == state.prefs.version {
        return false;
    }
    state.prefs.version = version;
    state.prefs.bad_line = 0;
    if !load(state) {
        return false;
    }
    let (mut at, mut number) = (0, 0);
    while at < state.prefs.old_text.len() {
        number += 1;
        let end = line_end(state.prefs.old_text.bytes(), at);
        if !apply(state, at, end) && state.prefs.bad_line == 0 {
            state.prefs.bad_line = number;
        }
        at = end + 1;
    }
    state.changed = 1;
    true
}

/// The first line that is about no setting at all, counted from 1, or zero. Every other line
/// is right after [`write`].
fn first_unknown(text: &[u8]) -> u32 {
    let (mut at, mut number) = (0, 0);
    while at < text.len() {
        number += 1;
        let end = line_end(text, at);
        if let Some((key, _)) = split(&text[at..end])
            && Pref::with_key(key).is_none()
        {
            return number;
        }
        at = end + 1;
    }
    0
}

/// Does what one line says. Returns false if it makes no sense.
fn apply(state: &mut State, from: usize, to: usize) -> bool {
    let Some((key, value)) = split(&state.prefs.old_text.bytes()[from..to]) else { return true };
    let Some(pref) = Pref::with_key(key) else { return false };
    let Some(value) = pref.parse(value) else { return false };
    if pref.get(state) != value {
        pref.set(state, value);
    }
    true
}

/// Writes the settings down. Notes and lines that somebody else put there stay as they are.
fn write(state: &mut State) {
    let there = load(state);
    if state.prefs.trouble != FINE {
        return;
    }
    if !there {
        let notes = words!(
            "# The settings of chos, one on each line.\n# Change a value here and save the file, and it takes effect at once.\n"
        );
        state.prefs.old_text.set(notes.bytes());
    }
    state.prefs.new_text.clear();
    let (mut at, mut done) = (0, 0u32);
    while at < state.prefs.old_text.len() {
        let end = line_end(state.prefs.old_text.bytes(), at);
        let known = match split(&state.prefs.old_text.bytes()[at..end]) {
            Some((key, _)) => Pref::with_key(key),
            None => None,
        };
        match known {
            Some(pref) => put(state, pref, &mut done),
            None => {
                let prefs = &mut state.prefs;
                prefs.new_text.add(&prefs.old_text.bytes()[at..end]);
                prefs.new_text.push(b'\n');
            }
        }
        at = end + 1;
    }
    let mut i = 0;
    while i < COUNT {
        put(state, Pref::ALL[i], &mut done);
        i += 1;
    }
    if state.prefs.new_text.room() == 0 {
        state.prefs.trouble = TOO_LONG;
        return;
    }
    let (files, prefs) = (&mut state.apps.files, &mut state.prefs);
    let saved = save(files, state.apps.home, prefs);
    prefs.trouble = if saved { FINE } else { NOT_SAVED };
    if saved {
        prefs.bad_line = first_unknown(prefs.new_text.bytes());
        // What made no sense is still there, but the rest of the file is as it should be.
        prefs.version = match files.info(prefs.file) {
            Ok(info) => info.version,
            Err(_) => 0,
        };
    }
}

/// Adds the line of a setting, once.
fn put(state: &mut State, pref: Pref, done: &mut u32) {
    if *done & 1 << pref as u32 != 0 {
        return;
    }
    *done |= 1 << pref as u32;
    let mut value = Label::new();
    pref.say(pref.get(state), &mut value);
    // Only the names of time zones keep their capitals.
    let name = matches!(pref, Pref::Zone) && pref.get(state) != 0;
    let text = &mut state.prefs.new_text;
    text.add(pref.key().bytes());
    text.add(b" = ");
    let mut i = 0;
    while i < value.len() {
        let letter = value.bytes()[i];
        text.push(if name { letter } else { letter.to_ascii_lowercase() });
        i += 1;
    }
    text.push(b'\n');
}

fn save(files: &mut Files, home: Id, prefs: &mut Memory) -> bool {
    if !prefs.file.exists() {
        let folder = match files.find(ME, home, FOLDER_NAME.bytes()) {
            Ok(id) => id,
            Err(_) => match files.create(ME, home, FOLDER_NAME.bytes(), FOLDER) {
                Ok(id) => id,
                Err(_) => return false,
            },
        };
        prefs.file = match files.create(ME, folder, FILE_NAME.bytes(), FILE) {
            Ok(id) => id,
            Err(_) => return false,
        };
    }
    // Written before it is cut, so that a full disk never leaves it empty.
    files.write(ME, prefs.file, 0, prefs.new_text.bytes()).is_ok()
        && files.cut_to(ME, prefs.file, prefs.new_text.len()).is_ok()
}

pub fn check(state: &State) -> Result<(), &'static str> {
    let prefs = &state.prefs;
    if prefs.step_count as usize > STEPS || prefs.trouble > TOO_LONG {
        return Err("the settings lost count");
    }
    let mut i = 0;
    while i < COUNT {
        let [low, high, _] = Pref::ALL[i].range();
        let now = Pref::ALL[i].get(state);
        if now < low || now > high {
            return Err("a setting has an impossible value");
        }
        i += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(pref: Pref, value: i32) -> String {
        let mut out = Label::new();
        pref.say(value, &mut out);
        String::from_utf8(out.bytes().to_vec()).unwrap()
    }

    #[test]
    fn every_value_can_be_written_and_read_again() {
        for (i, pref) in Pref::ALL.into_iter().enumerate() {
            assert_eq!(pref as usize, i);
            let [low, high, step] = pref.range();
            let mut seen = std::collections::BTreeSet::new();
            for value in (low..=high).step_by(step as usize) {
                let text = words(pref, value);
                assert!(seen.insert(text.clone()), "{pref:?} has {text} twice");
                assert_eq!(pref.parse(text.to_lowercase().as_bytes()), Some(value), "{text}");
            }
            let normal = pref.normal();
            assert!(normal >= low && normal <= high && (normal - low) % step == 0);
            assert_eq!(Pref::with_key(pref.key().bytes()), Some(pref));
            assert_eq!((pref.parse(b""), pref.parse(b"sideways")), (None, None));
        }
        assert_eq!(Pref::with_key(b"colour"), None);
        assert_eq!(Pref::DoubleClick.parse(b"901"), None);
        assert_eq!(Pref::DoubleClick.parse(b"450"), Some(450));
        assert_eq!(words(Pref::Zone, 1), "Amsterdam");
        assert_eq!(words(Pref::Zone, 79), "Zurich");
        assert_eq!(words(Pref::Zone, 80), "UTC-12:00");
        assert_eq!(words(Pref::Zone, 102), "UTC+05:30");
    }

    #[test]
    fn lines_are_taken_apart() {
        assert_eq!(split(b"  theme =  dark \r"), Some((b"theme".as_slice(), b"dark".as_slice())));
        assert_eq!(split(b"theme"), Some((b"theme".as_slice(), b"".as_slice())));
        assert_eq!((split(b"# theme = dark"), split(b"   ")), (None, None));
        assert_eq!(split(b"= dark"), Some((b"".as_slice(), b"dark".as_slice())));
    }
}
