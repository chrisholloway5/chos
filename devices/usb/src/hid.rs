//! Keyboards, mice, tablets, touchscreens and media buttons.
//!
//! Each device describes the layout of its own reports. This reads that
//! description, keeps the parts we understand, and turns reports into events.
//!
//! Written from the public specifications "Device Class Definition for Human
//! Interface Devices", version 1.11, and "HID Usage Tables".

use crate::news::{Event, Id, News, Press};

const FIELDS: usize = 48;
const REPORTS: usize = 16;
const USAGES: usize = 16;
const NESTING: usize = 4;
/// Values we look at in all reports together. Keyboards have a few hundred. Without
/// a limit, a device could make each of its reports take very long.
const VALUES: u32 = 2_048;
const MEDIA: usize = 4;
/// Longest report we accept, in bits, with room left for its number.
const MAX_BITS: u32 = 1023 * 8;
const NO_FIELD: u16 = u16::MAX;
pub(crate) const MAX_LIGHT_REPORT: usize = 64;

// Usage pages and usages.
const DESKTOP: u32 = 0x01;
const KEYBOARD: u32 = 0x07;
const LIGHTS: u32 = 0x08;
const BUTTONS: u32 = 0x09;
const CONSUMER: u32 = 0x0c;
const TOUCH: u32 = 0x0d;
const X: u32 = DESKTOP << 16 | 0x30;
const Y: u32 = DESKTOP << 16 | 0x31;
const WHEEL: u32 = DESKTOP << 16 | 0x38;
const POWER: u32 = DESKTOP << 16 | 0x81;
const WAKE: u32 = DESKTOP << 16 | 0x83;
const PAN: u32 = CONSUMER << 16 | 0x238;
const TIP: u32 = TOUCH << 16 | 0x42;

/// "Too many keys at once": the keyboard no longer knows which are down.
const TOO_MANY_KEYS: u32 = 1;
const FIRST_MODIFIER: u32 = 0xe0;
const LAST_MODIFIER: u32 = 0xe7;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Each value is the number of a pressed key.
    KeyList,
    /// One bit for each key.
    KeyBits,
    MediaList,
    MediaBits,
    /// Pressed when the value equals `min`.
    MediaValue,
    ButtonBits,
    X,
    Y,
    Wheel,
    Pan,
}

/// One part of a report.
#[derive(Clone, Copy)]
struct Field {
    kind: Kind,
    report: u8,
    /// Size of one value, and how many there are.
    bits: u8,
    count: u16,
    /// Where it starts, in bits.
    at: u16,
    relative: bool,
    usage: u32,
    min: i32,
    max: i32,
}

#[derive(Clone, Copy)]
struct Report {
    number: u8,
    /// Length in bits, without the number.
    input: u32,
    output: u32,
}

/// What reading a description came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Good,
    /// It is in order, but nothing in it is for us.
    Nothing,
    Broken,
}

pub(crate) struct Hid {
    /// Device number, or `FREE`.
    pub owner: u8,
    pub interface: u8,
    /// The device also knows the fixed start-up layout: 1 keyboard, 2 mouse.
    pub simple: u8,
    pub description_len: u16,
    /// The lights now shown.
    pub lit: u8,
    fields: [Field; FIELDS],
    field_count: usize,
    value_count: u32,
    reports: [Report; REPORTS],
    report_count: usize,
    numbered: bool,
    // What each report last said, and what we have told others.
    keys: [[u32; 8]; REPORTS],
    keys_told: [u32; 8],
    buttons: [u32; REPORTS],
    buttons_told: u32,
    media: [[u32; MEDIA]; REPORTS],
    place: [u16; 2],
    lights_report: u8,
    lights_at: [u16; 3],
}

/// An entry that belongs to no device.
pub(crate) const FREE: u8 = u8::MAX;

#[derive(Clone, Copy)]
struct Global {
    page: u32,
    min: i32,
    max: i32,
    /// `max` read as a number without a sign.
    max_plain: i32,
    size: u32,
    count: u32,
    number: u8,
}

impl Hid {
    pub const EMPTY: Hid = Hid {
        owner: FREE,
        interface: 0,
        simple: 0,
        description_len: 0,
        lit: 0,
        fields: [Field {
            kind: Kind::X,
            report: 0,
            bits: 0,
            count: 0,
            at: 0,
            relative: false,
            usage: 0,
            min: 0,
            max: 0,
        }; FIELDS],
        field_count: 0,
        value_count: 0,
        reports: [Report { number: 0, input: 0, output: 0 }; REPORTS],
        report_count: 0,
        numbered: false,
        keys: [[0; 8]; REPORTS],
        keys_told: [0; 8],
        buttons: [0; REPORTS],
        buttons_told: 0,
        media: [[0; MEDIA]; REPORTS],
        place: [0; 2],
        lights_report: 0,
        lights_at: [NO_FIELD; 3],
    };

    /// Frees this entry for another device. Call `let_go` first.
    pub fn clear(&mut self) {
        self.owner = FREE;
        self.simple = 0;
        self.lit = 0;
        self.place = [0; 2];
        self.forget_layout();
    }

    fn forget_layout(&mut self) {
        self.field_count = 0;
        self.value_count = 0;
        self.report_count = 0;
        self.numbered = false;
        self.lights_at = [NO_FIELD; 3];
    }

    /// Reads a device's description of its reports.
    pub fn learn(&mut self, text: &[u8]) -> Layout {
        self.forget_layout();
        let mut global =
            Global { page: 0, min: 0, max: 0, max_plain: 0, size: 0, count: 0, number: 0 };
        let mut saved = [global; NESTING];
        let mut saved_count = 0;
        let mut names = Names { list: [[0; 2]; USAGES], count: 0, page: 0 };
        let mut name_min = 0;
        // The outermost collection says what the device is: mouse, keyboard...
        let (mut depth, mut app, mut app_depth) = (0u32, 0u32, 0u32);

        let mut at = 0;
        while at < text.len() {
            let head = text[at];
            if head == 0xfe {
                // A long item. None are in use, so step over it.
                let Some(&len) = text.get(at + 1) else { return Layout::Broken };
                at += 3 + len as usize;
                continue;
            }
            let len = if head & 3 == 3 { 4 } else { (head & 3) as usize };
            if at + 1 + len > text.len() {
                return Layout::Broken;
            }
            let mut value = 0u32;
            let mut i = 0;
            while i < len {
                value |= (text[at + 1 + i] as u32) << (8 * i);
                i += 1;
            }
            at += 1 + len;
            let signed = match len {
                1 => value as u8 as i8 as i32,
                2 => value as u16 as i16 as i32,
                _ => value as i32,
            };

            match head & 0xfc {
                // Main items: these use up the names collected before them.
                0x80 | 0x90 => {
                    names.page = global.page;
                    if self.add(&global, &names, value, app, head & 0xfc == 0x80) == Layout::Broken
                    {
                        return Layout::Broken;
                    }
                }
                0xa0 => {
                    depth += 1;
                    if depth > 32 {
                        return Layout::Broken;
                    }
                    if value & 0xff == 1 && app == 0 && names.count > 0 {
                        names.page = global.page;
                        app = names.range(0)[0];
                        app_depth = depth;
                    }
                }
                0xc0 => {
                    if depth == 0 {
                        return Layout::Broken;
                    }
                    if depth == app_depth {
                        app = 0;
                        app_depth = 0;
                    }
                    depth -= 1;
                }
                // Global items: these stay until changed.
                0x04 => global.page = value & 0xffff,
                0x14 => global.min = signed,
                0x24 => {
                    global.max = signed;
                    global.max_plain = value as i32;
                }
                0x74 => global.size = value,
                0x84 => {
                    if value == 0 || value > 255 {
                        return Layout::Broken;
                    }
                    global.number = value as u8;
                    self.numbered = true;
                }
                0x94 => global.count = value,
                0xa4 => {
                    if saved_count == NESTING {
                        return Layout::Broken;
                    }
                    saved[saved_count] = global;
                    saved_count += 1;
                }
                0xb4 => {
                    if saved_count == 0 {
                        return Layout::Broken;
                    }
                    saved_count -= 1;
                    global = saved[saved_count];
                }
                // Local items: names for the values in the next main item.
                0x08 | 0x18 | 0x28 => {
                    // A name of 4 bytes carries its own page.
                    let name = if len == 4 { value } else { value & 0xffff };
                    if head & 0xfc == 0x18 {
                        name_min = name;
                    } else if names.count < USAGES {
                        let first = if head & 0xfc == 0x28 { name_min } else { name };
                        if name >= first {
                            names.list[names.count] = [first, name];
                            names.count += 1;
                        }
                    }
                }
                _ => {}
            }
            if head & 0x0c == 0 {
                names.count = 0;
                name_min = 0;
            }
        }
        if self.field_count == 0 { Layout::Nothing } else { Layout::Good }
    }

    /// Adds one input or output item.
    fn add(&mut self, g: &Global, names: &Names, flags: u32, app: u32, input: bool) -> Layout {
        let mut report = 0;
        while report < self.report_count && self.reports[report].number != g.number {
            report += 1;
        }
        if report == self.report_count {
            if report == REPORTS {
                return Layout::Broken;
            }
            self.reports[report] = Report { number: g.number, input: 0, output: 0 };
            self.report_count += 1;
        }
        if g.size > MAX_BITS || g.count > MAX_BITS {
            return Layout::Broken;
        }
        let entry = &mut self.reports[report];
        let total = if input { &mut entry.input } else { &mut entry.output };
        let start = *total;
        *total += g.size * g.count;
        if *total > MAX_BITS {
            return Layout::Broken;
        }
        // Padding, or values of a size that is not a number.
        if flags & 1 != 0 || g.size == 0 || g.size > 32 || g.count == 0 {
            return Layout::Nothing;
        }

        // Many devices write 255 in one byte, which reads as -1.
        let max = if g.min >= 0 && g.max < g.min { g.max_plain } else { g.max };
        let mut field = Field {
            kind: Kind::X,
            report: report as u8,
            bits: g.size as u8,
            count: g.count as u16,
            at: start as u16,
            relative: flags & 4 != 0,
            usage: 0,
            min: g.min,
            max,
        };
        let is_list = flags & 2 == 0;
        if !input {
            if !is_list && g.size == 1 {
                self.add_lights(&field, names);
            }
            return Layout::Good;
        }
        if is_list {
            self.add_list(field, names);
            return Layout::Good;
        }

        let mut done = 0;
        let mut i = 0;
        while i < names.count && done < g.count {
            let [first, last] = names.range(i);
            let count = (last - first).saturating_add(1).min(g.count - done);
            field.at = (start + done * g.size) as u16;
            field.count = count as u16;
            field.usage = first;
            self.add_values(field, app);
            done += count;
            i += 1;
        }
        Layout::Good
    }

    /// Values that each name a pressed key or button.
    fn add_list(&mut self, mut field: Field, names: &Names) {
        if names.count == 0 {
            return;
        }
        let [first, last] = names.range(0);
        field.usage = first;
        if first >> 16 == KEYBOARD {
            field.kind = Kind::KeyList;
            self.keep(field);
        } else if first >> 16 == CONSUMER || is_media(first) {
            if names.count == 1 && last != first {
                field.kind = Kind::MediaList;
                self.keep(field);
                return;
            }
            // Separate names: the value says which one of them is pressed.
            field.kind = Kind::MediaValue;
            let mut i = 0;
            while i < names.count {
                field.usage = names.range(i)[0];
                self.keep(field);
                field.min = field.min.saturating_add(1);
                i += 1;
            }
        }
    }

    /// Values in a fixed place, named one after the other.
    fn add_values(&mut self, mut field: Field, app: u32) {
        // A game controller has an X and a Y too, but must not move the pointer.
        let pointer = matches!(
            app,
            0x1_0001 | 0x1_0002 | 0xd_0001 | 0xd_0002 | 0xd_0004 // pointer, mouse, pens, touch
        );
        let usage = field.usage;
        if usage >> 16 == KEYBOARD {
            field.kind = Kind::KeyBits;
            self.keep(field);
        } else if usage >> 16 == BUTTONS && pointer {
            field.kind = Kind::ButtonBits;
            self.keep(field);
        } else if usage == TIP && pointer {
            field.kind = Kind::ButtonBits;
            field.usage = BUTTONS << 16 | 1;
            field.count = 1;
            self.keep_first(field);
        } else if usage == PAN {
            field.kind = Kind::Pan;
            field.count = 1;
            self.keep_first(field);
        } else if is_media(usage) {
            field.kind = Kind::MediaBits;
            self.keep(field);
        } else if usage >> 16 == DESKTOP && pointer {
            // X and Y can come as a range, so look at each name.
            let (start, count) = (field.at as u32, (field.count as u32).min(16));
            field.count = 1;
            let mut i = 0;
            while i < count {
                field.at = (start + i * field.bits as u32) as u16;
                field.kind = match usage + i {
                    X => Kind::X,
                    Y => Kind::Y,
                    WHEEL => Kind::Wheel,
                    _ => Kind::KeyBits,
                };
                if field.kind != Kind::KeyBits {
                    self.keep_first(field);
                }
                i += 1;
            }
        }
    }

    fn keep(&mut self, field: Field) {
        let values = self.value_count + field.count as u32;
        if self.field_count < FIELDS && values <= VALUES {
            self.fields[self.field_count] = field;
            self.field_count += 1;
            self.value_count = values;
        }
    }

    /// A touchscreen lists a position for every finger. The first finger counts.
    fn keep_first(&mut self, field: Field) {
        let mut i = 0;
        while i < self.field_count {
            let other = &self.fields[i];
            if other.kind == field.kind && other.report == field.report {
                return;
            }
            i += 1;
        }
        self.keep(field);
    }

    fn add_lights(&mut self, field: &Field, names: &Names) {
        let end = field.at as u32 + field.count as u32;
        let mut at = field.at as u32;
        let mut i = 0;
        while i < names.count {
            let [first, last] = names.range(i);
            let mut light = 0;
            while light < 3 {
                let name = LIGHTS << 16 | (light as u32 + 1);
                if name >= first && name <= last {
                    let place = at.saturating_add(name - first);
                    if place < end {
                        self.lights_at[light] = place as u16;
                        self.lights_report = field.report;
                    }
                }
                light += 1;
            }
            at = at.saturating_add(last - first).saturating_add(1);
            i += 1;
        }
    }

    pub fn has_lights(&self) -> bool {
        self.lights_at[0] != NO_FIELD
            || self.lights_at[1] != NO_FIELD
            || self.lights_at[2] != NO_FIELD
    }

    /// Makes the report that sets the lights. Gives its number and length, or a
    /// length of 0 if it would be too long.
    pub fn light_report(&self, lights: u8, out: &mut [u8; MAX_LIGHT_REPORT]) -> (u8, usize) {
        let report = &self.reports[self.lights_report as usize % REPORTS];
        let first = self.numbered as usize;
        let len = report.output.div_ceil(8) as usize + first;
        if len > MAX_LIGHT_REPORT {
            return (report.number, 0);
        }
        *out = [0; MAX_LIGHT_REPORT];
        if self.numbered {
            out[0] = report.number;
        }
        let mut light = 0;
        while light < 3 {
            let at = self.lights_at[light] as usize;
            let byte = first + at / 8;
            if byte < len && lights >> light & 1 != 0 {
                out[byte] |= 1 << (at % 8);
            }
            light += 1;
        }
        (report.number, len)
    }

    /// The longest report it can send, in bytes.
    pub fn longest(&self) -> u32 {
        let mut most = 0;
        let mut i = 0;
        while i < self.report_count {
            most = most.max(self.reports[i].input);
            i += 1;
        }
        most.div_ceil(8) + self.numbered as u32
    }

    /// Turns one report into events.
    pub fn report(&mut self, bytes: &[u8], id: Id, news: &mut News) {
        let mut report = 0;
        let mut body = bytes;
        if self.numbered {
            let Some((&number, rest)) = bytes.split_first() else { return };
            while report < self.report_count && self.reports[report].number != number {
                report += 1;
            }
            body = rest;
        }
        // A report that is cut short would look as if keys were let go.
        if report >= self.report_count || (body.len() as u32) * 8 < self.reports[report].input {
            return;
        }

        let mut keys = [0u32; 8];
        let mut buttons = 0u32;
        let mut media = [0u32; MEDIA];
        let mut media_count = 0;
        let mut lost_keys = false;
        let (mut x, mut y, mut wheel, mut pan) = (0, 0, 0, 0);
        let mut place = self.place;

        let mut i = 0;
        while i < self.field_count {
            let field = self.fields[i];
            i += 1;
            if field.report as usize != report {
                continue;
            }
            let mut n = 0;
            while n < field.count as u32 {
                let value = read(body, field.at as u32 + n * field.bits as u32, &field);
                let inside = value >= field.min && value <= field.max;
                // The key or button this value says is pressed, or 0.
                let pressed = match field.kind {
                    Kind::KeyBits | Kind::MediaBits | Kind::ButtonBits if value != 0 => {
                        field.usage.wrapping_add(n)
                    }
                    Kind::KeyList | Kind::MediaList if inside => {
                        field.usage.wrapping_add(value.wrapping_sub(field.min) as u32)
                    }
                    Kind::MediaValue if value == field.min => field.usage,
                    _ => 0,
                };
                n += 1;
                let low = pressed & 0xffff;
                match field.kind {
                    Kind::KeyList if low == TOO_MANY_KEYS => lost_keys = true,
                    Kind::KeyBits | Kind::KeyList => {
                        if (4..=LAST_MODIFIER).contains(&low) {
                            keys[low as usize / 32] |= 1 << (low % 32);
                        }
                    }
                    Kind::ButtonBits => {
                        if (1..=32).contains(&low) {
                            buttons |= 1 << (low - 1);
                        }
                    }
                    Kind::MediaBits | Kind::MediaList | Kind::MediaValue => {
                        if is_media(pressed) && media_count < MEDIA {
                            media[media_count] = pressed;
                            media_count += 1;
                        }
                    }
                    Kind::X if field.relative => x = value,
                    Kind::Y if field.relative => y = value,
                    // A value outside the limits means "no position now".
                    Kind::X if inside => place[0] = scale(value, &field),
                    Kind::Y if inside => place[1] = scale(value, &field),
                    Kind::X | Kind::Y => {}
                    Kind::Wheel => wheel = value,
                    Kind::Pan => pan = value,
                }
            }
        }

        if x != 0 || y != 0 {
            news.push(Event::Move { id, x, y });
        }
        if place != self.place {
            self.place = place;
            news.push(Event::Place { id, x: place[0], y: place[1] });
        }
        self.buttons[report] = buttons;
        self.tell_buttons(id, news);
        if wheel != 0 || pan != 0 {
            news.push(Event::Scroll { id, up: wheel, right: pan });
        }
        if !lost_keys {
            self.keys[report] = keys;
            self.tell_keys(id, news);
        }
        self.tell_media(report, media, id, news);
    }

    /// Lets go of everything that is still pressed, because the device is gone.
    pub fn let_go(&mut self, id: Id, news: &mut News) {
        let mut report = 0;
        while report < REPORTS {
            self.keys[report] = [0; 8];
            self.buttons[report] = 0;
            self.tell_media(report, [0; MEDIA], id, news);
            report += 1;
        }
        self.tell_keys(id, news);
        self.tell_buttons(id, news);
    }

    fn tell_keys(&mut self, id: Id, news: &mut News) {
        let mut now = [0u32; 8];
        let mut same = true;
        let mut i = 0;
        while i < 8 {
            let mut report = 0;
            while report < self.report_count {
                now[i] |= self.keys[report][i];
                report += 1;
            }
            same &= now[i] == self.keys_told[i];
            i += 1;
        }
        if same {
            return;
        }
        // Shift goes down before other keys and comes up after them. Otherwise
        // Shift and A in one report would give a small "a".
        self.tell_range(&now, FIRST_MODIFIER, LAST_MODIFIER, true, id, news);
        self.tell_range(&now, 0, FIRST_MODIFIER - 1, false, id, news);
        self.tell_range(&now, 0, FIRST_MODIFIER - 1, true, id, news);
        self.tell_range(&now, FIRST_MODIFIER, LAST_MODIFIER, false, id, news);
    }

    fn tell_range(
        &mut self,
        now: &[u32; 8],
        first: u32,
        last: u32,
        down: bool,
        id: Id,
        news: &mut News,
    ) {
        let mut key = first;
        while key <= last {
            let (word, bit) = (key as usize / 32, 1 << (key % 32));
            let is = now[word] & bit != 0;
            if is == down && is != (self.keys_told[word] & bit != 0) {
                self.keys_told[word] ^= bit;
                news.push(Event::Key { id, key: key as u8, press: Press::of(down) });
            }
            key += 1;
        }
    }

    fn tell_buttons(&mut self, id: Id, news: &mut News) {
        let mut now = 0;
        let mut report = 0;
        while report < self.report_count {
            now |= self.buttons[report];
            report += 1;
        }
        let mut changed = now ^ self.buttons_told;
        while changed != 0 {
            let bit = changed.trailing_zeros();
            changed &= changed - 1;
            news.push(Event::Button {
                id,
                button: bit as u8 + 1,
                press: Press::of(now >> bit & 1 != 0),
            });
        }
        self.buttons_told = now;
    }

    fn tell_media(&mut self, report: usize, now: [u32; MEDIA], id: Id, news: &mut News) {
        let before = self.media[report];
        let mut i = 0;
        while i < MEDIA {
            if before[i] != 0 && !has(&now, before[i], MEDIA) && !has(&before, before[i], i) {
                news.push(Event::Media { id, button: before[i], press: Press::Up });
            }
            i += 1;
        }
        i = 0;
        while i < MEDIA {
            if now[i] != 0 && !has(&before, now[i], MEDIA) && !has(&now, now[i], i) {
                news.push(Event::Media { id, button: now[i], press: Press::Down });
            }
            i += 1;
        }
        self.media[report] = now;
    }
}

/// Is `usage` among the first `count` of these?
fn has(list: &[u32; MEDIA], usage: u32, count: usize) -> bool {
    let mut i = 0;
    while i < count && i < MEDIA {
        if list[i] == usage {
            return true;
        }
        i += 1;
    }
    false
}

/// The names given to the values of one item, as ranges.
struct Names {
    list: [[u32; 2]; USAGES],
    count: usize,
    page: u32,
}

impl Names {
    fn range(&self, index: usize) -> [u32; 2] {
        let [first, last] = self.list[index];
        let first = with_page(first, self.page);
        [first, with_page(last, self.page).max(first)]
    }
}

fn with_page(usage: u32, page: u32) -> u32 {
    if usage >> 16 == 0 { page << 16 | usage } else { usage }
}

fn is_media(usage: u32) -> bool {
    (usage >> 16 == CONSUMER && usage & 0xffff != 0) || (POWER..=WAKE).contains(&usage)
}

/// Turns a position between the field's limits into one from 0 to 65,535.
fn scale(value: i32, field: &Field) -> u16 {
    let span = field.max as i64 - field.min as i64;
    if span <= 0 { 0 } else { ((value as i64 - field.min as i64) * 65_535 / span) as u16 }
}

/// One value from a report.
fn read(body: &[u8], at: u32, field: &Field) -> i32 {
    let bits = field.bits as u32;
    let mut value = 0u32;
    let mut i = 0;
    while i < bits {
        let place = at + i;
        let byte = match body.get(place as usize / 8) {
            Some(&byte) => byte as u32,
            None => 0,
        };
        // Take as many bits from this byte as it has for us.
        let take = (8 - place % 8).min(bits - i);
        value |= (byte >> (place % 8) & ((1 << take) - 1)) << i;
        i += take;
    }
    if field.min < 0 && bits < 32 {
        ((value << (32 - bits)) as i32) >> (32 - bits)
    } else {
        value as i32
    }
}

/// The fixed layouts that every simple keyboard and mouse can fall back on, from
/// appendix B of the specification.
pub(crate) const SIMPLE_KEYBOARD: [u8; 65] = [
    0x05, 0x01, 0x09, 0x06, 0xa1, 0x01, 0x05, 0x07, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0x00, 0x25, 0x01,
    0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01,
    0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06,
    0x75, 0x08, 0x15, 0x00, 0x26, 0xff, 0x00, 0x05, 0x07, 0x19, 0x00, 0x2a, 0xff, 0x00, 0x81, 0x00,
    0xc0,
];
pub(crate) const SIMPLE_MOUSE: [u8; 50] = [
    0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03,
    0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01,
    0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x02, 0x81, 0x06,
    0xc0, 0xc0,
];

#[cfg(test)]
#[path = "hid_tests.rs"]
mod tests;
