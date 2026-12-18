//! The form in Scheduled Tasks for making a task and for changing one.

use chos_services::clock::{Kind, When, write_minute};
use chos_services::text as plain;
use chos_shell::text::{Text, find_byte, lower, starts_with};

use super::{State, add_days, add_time, day_name, service_at, weekday};
use crate::control::{Label, MAIN, ON, OWN, Part, Ui, Widget};
use crate::draw::{Align, Painter};
use crate::font::Face;
use crate::form;
use crate::geom::{Rect, Scale, limit, max, min};
use crate::jobs::RUN;
use crate::orders::{self, add_word};
use crate::state::State as Desktop;
use crate::theme::Role;
use crate::toolbar;
use crate::words;
use crate::words::Words;

// The parts of the form.
pub const NAME: u32 = 20;
const DOES: u32 = 21;
pub const WHAT: u32 = 22;
const WHICH: u32 = 23;
const KIND: u32 = 24;
const EVERY: u32 = 25;
const DAY: u32 = 26;
const MONTH: u32 = 27;
const YEAR: u32 = 28;
const HOUR: u32 = 29;
const MINUTE: u32 = 30;
pub const SAVE: u32 = 31;
pub const CANCEL: u32 = 32;
/// The check boxes for the days, from Monday.
const WEEK: u32 = 40;
const SUNDAY: u32 = 46;
const LABELS: u32 = 50;

// What a task can do.
const COMMAND: u32 = 0;
const SERVICE: u32 = 1;
const REMIND: u32 = 2;
/// A part of the desktop, which the form cannot make or change.
const OWN_WORK: u32 = 3;

// When it can run.
const ONCE: u32 = 0;
const MINUTES: u32 = 1;
const HOURS: u32 = 2;
const DAILY: u32 = 3;
const WEEKLY: u32 = 4;
const MONTHLY: u32 = 5;
const AT_START: u32 = 6;
const KINDS: u32 = 7;

/// The longest command or reminder. A little is left for the words around it.
const WHAT_MAX: usize = 80;

const fn does_name(number: u32) -> Words {
    match number {
        COMMAND => words!("Run a command"),
        SERVICE => words!("Start a service"),
        REMIND => words!("Remind me"),
        _ => words!("A part of the desktop"),
    }
}

const fn kind_name(number: u32) -> Words {
    match number {
        ONCE => words!("Once"),
        MINUTES => words!("Every few minutes"),
        HOURS => words!("Every few hours"),
        DAILY => words!("Every day"),
        WEEKLY => words!("On some days of the week"),
        MONTHLY => words!("Every month"),
        _ => words!("When chos starts"),
    }
}

const fn most_between(kind: u32) -> i32 {
    if kind == MINUTES { 59 } else { 23 }
}

const fn has_time(kind: u32) -> bool {
    matches!(kind, ONCE | DAILY | WEEKLY | MONTHLY)
}

pub fn check(me: &State) -> Result<(), &'static str> {
    if me.does > OWN_WORK || me.kind >= KINDS || me.days > 0x7f {
        return Err("the form for a task has an unknown choice");
    }
    if me.open != 0 && !(1..=most_between(me.kind)).contains(&me.every) {
        return Err("the form for a task has an impossible number");
    }
    me.name.check()?;
    me.what.check()
}

// ---- Opening and closing ----

/// True if the form can show when a task runs. A file can say more than that.
pub fn can_edit(state: &Desktop, t: usize) -> bool {
    kind_of(&state.apps.jobs.engine().tasks[t].plan.when).is_some()
}

/// The choice in the form for a timetable, and the number that goes with it.
fn kind_of(when: &When) -> Option<(u32, i32)> {
    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 60 * MINUTE;
    match when.kind {
        Kind::Once => Some((ONCE, 1)),
        Kind::Every if when.every_ms.is_multiple_of(HOUR) && when.every_ms < 24 * HOUR => {
            Some((HOURS, (when.every_ms / HOUR) as i32))
        }
        Kind::Every if when.every_ms.is_multiple_of(MINUTE) && when.every_ms < HOUR => {
            Some((MINUTES, (when.every_ms / MINUTE) as i32))
        }
        Kind::Every | Kind::Event => None,
        Kind::Daily => Some((DAILY, 1)),
        Kind::Weekly => Some((WEEKLY, 1)),
        Kind::Monthly => Some((MONTHLY, 1)),
        Kind::Startup => Some((AT_START, 1)),
    }
}

/// The number in a part of a text. The text has only digits there.
fn digits(text: &[u8], from: usize, to: usize) -> i32 {
    let (mut value, mut i) = (0, from);
    while i < to && i < text.len() {
        value = value * 10 + text[i].wrapping_sub(b'0') as i32;
        i += 1;
    }
    value
}

/// Fills in a date and a time, in seconds of local time since 1970.
fn set_time(me: &mut State, local: i64) {
    let mut text = plain::Text::<32>::new();
    write_minute(local, &mut text);
    // Such as `2026-12-24 18:00`.
    let text = text.bytes();
    me.year = limit(digits(text, 0, 4), 2000, 2099);
    me.month = limit(digits(text, 5, 7), 1, 12);
    me.day = limit(digits(text, 8, 10), 1, 31);
    me.hour = limit(digits(text, 11, 13), 0, 23);
    me.minute = limit(digits(text, 14, 16), 0, 59);
}

pub fn open_new(state: &mut Desktop, slot: u32) {
    let first = service_at(state, 0);
    let apps = &mut state.apps;
    let engine = apps.jobs.engine();
    let now = engine.clock.local();
    let me = &mut apps.schedule;
    if let Some(i) = first {
        me.service = engine.services[i].about.name;
    }
    me.open = 1;
    me.old = 0;
    me.does = COMMAND;
    me.kind = DAILY;
    me.every = 1;
    // Monday to Friday.
    me.days = 0b11_1110;
    // The next full hour.
    set_time(me, (now / 3600 + 1) * 3600);
    me.name.set(b"");
    me.what.set(b"");
    let window = state.window_mut(slot);
    window.scroll = 0;
    window.focus = NAME;
}

pub fn open_old(state: &mut Desktop, slot: u32, t: usize) {
    open_new(state, slot);
    let apps = &mut state.apps;
    let task = &apps.jobs.engine().tasks[t];
    let me = &mut apps.schedule;
    me.old = 1;
    me.chosen = task.id;
    me.name.set(task.about.name.bytes());
    let when = task.plan.when;
    if let Some((kind, every)) = kind_of(&when) {
        me.kind = kind;
        me.every = every;
    }
    if when.kind == Kind::Once {
        set_time(me, when.at);
    } else if when.uses_clock() {
        me.hour = (when.second / 3600) as i32;
        me.minute = (when.second / 60 % 60) as i32;
    }
    if when.kind == Kind::Weekly {
        me.days = when.days;
    }
    if when.kind == Kind::Monthly {
        me.day = when.days as i32;
    }
    let command = task.about.options.bytes();
    if !task.plan.service.is_empty() {
        me.does = SERVICE;
        me.service = task.plan.service;
    } else if !plain::same(task.about.program.bytes(), RUN.bytes()) {
        me.does = OWN_WORK;
    } else if let Some(words) = reminder(command) {
        me.does = REMIND;
        me.what.set(words);
    } else {
        me.what.set(command);
    }
    state.window_mut(slot).focus = KIND;
}

/// The words of `notify '…'`, the way this form writes that command.
fn reminder(command: &[u8]) -> Option<&[u8]> {
    const START: usize = 8;
    let ours = command.len() > START
        && starts_with(command, b"notify '")
        && plain::ends_with(command, b"'");
    if !ours {
        return None;
    }
    let words = &command[START..command.len() - 1];
    if find_byte(words, b'\'') < words.len() { None } else { Some(words) }
}

pub fn close(state: &mut Desktop, slot: u32) {
    state.apps.schedule.open = 0;
    state.window_mut(slot).focus = 0;
}

// ---- Filling it in ----

pub fn set(state: &mut Desktop, id: u32, value: i32) {
    let number = value as u32;
    if id == WHICH {
        if let Some(i) = service_at(state, number) {
            state.apps.schedule.service = state.apps.jobs.engine().services[i].about.name;
        }
        return;
    }
    let me = &mut state.apps.schedule;
    match id {
        DOES => me.does = number,
        KIND => {
            me.kind = number;
            me.every = limit(me.every, 1, most_between(number));
        }
        EVERY => me.every = value,
        DAY => me.day = value,
        MONTH => me.month = value,
        YEAR => me.year = value,
        HOUR => me.hour = value,
        MINUTE => me.minute = value,
        WEEK..=SUNDAY => {
            let bit = 1 << weekday(id - WEEK);
            me.days = if value != 0 { me.days | bit } else { me.days & !bit };
        }
        _ => {}
    }
}

pub fn options(state: &Desktop, id: u32) -> u32 {
    match id {
        DOES => 3,
        KIND => KINDS,
        WHICH => state.apps.jobs.engine().installed().count_ones(),
        _ => 0,
    }
}

pub fn option(state: &Desktop, id: u32, number: u32, out: &mut Label) {
    match id {
        DOES => out.add(does_name(number).bytes()),
        KIND => out.add(kind_name(number).bytes()),
        _ => {
            if let Some(i) = service_at(state, number) {
                out.add(state.apps.jobs.engine().services[i].about.name.bytes());
            }
        }
    }
}

/// What has to be filled in before this can be saved, and where. The engine checks the rest.
fn missing(me: &State) -> Option<(Words, u32)> {
    if me.name.bytes().is_empty() {
        return Some((words!("Give the task a name first."), NAME));
    }
    let has_text = me.does == COMMAND || me.does == REMIND;
    if has_text && me.what.bytes().is_empty() {
        let text = if me.does == REMIND {
            words!("Write what to remind you of first.")
        } else {
            words!("Write the command first.")
        };
        return Some((text, WHAT));
    }
    if has_text && me.what.bytes().len() > WHAT_MAX {
        return Some((words!("This is too long. There is room for 80 letters."), WHAT));
    }
    if me.kind == WEEKLY && me.days == 0 {
        return Some((words!("Choose at least one day."), WEEK));
    }
    None
}

// ---- Saving ----

/// Puts everything in one `schtasks` command and runs that.
pub fn save(state: &mut Desktop, slot: u32) {
    if let Some((text, part)) = missing(&state.apps.schedule) {
        state.notice(text.bytes());
        state.window_mut(slot).focus = part;
        return;
    }
    let me = &state.apps.schedule;
    let mut name = Text::<40>::new();
    let typed = me.name.bytes();
    let mut i = 0;
    while i < typed.len() {
        // Names have no spaces or capitals, so that they are easy to type in the Terminal.
        name.push(if typed[i] == b' ' { b'-' } else { lower(typed[i]) });
        i += 1;
    }
    let mut line = Text::<500>::new();
    line.add(b"schtasks ");
    line.add(if me.old != 0 { b"/change" } else { b"/create" });
    line.add(b" /tn");
    add_word(name.bytes(), &mut line);
    if me.does != OWN_WORK {
        let mut command = Text::<200>::new();
        write_command(me, &mut command);
        line.add(b" /tr");
        add_word(command.bytes(), &mut line);
    }
    write_schedule(me, &mut line);
    if !orders::act(state, line.bytes()) {
        return;
    }
    close(state, slot);
    let engine = state.apps.jobs.engine();
    if let Some(t) = engine.find_task(name.bytes()) {
        state.apps.schedule.chosen = engine.tasks[t].id;
    }
}

fn write_command(me: &State, out: &mut Text<200>) {
    let words = me.what.bytes();
    match me.does {
        SERVICE => {
            out.add(b"net start ");
            out.add(me.service.bytes());
        }
        REMIND => {
            // Between these quotes the command line changes nothing, such as the $ in $20.
            out.add(b"notify '");
            let mut i = 0;
            while i < words.len() {
                if words[i] == b'\'' {
                    out.add(b"\xe2\x80\x99"); // ’
                } else {
                    out.push(words[i]);
                }
                i += 1;
            }
            out.push(b'\'');
        }
        _ => out.add(words),
    }
}

/// The words for `schtasks` that say when.
fn write_schedule(me: &State, line: &mut Text<500>) {
    let kind = match me.kind {
        ONCE => words!("once"),
        MINUTES => words!("minute"),
        HOURS => words!("hourly"),
        DAILY => words!("daily"),
        WEEKLY => words!("weekly"),
        MONTHLY => words!("monthly"),
        _ => words!("onstart"),
    };
    line.add(b" /sc ");
    line.add(kind.bytes());
    match me.kind {
        MINUTES | HOURS => {
            line.add(b" /mo ");
            line.number(me.every as u64);
        }
        ONCE => {
            line.add(b" /sd ");
            line.number_right(me.year as u64, 4, b'0');
            line.push(b'-');
            line.number_right(me.month as u64, 2, b'0');
            line.push(b'-');
            line.number_right(me.day as u64, 2, b'0');
        }
        WEEKLY => {
            line.add(b" /d ");
            add_days(me.days, words!(","), line);
        }
        MONTHLY => {
            line.add(b" /d ");
            line.number(me.day as u64);
        }
        _ => {}
    }
    if has_time(me.kind) {
        line.add(b" /st ");
        add_time((me.hour * 3600 + me.minute * 60) as u32, line);
    }
}

// ---- Where things are ----

const ROWS: i32 = 6;

/// A row of the form, without its label.
fn row(scale: Scale, body: Rect, number: i32) -> Rect {
    let (pad, label) = (scale.px(16), scale.px(112));
    let y = body.y + scale.px(14) + number * scale.px(42);
    let left = body.x + pad + label;
    Rect::new(left, y, max(body.right() - pad - left, 0), scale.px(32))
}

/// A row for something that does not get better with more room.
fn narrow(scale: Scale, body: Rect, number: i32) -> Rect {
    let row = row(scale, body, number);
    Rect { w: min(row.w, scale.px(280)), ..row }
}

fn label_place(scale: Scale, body: Rect, number: i32) -> Rect {
    Rect { x: body.x + scale.px(16), w: scale.px(106), ..row(scale, body, number) }
}

/// One of the number boxes in a row.
fn number_place(scale: Scale, row: Rect, number: i32) -> Rect {
    let w = scale.px(112);
    Rect { x: row.x + number * (w + scale.px(8)), w, ..row }
}

/// What stands in front of a row. Empty if the row is not there.
fn label(me: &State, number: i32) -> Words {
    match number {
        0 => words!("Name"),
        1 => words!("What to do"),
        2 => match me.does {
            COMMAND => words!("Command"),
            SERVICE => words!("Service"),
            REMIND => words!("Remind me of"),
            _ => words!(""),
        },
        3 => words!("When"),
        5 if me.kind == DAILY => words!(""),
        4 => match me.kind {
            DAILY => words!("Time"),
            ONCE => words!("Day and month"),
            MINUTES => words!("Minutes"),
            HOURS => words!("Hours"),
            WEEKLY => words!("Days"),
            MONTHLY => words!("Day"),
            _ => words!(""),
        },
        _ if has_time(me.kind) => words!("Time"),
        _ => words!(""),
    }
}

// ---- Drawing ----

pub fn parts(state: &Desktop, body: Rect, foot: Rect, ui: &mut Ui) {
    let me = &state.apps.schedule;
    let mut i = 0;
    while i < ROWS {
        let name = label(me, i);
        if !name.bytes().is_empty() {
            let place = label_place(state.scale(), body, i);
            ui.add(Part::new(Widget::Note, LABELS + i as u32, place).with(OWN), name);
        }
        i += 1;
    }
    controls(state, body, foot, ui);
}

/// What can be filled in, from top to bottom, and the two buttons.
fn controls(state: &Desktop, body: Rect, foot: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.schedule;
    if me.old != 0 {
        // Another name would be another task.
        ui.add(Part::new(Widget::Note, NAME, row(scale, body, 0)), me.name.bytes());
    } else {
        let part = Part::new(Widget::Field, NAME, narrow(scale, body, 0)).with(OWN);
        ui.add_with(part, b"Name", me.name.bytes());
    }
    let place = narrow(scale, body, 1);
    if me.does == OWN_WORK {
        ui.add(Part::new(Widget::Note, DOES, place), does_name(OWN_WORK));
    } else {
        let part = Part::new(Widget::Choice, DOES, place).value(me.does as i32, 0, 2, 1);
        ui.add_with(part, b"What to do", does_name(me.does).bytes());
    }
    if me.does == SERVICE {
        let part = Part::new(Widget::Choice, WHICH, narrow(scale, body, 2));
        let part = part.value(service_number(state), 0, 63, 1);
        ui.add_with(part, b"Service", me.service.bytes());
    } else if me.does != OWN_WORK {
        let part = Part::new(Widget::Field, WHAT, row(scale, body, 2)).with(OWN);
        ui.add_with(part, label(me, 2).bytes(), me.what.bytes());
    }
    let part = Part::new(Widget::Choice, KIND, narrow(scale, body, 3));
    let part = part.value(me.kind as i32, 0, KINDS as i32 - 1, 1);
    ui.add_with(part, b"When", kind_name(me.kind).bytes());
    timetable(state, body, ui);
    let save = Part::new(Widget::Button, SAVE, toolbar::from_right(scale, foot, 100, 1)).with(MAIN);
    ui.add(save, words!("Save"));
    ui.add(
        Part::new(Widget::Button, CANCEL, toolbar::from_right(scale, foot, 100, 0)),
        words!("Cancel"),
    );
}

/// The last two rows, which depend on the kind of timetable.
fn timetable(state: &Desktop, body: Rect, ui: &mut Ui) {
    let scale = state.scale();
    let me = &state.apps.schedule;
    let line = row(scale, body, 4);
    let at = |number: i32| number_place(scale, line, number);
    match me.kind {
        MINUTES => number(ui, EVERY, at(0), words!("Minutes between"), [me.every, 1, 59]),
        HOURS => number(ui, EVERY, at(0), words!("Hours between"), [me.every, 1, 23]),
        MONTHLY => number(ui, DAY, at(0), words!("Day of the month"), [me.day, 1, 31]),
        ONCE => {
            number(ui, DAY, at(0), words!("Day"), [me.day, 1, 31]);
            number(ui, MONTH, at(1), words!("Month"), [me.month, 1, 12]);
            number(ui, YEAR, at(2), words!("Year"), [me.year, 2000, 2099]);
        }
        WEEKLY => {
            let mut i = 0;
            while i < 7 {
                let w = scale.px(62);
                let place = Rect { x: line.x + i as i32 * w, w, ..line };
                let on = me.days >> weekday(i) & 1 != 0;
                let part = Part::new(Widget::CheckBox, WEEK + i, place).when(on, ON);
                ui.add(part, day_name(weekday(i)));
                i += 1;
            }
        }
        _ => {}
    }
    if has_time(me.kind) {
        // Without anything in between, the time comes right below.
        let line = row(scale, body, if me.kind == DAILY { 4 } else { 5 });
        let (first, second) = (number_place(scale, line, 0), number_place(scale, line, 1));
        number(ui, HOUR, first, words!("Hour"), [me.hour, 0, 23]);
        number(ui, MINUTE, second, words!("Minute"), [me.minute, 0, 59]);
    }
}

/// A number box. `value` is the value, the smallest and the largest.
fn number(ui: &mut Ui, id: u32, place: Rect, name: Words, value: [i32; 3]) {
    let mut text = Label::new();
    if id == HOUR || id == MINUTE {
        text.number_right(value[0] as u64, 2, b'0');
    }
    let part = Part::new(Widget::Number, id, place).value(value[0], value[1], value[2], 1);
    ui.add_with(part, name.bytes(), text.bytes());
}

/// Which choice the service in the form is.
fn service_number(state: &Desktop) -> i32 {
    let wanted = state.apps.schedule.service;
    let mut i = 0;
    while let Some(service) = service_at(state, i) {
        let name = &state.apps.jobs.engine().services[service].about.name;
        if plain::same(name.bytes(), wanted.bytes()) {
            return i as i32;
        }
        i += 1;
    }
    0
}

pub fn draw(state: &Desktop, slot: u32, body: Rect, foot: Rect, p: &mut Painter) {
    let me = &state.apps.schedule;
    let mut i = 0;
    while i < ROWS {
        let place = label_place(p.scale, body, i);
        p.text(Face::Body, place, Align::Left, label(me, i), p.colour(Role::Quiet));
        i += 1;
    }
    if me.old == 0 {
        let area = narrow(p.scale, body, 0);
        form::draw(state, slot, NAME, &me.name, area, words!("Such as tea-break"), p);
    }
    if me.does == COMMAND || me.does == REMIND {
        let hint = if me.does == REMIND {
            words!("Such as water the plants")
        } else {
            words!("Such as echo hello >> diary.txt")
        };
        form::draw(state, slot, WHAT, &me.what, row(p.scale, body, 2), hint, p);
    }
    controls(state, body, foot, &mut Ui::paint(p, state.pressed_in(slot)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_is_known_by_its_command() {
        assert_eq!(reminder(b"notify 'Tea is ready'"), Some(b"Tea is ready".as_slice()));
        assert_eq!(reminder(b"notify Tea"), None);
        assert_eq!(reminder(b"notify 'Tea' 'is ready'"), None);
        assert_eq!(reminder(b"notify '"), None);
        // The command line would put something else in place of the last word.
        assert_eq!(reminder(b"notify \"Good morning, $USER\""), None);
    }
}
