//! Attacks on a signed image. None of the keys here protect anything: they are
//! made up on the spot, or printed in an internet standard.

use super::*;
use crate::key::PRIVATE_KEY_LEN;
use chos_abi::image::{self, CLASSIC_LEN, POST_QUANTUM_LEN, SIGNATURE_LEN, SIGNED_LEN};
use chos_loader::signature::PURPOSE;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use zeroize::Zeroizing;

const CONTENTS: &[u8] = b"a very small operating system";

/// A throwaway key that is always the same for the same number.
fn test_key(number: u8) -> PrivateKey {
    PrivateKey::from_bytes(Zeroizing::new([number; PRIVATE_KEY_LEN]))
}

fn image(key: &PrivateKey, os_version: u64) -> Vec<u8> {
    [&signed_header(key, os_version, CONTENTS).unwrap()[..], CONTENTS].concat()
}

fn judge(keys: &[&PrivateKey], lowest_version: u64, image: &[u8]) -> Result<u64, Stop> {
    let keys: Vec<_> = keys.iter().map(|key| key.public()).collect();
    check(&Trusted { keys: &keys, lowest_version }, image).map(|header| header.os_version)
}

/// Shares the work between at most 12 threads.
fn on_all_threads(work: impl Fn(u64, u64) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(12)) as u64;
    let work = &work;
    std::thread::scope(|scope| {
        for thread in 0..threads {
            scope.spawn(move || work(thread, threads));
        }
    });
}

/// Made by the authors of RFC 10073, appendix E. The private half is printed
/// there for everyone to read.
#[test]
fn agrees_with_the_example_published_in_the_rfc() {
    const PRIVATE: &str = "23a578205289555e65ddf567601cb4715fb593a7796a8f71d668c3bca876d937\
                           60e9741f5fb8a68b3c490b93e4aa0e5d82206ef3b8e2242e1bcf4729f2e146aa";
    let published = include_bytes!("../../loader/tests/rfc10073.bin");
    let (public, signature) = published.split_first_chunk::<1984>().unwrap();
    let mut private = Zeroizing::new([0; PRIVATE_KEY_LEN]);
    for (index, byte) in private.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&PRIVATE[2 * index..][..2], 16).unwrap();
    }
    let key = PrivateKey::from_bytes(private);
    assert_eq!(&key.public(), public);
    // Only Ed25519 always gives the same signature: ML-DSA may mix in chance.
    let ours = key.sign(b"", b"The quick brown fox jumps over the lazy dog.").unwrap();
    assert_eq!(ours[POST_QUANTUM_LEN..], signature[POST_QUANTUM_LEN..SIGNATURE_LEN]);
}

#[test]
fn any_flipped_bit_is_caught() {
    let key = test_key(1);
    let good = image(&key, 7);
    assert_eq!(judge(&[&key], 7, &good), Ok(7));
    let public = [key.public()];
    let trusted = Trusted { keys: &public, lowest_version: 7 };
    on_all_threads(|thread, threads| {
        let mut image = good.clone();
        for bit in (thread as usize..image.len() * 8).step_by(threads as usize) {
            image[bit / 8] ^= 1 << (bit % 8);
            assert!(check(&trusted, &image).is_err(), "bit {bit}");
            image[bit / 8] ^= 1 << (bit % 8);
        }
    });
}

#[test]
fn both_signatures_must_be_right() {
    let (ours, theirs) = (test_key(1), test_key(2));
    let good = signed_header(&ours, 7, CONTENTS).unwrap();
    let judge = |header: &[u8; HEADER_LEN]| judge(&[&ours], 1, &[header, CONTENTS].concat());
    let with_signature = |edit: &dyn Fn(&mut [u8], &mut [u8])| {
        let (mut header, mut signature) = (good, image::signature(&good));
        let (post_quantum, classic) = signature.split_at_mut(POST_QUANTUM_LEN);
        edit(post_quantum, classic);
        image::set_signature(&mut header, &signature);
        judge(&header)
    };
    assert_eq!(judge(&good), Ok(7));
    assert_eq!(with_signature(&|one, _| one.fill(0)), Err(Stop::BadPostQuantum));
    assert_eq!(with_signature(&|_, two| two.fill(0)), Err(Stop::BadClassic));
    assert_eq!(with_signature(&|_, two| two[CLASSIC_LEN - 1] = 0xff), Err(Stop::BadClassic));
    assert_eq!(with_signature(&|one, two| (one.fill(0), two.fill(0)).0), Err(Stop::NotSigned));

    // An attacker who has broken one of the two, and signs that half for real.
    let mut forged = good;
    forged[56] += 1; // claims to be a newer version
    assert_eq!(judge(&forged), Err(Stop::BadSignatures));
    let message = image::signed_part(&forged);
    let real = ours.sign(PURPOSE, &message).unwrap();
    let fake = theirs.sign(PURPOSE, &message).unwrap();
    for (post_quantum, classic, answer) in
        [(&real, &fake, Stop::BadClassic), (&fake, &real, Stop::BadPostQuantum)]
    {
        let mut mixed = *post_quantum;
        mixed[POST_QUANTUM_LEN..].copy_from_slice(&classic[POST_QUANTUM_LEN..]);
        image::set_signature(&mut forged, &mixed);
        assert_eq!(judge(&forged), Err(answer));
    }
    // Signed by a stranger who claims to be us.
    image::set_signature(&mut forged, &fake);
    assert_eq!(judge(&forged), Err(Stop::BadSignatures));
}

#[test]
fn parts_of_two_good_images_do_not_mix() {
    let key = test_key(1);
    let one = signed_header(&key, 7, CONTENTS).unwrap();
    let two = signed_header(&key, 8, b"another operating system").unwrap();
    for field in [16..24, 24..56, 56..64, SIGNED_LEN..SIGNED_LEN + SIGNATURE_LEN] {
        let mut mixed = one;
        mixed[field.clone()].copy_from_slice(&two[field.clone()]);
        let answer = judge(&[&key], 1, &[&mixed, CONTENTS].concat());
        assert_eq!(answer, Err(Stop::BadSignatures), "{field:?}");
    }
}

#[test]
fn changed_contents_are_caught_even_with_a_new_hash() {
    let key = test_key(1);
    let mut image = image(&key, 7);
    image[HEADER_LEN] ^= 1;
    assert_eq!(judge(&[&key], 1, &image), Err(Stop::DamagedImage));
    let hash = Sha256::digest(&image[HEADER_LEN..]);
    image[24..56].copy_from_slice(&hash);
    assert_eq!(judge(&[&key], 1, &image), Err(Stop::BadSignatures));
}

#[test]
fn a_key_can_be_replaced() {
    let (old, new, stranger) = (test_key(1), test_key(2), test_key(3));
    let (by_old, by_new) = (image(&old, 1), image(&new, 2));
    let unknown = |key: &PrivateKey| Err(Stop::UnknownKey(key_name(&key.public())));
    // First the loader learns the new key, and later it forgets the old one.
    assert_eq!(judge(&[&old], 1, &by_new), unknown(&new));
    assert_eq!(judge(&[&old, &new], 1, &by_old), Ok(1));
    assert_eq!(judge(&[&old, &new], 1, &by_new), Ok(2));
    assert_eq!(judge(&[&new], 1, &by_old), unknown(&old));
    assert_eq!(judge(&[&old, &new], 1, &image(&stranger, 2)), unknown(&stranger));
    assert_eq!(judge(&[], 1, &by_new), unknown(&new));
    // A fifth key is not looked at.
    let full = [&old, &old, &old, &old, &new];
    assert_eq!(judge(&full[1..], 1, &by_new), Ok(2));
    assert_eq!(judge(&full, 1, &by_new), unknown(&new));
}

#[test]
fn old_versions_are_refused() {
    let key = test_key(1);
    for (version, lowest, allowed) in
        [(5, 5, true), (6, 5, true), (4, 5, false), (0, 1, false), (u64::MAX, u64::MAX, true)]
    {
        let answer = if allowed { Ok(version) } else { Err(Stop::TooOld { version, lowest }) };
        assert_eq!(judge(&[&key], lowest, &image(&key, version)), answer);
    }
}

#[test]
fn the_same_input_makes_the_same_image() {
    assert_eq!(image(&test_key(1), 7), image(&test_key(1), 7));
}

/// UEFI promises 128 KiB of stack, and the firmware and loader need some too.
#[test]
#[cfg_attr(debug_assertions, ignore = "only holds for the optimized code that we ship")]
fn checking_fits_on_a_small_stack() {
    let key = test_key(1);
    let (keys, image) = ([key.public()], image(&key, 7));
    let small = std::thread::Builder::new().stack_size(96 << 10);
    let small =
        small.spawn(move || check(&Trusted { keys: &keys, lowest_version: 1 }, &image).is_ok());
    assert!(small.unwrap().join().unwrap());
}

/// Changes a million headers at random. None may crash the check, and none may
/// pass, not even with a signature that only looks different.
#[test]
#[cfg_attr(debug_assertions, ignore = "takes minutes without --release")]
fn a_million_changed_headers_are_all_refused() {
    const COUNT: u64 = 1_000_000;
    let key = test_key(1);
    let public = [key.public()];
    let trusted = Trusted { keys: &public, lowest_version: 0 };
    let good = signed_header(&key, 7, CONTENTS).unwrap();
    let other = signed_header(&key, 8, b"another operating system").unwrap();
    let (tried, reached_signatures) = (AtomicU64::new(0), AtomicU64::new(0));
    on_all_threads(|thread, threads| {
        let mut state = 0x6368_6f73 + thread;
        // SplitMix64, so that a failure can be repeated.
        let mut random = |below: usize| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut value = state;
            value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((value ^ (value >> 31)) % below as u64) as usize
        };
        for _ in (thread..COUNT).step_by(threads as usize) {
            let mut header = good;
            while header == good {
                for _ in 0..=random(3) {
                    // Half of the changes aim at the fields at the start.
                    let end = [84, HEADER_LEN][random(2)];
                    let at = random(end);
                    let longest = [1, 8, 64][random(3)].min(end - at);
                    let len = 1 + random(longest);
                    match random(5) {
                        0 => header[at] ^= 1 << random(8),
                        1 => header[at] = [0, 1, 0x7f, 0x80, 0xff][random(5)],
                        2 => header[at..at + len].fill_with(|| random(256) as u8),
                        3 => header[at..at + len].copy_from_slice(&other[at..at + len]),
                        _ => header.copy_within(at..at + len, random(HEADER_LEN - len)),
                    }
                }
            }
            let room = [0, 4096, 5000, u64::MAX][random(4).max(random(4))];
            match trusted.check(&header, room) {
                Ok(_) => panic!("accepted {header:?}"),
                Err(Stop::BadPostQuantum | Stop::BadClassic | Stop::BadSignatures) => {
                    reached_signatures.fetch_add(1, Ordering::Relaxed);
                }
                Err(_) => {}
            }
            tried.fetch_add(1, Ordering::Relaxed);
        }
    });
    assert_eq!(tried.into_inner(), COUNT);
    let reached = reached_signatures.into_inner();
    println!("{reached} of {COUNT} were stopped by the signatures, the rest before");
    assert!(reached > COUNT / 10, "only {reached} reached the signatures");
}

/// A new folder that disappears again.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let name = format!("chos-pack-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir(&folder).unwrap();
        Folder(folder)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn private_keys_stay_private() {
    let folder = Folder::new("private");
    let (private, public) = (folder.file("private"), folder.file("public"));
    make_key(&private, &public).unwrap();
    assert_eq!(fs::metadata(&private).unwrap().permissions().mode() & 0o777, 0o600);
    let key = PrivateKey::load(&private).unwrap();
    assert_eq!(fs::read(&public).unwrap(), key.public());
    // Never overwrites a key, and a failure leaves nothing half done.
    assert!(make_key(&private, &folder.file("second")).is_err());
    assert!(!folder.file("second").exists());

    fs::set_permissions(&private, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(PrivateKey::load(&private).is_err());
    fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();

    // A folder with a `.git` in it counts as a project, however deep inside.
    fs::create_dir_all(folder.file("project/.git")).unwrap();
    fs::create_dir_all(folder.file("project/deep/down")).unwrap();
    let inside = folder.file("project/deep/down/private");
    assert!(key.save(&inside).is_err());
    assert!(!inside.exists());
    fs::copy(&private, &inside).unwrap();
    assert!(PrivateKey::load(&inside).is_err());
    // So does a copy of chos itself, which need not have a `.git`.
    fs::create_dir_all(folder.file("chos/abi/src")).unwrap();
    fs::write(folder.file("chos/abi/src/image.rs"), b"").unwrap();
    assert!(key.save(&folder.file("chos/private")).is_err());
    assert!(!folder.file("chos/private").exists());
    // Not through a link either.
    std::os::unix::fs::symlink(&inside, folder.file("link")).unwrap();
    assert!(PrivateKey::load(&folder.file("link")).is_err());
}

#[test]
fn files_make_the_whole_trip() {
    let folder = Folder::new("files");
    let (private, public) = (folder.file("private"), folder.file("public"));
    let (contents, image) = (folder.file("contents"), folder.file("image"));
    make_key(&private, &public).unwrap();
    fs::write(&contents, CONTENTS).unwrap();
    sign_file(&private, "7", &contents, &image).unwrap();
    assert!(check_file(&public, "7", &image).is_ok());
    assert!(check_file(&public, "8", &image).is_err());
    assert!(check_file(&contents, "7", &image).is_err());
    assert!(sign_file(&private, "8", &contents, &image).is_err(), "overwrote an image");
    fs::write(&contents, b"").unwrap();
    assert!(sign_file(&private, "7", &contents, &folder.file("empty")).is_err());
}
