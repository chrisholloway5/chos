//! Clock: the time in other cities, alarms, a timer and a stopwatch.
//!
//! Alarms and the timer go on without a window: [`tick`] looks after them whenever time
//! passes. There is no sound yet, so they show a notification, and the window says so.

use chos_shell::text::Text;

use crate::apps::{Act, App, Group, Input, Program, paint_parts, part};
use crate::control::{CHOSEN, Label, MAIN, OFF, ON, OWN, PASS, Part, Ui, Widget};
use crate::dates;
use crate::draw::{Align, Painter};
use crate::event::key;
use crate::field::Field;
use crate::font::Face;
use crate::geom::{Rect, Scale, limit, max, min};
use crate::icon::Icon;
use crate::jobs::{self, REMINDERS};
use crate::state::{SHIFT, Spot, State as Desktop, Target, WINDOWS};
use crate::theme::Role;
use crate::tile;
use crate::words;
use crate::words::Words;
use crate::zones::{self, CITIES};

/// The most cities, alarms and laps.
const PLACES: usize = 12;
const ALARMS: usize = 12;
const LAPS: usize = 50;

const DAY: u32 = 24 * 60;
/// The bits of Monday to Friday, and of the weekend.
const WEEK: u32 = 0b001_1111;
const WEEKEND: u32 = 0b110_0000;

#[derive(Clone, Copy)]
#[repr(C)]
struct Alarm {
    /// Minutes after midnight.
    at: u32,
    /// The days on which it goes off, one bit each from Monday. None means once.
    days: u32,
    on: u32,
    name: Text<40>,
}

/// There is only one window of it, so there is one of these.
#[repr(C)]
pub struct State {
    tab: u32,

    /// Positions in [`CITIES`].
    places: [u32; PLACES],
    place_count: u32,

    alarms: [Alarm; ALARMS],
    alarm_count: u32,
    /// The last minute for which the alarms were looked at, as in [`Desktop::minutes`].
    looked: u32,
    /// The alarm in the form plus one, or zero if the form is closed. One after the last is a
    /// new one.
    editing: u32,
    draft: Alarm,
    name: Field,

    /// What the timer is set to: hours, minutes and seconds.
    set: [u32; 3],
    timer: u32,
    /// Milliseconds that are left while the timer waits, and when it ends while it runs.
    left: u32,
    ends: u32,

    /// Milliseconds counted before `since`, which is when the stopwatch last started.
    spent: u32,
    since: u32,
    running: u32,
    /// What the stopwatch said at each lap.
    laps: [u32; LAPS],
    lap_count: u32,
}

pub type Memory = State;

// The tabs.
const WORLD: u32 = 0;
const ALARM: u32 = 1;
const TIMER: u32 = 2;
const WATCH: u32 = 3;
const TABS: u32 = 4;

// What the timer does.
const SETTING: u32 = 0;
const COUNTING: u32 = 1;
const PAUSED: u32 = 2;

// The numbers of the parts. The tabs come first, from 1.
const ADD: u32 = 0x10;
const SAVE: u32 = 0x11;
const CANCEL: u32 = 0x12;
const HOUR: u32 = 0x13;
const MINUTE: u32 = 0x14;
const NAME_BOX: u32 = 0x15;
const GO: u32 = 0x16;
const LAP: u32 = 0x17;
const RESET: u32 = 0x18;
/// The timer's three boxes.
const UNITS: u32 = 0x20;
const LAST_UNIT: u32 = UNITS + 2;
/// The days in the form.
const DAYS: u32 = 0x30;
const LAST_DAY: u32 = DAYS + 6;
const PRESET: u32 = 0x40;
const LAST_PRESET: u32 = PRESET + PRESETS.len() as u32 - 1;
/// Text to read.
const TEXT: u32 = 0x100;
const REMOVE: u32 = 0x200;
const SWITCH: u32 = 0x300;
const CHANGE: u32 = 0x400;

/// The times on the buttons of the timer, in minutes.
const PRESETS: [u32; 6] = [1, 3, 5, 10, 25, 60];

pub struct This;

impl Program for This {
    const APP: App = App::Clock;
    const NAME: Words = words!("Clock");
    const WORDS: Words = words!("time alarm timer stopwatch world");
    const GROUP: Group = Group::Everyday;
    const ICON: Icon = Icon::ClockFace;
    const SIZE: [i32; 2] = [560, 520];
    const SMALLEST: [i32; 2] = [500, 300];
    const MEMORY: usize = size_of::<State>();
    const SINGLE: bool = true;
    const PAGE: bool = true;
    const BLINKS: bool = true;
    const FIRST: u32 = NAME_BOX;

    fn start(state: &mut Desktop, _slot: u32) {
        state.apps.clock.editing = 0;
    }

    fn parts(state: &Desktop, _slot: u32, page: Rect, ui: &mut Ui) {
        let (scale, me) = (state.scale(), &state.apps.clock);
        let mut i = 0;
        while i < TABS {
            let part = Part::new(Widget::Tab, i + 1, tab_place(scale, page, i));
            ui.add(part.when(me.tab == i, CHOSEN).when(me.tab != i, PASS), tab_name(i));
            i += 1;
        }
        match me.tab {
            WORLD => world_parts(state, page, ui),
            ALARM if me.editing != 0 => form_parts(state, page, ui),
            ALARM => alarm_parts(state, page, ui),
            TIMER => timer_parts(state, page, ui),
            _ => watch_parts(state, page, ui),
        }
        texts(state, page, &mut |id: u32, area: Rect, _: Look, words: &[u8]| {
            ui.add(Part::new(Widget::Note, TEXT + id, area).with(OWN), words);
        });
    }

    fn draw(state: &Desktop, slot: u32, page: Rect, p: &mut Painter) {
        draw(state, slot, page, p);
        paint_parts::<Self>(state, slot, page, p);
    }

    fn press(state: &mut Desktop, slot: u32, id: u32) {
        press(state, slot, id);
    }

    fn set(state: &mut Desktop, _slot: u32, id: u32, value: i32) {
        let me = &mut state.apps.clock;
        let value = max(value, 0) as u32;
        let item = (id & 0xff) as usize;
        match id {
            ADD => {
                if !me.add_place(value) {
                    state.notice(b"That city is in the list already.");
                }
            }
            HOUR => me.draft.at = value % 24 * 60 + me.draft.at % 60,
            MINUTE => me.draft.at = me.draft.at / 60 * 60 + value % 60,
            UNITS..=LAST_UNIT => {
                let end = if id == UNITS { 24 } else { 60 };
                me.set[(id - UNITS) as usize] = value % end;
            }
            DAYS..=LAST_DAY => me.draft.days ^= 1 << (id - DAYS),
            _ if id & !0xff == SWITCH && item < me.alarm_count as usize => {
                me.alarms[item].on = (value != 0) as u32;
            }
            _ => {}
        }
    }

    fn options(_state: &Desktop, _slot: u32, id: u32) -> u32 {
        match id {
            ADD => CITIES.len() as u32,
            HOUR | UNITS => 24,
            _ => 60,
        }
    }

    fn option(state: &Desktop, _slot: u32, id: u32, number: u32, out: &mut Label) {
        if id == ADD {
            out.add(CITIES[number as usize % CITIES.len()].name.bytes());
        } else if id == HOUR && state.habits.half_days != 0 {
            out.number((number as u64 + 11) % 12 + 1);
            out.add(if number < 12 { b" am" } else { b" pm" });
        } else if id >= UNITS {
            out.number(number as u64);
        } else {
            out.number_right(number as u64, 2, b'0');
        }
    }

    fn event(state: &mut Desktop, slot: u32, input: &Input) {
        event(state, slot, input);
    }

    fn is_text(state: &Desktop, slot: u32, x: i32, y: i32) -> bool {
        let me = &state.apps.clock;
        me.tab == ALARM && me.editing != 0 && name_place(state, slot).contains(x, y)
    }

    fn height(state: &Desktop, _slot: u32) -> i32 {
        height(state)
    }

    fn check(state: &Desktop, _slot: u32) -> Result<(), &'static str> {
        state.apps.clock.check()
    }
}

// ---- What goes on without a window ----

const STOPPED: &[u8] = b"You will not be told, because the service reminders is stopped.";

/// Some time went by: `before` is what the clock said at the last tick, in milliseconds.
pub fn tick(state: &mut Desktop, before: u32) {
    let (ms, minutes) = (state.ms, state.minutes);
    let me = &mut state.apps.clock;
    if me.timer == COUNTING && ms.wrapping_sub(me.ends) < 1 << 31 {
        me.timer = SETTING;
        let mut text = Text::<120>::new();
        text.add(b"Time is up: ");
        say_length(me.length(), &mut text);
        text.push(b'.');
        jobs::remind(state, App::Clock, text.bytes(), b"Timer", text.bytes());
    }
    if minutes != state.apps.clock.looked {
        ring(state);
    }
    let me = &state.apps.clock;
    let moves = match me.tab {
        // Ten times a second, because the seconds of the PC's own clock begin somewhere
        // between two of ours.
        WORLD => ms / 100 != before / 100,
        TIMER => me.timer == COUNTING && me.seconds_left(ms) != me.seconds_left(before),
        WATCH => me.running != 0 && ms / 30 != before / 30,
        _ => false,
    };
    if moves && is_seen(state) {
        state.changed = 1;
    }
}

/// True if a window of it is not minimised.
fn is_seen(state: &Desktop) -> bool {
    let mut slot = 0;
    while slot < WINDOWS as u32 {
        if state.shows(slot) && state.window(slot).app.same(App::Clock) {
            return true;
        }
        slot += 1;
    }
    false
}

/// Lets every alarm go off whose time has come since the last look.
fn ring(state: &mut Desktop) {
    let now = state.minutes;
    let from = state.apps.clock.looked;
    state.apps.clock.looked = now;
    // At first, and after the clock was put back, there is nothing to catch up with.
    if from == 0 || now < from || !state.apps.jobs.is_on(REMINDERS) {
        return;
    }
    let mut i = 0;
    while i < state.apps.clock.alarm_count as usize {
        let alarm = state.apps.clock.alarms[i];
        if alarm.on != 0 && alarm.came(from, now) {
            if alarm.days == 0 {
                state.apps.clock.alarms[i].on = 0;
            }
            let mut title = Label::new();
            title.add(b"Alarm, ");
            dates::time(alarm.at, state.habits.half_days != 0, &mut title);
            let name = alarm.name.bytes();
            let text = if name.is_empty() { b"It is time." } else { name };
            jobs::remind(state, App::Clock, title.bytes(), title.bytes(), text);
        }
        i += 1;
    }
}

impl Alarm {
    /// True if it goes off on this day since 1970.
    fn is_for(&self, day: u32) -> bool {
        // Day 0 was a Thursday.
        self.days == 0 || self.days & 1 << ((day + 3) % 7) != 0
    }

    fn is_due(&self, day: u32, from: u32, to: u32) -> bool {
        let at = day * DAY + self.at;
        self.is_for(day) && at > from && at <= to
    }

    /// True if its time came after `from` and no later than `to`. It looks back for one day.
    fn came(&self, from: u32, to: u32) -> bool {
        let today = to / DAY;
        self.is_due(today, from, to) || today > 0 && self.is_due(today - 1, from, to)
    }

    /// Minutes until it goes off next.
    fn wait(&self, now: u32) -> u32 {
        let mut day = now / DAY;
        while day * DAY + self.at <= now || !self.is_for(day) {
            day += 1;
        }
        day * DAY + self.at - now
    }
}

impl State {
    /// What the timer is set to, in milliseconds.
    fn length(&self) -> u32 {
        (self.set[0] * 3600 + self.set[1] * 60 + self.set[2]) * 1000
    }

    /// What is left of the timer, counting a part of a second as a whole one.
    fn seconds_left(&self, ms: u32) -> u32 {
        let left = match self.timer {
            SETTING => self.length(),
            COUNTING => self.ends.wrapping_sub(ms),
            _ => self.left,
        };
        left.div_ceil(1000)
    }

    /// What the stopwatch says, in milliseconds.
    fn watch(&self, ms: u32) -> u32 {
        let more = if self.running != 0 { ms.wrapping_sub(self.since) } else { 0 };
        self.spent.wrapping_add(more)
    }

    /// Returns false if it is there already, or there is no room.
    fn add_place(&mut self, city: u32) -> bool {
        let mut i = 0;
        while i < self.place_count {
            if self.places[i as usize] == city {
                return false;
            }
            i += 1;
        }
        if self.place_count as usize == PLACES || city as usize >= CITIES.len() {
            return false;
        }
        self.places[self.place_count as usize] = city;
        self.place_count += 1;
        true
    }

    fn check(&self) -> Result<(), &'static str> {
        if self.tab >= TABS
            || self.timer > PAUSED
            || self.place_count as usize > PLACES
            || self.alarm_count as usize > ALARMS
            || self.lap_count as usize > LAPS
            || self.editing > self.alarm_count + 1
            || self.editing as usize > ALARMS
        {
            return Err("the clock counts wrongly");
        }
        let mut i = 0;
        while i < self.alarm_count as usize {
            if self.alarms[i].at >= DAY || self.alarms[i].days >= 1 << 7 {
                return Err("an alarm has an impossible time");
            }
            i += 1;
        }
        self.name.check()
    }
}

// ---- What the buttons and keys do ----

fn press(state: &mut Desktop, slot: u32, id: u32) {
    let ms = state.ms;
    let me = &mut state.apps.clock;
    let item = (id & 0xff) as usize;
    match id {
        1..=TABS => {
            me.tab = id - 1;
            me.editing = 0;
            state.window_mut(slot).scroll = 0;
        }
        ADD if me.tab == WORLD => {
            let from = Target { spot: Spot::Part, index: slot, edges: ADD };
            let area = part(state, slot, ADD).area;
            state.open_list(from, area, -1);
        }
        ADD => {
            // A new alarm starts at the next full hour.
            let at = (state.minutes / 60 + 1) % 24 * 60;
            let draft = Alarm { at, days: 0, on: 1, name: Text::new() };
            let number = state.apps.clock.alarm_count;
            edit(state, slot, number, draft);
        }
        SAVE => save(state, slot),
        CANCEL => {
            me.editing = 0;
            state.window_mut(slot).focus = 0;
        }
        GO if me.tab == TIMER => {
            match me.timer {
                SETTING if me.length() == 0 => return,
                SETTING => me.ends = ms.wrapping_add(me.length()),
                PAUSED => me.ends = ms.wrapping_add(me.left),
                _ => me.left = me.ends.wrapping_sub(ms),
            }
            me.timer = if me.timer == COUNTING { PAUSED } else { COUNTING };
        }
        GO => {
            me.spent = me.watch(ms);
            me.since = ms;
            me.running ^= 1;
        }
        LAP if me.running != 0 && (me.lap_count as usize) < LAPS => {
            me.laps[me.lap_count as usize] = me.watch(ms);
            me.lap_count += 1;
        }
        RESET if me.tab == TIMER => me.timer = SETTING,
        RESET => {
            me.spent = 0;
            me.running = 0;
            me.lap_count = 0;
        }
        PRESET..=LAST_PRESET => {
            let minutes = PRESETS[(id - PRESET) as usize];
            me.set = [minutes / 60, minutes % 60, 0];
        }
        _ if id & !0xff == REMOVE && me.tab == WORLD && item < me.place_count as usize => {
            me.place_count -= 1;
            let mut i = item;
            while i < me.place_count as usize {
                me.places[i] = me.places[i + 1];
                i += 1;
            }
        }
        _ if id & !0xff == REMOVE && me.tab == ALARM && item < me.alarm_count as usize => {
            me.alarm_count -= 1;
            let mut i = item;
            while i < me.alarm_count as usize {
                me.alarms[i] = me.alarms[i + 1];
                i += 1;
            }
        }
        _ if id & !0xff == CHANGE && item < me.alarm_count as usize => {
            let alarm = me.alarms[item];
            edit(state, slot, item as u32, alarm);
        }
        _ => {}
    }
}

fn edit(state: &mut Desktop, slot: u32, number: u32, alarm: Alarm) {
    let me = &mut state.apps.clock;
    if number as usize >= ALARMS {
        return;
    }
    me.editing = number + 1;
    me.name.set(alarm.name.bytes());
    me.draft = alarm;
    let window = state.window_mut(slot);
    window.scroll = 0;
    window.focus = 0;
}

fn save(state: &mut Desktop, slot: u32) {
    let me = &mut state.apps.clock;
    let number = me.editing as usize;
    if number == 0 || number > ALARMS {
        return;
    }
    me.draft.name.set(me.name.bytes());
    // Whoever changes an alarm wants it to go off.
    me.draft.on = 1;
    me.alarms[number - 1] = me.draft;
    me.alarm_count = max(me.alarm_count as i32, number as i32) as u32;
    me.editing = 0;
    state.window_mut(slot).focus = 0;
}

fn event(state: &mut Desktop, slot: u32, input: &Input) {
    const SPACE: u32 = b' ' as u32;
    const L: u32 = b'l' as u32;
    const R: u32 = b'r' as u32;
    let me = &state.apps.clock;
    if me.tab == ALARM && me.editing != 0 {
        return in_form(state, slot, input);
    }
    let is_char = matches!(input.act, Act::Char);
    let go =
        is_char && input.code == SPACE || matches!(input.act, Act::Key) && input.code == key::ENTER;
    if me.tab >= TIMER && go {
        press(state, slot, GO);
    } else if is_char {
        match input.code | 0x20 {
            L if me.tab == WATCH => press(state, slot, LAP),
            R if me.tab >= TIMER => press(state, slot, RESET),
            _ => {}
        }
    }
}

/// Typing in the form goes to the name.
fn in_form(state: &mut Desktop, slot: u32, input: &Input) {
    let (scale, area) = (state.scale(), name_place(state, slot));
    let x = state.body(slot).x + input.x;
    let (held, apps) = (state.held, &mut state.apps);
    let name = &mut apps.clock.name;
    match input.act {
        Act::Press if input.part == NAME_BOX && input.code == 1 => {
            name.select(0, name.bytes().len());
        }
        Act::Press if input.part == NAME_BOX => {
            name.press(&state.metrics, scale, area, x, held & SHIFT != 0);
        }
        Act::Drag if input.part == NAME_BOX => name.press(&state.metrics, scale, area, x, true),
        Act::Char => name.typed(input.code),
        Act::Key => match input.code {
            key::ENTER => save(state, slot),
            key::ESCAPE => press(state, slot, CANCEL),
            code => name.key(code, held, &mut apps.clipboard),
        },
        _ => {}
    }
}

// ---- Where things are ----

const PAD: i32 = 24;
const TOP: i32 = 72;
const CARD: i32 = 64;
const GAP: i32 = 8;
/// The first card of the world clock, which is larger.
const HERE: i32 = 104;

const fn tab_name(tab: u32) -> Words {
    match tab {
        WORLD => words!("World clock"),
        ALARM => words!("Alarms"),
        TIMER => words!("Timer"),
        _ => words!("Stopwatch"),
    }
}

fn tab_place(scale: Scale, page: Rect, tab: u32) -> Rect {
    let w = scale.px(112);
    let x = page.x + scale.px(PAD - 12) + tab as i32 * w;
    Rect::new(x, page.y + scale.px(18), w, scale.px(38))
}

/// A strip as wide as the page, `y` below its top at 100%.
fn strip(scale: Scale, page: Rect, y: i32, h: i32) -> Rect {
    let pad = scale.px(PAD);
    Rect::new(page.x + pad, page.y + scale.px(y), page.w - 2 * pad, scale.px(h))
}

/// Where the cards start.
fn cards_top(tab: u32) -> i32 {
    if tab == WORLD { TOP + HERE + GAP } else { TOP + 96 }
}

fn card(scale: Scale, page: Rect, tab: u32, number: u32) -> Rect {
    strip(scale, page, cards_top(tab) + number as i32 * (CARD + GAP), CARD)
}

/// A control in a strip, `from` its right end at 100%.
fn at_right(scale: Scale, strip: Rect, from: i32, w: i32, h: i32) -> Rect {
    let (w, h) = (scale.px(w), scale.px(h));
    Rect::new(strip.right() - scale.px(from) - w, strip.y + (strip.h - h) / 2, w, h)
}

/// Where the list of laps starts, and the height of a row.
const LAP_TOP: i32 = TOP + 148;
const LAP_ROW: i32 = 30;

fn height(state: &Desktop) -> i32 {
    let me = &state.apps.clock;
    let cards = |count: u32| cards_top(me.tab) + count as i32 * (CARD + GAP);
    let h = match me.tab {
        WORLD => cards(me.place_count) + 24 + 16,
        ALARM if me.editing != 0 => FORM + 5 * LINE + 8,
        ALARM => cards(me.alarm_count) + 8,
        TIMER => TOP + 296,
        _ => LAP_TOP + me.lap_count as i32 * LAP_ROW + 16,
    };
    state.px(h)
}

/// The rows of the form.
const FORM: i32 = TOP + 8;
const LINE: i32 = 44;

fn form_row(scale: Scale, page: Rect, number: i32) -> Rect {
    strip(scale, page, FORM + number * LINE, 32)
}

/// The place for a control in a row, after the label.
fn after_label(scale: Scale, row: Rect) -> Rect {
    let by = scale.px(64);
    Rect { x: row.x + by, w: row.w - by, ..row }
}

fn name_place(state: &Desktop, slot: u32) -> Rect {
    let page = state.body(slot).moved(0, -state.window(slot).scroll);
    after_label(state.scale(), form_row(state.scale(), page, 1))
}

/// One of `count` places of the same width that stand in the middle of a strip.
fn in_middle(scale: Scale, strip: Rect, count: i32, w: i32, number: i32) -> Rect {
    let (w, gap) = (scale.px(w), scale.px(GAP));
    let all = count * w + (count - 1) * gap;
    Rect { x: strip.x + (strip.w - all) / 2 + number * (w + gap), w, ..strip }
}

// ---- What there is to use ----

fn world_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let here = strip(scale, page, TOP, HERE);
    let full = me.place_count as usize == PLACES;
    let add = Part::new(Widget::Button, ADD, at_right(scale, here, 16, 112, 32));
    ui.add(add.when(full, OFF), words!("Add a city"));
    let mut i = 0;
    while i < me.place_count {
        let place = at_right(scale, card(scale, page, WORLD, i), 12, 32, 32);
        let mut name = Label::new();
        name.add(b"Remove ");
        name.add(CITIES[me.places[i as usize] as usize].name.bytes());
        ui.add(Part::new(Widget::Button, REMOVE + i, place).icon(Icon::Bin), name.bytes());
        i += 1;
    }
}

fn alarm_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let full = me.alarm_count as usize == ALARMS;
    let add = at_right(scale, strip(scale, page, TOP + 48, 36), 0, 112, 32);
    ui.add(Part::new(Widget::Button, ADD, add).when(full, OFF), words!("New alarm"));
    let mut i = 0;
    while i < me.alarm_count {
        let alarm = &me.alarms[i as usize];
        let card = card(scale, page, ALARM, i);
        let mut time = Label::new();
        if ui.reads() {
            time.add(b" the alarm at ");
            dates::time(alarm.at, state.habits.half_days != 0, &mut time);
        }
        let switch = Part::new(Widget::Switch, SWITCH + i, at_right(scale, card, 96, 80, 32));
        ui.add(switch.when(alarm.on != 0, ON), together(b"Use", &time).bytes());
        let change = Part::new(Widget::Button, CHANGE + i, at_right(scale, card, 48, 32, 32));
        ui.add(change.icon(Icon::Rename), together(b"Change", &time).bytes());
        let remove = Part::new(Widget::Button, REMOVE + i, at_right(scale, card, 12, 32, 32));
        ui.add(remove.icon(Icon::Bin), together(b"Delete", &time).bytes());
        i += 1;
    }
}

fn together(first: &[u8], then: &Label) -> Label {
    let mut out = Label::new();
    out.add(first);
    out.add(then.bytes());
    out
}

const fn day_name(day: u32) -> Words {
    match day {
        0 => words!("Mon"),
        1 => words!("Tue"),
        2 => words!("Wed"),
        3 => words!("Thu"),
        4 => words!("Fri"),
        5 => words!("Sat"),
        _ => words!("Sun"),
    }
}

fn form_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let first = after_label(scale, form_row(scale, page, 0));
    let hour = Rect { w: scale.px(96), ..first };
    let minute = Rect { x: hour.right() + scale.px(GAP), ..hour };
    let mut text = Label::new();
    This::option(state, 0, HOUR, me.draft.at / 60, &mut text);
    let part = Part::new(Widget::Choice, HOUR, hour);
    ui.add_with(part.value(me.draft.at as i32 / 60, 0, 23, 1), b"Hour", text.bytes());
    text.clear();
    This::option(state, 0, MINUTE, me.draft.at % 60, &mut text);
    let part = Part::new(Widget::Choice, MINUTE, minute);
    ui.add_with(part.value(me.draft.at as i32 % 60, 0, 59, 1), b"Minute", text.bytes());

    let name = after_label(scale, form_row(scale, page, 1));
    let part = Part::new(Widget::Field, NAME_BOX, name).with(OWN);
    ui.add_with(part, b"Name of the alarm", me.name.bytes());

    let row = form_row(scale, page, 2);
    let w = min(row.w / 7, scale.px(76));
    let mut i = 0;
    while i < 7 {
        let place = Rect { x: row.x + i as i32 * w, w: w - scale.px(2), ..row };
        let part = Part::new(Widget::CheckBox, DAYS + i, place);
        ui.add(part.when(me.draft.days & 1 << i != 0, ON), day_name(i));
        i += 1;
    }
    let row = form_row(scale, page, 4);
    let save = Part::new(Widget::Button, SAVE, at_right(scale, row, 104, 96, 32));
    ui.add(save.with(MAIN), words!("Save"));
    let cancel = Part::new(Widget::Button, CANCEL, at_right(scale, row, 0, 96, 32));
    ui.add(cancel, words!("Cancel"));
}

const fn unit_name(unit: u32) -> Words {
    match unit {
        0 => words!("Hours"),
        1 => words!("Minutes"),
        _ => words!("Seconds"),
    }
}

fn unit_place(scale: Scale, page: Rect, unit: u32) -> Rect {
    in_middle(scale, strip(scale, page, TOP + 172, 32), 3, 112, unit as i32)
}

fn timer_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let setting = me.timer == SETTING;
    let name = match me.timer {
        SETTING => words!("Start"),
        COUNTING => words!("Pause"),
        _ => words!("Go on"),
    };
    let row = strip(scale, page, TOP + 92, 32);
    let go = Part::new(Widget::Button, GO, in_middle(scale, row, 2, 112, 0)).with(MAIN);
    ui.add(go.when(setting && me.length() == 0, OFF), name);
    let reset = Part::new(Widget::Button, RESET, in_middle(scale, row, 2, 112, 1));
    ui.add(reset.when(setting, OFF), words!("Reset"));
    if !setting {
        return;
    }
    let mut i = 0;
    while i < 3 {
        let now = me.set[i as usize];
        let mut text = Label::new();
        text.number(now as u64);
        let part = Part::new(Widget::Choice, UNITS + i, unit_place(scale, page, i));
        let part = part.value(now as i32, 0, if i == 0 { 23 } else { 59 }, 1);
        ui.add_with(part, unit_name(i).bytes(), text.bytes());
        i += 1;
    }
    let row = strip(scale, page, TOP + 216, 32);
    let mut i = 0;
    while i < PRESETS.len() {
        let mut text = Label::new();
        text.number(PRESETS[i] as u64);
        text.add(b" min");
        let place = in_middle(scale, row, PRESETS.len() as i32, 66, i as i32);
        ui.add(Part::new(Widget::Button, PRESET + i as u32, place), text.bytes());
        i += 1;
    }
}

fn watch_parts(state: &Desktop, page: Rect, ui: &mut Ui) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let row = strip(scale, page, TOP + 92, 32);
    let runs = me.running != 0;
    let name = match (runs, me.spent) {
        (true, _) => words!("Stop"),
        (_, 0) => words!("Start"),
        _ => words!("Go on"),
    };
    ui.add(Part::new(Widget::Button, GO, in_middle(scale, row, 3, 112, 0)).with(MAIN), name);
    let lap = Part::new(Widget::Button, LAP, in_middle(scale, row, 3, 112, 1));
    ui.add(lap.when(!runs || me.lap_count as usize == LAPS, OFF), words!("Lap"));
    let reset = Part::new(Widget::Button, RESET, in_middle(scale, row, 3, 112, 2));
    ui.add(reset.when(!runs && me.spent == 0, OFF), words!("Reset"));
}

// ---- What there is to read ----

/// How a piece of text looks.
#[derive(Clone, Copy)]
struct Look {
    face: Face,
    align: Align,
    role: Role,
}

const fn look(face: Face, align: Align, role: Role) -> Look {
    Look { face, align, role }
}

const HEAD: Look = look(Face::Strong, Align::Left, Role::Text);
const SMALL: Look = look(Face::Caption, Align::Left, Role::Quiet);
const BODY: Look = look(Face::Body, Align::Left, Role::Text);

/// Tells `each` about every text that is no control: its number, place, look and words. The
/// description and the drawing both come from here.
fn texts(state: &Desktop, page: Rect, each: &mut impl FnMut(u32, Rect, Look, &[u8])) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let large = strip(scale, page, TOP + 8, 48);
    match me.tab {
        WORLD => world_texts(state, page, each),
        ALARM if me.editing != 0 => {
            each(0, form_row(scale, page, 0), BODY, b"Time");
            each(1, form_row(scale, page, 1), BODY, b"Name");
            let text: &[u8] = if me.draft.days == 0 {
                b"Without a day, it goes off once."
            } else {
                b"It goes off on these days, every week."
            };
            each(2, form_row(scale, page, 3).moved(0, -scale.px(10)), SMALL, text);
        }
        ALARM => alarm_texts(state, page, each),
        TIMER => {
            let mut time = Label::new();
            say_seconds(me.seconds_left(state.ms), &mut time);
            each(0, large, look(Face::Title, Align::Middle, Role::Text), time.bytes());
            let mut y = TOP + 140;
            if me.timer == SETTING {
                let mut i = 0;
                while i < 3 {
                    let place = unit_place(scale, page, i);
                    let place = Rect { y: place.y - scale.px(22), h: scale.px(20), ..place };
                    each(2 + i, place, SMALL, unit_name(i).bytes());
                    i += 1;
                }
                y = TOP + 260;
            }
            let text: &[u8] = if state.apps.jobs.is_on(REMINDERS) {
                b"A notification says when it is over. chos has no sound yet."
            } else {
                STOPPED
            };
            let quiet = look(Face::Caption, Align::Middle, Role::Quiet);
            each(1, strip(scale, page, y, 20), quiet, text);
        }
        _ => {
            let mut time = Label::new();
            say_watch(me.watch(state.ms), &mut time);
            each(0, large, look(Face::Title, Align::Middle, Role::Text), time.bytes());
            let mut i = 0;
            while i < me.lap_count {
                // The newest comes first.
                let number = (me.lap_count - 1 - i) as usize;
                let at = me.laps[number];
                let last = if number == 0 { 0 } else { me.laps[number - 1] };
                let mut text = Label::new();
                text.add(b"Lap ");
                text.number(number as u64 + 1);
                text.add(b": ");
                say_watch(at.wrapping_sub(last), &mut text);
                text.add(b", in all ");
                say_watch(at, &mut text);
                let place = strip(scale, page, LAP_TOP + i as i32 * LAP_ROW, LAP_ROW);
                each(1 + i, place, look(Face::Body, Align::Middle, Role::Text), text.bytes());
                i += 1;
            }
        }
    }
}

fn world_texts(state: &Desktop, page: Rect, each: &mut impl FnMut(u32, Rect, Look, &[u8])) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let half_days = state.habits.half_days != 0;
    let (now, zone) = (state.apps.system.now, state.apps.system.zone);
    let here = strip(scale, page, TOP, HERE);
    let line = |y: i32, h: i32| Rect {
        x: here.x + scale.px(16),
        y: here.y + scale.px(y),
        w: here.w - scale.px(160),
        h: scale.px(h),
    };
    let known = state.minutes > 0;
    let mut text = Label::new();
    if known {
        dates::time(state.minutes, false, &mut text);
        text.push(b':');
        text.number_right(now % 60, 2, b'0');
    } else {
        text.add(b"The time is not known");
    }
    each(0, line(10, 36), look(Face::Title, Align::Left, Role::Text), text.bytes());
    if known {
        text.clear();
        dates::long(state.minutes, &mut text);
        each(1, line(50, 20), BODY, text.bytes());
        text.clear();
        text.add(b"The time here, ");
        say_ahead(zone, b"UTC", &mut text);
        each(2, line(72, 18), SMALL, text.bytes());
    }
    let mut i = 0;
    while i < me.place_count {
        let city = me.places[i as usize];
        let card = card(scale, page, WORLD, i);
        let left = Rect {
            x: card.x + scale.px(16),
            y: card.y + scale.px(12),
            w: card.w - scale.px(190),
            h: scale.px(20),
        };
        each(10 + 3 * i, left, HEAD, CITIES[city as usize].name.bytes());
        if known {
            let ahead = zones::ahead(city, now);
            let there = max((now / 60) as i32 + ahead, 0) as u32;
            text.clear();
            text.add(match (there / DAY) as i32 - (state.minutes / DAY) as i32 {
                0 => b"Today, ".as_slice(),
                1 => b"Tomorrow, ",
                -1 => b"Yesterday, ",
                _ => b"",
            });
            say_ahead(ahead - zone, b"here", &mut text);
            each(11 + 3 * i, left.moved(0, left.h), SMALL, text.bytes());
            text.clear();
            dates::time(there, half_days, &mut text);
            let place = at_right(scale, card, 56, 112, 32);
            let right = look(Face::Subtitle, Align::Right, Role::Text);
            each(12 + 3 * i, place, right, text.bytes());
        }
        i += 1;
    }
    let foot = strip(scale, page, cards_top(WORLD) + i as i32 * (CARD + GAP), 20);
    each(3, foot, SMALL, zones::SOURCE.bytes());
}

fn alarm_texts(state: &Desktop, page: Rect, each: &mut impl FnMut(u32, Rect, Look, &[u8])) {
    let (scale, me) = (state.scale(), &state.apps.clock);
    let row = strip(scale, page, TOP, 20);
    let text: &[u8] = if !state.apps.jobs.is_on(REMINDERS) {
        STOPPED
    } else if state.habits.quiet != 0 {
        b"Do not disturb is on, so alarms only go to the list behind the clock."
    } else {
        b"An alarm shows a notification, also while this window is closed."
    };
    each(0, row, SMALL, text);
    each(1, row.moved(0, row.h), SMALL, b"chos has no sound yet, so an alarm cannot wake you.");
    let half_days = state.habits.half_days != 0;
    let mut i = 0;
    while i < me.alarm_count {
        let alarm = &me.alarms[i as usize];
        let card = card(scale, page, ALARM, i);
        let time = Rect { x: card.x + scale.px(16), w: scale.px(92), ..card };
        let mut text = Text::<96>::new();
        dates::time(alarm.at, half_days, &mut text);
        each(10 + 3 * i, time, look(Face::Subtitle, Align::Left, Role::Text), text.bytes());
        let (x, y) = (time.right() + scale.px(4), card.y + scale.px(12));
        let line = Rect { x, y, w: card.right() - scale.px(180) - x, h: scale.px(20) };
        let name = alarm.name.bytes();
        each(11 + 3 * i, line, HEAD, if name.is_empty() { b"Alarm" } else { name });
        text.clear();
        say_days(alarm.days, &mut text);
        if alarm.on != 0 && state.minutes > 0 {
            text.add(b", in ");
            say_wait(alarm.wait(state.minutes), &mut text);
        }
        each(12 + 3 * i, line.moved(0, line.h), SMALL, text.bytes());
        i += 1;
    }
}

// ---- Times in words ----

/// Such as `1:05:09`.
fn say_seconds<const N: usize>(seconds: u32, out: &mut Text<N>) {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        out.number(h as u64);
        out.push(b':');
        out.number_right(m as u64, 2, b'0');
    } else {
        out.number(m as u64);
    }
    out.push(b':');
    out.number_right(s as u64, 2, b'0');
}

/// The same with hundredths, such as `0:09.25`.
fn say_watch<const N: usize>(ms: u32, out: &mut Text<N>) {
    say_seconds(ms / 1000, out);
    out.push(b'.');
    out.number_right((ms % 1000 / 10) as u64, 2, b'0');
}

fn say_one<const N: usize>(count: u32, one: &[u8], first: bool, out: &mut Text<N>) -> bool {
    if count == 0 {
        return first;
    }
    if !first {
        out.push(b' ');
    }
    out.number(count as u64);
    out.push(b' ');
    out.add(one);
    if count != 1 {
        out.push(b's');
    }
    false
}

/// Such as `1 hour 30 minutes`.
fn say_length<const N: usize>(ms: u32, out: &mut Text<N>) {
    let seconds = ms / 1000;
    let first = say_one(seconds / 3600, b"hour", true, out);
    let first = say_one(seconds / 60 % 60, b"minute", first, out);
    say_one(seconds % 60, b"second", first, out);
}

/// Such as `9 hours ahead of UTC` or `the same as here`.
fn say_ahead(minutes: i32, of: &[u8], out: &mut Label) {
    if minutes == 0 {
        out.add(b"the same as ");
        out.add(of);
        return;
    }
    let by = minutes.unsigned_abs();
    let first = say_one(by / 60, b"hour", true, out);
    say_one(by % 60, b"minute", first, out);
    out.add(if minutes > 0 { b" ahead of " } else { b" behind " });
    out.add(of);
}

/// Such as `2 d 3 h` or `7 h 30 min`.
fn say_wait<const N: usize>(minutes: u32, out: &mut Text<N>) {
    let (days, hours, minutes) = (minutes / DAY, minutes / 60 % 24, minutes % 60);
    if days > 0 {
        out.number(days as u64);
        out.add(b" d ");
    }
    if days > 0 || hours > 0 {
        out.number(hours as u64);
        out.add(b" h");
    }
    if days == 0 {
        out.add(if hours > 0 { b" " } else { b"" });
        out.number(minutes as u64);
        out.add(b" min");
    }
}

fn say_days<const N: usize>(days: u32, out: &mut Text<N>) {
    const ALL: u32 = WEEK | WEEKEND;
    match days {
        0 => return out.add(b"Once"),
        WEEK => return out.add(b"Monday to Friday"),
        WEEKEND => return out.add(b"Weekends"),
        ALL => return out.add(b"Every day"),
        _ => {}
    }
    let (mut day, mut first) = (0, true);
    while day < 7 {
        if days & 1 << day != 0 {
            if !first {
                out.add(b", ");
            }
            first = false;
            out.add(day_name(day).bytes());
        }
        day += 1;
    }
}

// ---- Drawing ----

fn draw(state: &Desktop, slot: u32, page: Rect, p: &mut Painter) {
    let me = &state.apps.clock;
    let scale = p.scale;
    if me.tab == WORLD {
        tile::back(p, strip(scale, page, TOP, HERE));
    }
    let cards = match me.tab {
        WORLD => me.place_count,
        ALARM if me.editing == 0 => me.alarm_count,
        _ => 0,
    };
    let mut i = 0;
    while i < cards {
        tile::back(p, card(scale, page, me.tab, i));
        i += 1;
    }
    if me.tab == ALARM && me.editing != 0 {
        let mark = state.active == slot && state.window(slot).focus == 0 && state.caret_on();
        me.name.draw(p, &state.metrics, name_place(state, slot), mark);
    }
    if me.tab == TIMER && me.timer != SETTING {
        // How much of the time is left.
        let bar = strip(scale, page, TOP + 64, 6);
        let bar = bar.middle(min(bar.w, scale.px(360)), bar.h);
        let left = if me.timer == PAUSED { me.left } else { me.ends.wrapping_sub(state.ms) };
        let whole = max(me.length() as i32, 1);
        let left = limit(left as i32, 0, whole);
        let w = (bar.w as i64 * left as i64 / whole as i64) as i32;
        p.fill(bar, bar.h / 2, p.colour(Role::Outline));
        p.fill(Rect { w, ..bar }, bar.h / 2, p.look.accent());
    }
    texts(state, page, &mut |_: u32, area: Rect, look: Look, words: &[u8]| {
        p.text(look.face, area, look.align, words, p.colour(look.role));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alarm(at: u32, days: u32) -> Alarm {
        Alarm { at, days, on: 1, name: Text::new() }
    }

    #[test]
    fn an_alarm_comes_on_its_days_and_only_once() {
        // Friday 18 December 2026.
        let day = 20_805 * DAY;
        let mondays_and_fridays = alarm(7 * 60, 0b001_0001);
        let mut came = Vec::new();
        for now in day + 1..=day + 14 * DAY {
            if mondays_and_fridays.came(now - 1, now) {
                came.push(now - day);
            }
        }
        let at = |days: u32| days * DAY + 7 * 60;
        assert_eq!(came, [at(0), at(3), at(7), at(10)]);
        // Nothing is lost if the clock jumps, for example when summer time starts.
        assert!(alarm(150, 0).came(day + 119, day + 180));
        assert!(alarm(23 * 60, 0).came(day + 22 * 60, day + DAY + 60));
        assert!(!alarm(150, 0).came(day + 150, day + 180));
    }

    #[test]
    fn the_wait_ends_when_the_alarm_comes() {
        let day = 20_805 * DAY;
        for days in [0, 1, 0b100_0000, 0b001_0000, 127] {
            for at in [0, 7 * 60, DAY - 1] {
                for now in [day, day + 7 * 60, day + 7 * 60 - 1, day + DAY - 1] {
                    let alarm = alarm(at, days);
                    let wait = alarm.wait(now);
                    assert!(wait > 0 && wait <= 7 * DAY);
                    assert!(alarm.came(now + wait - 1, now + wait));
                    assert!((1..wait).all(|w| !alarm.came(now + w - 1, now + w)));
                }
            }
        }
    }

    #[test]
    fn times_in_words() {
        let words = |write: &dyn Fn(&mut Label)| {
            let mut out = Label::new();
            write(&mut out);
            String::from_utf8(out.bytes().to_vec()).unwrap()
        };
        assert_eq!(words(&|out| say_seconds(3909, out)), "1:05:09");
        assert_eq!(words(&|out| say_watch(9257, out)), "0:09.25");
        assert_eq!(words(&|out| say_length(5_401_000, out)), "1 hour 30 minutes 1 second");
        assert_eq!(words(&|out| say_length(7_200_000, out)), "2 hours");
        assert_eq!(words(&|out| say_ahead(-330, b"here", out)), "5 hours 30 minutes behind here");
        assert_eq!(words(&|out| say_ahead(60, b"UTC", out)), "1 hour ahead of UTC");
        assert_eq!(words(&|out| say_ahead(0, b"UTC", out)), "the same as UTC");
        assert_eq!(words(&|out| say_wait(2 * DAY + 185, out)), "2 d 3 h");
        assert_eq!(words(&|out| say_wait(450, out)), "7 h 30 min");
        assert_eq!(words(&|out| say_wait(5, out)), "5 min");
        assert_eq!(words(&|out| say_days(0b010_0101, out)), "Mon, Wed, Sat");
    }
}
