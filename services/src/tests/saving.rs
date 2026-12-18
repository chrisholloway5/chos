use super::files::{CLEAN, PRINT};
use super::sim::{ADMIN, Sim, empty, text};
use crate::define::Start;
use crate::engine::{Begin, Engine, Fact};
use crate::log::Level;
use crate::save::{Loaded, Progress, Record, Saved};
use crate::service::State;
use chos_abi::call::Status;

pub fn save(engine: &Engine) -> Vec<Vec<u8>> {
    let mut progress = Progress::default();
    let mut record = Box::new(Record::new());
    let mut records = vec![];
    loop {
        let saved = engine.save_next(&mut progress, &mut record);
        assert_ne!(saved, Saved::Changed);
        assert!(!record.is_full());
        records.push(record.bytes().to_vec());
        if saved == Saved::Done {
            return records;
        }
    }
}

pub fn load(records: &[Vec<u8>]) -> Result<Box<Engine>, Loaded> {
    let mut engine = empty();
    let mut progress = Progress::default();
    for (i, record) in records.iter().enumerate() {
        match engine.load_next(&mut progress, record) {
            Loaded::More if i + 1 < records.len() => {}
            Loaded::Done if i + 1 == records.len() => return Ok(engine),
            other => return Err(other),
        }
    }
    Err(Loaded::More)
}

/// The kernel has restarted: every program is gone and its clock starts again.
pub fn after_restart(sim: &mut Sim, engine: Box<Engine>, how: Begin) {
    sim.engine = engine;
    sim.jobs.clear();
    sim.utc += sim.up_ms / 1000;
    sim.up_ms = 0;
    sim.pass(0);
    sim.engine.begin(how);
}

/// A system with a bit of everything in it.
fn busy() -> Sim {
    let mut sim = Sim::with(&[
        "files; start = startup",
        "network",
        "clock",
        "log-view",
        "old-print",
        "crash; restart-delay = 10s",
        "broken; restart = no",
        "off; start = disabled",
        "late; start = delayed",
    ]);
    sim.install(PRINT).unwrap();
    sim.install(CLEAN).unwrap();
    for name in ["print-queue", "crash", "broken"] {
        sim.start(name);
    }
    sim.pass(5_000);
    sim.obey();
    sim.ended("crash", 3);
    sim.ended("broken", 4);
    let row = sim.row("network");
    sim.engine.change_start(&ADMIN, row, Start::Used);
    sim.pass(1_000);
    let job = sim.job("files");
    sim.engine.say(job, Level::Warning, "Drive is 90% full \u{1f600}".as_bytes());
    sim
}

#[test]
fn everything_comes_back() {
    let sim = busy();
    let records = save(&sim.engine);
    let engine = load(&records).unwrap();
    // Saving again must give the same, apart from the order of the rows.
    let body = |records: &[Vec<u8>]| {
        let mut parts: Vec<_> =
            records.iter().map(|r| String::from_utf8_lossy(&r[16..]).to_string()).collect();
        let end = parts.len() - 1;
        parts[end].clear();
        parts.sort();
        parts
    };
    for (after, before) in body(&save(&engine)).iter().zip(body(&records)) {
        assert_eq!(*after, before);
    }
    assert_eq!(save(&engine).len(), records.len());
}

#[test]
fn a_resumed_system_goes_on_where_it_was() {
    let mut sim = busy();
    let engine = load(&save(&sim.engine)).unwrap();
    let old = sim.job("files");
    after_restart(&mut sim, engine, Begin::Resume);
    let mut orders = sim.obey();
    orders.sort();
    assert_eq!(
        orders,
        ["start clock", "start files", "start log-view", "start network", "start print-queue"]
            .into_iter()
            .filter(|o| *o != "start clock")
            .collect::<Vec<_>>()
    );
    assert_eq!(sim.fact(&Fact::heartbeat(old)), Status::StaleHandle);
    assert_eq!(sim.state("broken"), State::Failed);
    assert_eq!(sim.why("broken"), "It ended with code 4.");
    assert_eq!(sim.why("crash"), "It ended with code 3. Next try in 9s.");
    assert_eq!(sim.state("late"), State::Waiting);
    sim.pass(9_000);
    assert_eq!(sim.obey(), ["start crash"]);
    assert!(sim.command("journalctl -u files").1.contains("Drive is 90% full \u{1f600}"));
}

#[test]
fn a_fresh_start_follows_the_files_again() {
    let mut sim = busy();
    let engine = load(&save(&sim.engine)).unwrap();
    after_restart(&mut sim, engine, Begin::PowerOn);
    assert_eq!(sim.obey(), ["start files"]);
    assert_eq!(sim.state("broken"), State::Stopped);
    let row = sim.row("off");
    assert_eq!(sim.engine.services[row].start, Start::Disabled);
}

#[test]
fn restart_limits_hold_across_a_restart_of_the_kernel() {
    let mut sim = Sim::with(&["a; restart-delay = 1s;restart-limit = 3 in 10m"]);
    sim.start("a");
    let mut tries = 0;
    while sim.state("a") != State::Failed {
        sim.obey();
        sim.ended("a", 1);
        let engine = load(&save(&sim.engine)).unwrap();
        after_restart(&mut sim, engine, Begin::Resume);
        sim.restarts.clear(); // Its times are on the old clock.
        sim.pass(1_000);
        tries += 1;
    }
    assert_eq!(tries, 4);
}

#[test]
fn a_run_that_was_missed_while_off_is_caught_up() {
    let mut sim = Sim::new();
    sim.install(CLEAN).unwrap();
    sim.engine.begin(Begin::PowerOn);
    sim.pass(1_000); // Friday noon. The next run is on Monday.
    let engine = load(&save(&sim.engine)).unwrap();
    sim.utc += 4 * 86_400;
    after_restart(&mut sim, engine, Begin::PowerOn);
    sim.pass(1_000);
    assert_eq!(sim.obey(), ["start clean-up"]);
}

#[test]
fn any_damage_is_noticed() {
    let records = save(&busy().engine);
    let mut seed = 5usize;
    for _ in 0..20_000 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let mut damaged = records.clone();
        let at = (seed >> 33) % damaged.len();
        let byte = (seed >> 12) % damaged[at].len();
        damaged[at][byte] ^= 1 << (seed >> 60 & 7);
        // Only this record and the ones before it matter.
        assert!(load(&damaged).is_err(), "record {at}, byte {byte}");
    }
    for at in 0..records.len() {
        let mut missing = records.clone();
        missing.remove(at);
        assert!(load(&missing).is_err());
        let mut twice = records.clone();
        twice.insert(at, records[at].clone());
        assert!(load(&twice).is_err());
        let mut short = records.clone();
        short[at].pop();
        assert!(load(&short).is_err());
    }
    // A record from an older save of the same length.
    let mut sim = busy();
    sim.engine.say(sim.job("files"), Level::Info, b"something else");
    let newer = save(&sim.engine);
    let mut mixed = newer.clone();
    mixed[1] = records[1].clone();
    let service_changed = newer[1] != records[1];
    assert_eq!(load(&mixed).is_err(), service_changed);
    mixed = newer.clone();
    mixed[0] = records[0].clone();
    assert!(load(&mixed).is_err());
}

#[test]
fn hostile_numbers_with_a_good_checksum_are_survived() {
    let records = save(&busy().engine);
    let mut seed = 5usize;
    let mut accepted = 0;
    for _ in 0..20_000 {
        let mut changed = records.clone();
        {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let at = (seed >> 33) % changed.len();
            let byte = 16 + (seed >> 12) % (changed[at].len() - 16).min(250);
            changed[at][byte] = (seed >> 52) as u8;
        }
        reseal(&mut changed);
        if let Ok(mut engine) = load(&changed) {
            accepted += 1;
            assert_eq!(engine.fact(&Fact::time(0, 0, 0)), Status::Ok);
            engine.begin(Begin::Resume);
            for _ in 0..3 {
                engine.fact(&Fact::time(u64::MAX / 2, u64::MAX, i32::MIN));
                while engine.next_action().is_some() {}
            }
            let mut page = Box::new(crate::text::Page::new());
            crate::commands::command(&mut engine, &ADMIN, b"sc query", 0, &mut page);
            text(page.bytes());
        }
    }
    assert!(accepted > 1_000, "{accepted}");
}

/// Makes the checksums right again, as an attacker would.
pub fn reseal(records: &mut [Vec<u8>]) {
    let crc = |seed: u32, bytes: &[u8]| {
        let mut crc = !seed;
        for &byte in bytes {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = crc >> 1 ^ if crc & 1 != 0 { 0xedb8_8320 } else { 0 };
            }
        }
        !crc
    };
    let mut all = 0u32;
    let last = records.len() - 1;
    for (i, record) in records.iter_mut().enumerate() {
        if i == last {
            record[16..24].copy_from_slice(&(last as u64).to_le_bytes());
            record[24..32].copy_from_slice(&(all as u64).to_le_bytes());
        }
        let sum = crc(crc(0, &record[..12]), &record[16..]);
        record[12..16].copy_from_slice(&sum.to_le_bytes());
        all = crc(all, &sum.to_le_bytes());
    }
}

#[test]
fn the_checksum_is_the_usual_crc32() {
    let mut records = save(&busy().engine);
    let before = records.clone();
    reseal(&mut records);
    assert_eq!(records, before);
}

#[test]
fn saving_notices_changes_and_loading_wants_an_empty_engine() {
    let mut sim = busy();
    let mut progress = Progress::default();
    let mut record = Box::new(Record::new());
    assert_eq!(sim.engine.save_next(&mut progress, &mut record), Saved::More);
    sim.pass(1);
    assert_eq!(sim.engine.save_next(&mut progress, &mut record), Saved::Changed);

    let records = save(&sim.engine);
    let loaded = sim.engine.load_next(&mut Progress::default(), &records[0]);
    assert_eq!(loaded, Loaded::NotEmpty);
    // Half loaded, it does nothing.
    let mut engine = empty();
    let mut progress = Progress::default();
    engine.load_next(&mut progress, &records[0]);
    assert_eq!(engine.fact(&Fact::time(1, 1, 0)), Status::Unsupported);
    engine.begin(Begin::PowerOn);
    assert_eq!(engine.begun, 0);

    let mut old = records.clone();
    old[0][24] = 9;
    reseal(&mut old);
    assert_eq!(load(&old).err(), Some(Loaded::WrongVersion));
}
