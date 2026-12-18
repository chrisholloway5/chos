//! Saving the whole system and loading it again.
//!
//! The saved form is a row of records: a start, one for each service, task and log
//! entry, and an end. Every record has a checksum, and the end has one over all of
//! them, so damage and missing records are noticed. Making one record is a short
//! job, which lets the kernel save in small steps.
//!
//! A service is saved as the text of its file. That goes through the same checks as
//! any other file when it is loaded, and it stays readable if the numbers around it
//! change in a later version.

use crate::define::{Fault, Start};
use crate::engine::{Engine, LAST_MS};
use crate::graph::{SERVICES, bit};
use crate::log::{Level, SYSTEM};
use crate::service::{Reason, Why};
use crate::task::TASKS;
use crate::text::{HOUR, Name, Text, is_readable, words};

/// Raised when a record changes shape. Only this version can be loaded.
pub const VERSION: u64 = 1;

/// `chos-svc`, to recognise the start.
const MAGIC: u64 = u64::from_le_bytes(*b"chos-svc");

/// Kind, number, length and checksum, 4 bytes each.
const HEAD: usize = 16;

/// Room for the largest record.
pub type Record = Text<9216>;

words! {
    Part { Start = b"start", Service = b"service", Task = b"task", Entry = b"entry", End = b"end", }
}

words! {
    /// What came of asking for the next record.
    Saved {
        /// Keep this record and ask again.
        More = b"more",
        /// This was the last one.
        Done = b"done",
        /// Something has changed since the first record. Throw them all away and
        /// start again, or save from a copy of the engine instead.
        Changed = b"changed",
    }
}

words! {
    /// What came of loading a record. After anything but the first two, the engine
    /// must be cleared before it can be used.
    Loaded {
        More = b"more",
        Done = b"done",
        /// The engine was not empty.
        NotEmpty = b"not-empty",
        Damaged = b"damaged",
        /// A record is missing or in the wrong place.
        WrongOrder = b"wrong-order",
        /// Saved by another version of chos.
        WrongVersion = b"wrong-version",
        /// The checksum is right, but what it says makes no sense.
        Nonsense = b"nonsense",
    }
}

/// How far saving or loading has got. Start with `Progress::default()`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Progress {
    part: Part,
    /// The service, the task or the place in the log that comes next.
    at: u32,
    records: u32,
    /// Checksum over the checksums so far.
    all: u32,
    changes: u64,
}

impl Default for Progress {
    fn default() -> Self {
        Progress { part: Part::Start, at: 0, records: 0, all: 0, changes: 0 }
    }
}

impl Progress {
    fn count(&mut self, crc: u32) {
        self.all = checksum(self.all, &crc.to_le_bytes());
        self.records += 1;
    }
}

/// CRC-32, half a byte at a time.
fn checksum(seed: u32, bytes: &[u8]) -> u32 {
    const TABLE: [u32; 16] = {
        let mut table = [0; 16];
        let mut i = 0;
        while i < 16 {
            let mut value = i as u32;
            let mut k = 0;
            while k < 4 {
                value = value >> 1 ^ if value & 1 != 0 { 0xedb8_8320 } else { 0 };
                k += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };
    let mut crc = !seed;
    let mut i = 0;
    while i < bytes.len() {
        crc ^= bytes[i] as u32;
        crc = crc >> 4 ^ TABLE[crc as usize & 15];
        crc = crc >> 4 ^ TABLE[crc as usize & 15];
        i += 1;
    }
    !crc
}

fn add_number(out: &mut Record, value: u64) {
    out.add(&value.to_le_bytes());
}

/// Adds text with its length in front.
fn add_text(out: &mut Record, text: &[u8]) {
    add_number(out, text.len() as u64);
    out.add(text);
}

fn add_reason(out: &mut Record, reason: &Reason) {
    add_number(out, reason.why as u64);
    add_number(out, reason.code as u64);
    add_text(out, reason.name.bytes());
}

/// Reads a record. Once something is missing, everything after it is zero and
/// `bad` is set, so one check at the end is enough.
struct Reader<'a> {
    left: &'a [u8],
    bad: bool,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> &'a [u8] {
        if count > self.left.len() {
            self.bad = true;
            self.left = b"";
            return b"";
        }
        let (taken, left) = self.left.split_at(count);
        self.left = left;
        taken
    }

    fn number(&mut self) -> u64 {
        let bytes = self.bytes(8);
        let mut value = 0;
        let mut i = bytes.len();
        while i > 0 {
            i -= 1;
            value = value << 8 | bytes[i] as u64;
        }
        value
    }

    /// A number that must not be above `most`.
    fn up_to(&mut self, most: u64) -> u64 {
        let value = self.number();
        if value > most {
            self.bad = true;
            return 0;
        }
        value
    }

    fn text(&mut self, most: u64) -> &'a [u8] {
        let len = self.up_to(most);
        let text = self.bytes(len as usize);
        self.bad |= !is_readable(text);
        text
    }

    fn reason(&mut self) -> Reason {
        let why = Why::from_number(self.number());
        self.bad |= why.is_none();
        let code = self.up_to(u32::MAX as u64) as u32;
        let mut name = Name::new();
        name.set(self.text(32));
        Reason { why: why.unwrap_or(Why::NotYet), code, name }
    }
}

impl Engine {
    /// Makes the next record in `out`. The engine must not change in between, which
    /// is checked. Nothing about running programs is kept, because they do not
    /// outlive the kernel.
    pub fn save_next(&self, progress: &mut Progress, out: &mut Record) -> Saved {
        if progress.records == 0 {
            progress.changes = self.changes;
        } else if progress.changes != self.changes {
            return Saved::Changed;
        }
        // Skip rows that are empty.
        loop {
            let at = progress.at as usize;
            match progress.part {
                Part::Service if at == SERVICES => (progress.part, progress.at) = (Part::Task, 0),
                Part::Task if at == TASKS => {
                    (progress.part, progress.at) = (Part::Entry, self.log.oldest());
                }
                Part::Entry if at == 0 => progress.part = Part::End,
                Part::Service if self.installed() & bit(at) == 0 => progress.at += 1,
                Part::Task if !self.has_task(at) => progress.at += 1,
                _ => break,
            }
        }
        out.clear();
        out.add(&(progress.part as u32).to_le_bytes());
        out.add(&progress.records.to_le_bytes());
        out.add(&[0; 8]);
        let at = progress.at as usize;
        let is_last = progress.part == Part::End;
        match progress.part {
            Part::Start => {
                let [last_run, last_id] = self.counters();
                add_number(out, MAGIC);
                add_number(out, VERSION);
                add_number(out, self.clock.up_ms);
                add_number(out, self.clock.utc);
                add_number(out, self.clock.zone as i64 as u64);
                add_number(out, last_run);
                add_number(out, last_id);
                add_number(out, self.log.last_number());
                add_number(out, self.log.dropped);
                (progress.part, progress.at) = (Part::Service, 0);
            }
            Part::Service => {
                self.save_service(at, out);
                progress.at += 1;
            }
            Part::Task => {
                self.save_task(at, out);
                progress.at += 1;
            }
            Part::Entry => {
                let entry = self.log.get(progress.at);
                let kind = if entry.source < SERVICES as u32 {
                    0
                } else if entry.source < SYSTEM {
                    1
                } else {
                    2
                };
                add_number(out, entry.number);
                add_number(out, entry.utc);
                add_number(out, entry.up_ms);
                add_number(out, entry.level as u64);
                add_number(out, kind);
                add_text(out, entry.name.bytes());
                add_text(out, entry.text.bytes());
                progress.at = self.log.after(progress.at);
            }
            Part::End => {
                add_number(out, progress.records as u64);
                add_number(out, progress.all as u64);
            }
        }
        let len = (out.len() - HEAD) as u32;
        out.put(8, &len.to_le_bytes());
        let crc = record_checksum(out.bytes());
        out.put(12, &crc.to_le_bytes());
        progress.count(crc);
        if is_last { Saved::Done } else { Saved::More }
    }

    fn save_service(&self, i: usize, out: &mut Record) {
        let service = &self.services[i];
        let it = bit(i);
        let flags = ((self.wanted | self.was_wanted) & it != 0) as u64
            | ((self.failed & it != 0) as u64) << 1
            | ((self.delayed & it != 0) as u64) << 2
            | ((self.held & it != 0) as u64) << 3
            | ((self.retry & it != 0) as u64) << 4;
        add_number(out, flags);
        add_number(out, service.id);
        add_number(out, service.start as u64);
        add_number(out, service.starts as u64);
        add_number(out, service.since_ms);
        add_number(out, service.since_utc);
        add_number(out, if self.held & it != 0 { self.due[i] } else { 0 });
        add_number(out, service.tried as u64);
        add_number(out, service.streak as u64);
        let mut k = 0;
        while k < service.tries.len() {
            add_number(out, service.tries[k]);
            k += 1;
        }
        add_reason(out, &service.reason);
        self.write_service(i, out);
    }

    fn save_task(&self, t: usize, out: &mut Record) {
        let task = &self.tasks[t];
        add_number(out, task.id);
        add_number(out, task.enabled as u64);
        add_number(out, task.next as u64);
        add_number(out, task.next_ms);
        add_number(out, task.last_utc);
        add_number(out, task.runs as u64);
        add_number(out, task.pending as u64);
        add_reason(out, &task.last);
        self.write_task(t, out);
    }

    /// Loads the next record into an engine that was all zero bytes. Nothing works
    /// until the last record is in. Then call `begin`.
    pub fn load_next(&mut self, progress: &mut Progress, record: &[u8]) -> Loaded {
        if record.len() < HEAD {
            return Loaded::Damaged;
        }
        let word = |at: usize| {
            u32::from_le_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
        };
        let crc = word(12);
        if word(8) as usize != record.len() - HEAD || record_checksum(record) != crc {
            return Loaded::Damaged;
        }
        let Some(part) = Part::from_number(word(0) as u64) else { return Loaded::Nonsense };
        let first = progress.records == 0;
        let in_order = (part == Part::Start) == first
            && part as u32 >= progress.part as u32
            && progress.part != Part::End;
        if word(4) != progress.records || !in_order {
            return Loaded::WrongOrder;
        }
        if first {
            if self.used != 0 || self.tasks_used != 0 || self.log.count() != 0 || self.begun != 0 {
                return Loaded::NotEmpty;
            }
        } else if self.loading == 0 {
            return Loaded::WrongOrder;
        }
        let mut from = Reader { left: &record[HEAD..], bad: false };
        match part {
            Part::Start => {
                if from.number() != MAGIC {
                    return Loaded::Nonsense;
                }
                if from.number() != VERSION {
                    return Loaded::WrongVersion;
                }
                self.loading = 1;
                let most = LAST_MS;
                self.clock.up_ms = from.up_to(most);
                self.clock.base_ms = self.clock.up_ms;
                self.clock.utc = from.up_to(crate::clock::LAST as u64);
                self.clock.zone = (from.number() as i64).clamp(-900, 900) as i32;
                let last_run = from.up_to(most);
                let last_id = from.up_to(u32::MAX as u64);
                self.restore_counters(last_run, last_id);
                self.log.skip_to(0);
                progress.changes = from.up_to(most);
                self.log.dropped = from.up_to(most);
            }
            Part::Service => self.load_service(&mut from),
            Part::Task => self.load_task(&mut from),
            Part::Entry => self.load_entry(&mut from, progress.changes),
            Part::End => {
                if from.number() != progress.records as u64 || from.number() != progress.all as u64
                {
                    return Loaded::WrongOrder;
                }
                self.log.skip_to(progress.changes);
            }
        }
        if from.bad || !from.left.is_empty() {
            return Loaded::Nonsense;
        }
        progress.count(crc);
        progress.part = part;
        if part == Part::End {
            self.loading = 0;
            return Loaded::Done;
        }
        Loaded::More
    }

    /// Puts the rest of the record through the same checks as any file. Returns
    /// false if it is not a new service or task, whichever was expected.
    fn load_file(&mut self, from: &mut Reader, is_task: bool) -> bool {
        let before = (self.installed.count_ones(), self.tasks_used.count_ones());
        let text = from.bytes(from.left.len());
        let [last_run, last_id] = self.counters();
        let mut fault = Fault::NONE;
        let good = self.install_text(text, &mut fault);
        self.restore_counters(last_run, last_id); // It has an id already.
        let after = (self.installed.count_ones(), self.tasks_used.count_ones());
        let expected = if is_task { (before.0, before.1 + 1) } else { (before.0 + 1, before.1) };
        from.bad |= !good || after != expected;
        !from.bad
    }

    fn load_service(&mut self, from: &mut Reader) {
        let small = u32::MAX as u64;
        let flags = from.up_to(31);
        let id = from.up_to(self.counters()[1]);
        from.bad |= id == 0;
        let start = Start::from_number(from.number());
        let starts = from.up_to(small) as u32;
        let since_ms = from.up_to(self.clock.up_ms);
        let since_utc = from.up_to(crate::clock::LAST as u64);
        let due = from.up_to(self.clock.up_ms + HOUR); // The longest wait for a next try.
        let tried = from.up_to(small / 2) as u32;
        let streak = from.up_to(small / 2) as u32;
        let mut tries = [0; crate::define::RESTART_MAX];
        let mut k = 0;
        while k < tries.len() {
            tries[k] = from.up_to(self.clock.up_ms);
            k += 1;
        }
        let reason = from.reason();
        let Some(start) = start else {
            from.bad = true;
            return;
        };
        if from.bad || !self.load_file(from, false) {
            return;
        }
        let Some(i) = self.find_service(self.draft.about.name.bytes()) else { return };
        let put = |set: &mut u64, flag: u32| {
            if flags >> flag & 1 != 0 {
                *set |= bit(i);
            }
        };
        put(&mut self.was_wanted, 0);
        put(&mut self.failed, 1);
        put(&mut self.delayed, 2);
        put(&mut self.held, 3);
        put(&mut self.retry, 4);
        self.due[i] = due;
        self.set_start(i, start);
        let service = &mut self.services[i];
        service.id = id;
        service.starts = starts;
        service.since_ms = since_ms;
        service.since_utc = since_utc;
        service.tried = tried;
        service.streak = streak;
        service.tries = tries;
        service.reason = reason;
    }

    fn load_task(&mut self, from: &mut Reader) {
        let small = u32::MAX as u64;
        let id = from.up_to(self.counters()[1]);
        from.bad |= id == 0;
        let enabled = from.up_to(1) as u32;
        let next = from.up_to(i64::MAX as u64) as i64;
        let next_ms = from.up_to(2 * LAST_MS);
        let last_utc = from.up_to(crate::clock::LAST as u64);
        let runs = from.up_to(small) as u32;
        let pending = from.up_to(1) as u32;
        let last = from.reason();
        if from.bad || !self.load_file(from, true) {
            return;
        }
        let Some(t) = self.find_task(self.draft.about.name.bytes()) else { return };
        if pending != 0 && !self.tasks[t].plan.service.is_empty() {
            from.bad = true; // It has no program of its own, so it never waits.
            return;
        }
        self.tasks_busy |= pending << t;
        let task = &mut self.tasks[t];
        task.id = id;
        task.enabled = enabled;
        task.next = next;
        task.next_ms = next_ms;
        task.last_utc = last_utc;
        task.runs = runs;
        task.pending = pending;
        task.last = last;
    }

    fn load_entry(&mut self, from: &mut Reader, last_number: u64) {
        let number = from.up_to(last_number);
        let utc = from.up_to(crate::clock::LAST as u64);
        let up_ms = from.up_to(self.clock.up_ms);
        let level = Level::from_number(from.number());
        let kind = from.up_to(2);
        let mut name = Name::new();
        name.set(from.text(32));
        let text = from.text(160);
        from.bad |= number <= self.log.last_number() || self.log.count() == crate::log::ENTRIES;
        let Some(level) = level else {
            from.bad = true;
            return;
        };
        if from.bad {
            return;
        }
        // An entry from something that has been removed counts for the system.
        let source = match kind {
            0 => self.find_service(name.bytes()),
            1 => self.find_task(name.bytes()).map(|t| SERVICES + t),
            _ => None,
        };
        self.log.skip_to(number - 1);
        self.log.add(level, source.unwrap_or(SYSTEM as usize) as u32, &name, utc, up_ms).add(text);
    }
}

/// The checksum of a record, leaving out the place where it is kept.
fn record_checksum(record: &[u8]) -> u32 {
    checksum(checksum(0, &record[..12]), &record[HEAD..])
}
