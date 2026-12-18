//! Calendar: months, weeks and days, with events that can repeat and remind.
//!
//! Reminders go on without a window: [`tick`] looks after them whenever time passes. What an
//! event is and when it comes is in `agenda.rs`, and `ics.rs` reads and writes its files.

use chos_shell::files::{Error, FILE, Files, Id, NAME_MAX, PATH_TEXT};
use chos_shell::text::{Text, find_byte, name_start};

use crate::agenda::{
    COLOURS, DAILY, DAY, Day, Event, LAST_YEAR, MONTHLY, NEVER, REPEATS, WEEKDAY, WEEKLY, YEARLY,
    add_months, set_name, weekday,
};
use crate::apps::{Act, App, Group, Input, ME, Program};
use crate::ask::Ask;
use crate::control::{CHOSEN, Label, MAIN, OFF, ON, OWN, PASS, Part, Ui, Widget};
use crate::dates;
use crate::draw::{AWAY, Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max, min};
use crate::icon::{Icon, WEIGHT};
use crate::ics::{self, Found, Here, ROOM, Reader};
use crate::jobs;
use crate::picker::{Outcome, Picker};
use crate::state::{ALT, CTRL, NONE, SHIFT, State as Desktop};
use crate::theme::{ACCENTS, Role, fade};
use crate::toolbar;
use crate::words;
use crate::words::Words;

const EVENTS: usize = 200;
/// The days of the month view, which is six weeks.
const DAYS: usize = 42;
/// Room for what is in view. Each day gets its share of it.
const SEEN: usize = 420;
/// The most events that stand next to each other in a day.
const LANES: usize = 6;

/// Where an event is in one of the days in view.
#[derive(Clone, Copy)]
#[repr(C)]
struct Seen {
    /// A position in [`State::events`].
    event: u32,
    /// The day on which it started this time.
    day: u32,
    /// Minutes after midnight.
    from: u32,
    to: u32,
    /// 1 if it fills the day, and so stands above the hours.
    whole: u32,
    lane: u32,
    lanes: u32,
}

/// There is only one window of it, so there is one of these.
#[repr(C)]
pub struct State {
    view: u32,
    /// The day and the hour that are chosen.
    day: u32,
    hour: u32,
    /// A day in the month that is in view.
    anchor: u32,
    /// The last minute for which the reminders were looked at, as in [`Desktop::minutes`].
    looked: u32,

    events: [Event; EVENTS],
    count: u32,

    /// What is in view, worked out again whenever that changes.
    seen: [Seen; SEEN],
    /// How many of them each day has here, and how many it has in all.
    shown: [u32; DAYS],
    totals: [u32; DAYS],

    /// The event in the form plus one, or zero if the form is closed. One after the last is a
    /// new one.
    editing: u32,
    /// The day on which the event in the form was clicked.
    clicked: u32,
    draft: Event,
    title: Field,
    place: Field,
    ask: Ask,

    /// 1 while a file to read is chosen, 2 for one to write.
    picking: u32,
    picker: Picker,
    job: u32,
    file: Id,
    /// How far the job is: bytes or events.
    at: u32,
    /// Events that were added, that were there already, and for which there was no room.
    added: u32,
    again: u32,
    no_room: u32,
    /// Days on which a repeating event does not happen, although the file did not come to that
    /// event yet: its key, and the day.
    early_keys: [u64; AHEAD],
    early_days: [u32; AHEAD],
    early_count: u32,
    reader: Reader,
}

/// The most of those days.
const AHEAD: usize = 64;

pub type Memory = State;

// The views.
const MONTH: u32 = 0;
const WEEK: u32 = 1;
const ONE_DAY: u32 = 2;
const VIEWS: u32 = 3;

// What [`Program::work`] does.
const IDLE: u32 = 0;
const READING: u32 = 1;
const WRITING: u32 = 2;

// The questions.
const DELETE: u32 = 1;
const DELETE_WHICH: u32 = 2;
const REPLACE: u32 = 3;

// The numbers of the parts. The views come first, from 1.
const PREVIOUS: u32 = 0x10;
const NEXT: u32 = 0x11;
const TODAY: u32 = 0x12;
const NEW: u32 = 0x13;
const IMPORT: u32 = 0x14;
const EXPORT: u32 = 0x15;
const GRID: u32 = 0x16;
const TITLE: u32 = 0x20;
const PLACE: u32 = 0x21;
const DATE: u32 = 0x22;
const MONTH_BOX: u32 = 0x23;
const YEAR: u32 = 0x24;
const WHOLE: u32 = 0x25;
const HOUR: u32 = 0x26;
const MINUTE: u32 = 0x27;
const LENGTH: u32 = 0x28;
const LONG: u32 = 0x29;
const REPEAT: u32 = 0x2a;
const EVERY: u32 = 0x2b;
const UNTIL: u32 = 0x2c;
const REMIND: u32 = 0x2d;
const SAVE: u32 = 0x2e;
const CANCEL: u32 = 0x2f;
const REMOVE: u32 = 0x30;
/// The weekdays and colours in the form.
const ON_DAYS: u32 = 0x40;
const LAST_ON_DAY: u32 = ON_DAYS + 6;
const COLOUR: u32 = 0x50;
const LAST_COLOUR: u32 = COLOUR + COLOURS - 1;
/// The names over the days of a week.
const HEAD: u32 = 0x60;
const LAST_HEAD: u32 = HEAD + 6;
/// "3 more" in each of the days in view.
const MORE: u32 = 0x80;
const LAST_MORE: u32 = MORE + DAYS as u32 - 1;
/// Text to read.
const TEXT: u32 = 0x100;
const CELL: u32 = 0x1000;
const LAST_CELL: u32 = CELL + DAYS as u32 - 1;
/// The hours of the days in view.
const HOURS: u32 = 0x2000;
const LAST_HOUR: u32 = HOURS + 7 * 24 - 1;
const CHIP: u32 = 0x4000;
const LAST_CHIP: u32 = CHIP + SEEN as u32 - 1;

/// The first and last day that can be chosen. Before and after them, there is room for the
/// rest of the month view.
const EARLY: u32 = 31;
const LATE: u32 = 84_005;

/// How much of a file is read, and how many events are written, at a time.
const PIECE: usize = 2048;
const AT_ONCE: u32 = 2;
/// No honest calendar with 200 events is larger than this.
const LARGEST: u32 = 2 * 1024 * 1024;

const LENGTHS: [u32; 13] = [0, 15, 30, 45, 60, 90, 120, 180, 240, 360, 480, 720, 1440];
/// Minutes before an event, and before a day that starts at midnight.
const BEFORE: [i32; 10] = [0, 5, 10, 15, 30, 60, 120, 1440, 2 * 1440, 7 * 1440];
const BEFORE_DAY: [i32; 4] = [-540, 900, 2340, 9540];

pub struct This;

impl Program for This {
    const APP: App = App::Calendar;
    const NAME: Words = words!("Calendar");
    const WORDS: Words = words!("date month week day appointment diary event reminder ics");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::Calendar;
    const SIZE: [i32; 2] = [900, 640];
    const SMALLEST: [i32; 2] = [520, 360];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = GRID;
    const OPENS: Words = words!("ics");

    fn start(state: &mut Desktop, slot: u32) {
        let today = state.minutes / DAY;
        let me = &mut state.apps.calendar;
        if me.day == 0 {
            me.day = if today == 0 { dates::days(1, 1, 2026) } else { today };
            me.anchor = me.day;
            me.hour = 9;
        }
        me.editing = 0;
        me.picking = 0;
        me.ask.close();
        lay(me);
        start_hour(state, slot);
    }

    fn title(state: &Desktop, _slot: u32, out: &mut crate::apps::Title) {
        let me = &state.apps.calendar;
        out.add(match me.editing {
            0 => b"Calendar".as_slice(),
            number if number > me.count => b"New event - Calendar",
            _ => b"Event - Calendar",
        });
    }

    fn parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
        let me = &state.apps.calendar;
        if me.ask.is_open() {
            let mut text = Label::new();
            let (title, buttons) = question(me, &mut text);
            let buttons = &buttons[..answers(me.ask.about) as usize];
            me.ask.parts(state.scale(), body, title.bytes(), text.bytes(), buttons, ui);
        } else if me.picking != 0 {
            let scroll = state.window(slot).scroll;
            me.picker.parts(state.scale(), body, &state.apps.files, scroll, ui);
        } else if me.editing != 0 {
            form_parts(state, slot, body, ui);
        } else {
            main_parts(state, slot, body, ui);
        }
    }

    fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
        draw(state, slot, body, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        press(state, slot, id);
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        set(&mut state.apps.calendar.draft, id, value);
    }

    fn options(state: &Desktop, _slot: u32, id: u32) -> u32 {
        let draft = &state.apps.calendar.draft;
        match id {
            DATE => {
                let [_, m, y] = dates::date(draft.start / DAY);
                dates::length(m, y)
            }
            MONTH_BOX => 12,
            YEAR => LAST_YEAR - 1970 + 1,
            HOUR => 24,
            MINUTE => 60,
            LENGTH => LENGTHS.len() as u32,
            REPEAT => REPEATS,
            UNTIL => ENDS,
            REMIND if draft.whole_day != 0 => BEFORE_DAY.len() as u32 + 1,
            REMIND => BEFORE.len() as u32 + 1,
            _ => 0,
        }
    }

    fn option(state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        option(state, id, number, out);
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        let me = &mut state.apps.calendar;
        if me.ask.is_open() {
            if matches!(input.act, Act::Key) {
                let about = me.ask.about;
                let answer = me.ask.key(input.code, answers(about));
                if answer != NONE {
                    answered(state, slot, about, answer);
                }
            }
        } else if me.picking != 0 {
            pick_event(state, slot, input);
        } else if me.editing != 0 {
            form_event(state, slot, input);
        } else {
            main_event(state, slot, input);
        }
    }

    fn view(state: &Desktop, _slot: u32, body: Rect) -> Rect {
        let (scale, me) = (state.scale(), &state.apps.calendar);
        if me.picking != 0 {
            me.picker.view(scale, body)
        } else if me.editing != 0 {
            form_area(scale, body)
        } else {
            grid(scale, body, me)
        }
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        let (scale, me) = (state.scale(), &state.apps.calendar);
        if me.picking != 0 {
            me.picker.height(scale)
        } else if me.editing != 0 {
            scale.px(2 * 12 + row_of(&me.draft, ROWS) * LINE)
        } else if me.view != MONTH {
            24 * scale.px(HOUR_H)
        } else {
            0
        }
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let (scale, body, me) = (state.scale(), state.body(slot), &state.apps.calendar);
        if me.ask.is_open() {
            false
        } else if me.picking != 0 {
            me.picker.field(scale, body).contains(x, y)
        } else {
            let there = form_area(scale, body).contains(x, y);
            let title = field_place(state, slot, TITLE).contains(x, y);
            me.editing != 0 && there && (title || field_place(state, slot, PLACE).contains(x, y))
        }
    }

    fn is_busy(state: &Desktop, _slot: u32) -> bool {
        state.apps.calendar.job != IDLE
    }

    fn work(state: &mut Desktop, _slot: u32) {
        match state.apps.calendar.job {
            READING => read_on(state),
            WRITING => write_on(state),
            _ => {}
        }
    }

    fn is_asking(state: &Desktop, _slot: u32) -> bool {
        state.apps.calendar.ask.is_open()
    }

    fn delays(_state: &Desktop, _slot: u32) -> bool {
        false
    }

    fn closed(state: &mut Desktop, _slot: u32) {
        let me = &mut state.apps.calendar;
        let (job, file) = (me.job, me.file);
        me.job = IDLE;
        me.editing = 0;
        if job == READING {
            report(state, b"Stopped early. ");
        } else if job == WRITING {
            let _ = state.apps.files.remove(ME, file);
            state.notice(b"The calendar file was not finished, so it is gone again.");
        }
    }

    fn refresh(state: &mut Desktop, _slot: u32) {
        let apps = &mut state.apps;
        if apps.calendar.picking != 0 {
            apps.calendar.picker.refresh(&apps.files);
        }
    }

    fn open_file(state: &mut Desktop, id: Id) {
        // This goes back to the window if there is one.
        state.open(App::Calendar);
        if state.windows_of(App::Calendar) > 0 {
            begin_to_read(state, id);
        }
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        state.apps.calendar.check()
    }
}

// ---- What goes on without a window ----

/// Some time went by.
pub fn tick(state: &mut Desktop) {
    let now = state.minutes;
    let from = state.apps.calendar.looked;
    if now == from {
        return;
    }
    state.apps.calendar.looked = now;
    if state.shows_app(App::Calendar) {
        state.changed = 1;
    }
    // At first, and after the clock was put back, there is nothing to catch up with. After a
    // long sleep, only what came in the last day still matters.
    if from == 0 || now < from {
        return;
    }
    let from = if now - from > DAY { now - DAY } else { from };
    let mut i = 0;
    while i < state.apps.calendar.count as usize {
        let start = state.apps.calendar.events[i].due(from, now);
        if start != 0 {
            remind(state, i, start);
        }
        i += 1;
    }
}

fn remind(state: &mut Desktop, number: usize, start: u32) {
    let event = &state.apps.calendar.events[number];
    let mut text = Text::<120>::new();
    match (start / DAY).wrapping_sub(state.minutes / DAY) {
        0 => text.add(b"Today"),
        1 => text.add(b"Tomorrow"),
        _ => dates::short(start, 0, &mut text),
    }
    if event.whole_day == 0 {
        text.add(b" at ");
        dates::time(start, state.habits.half_days != 0, &mut text);
    }
    if !event.place.is_empty() {
        text.add(b", ");
        text.add(event.place.bytes());
    }
    let title = event.title;
    jobs::remind(state, App::Calendar, b"A reminder", name_or(&title), text.bytes());
}

fn name_or(title: &Text<64>) -> &[u8] {
    if title.is_empty() { b"No title" } else { title.bytes() }
}

// ---- What is in view ----

/// The first day in view, and how many there are.
fn days_in_view(me: &State) -> [u32; 2] {
    match me.view {
        MONTH => {
            let [d, _, _] = dates::date(me.anchor);
            let first = me.anchor + 1 - d;
            [first - weekday(first), DAYS as u32]
        }
        WEEK => [me.day - weekday(me.day), 7],
        _ => [me.day, 1],
    }
}

/// Finds the events of every day in view. Each day has its own share of the room, so that one
/// full day never hides another.
fn lay(me: &mut State) {
    let [first, count] = days_in_view(me);
    let share = SEEN / count as usize;
    let mut d = 0;
    while d < DAYS {
        me.shown[d] = 0;
        me.totals[d] = 0;
        d += 1;
    }
    let mut i = 0;
    while i < me.count as usize {
        lay_event(me, i, first, count, share);
        i += 1;
    }
    if me.view != MONTH {
        let mut d = 0;
        while d < count as usize {
            let from = d * share;
            side_by_side(&mut me.seen, from, from + me.shown[d] as usize);
            d += 1;
        }
    }
}

fn lay_event(me: &mut State, number: usize, first: u32, count: u32, share: usize) {
    let event = &me.events[number];
    let starts = Day::new(event.start / DAY);
    let more = event.more_days();
    // It may have started before the first day in view.
    let mut day = first.saturating_sub(more);
    day = max(day as i32, starts.number as i32) as u32;
    let mut started = NONE;
    while day < first + count {
        let event = &me.events[number];
        if event.starts(&Day::new(day), &starts) {
            started = day;
        } else if event.repeat == NEVER && started == NONE {
            return;
        }
        if day >= first && started != NONE && day - started <= more {
            let begins = started * DAY + event.start % DAY;
            let ends = begins + event.length;
            let whole = event.whole_day != 0 || event.length >= DAY;
            let from = if begins / DAY == day { begins % DAY } else { 0 };
            let to = if ends >= (day + 1) * DAY { DAY } else { ends - day * DAY };
            let seen = Seen {
                event: number as u32,
                day: started,
                from,
                to,
                whole: whole as u32,
                lane: 0,
                lanes: 1,
            };
            let d = (day - first) as usize;
            me.totals[d] += 1;
            let slot = &mut me.shown[d];
            *slot = put(&mut me.seen, d * share, *slot as usize, share, seen) as u32;
        }
        day += 1;
    }
}

/// Puts one in its place in the list of a day, which is in the order of time. The last one
/// falls off if there is no room. Returns how many there are now.
fn put(list: &mut [Seen; SEEN], start: usize, count: usize, share: usize, seen: Seen) -> usize {
    let order = |s: &Seen| if s.whole != 0 { 0 } else { 1 + s.from };
    let mut at = count;
    while at > 0 && order(&list[start + at - 1]) > order(&seen) {
        if at < share {
            list[start + at] = list[start + at - 1];
        }
        at -= 1;
    }
    if at < share {
        list[start + at] = seen;
    }
    if count < share { count + 1 } else { share }
}

/// Gives events at the same time a lane each, so that all of them can be seen.
fn side_by_side(list: &mut [Seen; SEEN], start: usize, end: usize) {
    let mut ends = [0u32; LANES];
    // The ones that touch each other, directly or through others, share the width.
    let (mut group, mut group_end, mut lanes) = (start, 0, 1);
    let mut i = start;
    while i < end {
        let seen = list[i];
        if seen.whole == 0 {
            if seen.from >= group_end {
                share_width(list, group, i, lanes);
                (group, lanes) = (i, 1);
                ends = [0; LANES];
            }
            let mut lane = 0;
            while lane < LANES - 1 && ends[lane] > seen.from {
                lane += 1;
            }
            // The shortest are drawn taller than they are.
            let to = max(seen.to as i32, seen.from as i32 + 25) as u32;
            ends[lane] = max(ends[lane] as i32, to as i32) as u32;
            group_end = max(group_end as i32, to as i32) as u32;
            list[i].lane = lane as u32;
            lanes = max(lanes as i32, lane as i32 + 1) as u32;
        }
        i += 1;
    }
    share_width(list, group, end, lanes);
}

fn share_width(list: &mut [Seen; SEEN], from: usize, to: usize, lanes: u32) {
    let mut i = from;
    while i < to {
        list[i].lanes = lanes;
        i += 1;
    }
}

impl State {
    fn check(&self) -> Result<(), &'static str> {
        if self.view >= VIEWS
            || self.hour > 23
            || self.count as usize > EVENTS
            || self.editing > self.count + 1
            || self.editing as usize > EVENTS
            || self.job > WRITING
            || self.picking > 2
        {
            return Err("the calendar counts wrongly");
        }
        if self.day != 0 && (self.day < EARLY || self.day > LATE || self.anchor < EARLY) {
            return Err("the calendar shows an impossible day");
        }
        let mut i = 0;
        while i < self.count as usize {
            if !self.events[i].is_sound() {
                return Err("an event is impossible");
            }
            i += 1;
        }
        if self.editing != 0 && !self.draft.is_sound() {
            return Err("the event in the form is impossible");
        }
        let [_, days] = if self.day == 0 { [0, 0] } else { days_in_view(self) };
        let mut d = 0;
        while d < days as usize {
            let share = SEEN / days as usize;
            if self.shown[d] as usize > share || self.shown[d] > self.totals[d] {
                return Err("a day has too many events");
            }
            let mut i = 0;
            while i < self.shown[d] as usize {
                if self.seen[d * share + i].event >= self.count {
                    return Err("an unknown event is in view");
                }
                i += 1;
            }
            d += 1;
        }
        if self.picking != 0 {
            self.picker.check()?;
        }
        self.title.check()?;
        self.place.check()
    }
}

// ---- Going from day to day ----

/// Chooses a day and goes to where it is.
fn go_to(state: &mut Desktop, day: i64) {
    let me = &mut state.apps.calendar;
    me.day = if day < EARLY as i64 {
        EARLY
    } else if day > LATE as i64 {
        LATE
    } else {
        day as u32
    };
    me.anchor = me.day;
    lay(me);
}

/// One month, week or day on, or back.
fn step(state: &mut Desktop, by: i32) {
    let me = &state.apps.calendar;
    let day = match me.view {
        MONTH => {
            // The day that was chosen may be in another month than the one in view.
            let [_, m, y] = dates::date(me.anchor);
            let same = dates::date(me.day)[1..] == [m, y];
            add_months(if same { me.day } else { me.anchor }, by) as i64
        }
        WEEK => me.day as i64 + 7 * by as i64,
        _ => me.day as i64 + by as i64,
    };
    go_to(state, day);
}

fn look_at(state: &mut Desktop, slot: u32, view: u32) {
    let me = &mut state.apps.calendar;
    me.view = view;
    me.anchor = me.day;
    lay(me);
    start_hour(state, slot);
}

/// Scrolls until the hour that is chosen is the third one from the top.
fn start_hour(state: &mut Desktop, slot: u32) {
    let shown = This::view(state, slot, state.body(slot)).h;
    let hour = state.apps.calendar.hour as i32;
    let y = (hour - 2) * state.px(HOUR_H);
    let scroll = if state.apps.calendar.view == MONTH { 0 } else { y };
    state.scroll_to(slot, Rect::new(0, scroll, 1, shown));
}

/// Scrolls until the hour that is chosen can be seen, with some room around it.
fn show_hour(state: &mut Desktop, slot: u32) {
    let h = state.px(HOUR_H);
    let hour = state.apps.calendar.hour as i32;
    state.scroll_to(slot, Rect::new(0, (hour - 1) * h, 1, 3 * h));
}

fn main_event(state: &mut Desktop, slot: u32, input: &Input) {
    const D: u32 = b'd' as u32;
    const M: u32 = b'm' as u32;
    const N: u32 = b'n' as u32;
    const T: u32 = b't' as u32;
    const W: u32 = b'w' as u32;
    let me = &mut state.apps.calendar;
    let (view, day) = (me.view, me.day as i64);
    match input.act {
        Act::Press => {
            let [first, _] = days_in_view(me);
            match input.part {
                // The second click of a double one adds an event.
                CELL..=LAST_HOUR if input.code == 1 => new_event(state, slot),
                CELL..=LAST_CELL => {
                    me.day =
                        limit((first + input.part - CELL) as i32, EARLY as i32, LATE as i32) as u32;
                }
                HOURS..=LAST_HOUR => {
                    let number = input.part - HOURS;
                    me.hour = number % 24;
                    go_to(state, (first + number / 24) as i64);
                }
                _ => {}
            }
        }
        Act::Key if state.held & (CTRL | ALT) == 0 => match input.code {
            key::LEFT => go_to(state, day - 1),
            key::RIGHT => go_to(state, day + 1),
            key::UP if view == MONTH => go_to(state, day - 7),
            key::DOWN if view == MONTH => go_to(state, day + 7),
            key::UP | key::DOWN => {
                let by = if input.code == key::UP { -1 } else { 1 };
                me.hour = limit(me.hour as i32 + by, 0, 23) as u32;
                show_hour(state, slot);
            }
            key::PAGE_UP => step(state, -1),
            key::PAGE_DOWN => step(state, 1),
            key::HOME => go_to(state, day - weekday(day as u32) as i64),
            key::END => go_to(state, day + 6 - weekday(day as u32) as i64),
            key::ENTER if view == MONTH => look_at(state, slot, ONE_DAY),
            key::ENTER => new_event(state, slot),
            key::ESCAPE if view != MONTH => look_at(state, slot, MONTH),
            _ => {}
        },
        Act::Char => match input.code | 0x20 {
            T => press(state, slot, TODAY),
            N => new_event(state, slot),
            M => look_at(state, slot, MONTH),
            W => look_at(state, slot, WEEK),
            D => look_at(state, slot, ONE_DAY),
            _ => {}
        },
        _ => {}
    }
}

fn press(state: &mut Desktop, slot: u32, id: u32) {
    let today = state.minutes / DAY;
    let apps = &mut state.apps;
    let me = &mut apps.calendar;
    if me.ask.is_open() {
        let about = me.ask.about;
        let answer = me.ask.answer(id, answers(about));
        if answer != NONE {
            answered(state, slot, about, answer);
        }
        return;
    }
    if me.picking != 0 {
        let outcome = me.picker.press(&apps.files, id);
        return come_out(state, slot, outcome);
    }
    match id {
        1..=VIEWS => look_at(state, slot, id - 1),
        PREVIOUS => step(state, -1),
        NEXT => step(state, 1),
        TODAY if today != 0 => go_to(state, today as i64),
        NEW => new_event(state, slot),
        IMPORT | EXPORT => pick(state, slot, id == EXPORT),
        HEAD..=LAST_HEAD => {
            let [first, _] = days_in_view(me);
            go_to(state, (first + id - HEAD) as i64);
            look_at(state, slot, ONE_DAY);
        }
        MORE..=LAST_MORE => {
            let [first, _] = days_in_view(me);
            go_to(state, (first + id - MORE) as i64);
            look_at(state, slot, ONE_DAY);
        }
        CHIP..=LAST_CHIP => {
            let seen = me.seen[(id - CHIP) as usize];
            if seen.event < me.count {
                me.clicked = seen.day;
                let event = me.events[seen.event as usize];
                edit(state, slot, seen.event, event);
            }
        }
        COLOUR..=LAST_COLOUR if me.editing != 0 => me.draft.colour = id - COLOUR,
        SAVE => save(state, slot),
        CANCEL => leave_form(state, slot),
        REMOVE if me.editing <= me.count => {
            let about = if me.draft_was_repeating() { DELETE_WHICH } else { DELETE };
            me.ask.open(about);
        }
        _ => {}
    }
}

// ---- The form ----

impl State {
    /// True if the event in the form repeats, whatever the form says now.
    fn draft_was_repeating(&self) -> bool {
        let number = self.editing as usize;
        number > 0 && number <= self.count as usize && self.events[number - 1].repeat != NEVER
    }
}

fn new_event(state: &mut Desktop, slot: u32) {
    let me = &state.apps.calendar;
    if me.count as usize == EVENTS {
        return state.notice(b"There is no room for more events. Delete some first.");
    }
    let mut event = Event::new();
    // Today, it starts at the next full hour.
    let next = min(state.minutes as i32 / 60 % 24 + 1, 23) as u32;
    let hour = match me.view {
        MONTH if me.day == state.minutes / DAY => next,
        MONTH => 9,
        _ => me.hour,
    };
    event.start = me.day * DAY + hour * 60;
    event.reminds = 1;
    event.before = 15;
    let number = me.count;
    edit(state, slot, number, event);
}

fn edit(state: &mut Desktop, slot: u32, number: u32, event: Event) {
    let me = &mut state.apps.calendar;
    me.editing = number + 1;
    me.title.set(event.title.bytes());
    me.place.set(event.place.bytes());
    me.draft = event;
    let window = state.window_mut(slot);
    window.scroll = 0;
    window.focus = TITLE;
}

fn leave_form(state: &mut Desktop, slot: u32) {
    state.apps.calendar.editing = 0;
    state.window_mut(slot).focus = 0;
    lay(&mut state.apps.calendar);
    start_hour(state, slot);
}

fn save(state: &mut Desktop, slot: u32) {
    let (now, ms) = (state.apps.system.now, state.ms);
    let me = &mut state.apps.calendar;
    let number = me.editing as usize;
    if number == 0 || number > EVENTS {
        return;
    }
    set_name(&mut me.draft.title, me.title.bytes());
    set_name(&mut me.draft.place, me.place.bytes());
    if me.draft.key == 0 {
        // The time makes it different from all others.
        me.draft.key = ics::make_key(me.draft.title.bytes(), now << 32 | ms as u64);
    }
    me.draft.settle();
    me.events[number - 1] = me.draft;
    me.count = max(me.count as i32, number as i32) as u32;
    me.day = limit((me.draft.start / DAY) as i32, EARLY as i32, LATE as i32) as u32;
    me.anchor = me.day;
    if me.draft.whole_day == 0 {
        me.hour = me.draft.start / 60 % 24;
    }
    leave_form(state, slot);
}

fn set(draft: &mut Event, id: u32, value: i32) {
    let value = max(value, 0) as u32;
    let [d, m, y] = dates::date(draft.start / DAY);
    match id {
        DATE => set_date(draft, value + 1, m, y),
        MONTH_BOX => set_date(draft, d, value % 12 + 1, y),
        YEAR => set_date(draft, d, m, 1970 + min(value as i32, LAST_YEAR as i32 - 1970) as u32),
        WHOLE => {
            // What fits the one does not fit the other, so these start again.
            draft.whole_day = (value != 0) as u32;
            draft.start -= draft.start % DAY;
            draft.reminds = 0;
            draft.before = 0;
            if value != 0 {
                draft.length = DAY;
            } else {
                draft.length = 60;
                draft.start += 9 * 60;
            }
        }
        HOUR => draft.start = draft.start / DAY * DAY + value % 24 * 60 + draft.start % 60,
        MINUTE => draft.start = draft.start / 60 * 60 + value % 60,
        LENGTH => draft.length = LENGTHS[value as usize % LENGTHS.len()],
        LONG => draft.length = limit(value as i32, 1, 31) as u32 * DAY,
        REPEAT => {
            draft.repeat = value % REPEATS;
            draft.every = 1;
            draft.days = 0;
            draft.last = 0;
            if draft.repeat == NEVER {
                draft.until = 0;
            }
            draft.settle();
        }
        EVERY => draft.every = limit(value as i32, 1, 99) as u32,
        ON_DAYS..=LAST_ON_DAY => {
            draft.days ^= 1 << (id - ON_DAYS);
            draft.settle();
        }
        UNTIL => draft.until = end_day(draft.start / DAY, value),
        REMIND if value == 0 => draft.reminds = 0,
        REMIND => {
            let number = value as usize - 1;
            draft.reminds = 1;
            draft.before = if draft.whole_day != 0 {
                BEFORE_DAY[number % BEFORE_DAY.len()]
            } else {
                BEFORE[number % BEFORE.len()]
            };
        }
        _ => {}
    }
}

/// The 31st becomes the last day in a shorter month.
fn set_date(draft: &mut Event, d: u32, m: u32, y: u32) {
    let d = min(d as i32, dates::length(m, y) as i32) as u32;
    let old = draft.start / DAY;
    let day = dates::days(d, m, y);
    draft.start = day * DAY + draft.start % DAY;
    // An event on one day of the week moves with it.
    if draft.days == 1 << weekday(old) {
        draft.days = 1 << weekday(day);
    }
    if draft.until != 0 && draft.until < day {
        draft.until = 0;
    }
    draft.settle();
}

/// How many ends there are to choose from. The first is none.
const ENDS: u32 = 10;

/// The last day on which an event can come, if it starts on `first`.
fn end_day(first: u32, number: u32) -> u32 {
    match number {
        0 => 0,
        1 => first + 7,
        2 => first + 14,
        _ => add_months(first, end_months(number)),
    }
}

const fn end_months(number: u32) -> i32 {
    match number {
        3 => 1,
        4 => 2,
        5 => 3,
        6 => 6,
        7 => 12,
        8 => 24,
        _ => 60,
    }
}

fn option(state: &Desktop, id: u32, number: u32, out: &mut Label) {
    let draft = &state.apps.calendar.draft;
    let first = draft.start / DAY;
    let [d, m, y] = dates::date(first);
    match id {
        DATE => {
            out.number(number as u64 + 1);
            out.push(b' ');
            let day = dates::days(1, m, y) + number;
            out.add(&dates::day_name(day).bytes()[..3]);
        }
        MONTH_BOX => out.add(dates::month_name(number + 1).bytes()),
        YEAR => out.number(1970 + number as u64),
        HOUR if state.habits.half_days != 0 => {
            out.number((number as u64 + 11) % 12 + 1);
            out.add(if number < 12 { b" am" } else { b" pm" });
        }
        HOUR | MINUTE => out.number_right(number as u64, 2, b'0'),
        LENGTH => say_length(LENGTHS[number as usize % LENGTHS.len()], out),
        REPEAT => say_repeat(number, d, m, y, out),
        UNTIL if number == 0 => out.add(b"For ever"),
        UNTIL => {
            match number {
                1 => out.add(b"1 week"),
                2 => out.add(b"2 weeks"),
                _ => {
                    let months = end_months(number) as u32;
                    let years = months / 12;
                    say_count(if years > 0 { years } else { months }, years > 0, out);
                }
            }
            out.add(b", to ");
            say_day(end_day(first, number), out);
        }
        REMIND if number == 0 => out.add(b"None"),
        REMIND if draft.whole_day != 0 => {
            say_reminder(BEFORE_DAY[(number as usize - 1) % BEFORE_DAY.len()], true, out);
        }
        REMIND => say_reminder(BEFORE[(number as usize - 1) % BEFORE.len()], false, out),
        _ => {}
    }
}

fn say_count(count: u32, years: bool, out: &mut Label) {
    out.number(count as u64);
    out.add(if years { b" year" } else { b" month" });
    if count != 1 {
        out.push(b's');
    }
}

/// Such as `18 Dec 2026`.
fn say_day<const N: usize>(day: u32, out: &mut Text<N>) {
    let [d, m, y] = dates::date(day);
    out.number(d as u64);
    out.push(b' ');
    out.add(&dates::month_name(m).bytes()[..3]);
    out.push(b' ');
    out.number(y as u64);
}

/// Such as `1 day 2 hours`.
fn say_length<const N: usize>(minutes: u32, out: &mut Text<N>) {
    let counts = [minutes / DAY, minutes / 60 % 24, minutes % 60];
    let mut first = true;
    let mut i = 0;
    while i < 3 {
        if counts[i] > 0 || i == 2 && first {
            if !first {
                out.push(b' ');
            }
            first = false;
            out.number(counts[i] as u64);
            out.add(match i {
                0 => b" day".as_slice(),
                1 => b" hour",
                _ => b" minute",
            });
            if counts[i] != 1 {
                out.push(b's');
            }
        }
        i += 1;
    }
}

fn say_repeat(repeat: u32, d: u32, m: u32, y: u32, out: &mut Label) {
    match repeat {
        NEVER => out.add(b"Never"),
        DAILY => out.add(b"Daily"),
        WEEKLY => out.add(b"Weekly"),
        MONTHLY => {
            out.add(b"Monthly on day ");
            out.number(d as u64);
        }
        WEEKDAY => {
            out.add(b"Monthly on the ");
            out.add(match (d - 1) / 7 {
                0 => b"first ".as_slice(),
                1 => b"second ",
                2 => b"third ",
                3 => b"fourth ",
                _ => b"last ",
            });
            out.add(dates::day_name(dates::days(d, m, y)).bytes());
        }
        _ => {
            out.add(b"Yearly on ");
            out.number(d as u64);
            out.push(b' ');
            out.add(dates::month_name(m).bytes());
        }
    }
}

fn say_reminder(before: i32, whole_day: bool, out: &mut Label) {
    if whole_day {
        // A day starts at midnight, so this says at what time on which day.
        let days = max(before, 0).unsigned_abs().div_ceil(DAY);
        let at = (days as i32 * DAY as i32 - before) as u32;
        out.add(b"At ");
        dates::time(at, false, out);
        if days == 0 {
            out.add(b" that day");
        } else {
            out.add(b", ");
            say_length(days * DAY, out);
            out.add(b" before");
        }
    } else if before == 0 {
        out.add(b"When it starts");
    } else {
        say_length(before.unsigned_abs(), out);
        out.add(if before > 0 { b" before" } else { b" after it starts" });
    }
}

/// Which of the choices is the one that is set, or the first.
fn choice_of(draft: &Event, id: u32) -> i32 {
    let mut i = 0;
    match id {
        LENGTH => {
            while i + 1 < LENGTHS.len() && LENGTHS[i + 1] <= draft.length {
                i += 1;
            }
        }
        REMIND if draft.reminds == 0 => {}
        REMIND if draft.whole_day != 0 => {
            i = 1;
            while i < BEFORE_DAY.len() && BEFORE_DAY[i] <= draft.before {
                i += 1;
            }
        }
        REMIND => {
            i = 1;
            while i < BEFORE.len() && BEFORE[i] <= draft.before {
                i += 1;
            }
        }
        _ => {
            let mut number = ENDS;
            while number > 1 {
                number -= 1;
                if draft.until == end_day(draft.start / DAY, number) {
                    return number as i32;
                }
            }
        }
    }
    i as i32
}

/// Typing in the form goes to the title or the place.
fn form_event(state: &mut Desktop, slot: u32, input: &Input) {
    let mut to = state.window(slot).focus;
    if matches!(input.act, Act::Press) && matches!(input.part, TITLE | PLACE) {
        to = input.part;
        state.window_mut(slot).focus = to;
    }
    if matches!(input.act, Act::Drag) {
        to = input.part;
    }
    if matches!(input.act, Act::Key) {
        match input.code {
            key::ENTER => return save(state, slot),
            key::ESCAPE => return leave_form(state, slot),
            _ => {}
        }
    }
    if matches!(input.act, Act::Char) && to == 0 {
        to = TITLE;
        state.window_mut(slot).focus = to;
    }
    if !matches!(to, TITLE | PLACE) {
        return;
    }
    let (scale, area) = (state.scale(), field_place(state, slot, to));
    let x = state.body(slot).x + input.x;
    let (held, apps) = (state.held, &mut state.apps);
    let me = &mut apps.calendar;
    let field = if to == TITLE { &mut me.title } else { &mut me.place };
    match input.act {
        Act::Press if input.part == to && input.code == 1 => field.select(0, field.bytes().len()),
        Act::Press if input.part == to => {
            field.press(&state.metrics, scale, area, x, held & SHIFT != 0);
        }
        Act::Drag => field.press(&state.metrics, scale, area, x, true),
        Act::Char => field.typed(input.code),
        Act::Key => field.key(input.code, held, &mut apps.clipboard),
        _ => {}
    }
}

// ---- Questions ----

const fn answers(about: u32) -> u32 {
    if about == DELETE_WHICH { 3 } else { 2 }
}

fn question(me: &State, text: &mut Label) -> (Words, [Words; 3]) {
    let nothing = words!("");
    if me.ask.about == REPLACE {
        text.add(b"What is in it now will be lost.");
        let buttons = [words!("Replace"), words!("Cancel"), nothing];
        return (words!("There is a file with that name. Replace it?"), buttons);
    }
    text.add(name_or(&me.draft.title));
    if me.ask.about == DELETE_WHICH {
        let buttons = [words!("Only this one"), words!("All of them"), words!("Cancel")];
        (words!("Delete this event, or every time it comes?"), buttons)
    } else {
        (words!("Delete this event?"), [words!("Delete"), words!("Cancel"), nothing])
    }
}

fn answered(state: &mut Desktop, slot: u32, about: u32, answer: u32) {
    let me = &mut state.apps.calendar;
    me.ask.close();
    let number = me.editing as usize;
    if answer == answers(about) - 1 {
        return;
    }
    if about == REPLACE {
        return picked(state, slot, true);
    }
    if number == 0 || number > me.count as usize {
        return;
    }
    if about == DELETE_WHICH && answer == 0 {
        let day = me.clicked;
        if !me.events[number - 1].skip(day) {
            return state.notice(b"No more single days can be taken out of this event.");
        }
    } else {
        me.count -= 1;
        let mut i = number - 1;
        while i < me.count as usize {
            me.events[i] = me.events[i + 1];
            i += 1;
        }
    }
    leave_form(state, slot);
}

// ---- Files ----

fn pick(state: &mut Desktop, slot: u32, saving: bool) {
    let apps = &mut state.apps;
    let me = &mut apps.calendar;
    if me.job != IDLE || saving && me.count == 0 {
        return;
    }
    let folder = apps.files.find(ME, apps.home, b"Documents").unwrap_or(apps.home);
    let name: &[u8] = if saving { b"Calendar.ics" } else { b"" };
    me.picker.open(&apps.files, folder, apps.home, saving, name);
    me.picking = 1 + saving as u32;
    let window = state.window_mut(slot);
    window.scroll = 0;
    window.focus = 0;
}

fn stop_picking(state: &mut Desktop, slot: u32) {
    state.apps.calendar.picking = 0;
    state.window_mut(slot).focus = 0;
    start_hour(state, slot);
}

fn pick_event(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, held) = (state.scale(), state.held);
    let body = Rect { x: 0, y: 0, ..state.body(slot) };
    let apps = &mut state.apps;
    let picker = &mut apps.calendar.picker;
    let outcome =
        picker.event(scale, &state.metrics, body, &apps.files, &mut apps.clipboard, held, input);
    let by_key = matches!(input.act, Act::Key) && matches!(outcome, Outcome::Nothing);
    if by_key && picker.has_cursor() {
        let row = picker.cursor(scale);
        state.scroll_to(slot, row);
    }
    come_out(state, slot, outcome);
}

/// Goes on with what came out of the list of files.
fn come_out(state: &mut Desktop, slot: u32, outcome: Outcome) {
    match outcome {
        Outcome::Nothing => {}
        Outcome::Cancelled => stop_picking(state, slot),
        Outcome::Chosen => picked(state, slot, false),
    }
}

/// A file was chosen. `replace` means that replacing it was agreed to.
fn picked(state: &mut Desktop, slot: u32, replace: bool) {
    let apps = &mut state.apps;
    let me = &mut apps.calendar;
    let saving = me.picking == 2;
    let mut path = Text::<PATH_TEXT>::new();
    path.set(me.picker.name());
    let last = &me.picker.name()[name_start(me.picker.name())..];
    // A name that was typed without an ending gets one.
    if saving
        && !last.is_empty()
        && find_byte(last, b'.') == last.len()
        && last.len() + 4 <= NAME_MAX
    {
        path.add(b".ics");
    }
    let place = match apps.files.locate(ME, me.picker.folder(), path.bytes()) {
        Ok(place) => place,
        Err(error) => return me.picker.complain(error.text()),
    };
    if apps.files.is_folder(place.found) {
        return me.picker.enter(&apps.files, place.found);
    }
    if !saving {
        if !place.found.exists() {
            return me.picker.complain(b"There is no file with that name here.");
        }
        stop_picking(state, slot);
        return begin_to_read(state, place.found);
    }
    if place.found.exists() && !replace {
        return me.ask.open(REPLACE);
    }
    let mut file = place.found;
    let result = if file.exists() {
        empty_file(&mut apps.files, file, me.count)
    } else if !apps.files.fits(room_for(me.count), 0) {
        Err(Error::DiskFull)
    } else {
        match apps.files.create(ME, place.folder, place.name(path.bytes()), FILE) {
            Ok(id) => {
                file = id;
                Ok(())
            }
            Err(error) => Err(error),
        }
    };
    if let Err(error) = result {
        return me.picker.complain(error.text());
    }
    me.file = file;
    me.job = WRITING;
    me.at = 0;
    stop_picking(state, slot);
}

/// More than that many events need in a file.
fn room_for(events: u32) -> usize {
    ROOM * (events as usize + 1)
}

fn empty_file(files: &mut Files, file: Id, events: u32) -> Result<(), Error> {
    let old = files.info(file)?.size as usize;
    if !files.fits(room_for(events), old) {
        return Err(Error::DiskFull);
    }
    files.cut_to(ME, file, 0)
}

/// Writes the next few events.
fn write_on(state: &mut Desktop) {
    let now = state.apps.system.now;
    let apps = &mut state.apps;
    let me = &mut apps.calendar;
    let mut result = Ok(());
    let mut out = Text::<ROOM>::new();
    if me.at == 0 {
        ics::write_head(&mut out);
        result = append(&mut apps.files, me.file, out.bytes());
    }
    let mut left = AT_ONCE;
    while left > 0 && me.at < me.count && result.is_ok() {
        out.clear();
        ics::write_event(&me.events[me.at as usize], now, &mut out);
        result = append(&mut apps.files, me.file, out.bytes());
        me.at += 1;
        left -= 1;
    }
    let done = me.at >= me.count;
    if done && result.is_ok() {
        out.clear();
        ics::write_end(&mut out);
        result = append(&mut apps.files, me.file, out.bytes());
    }
    if let Err(error) = result {
        me.job = IDLE;
        state.changed = 1;
        return state.notice(error.text());
    }
    if done {
        me.job = IDLE;
        let mut text = Text::<120>::new();
        text.add(b"Wrote ");
        add_events(me.at, &mut text);
        text.add(b" to the file. Shutting down erases all files.");
        state.notice(text.bytes());
        state.changed = 1;
    }
}

fn append(files: &mut Files, file: Id, bytes: &[u8]) -> Result<(), Error> {
    let size = files.info(file)?.size as usize;
    files.write(ME, file, size, bytes)
}

fn add_events<const N: usize>(count: u32, out: &mut Text<N>) {
    out.number(count as u64);
    out.add(if count == 1 { b" event" } else { b" events" });
}

fn begin_to_read(state: &mut Desktop, file: Id) {
    let apps = &mut state.apps;
    let me = &mut apps.calendar;
    if me.job != IDLE {
        return state.notice(b"Calendar is still busy with another file.");
    }
    match apps.files.info(file) {
        Err(error) => return state.notice(error.text()),
        Ok(info) if info.size > LARGEST => {
            return state.notice(b"This file is too large for a calendar.");
        }
        _ => {}
    }
    me.job = READING;
    me.file = file;
    me.at = 0;
    me.added = 0;
    me.again = 0;
    me.no_room = 0;
    me.early_count = 0;
    me.reader.start();
}

/// Reads the next piece of the file.
fn read_on(state: &mut Desktop) {
    let system = &state.apps.system;
    let here = Here { now: system.now, zone: system.zone, choice: state.habits.zone };
    let apps = &mut state.apps;
    let me = &mut apps.calendar;
    let mut piece = [0u8; PIECE];
    let len = match apps.files.read(ME, me.file, me.at as usize, &mut piece) {
        Ok(len) => len,
        Err(error) => {
            me.job = IDLE;
            lay(me);
            state.changed = 1;
            return state.notice(error.text());
        }
    };
    let mut found = Found::NONE;
    let mut i = 0;
    while i < len {
        if me.reader.push(piece[i], here, &mut found) {
            me.take(&found);
        }
        i += 1;
    }
    me.at += len as u32;
    // The file may grow while it is read, but not without end.
    if len > 0 && me.at < LARGEST {
        return;
    }
    if me.reader.finish(here, &mut found) {
        me.take(&found);
    }
    me.job = IDLE;
    state.changed = 1;
    if state.apps.calendar.reader.known == 0 {
        return state.notice(b"This is not a calendar file.");
    }
    lay(&mut state.apps.calendar);
    report(state, b"");
}

impl State {
    /// Adds an event from a file, unless it is there already.
    fn take(&mut self, found: &Found) {
        let mut event = found.event;
        if found.instead != 0 {
            // It takes the place of one day of another event, which has the same key.
            self.leave_out(event.key, found.instead - 1);
            event.key ^= ics::make_key(&[], found.instead as u64);
        } else {
            let mut i = 0;
            while i < self.early_count as usize {
                if self.early_keys[i] == event.key && !event.skip(self.early_days[i]) {
                    self.reader.partly += 1;
                }
                i += 1;
            }
        }
        if found.gone != 0 {
            return;
        }
        let mut i = 0;
        while i < self.count as usize {
            if self.events[i].key == event.key {
                self.again += 1;
                return;
            }
            i += 1;
        }
        if self.count as usize == EVENTS {
            self.no_room += 1;
            return;
        }
        self.events[self.count as usize] = event;
        self.count += 1;
        self.added += 1;
    }

    /// The event with this key does not happen on this day. It may still be further on in the
    /// file, because nothing says which of them comes first.
    fn leave_out(&mut self, key: u64, day: u32) {
        let mut i = 0;
        while i < self.count as usize {
            if self.events[i].key == key {
                if !self.events[i].skip(day) {
                    self.reader.partly += 1;
                }
                return;
            }
            i += 1;
        }
        let at = self.early_count as usize;
        if at == AHEAD {
            self.reader.partly += 1;
            return;
        }
        self.early_keys[at] = key;
        self.early_days[at] = day;
        self.early_count += 1;
    }
}

/// Says what came of reading a file, and what did not.
fn report(state: &mut Desktop, first: &[u8]) {
    let me = &state.apps.calendar;
    let mut title = Label::new();
    title.add(b"Added ");
    add_events(me.added, &mut title);
    let mut text = Text::<120>::new();
    text.add(first);
    let counts = [me.again, me.no_room, me.reader.lost, me.reader.partly, me.reader.strange];
    let mut i = 0;
    let mut any = false;
    while i < counts.len() {
        if counts[i] > 0 {
            if any {
                text.add(b", ");
            }
            any = true;
            text.number(counts[i] as u64);
            text.add(match i {
                0 => b" were here already".as_slice(),
                1 => b" found no room",
                2 => b" left out",
                3 => b" only in part",
                _ => b" in an unknown time zone",
            });
        }
        i += 1;
    }
    text.add(if any { b"." } else { b"Everything in the file is there." });
    if me.reader.unsure > 0 {
        text.add(b" Times may be an hour off: choose your city in Settings.");
    }
    state.notify(App::Calendar, title.bytes(), text.bytes());
}

// ---- Where things are ----

const PAD: i32 = 12;
/// The two rows at the top.
const TOP: i32 = 88;
/// The names of the days under them.
const NAMES: i32 = 26;
const GUTTER: i32 = 60;
const HOUR_H: i32 = 44;
/// An event in a month, or above the hours.
const CHIP_H: i32 = 20;
/// The line with the number of a day.
const NUMBER: i32 = 24;
/// The most dots for events next to it, if there is no room for lines.
const DOTS: i32 = 3;

/// How many lines for events there are in a day of the month.
fn lines_in(scale: Scale, cell: Rect) -> i32 {
    max(cell.h - scale.px(NUMBER + 2), 0) / scale.px(CHIP_H + 2)
}

fn row(scale: Scale, body: Rect, number: i32) -> Rect {
    let y = body.y + scale.px(if number == 0 { 10 } else { 50 });
    Rect::new(body.x + scale.px(PAD), y, body.w - 2 * scale.px(PAD), scale.px(32))
}

/// A control in a row, `from` its right end at 100%.
fn at_right(scale: Scale, row: Rect, from: i32, w: i32) -> Rect {
    Rect { x: row.right() - scale.px(from + w), w: scale.px(w), ..row }
}

fn at_left(scale: Scale, row: Rect, from: i32, w: i32) -> Rect {
    Rect { x: row.x + scale.px(from), w: scale.px(w), ..row }
}

/// How many lines there are for whole days above the hours.
fn strip_lines(me: &State) -> i32 {
    let [_, count] = days_in_view(me);
    let mut most = 0;
    let mut d = 0;
    while d < count as usize {
        most = max(most, above_count(me, d));
        d += 1;
    }
    min(most, if me.view == WEEK { 3 } else { 5 })
}

/// How many events belong above the hours of the `d`th day in view: the ones that fill it, and
/// the ones that have no room in its list and are only counted.
fn above_count(me: &State, d: usize) -> i32 {
    let at_hours = me.shown[d] as i32 - whole_count(me, d);
    me.totals[d] as i32 - at_hours
}

/// How many events fill the `d`th day in view. They come first in its list.
fn whole_count(me: &State, d: usize) -> i32 {
    let [_, count] = days_in_view(me);
    let from = d * (SEEN / count as usize);
    let mut whole = 0;
    while whole < me.shown[d] as usize && me.seen[from + whole].whole != 0 {
        whole += 1;
    }
    whole as i32
}

/// The days of the month, or the hours.
fn grid(scale: Scale, body: Rect, me: &State) -> Rect {
    let above = match me.view {
        MONTH => TOP + NAMES,
        view => {
            let lines = strip_lines(me);
            let names = if view == WEEK { NAMES + 4 } else { 4 };
            TOP + names + if lines > 0 { lines * (CHIP_H + 2) + 6 } else { 0 }
        }
    };
    let above = scale.px(above);
    Rect { y: body.y + above, h: max(body.h - above, 0), ..body }
}

/// The column of the `d`th day in view, as high as `area`.
fn column(scale: Scale, area: Rect, me: &State, d: u32) -> Rect {
    let (left, count) = match me.view {
        MONTH => (0, 7),
        WEEK => (scale.px(GUTTER), 7),
        _ => (scale.px(GUTTER), 1),
    };
    // The scroll bar has the right edge of the hours.
    let right = if me.view == MONTH { 0 } else { scale.px(14) };
    let w = max(area.w - left - right, 0);
    let x = |d: i32| area.x + left + w * d / count;
    let d = (d % 7) as i32;
    Rect { x: x(d), w: x(d + 1) - x(d), ..area }
}

fn cell(scale: Scale, body: Rect, me: &State, d: u32) -> Rect {
    let area = grid(scale, body, me);
    let y = |line: i32| area.y + area.h * line / 6;
    let line = (d / 7) as i32;
    Rect { y: y(line), h: y(line + 1) - y(line), ..column(scale, area, me, d) }
}

/// The place on the page for some minutes of a day in view.
fn time_place(scale: Scale, hours: Rect, me: &State, d: u32, from: u32, to: u32) -> Rect {
    let h = scale.px(HOUR_H);
    let (top, bottom) = (from as i32 * h / 60, to as i32 * h / 60);
    Rect { y: hours.y + top, h: bottom - top, ..column(scale, hours, me, d) }
}

// What [`chips`] tells about.
const IN_LINES: u32 = 0;
const AT_HOURS: u32 = 1;
/// So many more than there is room for.
const AND_MORE: u32 = 2;

/// Tells `each` about every event in view: what it is of the three above, its position or the
/// day in view, and its place. The last number is how many more there are.
fn chips(state: &Desktop, slot: u32, body: Rect, each: &mut impl FnMut(u32, u32, Rect, u32)) {
    let (scale, me) = (state.scale(), &state.apps.calendar);
    let [_, count] = days_in_view(me);
    let share = SEEN as u32 / count;
    let grid = grid(scale, body, me);
    let hours = Rect { y: grid.y - state.window(slot).scroll, ..grid };
    let line = scale.px(CHIP_H + 2);
    let lines = strip_lines(me);
    let mut d = 0;
    while d < count {
        let start = d * share;
        let shown = me.shown[d as usize];
        let total = me.totals[d as usize];
        // Those in lines under each other.
        let (area, fit, listed, all) = if me.view == MONTH {
            let cell = cell(scale, body, me, d);
            let top = scale.px(NUMBER);
            let area = Rect { y: cell.y + top, h: cell.h - top - scale.px(2), ..cell };
            (area, lines_in(scale, cell) as u32, shown, total)
        } else {
            let h = lines * line;
            let area = Rect { y: grid.y - h - scale.px(3), h, ..column(scale, grid, me, d) };
            let whole = whole_count(me, d as usize) as u32;
            (area, lines as u32, whole, above_count(me, d as usize) as u32)
        };
        let area = Rect { x: area.x + scale.px(3), w: area.w - scale.px(6), ..area };
        let place = |i: u32| Rect { y: area.y + i as i32 * line, h: scale.px(CHIP_H), ..area };
        let direct = if all <= fit { all } else { max(fit as i32 - 1, 0) as u32 };
        let direct = min(direct as i32, listed as i32) as u32;
        let mut i = 0;
        while i < direct {
            each(IN_LINES, start + i, place(i), 0);
            i += 1;
        }
        if all > direct && fit > 0 {
            each(AND_MORE, d, place(direct), all - direct);
        }
        // Those that stand at their hours.
        let mut i = if me.view == MONTH { shown } else { listed };
        while i < shown {
            let seen = &me.seen[(start + i) as usize];
            let place = time_place(scale, hours, me, d, seen.from, seen.to);
            let room = place.w - scale.px(6);
            let w = room / max(seen.lanes as i32, 1);
            let x = place.x + scale.px(2) + seen.lane as i32 * w;
            let h = max(place.h, scale.px(18));
            each(AT_HOURS, start + i, Rect { x, w: w - scale.px(2), h, ..place }, 0);
            i += 1;
        }
        d += 1;
    }
}

// ---- What there is to use ----

const fn view_name(view: u32) -> Words {
    match view {
        MONTH => words!("Month"),
        WEEK => words!("Week"),
        _ => words!("Day"),
    }
}

/// What is in view, such as `December 2026`.
fn heading(me: &State, out: &mut Label) {
    let [first, _] = days_in_view(me);
    match me.view {
        MONTH => {
            let [_, m, y] = dates::date(me.anchor);
            out.add(dates::month_name(m).bytes());
            out.push(b' ');
            out.number(y as u64);
        }
        WEEK => {
            let ([d, m, _], [_, m2, _]) = (dates::date(first), dates::date(first + 6));
            out.number(d as u64);
            if m != m2 {
                out.push(b' ');
                out.add(&dates::month_name(m).bytes()[..3]);
            }
            out.add(b" \xe2\x80\x93 ");
            say_day(first + 6, out);
        }
        _ => {
            out.add(&dates::day_name(me.day).bytes()[..3]);
            out.push(b' ');
            say_day(me.day, out);
        }
    }
}

fn heading_place(scale: Scale, body: Rect) -> Rect {
    let row = row(scale, body, 0);
    let x = row.x + scale.px(76);
    Rect { x, w: row.right() - scale.px(204) - x, ..row }
}

fn controls(state: &Desktop, body: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.calendar);
    let first = row(scale, body, 0);
    let previous = Part::new(Widget::Button, PREVIOUS, at_left(scale, first, 0, 32));
    let next = Part::new(Widget::Button, NEXT, at_left(scale, first, 34, 32));
    let (before, after) = match me.view {
        MONTH => (words!("Previous month"), words!("Next month")),
        WEEK => (words!("Previous week"), words!("Next week")),
        _ => (words!("Previous day"), words!("Next day")),
    };
    ui.add(previous.icon(Icon::Left), before);
    ui.add(next.icon(Icon::Right), after);
    let today = Part::new(Widget::Button, TODAY, at_right(scale, first, 112, 80));
    ui.add(today.when(state.minutes == 0, OFF), words!("Today"));
    let new = Part::new(Widget::Button, NEW, at_right(scale, first, 0, 104)).with(MAIN);
    ui.add(new, words!("New event"));

    let second = row(scale, body, 1);
    let tabs = at_left(scale, second, 0, 76);
    toolbar::tabs(scale, tabs, 76, me.view, VIEWS, view_name, ui);
    let busy = me.job != IDLE;
    let import = Part::new(Widget::Button, IMPORT, at_right(scale, second, 112, 80));
    ui.add(import.when(busy, OFF), words!("Import"));
    let export = Part::new(Widget::Button, EXPORT, at_right(scale, second, 0, 104));
    ui.add(export.when(busy || me.count == 0, OFF), words!("Export"));
}

/// The name of a day in view over its column, or nothing for a single day.
fn head_place(scale: Scale, body: Rect, me: &State, d: u32) -> Rect {
    let names = if me.view == ONE_DAY { 0 } else { NAMES };
    let area = Rect { y: body.y + scale.px(TOP), h: scale.px(names), ..body };
    column(scale, area, me, d)
}

fn main_parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.calendar);
    controls(state, body, ui);
    let [first, count] = days_in_view(me);
    let mut text = Label::new();
    if ui.reads() {
        heading(me, &mut text);
    }
    let note = Part::new(Widget::Note, TEXT, heading_place(scale, body)).with(OWN);
    ui.add(note, text.bytes());
    let mut d = 0;
    while me.view == WEEK && d < 7 {
        text.clear();
        if ui.reads() {
            dates::long((first + d) * DAY, &mut text);
        }
        let place = head_place(scale, body, me, d);
        ui.add(Part::new(Widget::Button, HEAD + d, place).with(OWN | PASS), text.bytes());
        d += 1;
    }
    let grid = grid(scale, body, me);
    // Above the hours first, because those do not move.
    chip_parts(state, slot, body, true, ui);
    let name = if me.view == MONTH { words!("Days") } else { words!("Hours") };
    if !ui.open(Part::new(Widget::List, GRID, grid), name) {
        return;
    }
    let moves = me.view != MONTH;
    let old = ui.narrow(grid, moves);
    if moves {
        chip_parts(state, slot, body, false, ui);
        hour_parts(state, slot, grid, first, count, ui);
    } else {
        day_parts(state, body, first, ui);
    }
    ui.widen(old, moves);
    ui.close();
}

/// The events in lines, or those at their hours.
fn chip_parts(state: &Desktop, slot: u32, body: Rect, in_lines: bool, ui: &mut Ui) {
    let me = &state.apps.calendar;
    let month = me.view == MONTH;
    chips(state, slot, body, &mut |what: u32, number: u32, area: Rect, left: u32| {
        if (what == AT_HOURS) == in_lines {
            return;
        }
        let mut text = Text::<160>::new();
        // In a month, the keyboard goes to the day first.
        if what == AND_MORE {
            say_more(me, number, left, &mut text);
            let part = Part::new(Widget::Link, MORE + number, area).with(OWN);
            return ui.add(part.when(month, PASS), text.bytes());
        }
        let seen = &me.seen[number as usize];
        let event = &me.events[seen.event as usize];
        if ui.reads() {
            say_when(state, event, seen.day, &mut text);
        }
        let part = Part::new(Widget::Button, CHIP + number, area).with(OWN);
        ui.add_with(part.when(month, PASS), name_or(&event.title), text.bytes());
    });
}

/// How many events of the `d`th day in view are not shown: `3 more`, or `3 events` if that is
/// all of them.
fn say_more<const N: usize>(me: &State, d: u32, left: u32, out: &mut Text<N>) {
    if left == me.totals[d as usize] {
        add_events(left, out);
    } else {
        out.number(left as u64);
        out.add(b" more");
    }
}

/// Such as `Fri 18 Dec, 14:00 to 15:00, Main Street`.
fn say_when(state: &Desktop, event: &Event, day: u32, out: &mut Text<160>) {
    let half_days = state.habits.half_days != 0;
    let start = day * DAY + event.start % DAY;
    dates::short(start, 0, out);
    if event.whole_day != 0 {
        if event.length > DAY {
            out.add(b", ");
            say_length(event.length, out);
        }
    } else {
        out.add(b", ");
        dates::time(start, half_days, out);
        if event.length > 0 {
            out.add(b" to ");
            let end = start + event.length;
            if end / DAY != start / DAY {
                dates::short(end, 0, out);
                out.push(b' ');
            }
            dates::time(end, half_days, out);
        }
    }
    if !event.place.is_empty() {
        out.add(b", ");
        out.add(event.place.bytes());
    }
}

fn day_parts(state: &Desktop, body: Rect, first: u32, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.calendar);
    let mut d = 0;
    while d < DAYS as u32 && !ui.is_done() {
        let (mut name, mut about) = (Label::new(), Label::new());
        if ui.reads() {
            dates::long((first + d) * DAY, &mut name);
            if me.totals[d as usize] > 0 {
                add_events(me.totals[d as usize], &mut about);
            }
            if first + d == state.minutes / DAY {
                about.add(if about.is_empty() { b"today" } else { b", today" });
            }
        }
        let part = Part::new(Widget::Row, CELL + d, cell(scale, body, me, d)).with(OWN);
        ui.add_with(part.when(first + d == me.day, CHOSEN), name.bytes(), about.bytes());
        d += 1;
    }
}

/// Only the hours that can be seen.
fn hour_parts(state: &Desktop, slot: u32, grid: Rect, first: u32, count: u32, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.calendar);
    let h = scale.px(HOUR_H);
    let scroll = state.window(slot).scroll;
    let hours = Rect { y: grid.y - scroll, ..grid };
    let mut d = 0;
    while d < count {
        let mut hour = (scroll / h) as u32;
        while hour < 24 && !ui.is_done() {
            let place = time_place(scale, hours, me, d, hour * 60, hour * 60 + 60);
            if place.y >= grid.bottom() {
                break;
            }
            let mut name = Label::new();
            if ui.reads() {
                let at = (first + d) * DAY + hour * 60;
                dates::short(at, 0, &mut name);
                name.push(b' ');
                dates::time(at, state.habits.half_days != 0, &mut name);
            }
            let part = Part::new(Widget::Row, HOURS + d * 24 + hour, place).with(OWN);
            let here = first + d == me.day && hour == me.hour;
            ui.add(part.when(here, CHOSEN), name.bytes());
            hour += 1;
        }
        d += 1;
    }
}

// ---- The form: where things are and what there is ----

// Its rows, from top to bottom.
const TITLE_ROW: u32 = 0;
const PLACE_ROW: u32 = 1;
const DATE_ROW: u32 = 2;
const TIME_ROW: u32 = 3;
const LENGTH_ROW: u32 = 4;
const REPEAT_ROW: u32 = 5;
const EVERY_ROW: u32 = 6;
const DAYS_ROW: u32 = 7;
const UNTIL_ROW: u32 = 8;
const REMIND_ROW: u32 = 9;
const COLOUR_ROW: u32 = 10;
/// Two things that are good to know.
const NOTE_ROW: u32 = 11;
const KEPT_ROW: u32 = 12;
const ROWS: u32 = 13;

const LINE: i32 = 42;
const FOOT: i32 = 56;
const LABEL: i32 = 84;

fn has_row(draft: &Event, row: u32) -> bool {
    match row {
        DAYS_ROW => draft.repeat == WEEKLY,
        EVERY_ROW | UNTIL_ROW => draft.repeat != NEVER,
        _ => true,
    }
}

/// How many rows come before this one.
fn row_of(draft: &Event, row: u32) -> i32 {
    let (mut count, mut i) = (0, 0);
    while i < row {
        count += has_row(draft, i) as i32;
        i += 1;
    }
    count
}

const fn row_name(row: u32) -> Words {
    match row {
        TITLE_ROW => words!("Title"),
        PLACE_ROW => words!("Place"),
        DATE_ROW => words!("Date"),
        TIME_ROW => words!("Time"),
        LENGTH_ROW => words!("Length"),
        REPEAT_ROW => words!("Repeats"),
        EVERY_ROW => words!("Every"),
        UNTIL_ROW => words!("Until"),
        REMIND_ROW => words!("Reminder"),
        COLOUR_ROW => words!("Colour"),
        _ => words!(""),
    }
}

/// The part of the window for the form, above its buttons.
fn form_area(scale: Scale, body: Rect) -> Rect {
    Rect { h: max(body.h - scale.px(FOOT), 0), ..body }
}

fn form_row(state: &Desktop, slot: u32, body: Rect, row: u32) -> Rect {
    let scale = state.scale();
    let y = 12 + row_of(&state.apps.calendar.draft, row) * LINE;
    let pad = scale.px(24);
    let w = min(body.w - 2 * pad, scale.px(620));
    Rect::new(body.x + pad, body.y + scale.px(y) - state.window(slot).scroll, w, scale.px(32))
}

/// The same without the name of the row.
fn controls_of(state: &Desktop, slot: u32, body: Rect, row: u32) -> Rect {
    let by = state.px(LABEL);
    let row = form_row(state, slot, body, row);
    Rect { x: row.x + by, w: row.w - by, ..row }
}

fn field_place(state: &Desktop, slot: u32, id: u32) -> Rect {
    let row = if id == TITLE { TITLE_ROW } else { PLACE_ROW };
    controls_of(state, slot, state.body(slot), row)
}

/// What a note in the form says.
fn note_text(state: &Desktop, row: u32) -> Words {
    if row == KEPT_ROW {
        words!("Shutting down the PC erases all events, like all files.")
    } else if state.minutes == 0 {
        words!("The time is not known, so no reminder can come.")
    } else if !state.apps.jobs.is_on(jobs::REMINDERS) {
        words!("No reminder comes, because the service reminders is stopped.")
    } else if state.habits.quiet != 0 {
        words!("Do not disturb is on, so reminders only go to the list behind the clock.")
    } else {
        words!("A reminder is a notification, also without this window. There is no sound yet.")
    }
}

fn form_parts(state: &Desktop, slot: u32, body: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.calendar);
    let area = form_area(scale, body);
    let old = ui.narrow(area, true);
    let mut row = 0;
    while row < ROWS {
        if has_row(&me.draft, row) {
            let place = controls_of(state, slot, body, row);
            row_parts(state, row, place, ui);
            let place = form_row(state, slot, body, row);
            let (place, name) = if row >= NOTE_ROW {
                (place, note_text(state, row))
            } else {
                (Rect { w: scale.px(LABEL), ..place }, row_name(row))
            };
            // The fields have the same names as their rows.
            if row != TITLE_ROW && row != PLACE_ROW && !name.bytes().is_empty() {
                ui.add(Part::new(Widget::Note, TEXT + row, place).with(OWN), name);
            }
        }
        row += 1;
    }
    ui.widen(old, true);

    let foot = Rect { y: area.bottom() + scale.px(12), h: scale.px(32), ..body };
    let foot = Rect { x: foot.x + scale.px(24), w: foot.w - scale.px(48), ..foot };
    let w = scale.px(96);
    ui.add(
        Part::new(Widget::Button, SAVE, Rect { x: foot.right() - 2 * w - scale.px(8), w, ..foot })
            .with(MAIN),
        words!("Save"),
    );
    let cancel = Rect { x: foot.right() - w, w, ..foot };
    ui.add(Part::new(Widget::Button, CANCEL, cancel), words!("Cancel"));
    if me.editing <= me.count {
        ui.add(Part::new(Widget::Button, REMOVE, Rect { w, ..foot }), words!("Delete"));
    }
}

/// A drop-down with what it says now.
fn choice(state: &Desktop, id: u32, place: Rect, name: Words, now: i32, ui: &mut Ui) {
    let last = This::options(state, 0, id) as i32 - 1;
    let draft = &state.apps.calendar.draft;
    let mut text = Label::new();
    if ui.reads() {
        match id {
            // These can have come from a file, and then they may not be in the list.
            LENGTH => say_length(draft.length, &mut text),
            REMIND if draft.reminds != 0 => {
                say_reminder(draft.before, draft.whole_day != 0, &mut text);
            }
            UNTIL if draft.until != 0 => say_day(draft.until, &mut text),
            _ => option(state, id, now as u32, &mut text),
        }
    }
    let part = Part::new(Widget::Choice, id, place).value(now, 0, last, 1);
    ui.add_with(part, name.bytes(), text.bytes());
}

fn row_parts(state: &Desktop, row: u32, place: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.calendar);
    let draft = &me.draft;
    let [d, m, y] = dates::date(draft.start / DAY);
    let at = |x: i32, w: i32| at_left(scale, place, x, w);
    match row {
        TITLE_ROW => {
            let part = Part::new(Widget::Field, TITLE, place).with(OWN);
            ui.add_with(part, b"Title", me.title.bytes());
        }
        PLACE_ROW => {
            let part = Part::new(Widget::Field, PLACE, place).with(OWN);
            ui.add_with(part, b"Place", me.place.bytes());
        }
        DATE_ROW => {
            choice(state, DATE, at(0, 92), words!("Day"), d as i32 - 1, ui);
            choice(state, MONTH_BOX, at(100, 130), words!("Month"), m as i32 - 1, ui);
            choice(state, YEAR, at(238, 88), words!("Year"), y as i32 - 1970, ui);
        }
        TIME_ROW => {
            let mut x = 0;
            if draft.whole_day == 0 {
                let (hour, minute) = (draft.start / 60 % 24, draft.start % 60);
                choice(state, HOUR, at(0, 92), words!("Hour"), hour as i32, ui);
                choice(state, MINUTE, at(100, 76), words!("Minute"), minute as i32, ui);
                x = 192;
            }
            let part = Part::new(Widget::CheckBox, WHOLE, at(x, 110));
            ui.add(part.when(draft.whole_day != 0, ON), words!("Whole day"));
        }
        LENGTH_ROW if draft.whole_day != 0 => {
            let days = (draft.length / DAY) as i32;
            let mut text = Label::new();
            say_length(draft.length, &mut text);
            let part = Part::new(Widget::Number, LONG, at(0, 176)).value(days, 1, 31, 1);
            ui.add_with(part, b"Length", text.bytes());
        }
        LENGTH_ROW => {
            let now = choice_of(draft, LENGTH);
            choice(state, LENGTH, at(0, 176), words!("Length"), now, ui);
        }
        REPEAT_ROW => {
            choice(state, REPEAT, at(0, 250), words!("Repeats"), draft.repeat as i32, ui);
        }
        EVERY_ROW => {
            let mut text = Label::new();
            if draft.every > 1 {
                text.number(draft.every as u64);
                text.push(b' ');
            }
            text.add(match draft.repeat {
                DAILY => b"day".as_slice(),
                WEEKLY => b"week",
                YEARLY => b"year",
                _ => b"month",
            });
            if draft.every > 1 {
                text.push(b's');
            }
            let part = Part::new(Widget::Number, EVERY, at(0, 176));
            let part = part.value(draft.every as i32, 1, 99, 1);
            ui.add_with(part, b"Every", text.bytes());
        }
        DAYS_ROW => {
            // They need the whole row.
            let by = scale.px(LABEL);
            let w = min((place.w + by) / 7, scale.px(76));
            let mut i = 0;
            while i < 7 {
                let area = Rect { x: place.x - by + i as i32 * w, w: w - scale.px(2), ..place };
                // The day on which it starts always counts.
                let start = i == weekday(draft.start / DAY);
                let part = Part::new(Widget::CheckBox, ON_DAYS + i, area);
                let part = part.when(draft.days & 1 << i != 0, ON).when(start, OFF);
                // Day 4 was a Monday.
                ui.add(part, &dates::day_name(4 + i).bytes()[..3]);
                i += 1;
            }
        }
        UNTIL_ROW => {
            let now = choice_of(draft, UNTIL);
            choice(state, UNTIL, at(0, 250), words!("Until"), now, ui);
        }
        REMIND_ROW => {
            let now = choice_of(draft, REMIND);
            choice(state, REMIND, at(0, 250), words!("Reminder"), now, ui);
        }
        COLOUR_ROW => {
            let mut i = 0;
            while i < COLOURS {
                let part = Part::new(Widget::Option, COLOUR + i, swatch(scale, place, i));
                let here = draft.colour == i;
                let part = part.with(OWN).when(here, CHOSEN).when(!here, PASS);
                ui.add(part, ACCENTS[i as usize].name);
                i += 1;
            }
        }
        _ => {}
    }
}

fn swatch(scale: Scale, place: Rect, colour: u32) -> Rect {
    let side = scale.px(22);
    let x = place.x + colour as i32 * scale.px(30);
    Rect::new(x, place.y + (place.h - side) / 2, side, side)
}

// ---- Drawing ----

fn draw(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.calendar;
    let pressed = state.pressed_in(slot);
    let (active, asking) = (state.active == slot, me.ask.is_open());
    let mouse = p.mouse;
    if asking {
        p.mouse = AWAY;
    }
    if me.picking != 0 {
        let scroll = state.window(slot).scroll;
        let mark = active && !asking && state.caret_on();
        me.picker.draw(p, &state.metrics, &state.apps.files, body, scroll, mark, pressed);
    } else if me.editing != 0 {
        draw_form(state, slot, body, p);
    } else {
        draw_main(state, slot, body, p);
    }
    if asking {
        p.mouse = mouse;
        let mut text = Label::new();
        let (title, buttons) = question(me, &mut text);
        let buttons = &buttons[..answers(me.ask.about) as usize];
        me.ask.draw(p, body, title.bytes(), text.bytes(), buttons, pressed);
    }
}

fn draw_main(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.calendar;
    let scale = p.scale;
    let mut text = Label::new();
    heading(me, &mut text);
    let place = heading_place(scale, body);
    p.text(Face::Subtitle, place, Align::Left, text.bytes(), p.colour(Role::Text));
    if me.view == MONTH {
        draw_month(state, body, p);
    } else {
        draw_hours(state, slot, body, p);
    }
    let line = Rect { y: body.y + scale.px(TOP), h: 1, ..body };
    p.fill(line, 0, p.colour(Role::Outline));

    let grid = grid(scale, body, me);
    let outer = p.narrow(body);
    // First what moves with the hours, and then what stands still.
    let mut round = 0;
    while round < 2 {
        let old = p.narrow(if round == 0 { grid } else { body });
        chips(state, slot, body, &mut |what: u32, number: u32, area: Rect, left: u32| {
            if (what == AT_HOURS) == (round == 1) {
                return;
            }
            if what != AND_MORE {
                return draw_chip(state, number, area, p);
            }
            let mut text = Label::new();
            say_more(&state.apps.calendar, number, left, &mut text);
            p.hover(area, p.px(4), false);
            let area = area.inset(p.px(2));
            p.text(Face::Caption, area, Align::Middle, text.bytes(), p.look.accent());
        });
        if round == 0 && me.view != MONTH {
            draw_now(state, slot, body, p);
        }
        p.widen(old);
        round += 1;
    }
    p.widen(outer);
    controls(state, body, &mut Ui::paint(p, state.pressed_in(slot)));
}

/// A line across today that says what time it is.
fn draw_now(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.calendar;
    let [first, count] = days_in_view(me);
    let today = state.minutes / DAY;
    if today < first || today >= first + count {
        return;
    }
    let grid = grid(p.scale, body, me);
    let hours = Rect { y: grid.y - state.window(slot).scroll, ..grid };
    let now = state.minutes % DAY;
    let place = time_place(p.scale, hours, me, today - first, now, now);
    p.fill(Rect { h: p.px(2), ..place }, 0, p.look.accent());
    let dot = p.px(8);
    let mark = Rect::new(place.x - dot / 2, place.y + p.px(1) - dot / 2, dot, dot);
    p.fill(mark, dot / 2, p.look.accent());
}

fn draw_chip(state: &Desktop, number: u32, area: Rect, p: &mut Painter) {
    let me = &state.apps.calendar;
    let seen = &me.seen[number as usize];
    let event = &me.events[seen.event as usize];
    let colour = p.look.accent_number(event.colour);
    let round = p.px(4);
    // So that the hours do not show through.
    p.fill(area, round, p.colour(Role::Page));
    p.fill(area, round, fade(colour, 24));
    p.fill(Rect { w: p.px(3), ..area }, p.px(1), colour);
    p.hover(area, round, false);
    let inside = Rect { x: area.x + p.px(7), w: area.w - p.px(10), ..area };
    let half_days = state.habits.half_days != 0;
    let mut time = Text::<160>::new();
    let timed = event.whole_day == 0 && (seen.from > 0 || event.start.is_multiple_of(DAY));
    if timed {
        dates::time(seen.from, half_days, &mut time);
    }
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let name = name_or(&event.title);
    let line = p.px(17);
    if me.view != MONTH && seen.whole == 0 && area.h >= 2 * line + p.px(4) {
        let first = Rect { y: inside.y + p.px(2), h: line, ..inside };
        p.text(Face::Caption, first, Align::Left, name, ink);
        if timed && event.length > 0 {
            time.add(b" \xe2\x80\x93 ");
            dates::time(event.start % DAY + event.length, half_days, &mut time);
        }
        if !event.place.is_empty() {
            time.add(b", ");
            time.add(event.place.bytes());
        }
        p.text(Face::Caption, first.moved(0, line), Align::Left, time.bytes(), quiet);
        return;
    }
    if timed {
        time.push(b' ');
    }
    time.add(name);
    p.text(Face::Caption, inside, Align::Left, time.bytes(), ink);
}

fn draw_month(state: &Desktop, body: Rect, p: &mut Painter) {
    let me = &state.apps.calendar;
    let scale = p.scale;
    let [first, count] = days_in_view(me);
    let [_, month, _] = dates::date(me.anchor);
    let today = state.minutes / DAY;
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let outline = p.colour(Role::Outline);
    let mut d = 0;
    while d < 7 {
        let name = dates::day_name(first + d);
        let place = head_place(scale, body, me, d);
        // The whole name if there is room for the longest one.
        let wide = place.w > p.px(90);
        let name = if wide { name.bytes() } else { &name.bytes()[..3] };
        p.text(Face::Caption, place, Align::Middle, name, quiet);
        d += 1;
    }
    let mut d = 0;
    while d < count {
        let area = cell(scale, body, me, d);
        let [date, m, _] = dates::date(first + d);
        let inside = m == month;
        if inside {
            p.fill(area, 0, p.colour(Role::Card));
        }
        p.fill(Rect { h: 1, ..area }, 0, outline);
        if d % 7 > 0 {
            p.fill(Rect { w: 1, ..area }, 0, outline);
        }
        p.hover(area, 0, false);
        if first + d == me.day {
            p.outline(area.inset(p.px(1)), p.px(3), p.px(2) as f32, p.look.accent());
        }
        let mut text = Label::new();
        text.number(date as u64);
        if date == 1 {
            text.push(b' ');
            text.add(&dates::month_name(m).bytes()[..3]);
        }
        let place = Rect::new(area.x + p.px(4), area.y + p.px(3), p.px(44), p.px(20));
        if first + d == today {
            let wide = p.width(Face::Strong, text.bytes()) + p.px(12);
            let mark = Rect { w: max(wide, place.h), ..place };
            p.fill(mark, mark.h / 2, p.look.accent());
            p.text(Face::Strong, mark, Align::Middle, text.bytes(), p.look.on_accent());
        } else {
            let place = place.moved(p.px(4), 0);
            let colour = if inside { ink } else { fade(quiet, 70) };
            p.text(Face::Body, place, Align::Left, text.bytes(), colour);
        }
        draw_dots(me, area, d, count, p);
        d += 1;
    }
}

/// In a small window there is no room for the words of an event, so a dot for each of them
/// stands next to the number of the day. The day itself then shows what they are.
fn draw_dots(me: &State, cell: Rect, d: u32, count: u32, p: &mut Painter) {
    if lines_in(p.scale, cell) > 0 {
        return;
    }
    let (dot, from) = (p.px(6), d * (SEEN as u32 / count));
    let most = min(me.shown[d as usize] as i32, DOTS);
    let mut i = 0;
    while i < most {
        let seen = &me.seen[(from + i as u32) as usize];
        let colour = p.look.accent_number(me.events[seen.event as usize].colour);
        let x = cell.right() - p.px(6) - (most - i) * (dot + p.px(2));
        p.fill(Rect::new(x, cell.y + p.px(10), dot, dot), dot / 2, colour);
        i += 1;
    }
}

fn draw_hours(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.calendar;
    let scale = p.scale;
    let [first, count] = days_in_view(me);
    let today = state.minutes / DAY;
    let (ink, quiet) = (p.colour(Role::Text), p.colour(Role::Quiet));
    let outline = p.colour(Role::Outline);
    let grid = grid(scale, body, me);
    let mut d = 0;
    while me.view == WEEK && d < count {
        let place = head_place(scale, body, me, d);
        let mut text = Label::new();
        text.add(&dates::day_name(first + d).bytes()[..3]);
        text.push(b' ');
        text.number(dates::date(first + d)[0] as u64);
        p.hover(place.inset(p.px(2)), p.px(4), false);
        let colour = if first + d == today { p.look.accent() } else { ink };
        let face =
            if first + d == today || first + d == me.day { Face::Strong } else { Face::Body };
        p.text(face, place, Align::Middle, text.bytes(), colour);
        d += 1;
    }
    p.fill(Rect { y: grid.y - 1, h: 1, ..grid }, 0, outline);
    let old = p.narrow(grid);
    let h = p.px(HOUR_H);
    let scroll = state.window(slot).scroll;
    let hours = Rect { y: grid.y - scroll, ..grid };
    let days = Rect { x: grid.x + p.px(GUTTER), w: grid.w - p.px(GUTTER), ..hours };
    p.fill(Rect { h: 24 * h, ..days }, 0, p.colour(Role::Card));
    // The hour that is chosen.
    let d = me.day - first;
    let here = time_place(scale, hours, me, d, me.hour * 60, me.hour * 60 + 60);
    p.fill(here, 0, p.look.selection());
    let mut hour = 0;
    while hour < 24 {
        let y = hours.y + hour as i32 * h;
        p.fill(Rect { y, h: 1, ..days }, 0, outline);
        if hour > 0 {
            let mut text = Label::new();
            dates::time(hour * 60, state.habits.half_days != 0, &mut text);
            let place = Rect::new(grid.x, y - p.px(9), p.px(GUTTER - 8), p.px(18));
            p.text(Face::Caption, place, Align::Right, text.bytes(), quiet);
        }
        hour += 1;
    }
    let mut d = 0;
    while d < count {
        let column = column(scale, grid, me, d);
        p.fill(Rect { w: 1, ..column }, 0, outline);
        d += 1;
    }
    p.widen(old);
}

fn draw_form(state: &Desktop, slot: u32, body: Rect, p: &mut Painter) {
    let me = &state.apps.calendar;
    let scale = p.scale;
    let area = form_area(scale, body);
    let old = p.narrow(area);
    let mut row = 0;
    while row < ROWS {
        if has_row(&me.draft, row) {
            let place = form_row(state, slot, body, row);
            if row >= NOTE_ROW {
                // The second one stands close under the first.
                let place = place.moved(0, -scale.px(if row == KEPT_ROW { 20 } else { 0 }));
                let colour = p.colour(Role::Quiet);
                p.text(Face::Caption, place, Align::Left, note_text(state, row), colour);
            } else {
                p.text(Face::Body, place, Align::Left, row_name(row), p.colour(Role::Text));
            }
        }
        row += 1;
    }
    let focus = state.window(slot).focus;
    let mark = |id: u32| state.active == slot && focus == id && state.caret_on();
    let mut id = TITLE;
    while id <= PLACE {
        let place = field_place(state, slot, id);
        let field = if id == TITLE { &me.title } else { &me.place };
        field.draw(p, &state.metrics, place, mark(id));
        if focus != id {
            // Only the one that is typed in has the colour of things in use.
            p.outline(place, p.px(5), p.px(1) as f32, p.colour(Role::Outline));
        }
        id += 1;
    }
    let colours = controls_of(state, slot, body, COLOUR_ROW);
    let mut i = 0;
    while i < COLOURS {
        let place = swatch(scale, colours, i);
        p.fill(place, place.h / 2, p.look.accent_number(i));
        p.hover(place, place.h / 2, false);
        if me.draft.colour == i {
            p.icon(Icon::Tick, place.inset(p.px(4)), WEIGHT * 1.6, p.look.on_accent());
        }
        i += 1;
    }
    p.widen(old);
    p.fill(Rect { y: area.bottom(), h: 1, ..body }, 0, p.colour(Role::Outline));
    form_parts(state, slot, body, &mut Ui::paint(p, state.pressed_in(slot)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Box<State> {
        // SAFETY: zero bytes are a valid start.
        let mut me: Box<State> = unsafe { Box::new_zeroed().assume_init() };
        me.day = dates::days(18, 12, 2026);
        me.anchor = me.day;
        me
    }

    fn add(me: &mut State, day: u32, from: u32, length: u32, repeat: u32) {
        let mut event = Event::new();
        event.key = me.count as u64 + 1;
        event.start = day * DAY + from;
        event.length = length;
        event.repeat = repeat;
        event.settle();
        me.events[me.count as usize] = event;
        me.count += 1;
    }

    #[test]
    fn the_last_day_is_right() {
        assert_eq!(LATE, dates::days(31, 12, LAST_YEAR));
        assert_eq!(dates::date(EARLY), [1, 2, 1970]);
        for day in [EARLY, LATE] {
            for view in 0..VIEWS {
                let mut me = state();
                (me.view, me.day, me.anchor) = (view, day, day);
                lay(&mut me);
                let [first, count] = days_in_view(&me);
                assert!(first <= day && day < first + count);
                assert_eq!(me.check(), Ok(()));
            }
        }
    }

    #[test]
    fn events_are_on_their_days() {
        let mut me = state();
        let day = me.day;
        add(&mut me, day, 9 * 60, 60, NEVER);
        add(&mut me, day - 1, 22 * 60, 240, NEVER);
        add(&mut me, day, 0, 3 * DAY, NEVER);
        add(&mut me, day - 30, 8 * 60, 0, DAILY);
        me.view = WEEK;
        lay(&mut me);
        // Monday the 14th is the first in view.
        assert_eq!(me.totals[..7], [1, 1, 1, 2, 4, 2, 2]);
        let friday: Vec<u32> = (0..4).map(|i| me.seen[4 * 60 + i].event).collect();
        // The whole days first, then in the order of time.
        assert_eq!(friday, [2, 1, 3, 0]);
        let night = me.seen[4 * 60 + 1];
        assert_eq!((night.from, night.to, night.day), (0, 120, day - 1));
        assert_eq!(whole_count(&me, 4), 1);
    }

    #[test]
    fn a_full_day_keeps_the_first_ones_and_counts_the_rest() {
        let mut me = state();
        let day = me.day;
        for i in 0..EVENTS as u32 {
            add(&mut me, day, (i * 37) % DAY, 10, NEVER);
        }
        for view in 0..VIEWS {
            me.view = view;
            lay(&mut me);
            let [first, count] = days_in_view(&me);
            let (d, share) = ((day - first) as usize, SEEN / count as usize);
            assert_eq!(me.totals[d], EVENTS as u32);
            assert_eq!(me.shown[d], share.min(EVENTS) as u32);
            let mut all: Vec<u32> = (0..EVENTS as u32).map(|i| (i * 37) % DAY).collect();
            all.sort();
            let list = &me.seen[d * share..][..me.shown[d] as usize];
            let seen: Vec<u32> = list.iter().map(|s| s.from).collect();
            assert_eq!(seen, all[..seen.len()]);
            assert_eq!(me.totals.iter().sum::<u32>(), EVENTS as u32);
            assert_eq!(me.check(), Ok(()));
        }
    }

    #[test]
    fn events_at_the_same_time_stand_side_by_side() {
        let mut me = state();
        let day = me.day;
        add(&mut me, day, 540, 60, NEVER);
        add(&mut me, day, 570, 60, NEVER);
        add(&mut me, day, 600, 60, NEVER);
        add(&mut me, day, 700, 60, NEVER);
        me.view = ONE_DAY;
        lay(&mut me);
        let lanes: Vec<_> = me.seen[..4].iter().map(|s| (s.lane, s.lanes)).collect();
        assert_eq!(lanes, [(0, 2), (1, 2), (0, 2), (0, 1)]);
        for _ in 0..20 {
            add(&mut me, day, 540, 60, NEVER);
        }
        lay(&mut me);
        assert!(me.seen[..24].iter().all(|s| s.lane < s.lanes && s.lanes <= LANES as u32));
    }

    #[test]
    fn times_in_words() {
        let words = |write: &dyn Fn(&mut Label)| {
            let mut out = Label::new();
            write(&mut out);
            String::from_utf8(out.bytes().to_vec()).unwrap()
        };
        assert_eq!(words(&|out| say_length(0, out)), "0 minutes");
        assert_eq!(words(&|out| say_length(DAY + 61, out)), "1 day 1 hour 1 minute");
        assert_eq!(words(&|out| say_reminder(0, false, out)), "When it starts");
        assert_eq!(words(&|out| say_reminder(90, false, out)), "1 hour 30 minutes before");
        assert_eq!(words(&|out| say_reminder(-60, false, out)), "1 hour after it starts");
        assert_eq!(words(&|out| say_reminder(-540, true, out)), "At 09:00 that day");
        assert_eq!(words(&|out| say_reminder(0, true, out)), "At 00:00 that day");
        assert_eq!(words(&|out| say_reminder(900, true, out)), "At 09:00, 1 day before");
        assert_eq!(words(&|out| say_reminder(1440, true, out)), "At 00:00, 1 day before");
        assert_eq!(words(&|out| say_reminder(9540, true, out)), "At 09:00, 7 days before");
        assert_eq!(words(&|out| say_repeat(WEEKDAY, 18, 12, 2026, out)), {
            "Monthly on the third Friday"
        });
        assert_eq!(words(&|out| say_repeat(YEARLY, 18, 12, 2026, out)), "Yearly on 18 December");
        let mut me = state();
        assert_eq!(words(&|out| heading(&me, out)), "December 2026");
        me.view = WEEK;
        assert_eq!(words(&|out| heading(&me, out)), "14 – 20 Dec 2026");
        me.day += 14;
        assert_eq!(words(&|out| heading(&me, out)), "28 Dec – 3 Jan 2027");
    }
}
