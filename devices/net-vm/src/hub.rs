//! The cable between two virtual PCs, as two sockets in a folder. No real network is
//! involved. Everything between the PCs may be lost, repeated, delayed or damaged.

use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::router::{CARD, answer, learn};

/// How often something goes wrong, per 10,000 frames.
#[derive(Clone, Copy)]
struct Trouble {
    lose: u64,
    repeat: u64,
    delay: u64,
    damage: u64,
}

#[derive(Default)]
struct Counts {
    frames: AtomicU64,
    lost: AtomicU64,
    repeated: AtomicU64,
    delayed: AtomicU64,
    damaged: AtomicU64,
}

pub fn run(words: &[String]) -> io::Result<()> {
    let [folder, numbers @ ..] = words else { return Err(io::Error::other("which folder?")) };
    let numbers: Vec<u64> = numbers.iter().filter_map(|word| word.parse().ok()).collect();
    let [lose, repeat, delay, damage, seed] = numbers[..] else {
        return Err(io::Error::other("needs five numbers"));
    };
    let trouble = Trouble { lose, repeat, delay, damage };
    let folder = Path::new(folder);
    let a = UnixDatagram::bind(folder.join("hub-a"))?;
    let b = UnixDatagram::bind(folder.join("hub-b"))?;
    let (to_a, to_b) = (folder.join("a"), folder.join("b"));
    let counts = Counts::default();
    std::thread::scope(|threads| {
        threads.spawn(|| carry((&a, &to_a), (&b, &to_b), false, trouble, seed, &counts));
        threads.spawn(|| carry((&b, &to_b), (&a, &to_a), true, trouble, seed + 1, &counts));
    });
    let Counts { frames, lost, repeated, delayed, damaged } = &counts;
    println!(
        "the cable carried {} frames: lost {}, repeated {}, delayed {}, added {} damaged copies",
        frames.load(Relaxed),
        lost.load(Relaxed),
        repeated.load(Relaxed),
        delayed.load(Relaxed),
        damaged.load(Relaxed),
    );
    let went_wrong = [(lose, lost), (repeat, repeated), (delay, delayed), (damage, damaged)];
    if went_wrong.iter().any(|(wanted, count)| *wanted > 0 && count.load(Relaxed) == 0) {
        return Err(io::Error::other("the cable was too good, so this test proves nothing"));
    }
    Ok(())
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % n
    }
}

/// One direction. Reads what one PC sends, answers it or passes it on. Ends when it has been quiet
/// for a while, or if nothing ever comes.
fn carry(
    (from, from_path): (&UnixDatagram, &Path),
    (to, to_path): (&UnixDatagram, &Path),
    is_server: bool,
    trouble: Trouble,
    seed: u64,
    counts: &Counts,
) {
    let mut random = Random(seed);
    let mut room = [0; 2048];
    // Held back, and how many frames may overtake it.
    let mut late: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut heard: Option<Instant> = None;
    let start = Instant::now();
    from.set_read_timeout(Some(Duration::from_millis(2))).expect("a time limit");
    // A PC that has stopped is not a mistake.
    let send = |frame: &[u8]| drop(to.send_to(frame, to_path));
    loop {
        let Ok(length) = from.recv(&mut room) else {
            for (_, frame) in late.drain(..) {
                send(&frame);
            }
            let quiet = heard.is_some_and(|heard| heard.elapsed() > Duration::from_secs(5));
            if quiet || (heard.is_none() && start.elapsed() > Duration::from_secs(30)) {
                return;
            }
            continue;
        };
        heard = Some(Instant::now());
        let frame = &room[..length];
        if length < 14 {
            continue;
        }
        if is_server {
            learn(frame);
        }
        for answer in answer(frame) {
            let _ = from.send_to(&answer, from_path);
        }
        if frame[..6] == CARD {
            continue;
        }
        counts.frames.fetch_add(1, Relaxed);
        let mut happens = |chance: u64, count: &AtomicU64| {
            let yes = random.below(10_000) < chance;
            count.fetch_add(yes as u64, Relaxed);
            yes
        };
        if happens(trouble.lose, &counts.lost) {
            continue;
        }
        if happens(trouble.damage, &counts.damaged) {
            // One bit, which every checksum notices.
            let mut bad = frame.to_vec();
            let bit = random.below(length as u64 * 8);
            bad[bit as usize / 8] ^= 1 << (bit % 8);
            send(&bad);
            send(frame);
        } else if happens(trouble.delay, &counts.delayed) {
            late.push((1 + random.below(6), frame.to_vec()));
        } else {
            let twice = happens(trouble.repeat, &counts.repeated);
            send(frame);
            if twice {
                send(frame);
            }
            late.retain_mut(|(wait, frame)| {
                *wait -= 1;
                if *wait == 0 {
                    send(frame);
                }
                *wait > 0
            });
        }
    }
}
