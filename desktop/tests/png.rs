//! Reading and writing `.png` files, checked against the `png` crate.

mod common;

use std::io::{Cursor, Write};

use chos_desktop::apps::{App, ME};
use chos_desktop::pictures::{self, HIGH, WIDE};
use chos_desktop::state::NONE;
use chos_shell::files::{FILE, Id};
use common::Desk;
use png::{BitDepth, ColorType, Filter, Transformations};

/// Random numbers that are the same every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % sides
    }
}

fn desk() -> (Desk, u32) {
    let mut d = Desk::new(1600, 900);
    let slot = d.open_app(App::About);
    // Files get their dates when the time is known, and that counts as a change.
    d.wait(1);
    (d, slot)
}

fn write(d: &mut Desk, name: &str, contents: &[u8]) -> Id {
    let home = d.apps.home;
    let files = &mut d.apps.files;
    let file = match files.find(ME, home, name.as_bytes()) {
        Ok(file) => file,
        Err(_) => files.create(ME, home, name.as_bytes(), FILE).unwrap(),
    };
    files.cut_to(ME, file, 0).unwrap();
    files.write(ME, file, 0, contents).unwrap();
    file
}

/// Lets time pass until the picture is there. Returns how many ticks that took.
fn read_all(d: &mut Desk) -> u32 {
    pictures::finish(d, &[]);
    let mut ticks = 0;
    while d.is_reading() {
        d.wait(8);
        ticks += 1;
        assert!(ticks < 4000, "it never ends");
    }
    ticks
}

/// Loads a file and returns its size, its colours and whether it is damaged.
fn load(d: &mut Desk, slot: u32, file: Id) -> Result<(u32, u32, Vec<u32>, bool), &'static [u8]> {
    let number = d.load_picture(slot, file)?;
    read_all(d);
    let (size, damaged) = (d.picture(number), d.is_damaged(number));
    let colours = d.colours(number).to_vec();
    d.close_picture(number);
    Ok((size.w as u32, size.h as u32, colours, damaged))
}

/// What the `png` crate sees in a file, laid over white.
fn expected(file: &[u8]) -> (u32, u32, Vec<u32>) {
    seen(file).unwrap()
}

/// The same, or nothing if the crate refuses the file.
fn seen(file: &[u8]) -> Option<(u32, u32, Vec<u32>)> {
    let mut decoder = png::Decoder::new(Cursor::new(file));
    decoder.set_transformations(Transformations::normalize_to_color8() | Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut bytes = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut bytes).ok()?;
    let mix = |part: u8, solid: u8| {
        ((part as u32 * solid as u32) + 255 * (255 - solid as u32) + 127) / 255
    };
    let colours = match info.color_type {
        ColorType::GrayscaleAlpha => {
            bytes.chunks(2).map(|p| mix(p[0], p[1]) * 0x01_0101).collect::<Vec<_>>()
        }
        ColorType::Rgba => bytes
            .chunks(4)
            .map(|p| mix(p[0], p[3]) << 16 | mix(p[1], p[3]) << 8 | mix(p[2], p[3]))
            .collect(),
        other => panic!("{other:?}"),
    };
    Some((info.width, info.height, colours))
}

fn parts(kind: ColorType) -> usize {
    match kind {
        ColorType::Grayscale | ColorType::Indexed => 1,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
    }
}

/// A file as other programs write it.
fn made(dice: &mut Dice, w: u32, h: u32, kind: ColorType, depth: BitDepth) -> Vec<u8> {
    let bits = depth as usize;
    let row = (w as usize * parts(kind) * bits).div_ceil(8);
    let smooth = dice.roll(2) == 0;
    let data: Vec<u8> = (0..row * h as usize)
        .map(|i| if smooth { (i / 7 + i / row * 3) as u8 } else { dice.roll(256) as u8 })
        .collect();
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, w, h);
    encoder.set_color(kind);
    encoder.set_depth(depth);
    encoder.set_filter(
        [Filter::NoFilter, Filter::Sub, Filter::Up, Filter::Avg, Filter::Paeth][dice.roll(5)],
    );
    let level = [png::Compression::Fast, png::Compression::High][dice.roll(2)];
    encoder.set_compression(level);
    if kind == ColorType::Indexed {
        let colours: Vec<u8> = (0..3 << bits).map(|_| dice.roll(256) as u8).collect();
        encoder.set_palette(colours);
        if dice.roll(2) == 0 {
            encoder.set_trns(
                (0..1 << (bits - 1)).map(|i| (i as u8).wrapping_mul(60)).collect::<Vec<_>>(),
            );
        }
    } else if matches!(kind, ColorType::Grayscale | ColorType::Rgb) && dice.roll(2) == 0 {
        // The colour of the first pixel is clear.
        let key: Vec<u8> = match bits {
            16 => data[..2 * parts(kind)].to_vec(),
            8 => data[..parts(kind)].iter().flat_map(|&b| [0, b]).collect(),
            _ => vec![0, data[0] >> (8 - bits)],
        };
        encoder.set_trns(key);
    }
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&data).unwrap();
    writer.finish().unwrap();
    file
}

const KINDS: [(ColorType, &[BitDepth]); 5] = {
    use BitDepth::*;
    [
        (ColorType::Grayscale, &[One, Two, Four, Eight, Sixteen]),
        (ColorType::Indexed, &[One, Two, Four, Eight]),
        (ColorType::GrayscaleAlpha, &[Eight, Sixteen]),
        (ColorType::Rgb, &[Eight, Sixteen]),
        (ColorType::Rgba, &[Eight, Sixteen]),
    ]
};

fn crc(bytes: &[u8]) -> u32 {
    let mut sum = u32::MAX;
    for byte in bytes {
        sum ^= *byte as u32;
        for _ in 0..8 {
            sum = if sum & 1 != 0 { sum >> 1 ^ 0xedb8_8320 } else { sum >> 1 };
        }
    }
    !sum
}

fn add_part(file: &mut Vec<u8>, name: &[u8; 4], contents: &[u8]) {
    file.extend((contents.len() as u32).to_be_bytes());
    let start = file.len();
    file.extend(name);
    file.extend(contents);
    let sum = crc(&file[start..]);
    file.extend(sum.to_be_bytes());
}

/// A woven file, which the `png` crate can read but not write.
fn woven(dice: &mut Dice, w: usize, h: usize, kind: ColorType, bits: usize) -> Vec<u8> {
    let mut data = Vec::new();
    for (x0, y0, dx, dy) in [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ] {
        let (across, down) = ((w + dx - 1 - x0) / dx, (h + dy - 1 - y0) / dy);
        if w > x0 && h > y0 {
            for _ in 0..down {
                data.push(dice.roll(5) as u8);
                data.extend(
                    (0..(across * parts(kind) * bits).div_ceil(8)).map(|_| dice.roll(256) as u8),
                );
            }
        }
    }
    let mut packer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    packer.write_all(&data).unwrap();
    let packed = packer.finish().unwrap();
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut head = Vec::new();
    head.extend((w as u32).to_be_bytes());
    head.extend((h as u32).to_be_bytes());
    head.extend([bits as u8, kind as u8, 0, 0, 1]);
    add_part(&mut file, b"IHDR", &head);
    add_part(&mut file, b"tEXt", b"Comment\0nothing to see here");
    // In many small parts, some of them empty.
    for part in packed.chunks(13) {
        add_part(&mut file, b"IDAT", part);
        if dice.roll(5) == 0 {
            add_part(&mut file, b"IDAT", &[]);
        }
    }
    add_part(&mut file, b"IEND", &[]);
    file
}

#[test]
fn files_from_other_programs_look_the_same() {
    let (mut d, slot) = desk();
    let mut dice = Dice(1);
    for (w, h) in [(1, 1), (2, 3), (7, 5), (33, 9), (100, 70)] {
        for (kind, depths) in KINDS {
            for &depth in depths {
                for _ in 0..6 {
                    let bytes = made(&mut dice, w, h, kind, depth);
                    let file = write(&mut d, "other.png", &bytes);
                    let (a, b, colours, damaged) = load(&mut d, slot, file).unwrap();
                    assert!(!damaged, "{w} by {h} {kind:?} {depth:?}");
                    assert!((a, b, colours) == expected(&bytes), "{w} by {h} {kind:?} {depth:?}");
                }
                if kind != ColorType::Indexed {
                    let bytes = woven(&mut dice, w as usize, h as usize, kind, depth as usize);
                    let file = write(&mut d, "other.png", &bytes);
                    let (a, b, colours, damaged) = load(&mut d, slot, file).unwrap();
                    assert!(!damaged, "woven {w} by {h} {kind:?} {depth:?}");
                    assert!((a, b, colours) == expected(&bytes), "woven {w} by {h} {kind:?}");
                }
            }
        }
    }
}

/// Fills a picture with lines and flat areas, like a window, or with noise.
fn paint(d: &mut Desk, number: u32, dice: &mut Dice, noise: bool) {
    let size = d.picture(number);
    for y in 0..size.h {
        for x in 0..size.w {
            let colour = if noise {
                dice.roll(1 << 24) as u32
            } else if y % 20 == 3 {
                (x * 0x010203 + y) as u32
            } else {
                0xf0_f0f0 - (y / 40 * 0x10) as u32
            };
            d.set_pixel(number, x, y, colour);
        }
    }
}

#[test]
fn what_chos_writes_can_be_read_everywhere() {
    let (mut d, slot) = desk();
    let mut dice = Dice(2);
    for (w, h) in [(1, 1), (1, 9), (9, 1), (401, 203), (WIDE, 3), (3, WIDE), (640, 480)] {
        for noise in [false, true] {
            let one = d.new_picture(slot, w, h, 0);
            pictures::finish(&mut d, &[]);
            paint(&mut d, one, &mut dice, noise);
            let file = write(&mut d, "ours.png", b"something old");
            d.save_picture(one, file).unwrap();
            pictures::finish(&mut d, &[]);
            d.check().unwrap();
            let bytes = d.file("/Users/me/ours.png").unwrap();
            let plain = (w * h * 3) as usize;
            assert!(bytes.len() < plain + h as usize * 25 + 200, "{w} by {h}: {}", bytes.len());
            if !noise && plain > 100_000 {
                assert!(bytes.len() * 8 < plain, "{w} by {h}: {} of {plain}", bytes.len());
            }
            let (a, b, colours) = expected(&bytes);
            assert_eq!((a, b), (w as u32, h as u32));
            assert!(colours == d.colours(one), "{w} by {h}");

            // Its own files are there at once.
            let two = d.load_picture(slot, file).unwrap();
            pictures::finish(&mut d, &[]);
            assert!(!d.is_reading() && !d.is_damaged(two));
            assert!(d.colours(two) == d.colours(one), "{w} by {h}");
            d.close_picture(one);
            d.close_picture(two);

            // Without the part that says where the rows are, it is read like any other.
            let mut other = bytes.clone();
            other[37..41].copy_from_slice(b"chRx");
            let file = write(&mut d, "other.png", &other);
            if w * h < 100_000 {
                let (_, _, again, damaged) = load(&mut d, slot, file).unwrap();
                assert!(!damaged && again == colours, "{w} by {h}");
            }
        }
    }
}

#[test]
fn a_row_that_somebody_changed_does_not_matter() {
    let (mut d, slot) = desk();
    let one = d.new_picture(slot, 60, 40, 0);
    pictures::finish(&mut d, &[]);
    paint(&mut d, one, &mut Dice(3), false);
    let file = write(&mut d, "a.png", b"");
    d.save_picture(one, file).unwrap();
    pictures::finish(&mut d, &[]);
    let colours = d.colours(one).to_vec();
    // The place of a row is wrong, but the rows are not.
    let mut bytes = d.file("/Users/me/a.png").unwrap();
    bytes[33 + 8 + 4 * 7 + 3] ^= 1;
    let file = write(&mut d, "a.png", &bytes);
    let two = d.load_picture(slot, file).unwrap();
    assert!(read_all(&mut d) > 0, "it is read the slow way");
    assert!(!d.is_damaged(two) && d.colours(two) == colours);
    d.close_picture(two);
    // Now a row itself is wrong. What comes before it can still be seen.
    let last = bytes.len() - 60;
    bytes[last] ^= 0x55;
    let file = write(&mut d, "a.png", &bytes);
    let two = d.load_picture(slot, file).unwrap();
    read_all(&mut d);
    assert!(d.is_damaged(two));
    assert_eq!(d.colours(two)[..60 * 30], colours[..60 * 30]);
}

/// The most time that one file may take, in ticks. More than any undamaged one of this size.
fn limit(bytes: usize) -> u32 {
    4 + bytes as u32 / 1000
}

#[test]
fn thousands_of_damaged_files_do_no_harm() {
    let (mut d, slot) = desk();
    let mut dice = Dice(4);
    let mut whole = Vec::new();
    for (kind, depths) in KINDS {
        for &depth in depths {
            whole.push(made(&mut dice, 30, 20, kind, depth));
            if kind != ColorType::Indexed {
                whole.push(woven(&mut dice, 30, 20, kind, depth as usize));
            }
        }
    }
    // One of ours.
    let one = d.new_picture(slot, 50, 40, 0);
    pictures::finish(&mut d, &[]);
    paint(&mut d, one, &mut dice, false);
    let file = write(&mut d, "a.png", b"");
    d.save_picture(one, file).unwrap();
    pictures::finish(&mut d, &[]);
    d.close_picture(one);
    let ours = d.file("/Users/me/a.png").unwrap();
    for _ in 0..8 {
        whole.push(ours.clone());
    }
    let (mut counts, mut refused) = ([0; 3], 0);
    for round in 0..40_000 {
        let mut bytes = whole[dice.roll(whole.len())].clone();
        match dice.roll(4) {
            0 => bytes.truncate(dice.roll(bytes.len())),
            1 => {
                // A piece from somewhere else.
                let (at, from) = (dice.roll(bytes.len()), dice.roll(bytes.len()));
                let len = dice.roll(40).min(bytes.len() - at.max(from));
                bytes.copy_within(from..from + len, at);
            }
            _ => {
                for _ in 0..1 + dice.roll(4) {
                    let at = dice.roll(bytes.len());
                    bytes[at] = [0, 255, dice.roll(256) as u8][dice.roll(3)];
                }
            }
        }
        if dice.roll(2) == 0 {
            mend(&mut bytes);
        }
        let file = write(&mut d, "a.png", &bytes);
        match d.load_picture(slot, file) {
            Ok(number) => {
                let ticks = read_all(&mut d);
                let area = d.picture(number).w * d.picture(number).h;
                assert!(ticks <= limit(bytes.len() + area as usize * 8), "{round}: {ticks} ticks");
                counts[1 + d.is_damaged(number) as usize] += 1;
                if !d.is_damaged(number) && !has_odd_key(&bytes) {
                    // Whatever it accepts must look the same elsewhere.
                    match seen(&bytes) {
                        Some((_, _, colours)) => assert!(colours == d.colours(number), "{round}"),
                        None => refused += 1,
                    }
                }
                d.close_picture(number);
            }
            Err(_) => counts[0] += 1,
        }
        d.check().unwrap();
    }
    // Every outcome is common, so each way through the code was used.
    assert!(counts.iter().all(|&count| count > 500), "{counts:?}");
    println!("{counts:?}, and the crate refused {refused} of the undamaged ones");
}

/// With few bits for each colour, the rest of the byte of a clear colour must be ignored, says
/// the standard. The crate does not do that.
fn has_odd_key(file: &[u8]) -> bool {
    let key = file.windows(4).position(|name| name == b"tRNS");
    key.is_some_and(|at| file[24] < 8 && file[at + 5] >> file[24] != 0)
}

/// A match can only copy what is already there.
#[test]
fn a_match_from_before_the_start_is_damage() {
    let (mut d, slot) = desk();
    for far in [0, 1, 4] {
        let (mut packed, mut at) = (vec![0x78, 0x01], 16);
        // From the first bit of a code to its last: the last block, with the usual codes. A zero,
        // four more from `far` + 1 bytes ago, and the end.
        let place = format!("{far:05b}");
        for bit in ["1", "10", "00110000", "0000010", &place, "0000000"].concat().bytes() {
            if at % 8 == 0 {
                packed.push(0);
            }
            *packed.last_mut().unwrap() |= (bit - b'0') << (at % 8);
            at += 1;
        }
        packed.extend([0, 5, 0, 1]);
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        add_part(&mut file, b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 1, 8, 0, 0, 0, 0]);
        add_part(&mut file, b"IDAT", &packed);
        add_part(&mut file, b"IEND", &[]);
        assert_eq!(seen(&file).is_some(), far == 0, "the crate agrees");
        let file = write(&mut d, "match.png", &file);
        let (_, _, colours, damaged) = load(&mut d, slot, file).unwrap();
        assert_eq!(damaged, far > 0, "{far}");
        assert!(damaged || colours == [0; 4]);
    }
}

/// Makes the sums of all parts right again, so that the damage gets further.
fn mend(file: &mut [u8]) {
    let mut at = 8;
    while at + 12 <= file.len() {
        let len = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        if len > file.len() || at + 12 + len > file.len() {
            return;
        }
        let sum = crc(&file[at + 4..at + 8 + len]);
        file[at + 8 + len..at + 12 + len].copy_from_slice(&sum.to_be_bytes());
        at += 12 + len;
    }
}

#[test]
fn damaged_bmp_files_do_no_harm() {
    let (mut d, slot) = desk();
    let mut dice = Dice(5);
    let mut counts = [0; 2];
    for _ in 0..4_000 {
        let bits = [1, 4, 8, 16, 24, 32][dice.roll(6)];
        let mut bytes = bmp(&mut dice, bits, 21, 9);
        for _ in 0..dice.roll(4) {
            let end = if dice.roll(3) == 0 { bytes.len() } else { 60 };
            let at = dice.roll(end);
            bytes[at] = dice.roll(256) as u8;
        }
        if dice.roll(4) == 0 {
            bytes.truncate(dice.roll(bytes.len()));
        }
        let file = write(&mut d, "a.bmp", &bytes);
        counts[load(&mut d, slot, file).is_ok() as usize] += 1;
        d.check().unwrap();
    }
    assert!(counts.iter().all(|&count| count > 500), "{counts:?}");
}

/// A `.bmp` file as other programs write it.
fn bmp(dice: &mut Dice, bits: usize, w: usize, h: usize) -> Vec<u8> {
    let colours = if bits <= 8 { 1 << bits } else { 0 };
    let row = (w * bits).div_ceil(32) * 4;
    let start = 54 + 4 * colours;
    let mut file = b"BM".to_vec();
    for number in [start + row * h, 0, start, 40, w, h, 1 | bits << 16, 0, row * h, 0, 0, 0, 0] {
        file.extend((number as u32).to_le_bytes());
    }
    file.extend((0..4 * colours + row * h).map(|_| dice.roll(256) as u8));
    file
}

#[test]
fn bmp_files_with_few_colours_are_right() {
    let (mut d, slot) = desk();
    let mut dice = Dice(6);
    for bits in [1, 4, 8, 16] {
        let bytes = bmp(&mut dice, bits, 21, 9);
        let file = write(&mut d, "a.bmp", &bytes);
        let (w, h, colours, _) = load(&mut d, slot, file).unwrap();
        assert_eq!((w, h), (21, 9));
        let start = u32::from_le_bytes(bytes[10..14].try_into().unwrap()) as usize;
        let row = (21 * bits).div_ceil(32) * 4;
        for (i, colour) in colours.into_iter().enumerate() {
            let (x, line) = (i % 21, &bytes[start + (8 - i / 21) * row..]);
            let expected = if bits == 16 {
                let all = line[2 * x] as u32 | (line[2 * x + 1] as u32) << 8;
                // 31 becomes 255, and everything between in proportion.
                let part = |shift: u32| {
                    let five = all >> shift & 31;
                    five << 3 | five >> 2
                };
                part(10) << 16 | part(5) << 8 | part(0)
            } else {
                let number =
                    (line[x * bits / 8] as usize >> (8 - bits - x * bits % 8)) % (1 << bits);
                let place = 54 + 4 * number;
                u32::from_le_bytes(bytes[place..place + 4].try_into().unwrap()) & 0xff_ffff
            };
            assert_eq!(colour, expected, "{bits} bits, pixel {i}");
        }
    }
}

#[test]
fn a_file_can_go_away_while_it_is_read() {
    let (mut d, slot) = desk();
    let mut dice = Dice(7);
    let bytes = made(&mut dice, 900, 700, ColorType::Rgba, BitDepth::Eight);
    let file = write(&mut d, "big.png", &bytes);
    let one = d.load_picture(slot, file).unwrap();
    pictures::finish(&mut d, &[]);
    d.wait(8);
    d.wait(8);
    let part = d.reading(one).unwrap();
    assert!(part < 50, "{part}");
    // What is there can be seen, and the rest is white.
    let right = expected(&bytes).2;
    assert!(d.colours(one)[..900] == right[..900]);
    assert_eq!(d.pixel(one, 899, 699), 0xff_ffff);
    let small = write(&mut d, "small.png", &made(&mut dice, 5, 5, ColorType::Rgb, BitDepth::Eight));
    assert!(d.load_picture(slot, small).is_err(), "one at a time");

    d.apps.files.remove(ME, file).unwrap();
    d.wait(8);
    assert!(!d.is_reading() && d.is_damaged(one));
    d.close_picture(one);

    // The window closes while the picture is read.
    let file = write(&mut d, "big.png", &bytes);
    assert_ne!(d.load_picture(slot, file).unwrap(), NONE);
    pictures::finish(&mut d, &[]);
    d.wait(8);
    d.close(slot);
    d.wait(8);
    assert!(!d.is_reading());

    // All of it, in the end.
    let slot = d.open_app(App::About);
    assert!(load(&mut d, slot, file).unwrap().2 == right);
}

#[test]
fn pictures_that_are_too_large_are_refused() {
    let (mut d, slot) = desk();
    let mut dice = Dice(8);
    for (w, h, fits) in [
        (WIDE as u32 + 1, 1, false),
        (1, WIDE as u32 + 1, false),
        (WIDE as u32, HIGH as u32 + 1, false),
        (HIGH as u32, WIDE as u32, true),
    ] {
        let mut bytes = made(&mut dice, 3, 3, ColorType::Rgb, BitDepth::Eight);
        bytes[16..20].copy_from_slice(&w.to_be_bytes());
        bytes[20..24].copy_from_slice(&h.to_be_bytes());
        mend(&mut bytes);
        let file = write(&mut d, "a.png", &bytes);
        assert_eq!(d.load_picture(slot, file).is_ok(), fits, "{w} by {h}");
    }
}
