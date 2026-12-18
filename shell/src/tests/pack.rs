//! Packing and unpacking, checked against other programs: Python's `zlib` and `zipfile`, and
//! the usual `tar`. They have to be there, and the tests fail if they are not.

use super::*;
use crate::pack::deflate::Deflater;
use crate::pack::inflate::{Inflater, Progress};
use crate::pack::{Aim, Kind, Packer, What, crc};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder on the real disk that goes away at the end.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let path = std::env::temp_dir().join(format!("chos-pack-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Place(path)
    }

    fn put(&self, name: &str, contents: &[u8]) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn get(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.0.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    /// Runs a program in this folder and returns what it wrote.
    #[track_caller]
    fn run(&self, program: &str, words: &[&str]) -> String {
        let mut command = Command::new(program);
        command.args(words).current_dir(&self.0).env("TZ", "UTC").env("LC_ALL", "C.UTF-8");
        let done = command.output().unwrap_or_else(|error| panic!("{program}: {error}"));
        let errors = String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "{program} {words:?}\n{errors}");
        String::from_utf8_lossy(&done.stdout).into_owned()
    }

    #[track_caller]
    fn python(&self, program: &str) -> String {
        self.run("python3", &["-I", "-c", program])
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Contents of many sorts: empty, short, all the same, text, noise and mixtures.
fn samples() -> Vec<Vec<u8>> {
    let mut random = Random(7);
    let mut all = vec![vec![], vec![b'a'], b"ab".to_vec(), b"abcabcabcabc".to_vec()];
    all.push(vec![0; 70_000]);
    all.push((0..100_000).map(|_| random.next() as u8).collect());
    let words = ["the ", "kernel ", "runs ", "on ", "a ", "card", ".\n", "window ", "Zug "];
    let mut text = Vec::new();
    while text.len() < 200_000 {
        text.extend(random.pick(&words).as_bytes());
    }
    all.push(text);
    for size in [257, 258, 259, 511, 512, 513, 8191, 8192, 8193, 32_767, 32_768, 32_769, 65_537] {
        let few = 1 + random.below(40);
        all.push((0..size).map(|_| random.below(few) as u8).collect());
    }
    // Repeats from exactly as far back as is allowed, and from one further.
    for far in [32_767, 32_768, 32_769] {
        let start: Vec<u8> = (0..far).map(|_| random.next() as u8).collect();
        let mut both = start.clone();
        both.extend(&start[..300]);
        all.push(both);
    }
    // Letters that are so unequal that the codes would get longer than allowed.
    let (mut a, mut b, mut steep) = (1usize, 1usize, Vec::new());
    for letter in 0..24u8 {
        steep.extend(std::iter::repeat_n(letter * 7, a));
        (a, b) = (b, a + b);
    }
    for i in (1..steep.len()).rev() {
        steep.swap(i, random.below(i + 1));
    }
    all.push(steep);
    all
}

fn pack(deflater: &mut Deflater, data: &[u8], random: &mut Random) -> Vec<u8> {
    let (mut at, mut out) = (0, Vec::new());
    deflater.start();
    loop {
        match deflater.step() {
            Progress::Hungry => {
                let room = deflater.room();
                assert!(room > 0);
                let most = room.min(data.len() - at);
                let count = if most > 1 { 1 + random.below(most) } else { most };
                deflater.feed(&data[at..at + count]);
                at += count;
            }
            Progress::Done => break,
            _ => {}
        }
        out.extend(deflater.out());
        deflater.take();
    }
    out.extend(deflater.out());
    deflater.take();
    out
}

/// Returns what came out, if the data was right, and how many bytes were left over.
fn unpack(inflater: &mut Inflater, data: &[u8], random: &mut Random) -> Option<(Vec<u8>, usize)> {
    let (mut at, mut out) = (0, Vec::new());
    inflater.start();
    // Each step makes or uses something. A thousand times as much is all there can be.
    for _ in 0..data.len() * 1100 + 1000 {
        let progress = inflater.step();
        let mut made = 0;
        while !inflater.out().is_empty() {
            let count = 1 + random.below(inflater.out().len());
            out.extend(&inflater.out()[..count]);
            inflater.take(count);
            made += count;
        }
        assert!(made <= 256 + 257, "a step made {made} bytes");
        match progress {
            Progress::More => {}
            Progress::Hungry => {
                let most = (data.len() - at).min(512);
                let count = if most > 1 { 1 + random.below(most) } else { most };
                at += inflater.feed(&data[at..at + count]);
            }
            Progress::Done => return Some((out, data.len() - at + inflater.unused() as usize)),
            Progress::Broken => return None,
        }
    }
    panic!("this never ends");
}

#[test]
fn check_numbers_are_right() {
    assert_eq!(crc::crc(0, b"123456789"), 0xcbf4_3926);
    assert_eq!(crc::crc(crc::crc(0, b"1234"), b"56789"), 0xcbf4_3926);
    assert_eq!(crc::crc(0, b""), 0);
}

#[test]
fn packed_data_can_be_read_by_others() {
    let place = Place::new("deflate");
    let mut random = Random(1);
    let mut deflater: Box<Deflater> = zeroed();
    let mut inflater: Box<Inflater> = zeroed();
    let samples = samples();
    for (i, sample) in samples.iter().enumerate() {
        let packed = pack(&mut deflater, sample, &mut random);
        // Never more than a little larger, and text gets a lot smaller.
        assert!(packed.len() <= sample.len() + sample.len() / 1000 + 20, "{i}: {}", packed.len());
        if i == 6 {
            assert!(packed.len() < sample.len() / 3, "{} of {}", packed.len(), sample.len());
        }
        let (back, left) = unpack(&mut inflater, &packed, &mut random).unwrap();
        assert!(back == *sample && left == 0, "sample {i}");
        place.put(&format!("{i}.raw"), sample);
        place.put(&format!("{i}.packed"), &packed);
    }
    place.python(&format!(
        "import zlib
for i in range({}):
    unpacker = zlib.decompressobj(-15)
    out = unpacker.decompress(open(f'{{i}}.packed', 'rb').read()) + unpacker.flush()
    assert out == open(f'{{i}}.raw', 'rb').read(), i
    assert unpacker.eof and not unpacker.unused_data, i",
        samples.len()
    ));
}

#[test]
fn data_packed_by_others_can_be_read() {
    let place = Place::new("inflate");
    let samples = samples();
    for (i, sample) in samples.iter().enumerate() {
        place.put(&format!("{i}.raw"), sample);
    }
    place.python(&format!(
        "import zlib
for i in range({}):
    raw = open(f'{{i}}.raw', 'rb').read()
    for level in (0, 1, 6, 9):
        for strategy in (zlib.Z_DEFAULT_STRATEGY, zlib.Z_HUFFMAN_ONLY, zlib.Z_RLE, zlib.Z_FIXED):
            packer = zlib.compressobj(level, zlib.DEFLATED, -15, 9, strategy)
            half = len(raw) // 2
            out = packer.compress(raw[:half]) + packer.flush(zlib.Z_FULL_FLUSH)
            out += packer.compress(raw[half:]) + packer.flush()
            open(f'{{i}}.{{level}}.{{strategy}}', 'wb').write(out + b'left over')",
        samples.len()
    ));
    let mut random = Random(2);
    let mut inflater: Box<Inflater> = zeroed();
    for (i, sample) in samples.iter().enumerate() {
        for level in [0, 1, 6, 9] {
            for strategy in [0, 2, 3, 4] {
                let packed = place.get(&format!("{i}.{level}.{strategy}"));
                let result = unpack(&mut inflater, &packed, &mut random);
                let (back, left) = result.unwrap_or_else(|| panic!("{i} {level} {strategy}"));
                assert!(back == *sample, "{i} {level} {strategy}");
                assert_eq!(left, "left over".len(), "{i} {level} {strategy}");
            }
        }
    }
}

/// Python says what is right and what is not, and this has to agree.
#[test]
fn damaged_data_is_noticed() {
    let place = Place::new("damaged");
    let mut random = Random(3);
    let mut inflater: Box<Inflater> = zeroed();
    let mut deflater: Box<Deflater> = zeroed();
    let sample: Vec<u8> = (0..3000).map(|i| b"abcdefgh"[(i * i / 7 + i) % 8]).collect();
    let packed = pack(&mut deflater, &sample, &mut random);
    let mut all = Vec::new();
    let mut results = Vec::new();
    for i in 0..6000 {
        let mut data = match i % 3 {
            0 => packed.clone(),
            1 => (0..1 + random.below(200)).map(|_| random.next() as u8).collect(),
            _ => packed[..random.below(packed.len())].to_vec(),
        };
        if i % 3 == 0 {
            for _ in 0..1 + random.below(3) {
                // Mostly near the start, where the codes are.
                let most = if random.below(2) == 0 { 50 } else { data.len() };
                let at = random.below(most);
                data[at] ^= 1 << random.below(8);
            }
        }
        if i % 3 == 1 {
            data[0] = data[0] & !6 | [2, 4][random.below(2)];
        }
        all.extend((data.len() as u32).to_le_bytes());
        all.extend(&data);
        let result = unpack(&mut inflater, &data, &mut random);
        results.push(result.map_or(0, |(out, _)| 1 + crc::crc(0, &out) as u64));
    }
    place.put("all", &all);
    let theirs = place.python(
        "import zlib
all = open('all', 'rb').read()
at = 0
while at < len(all):
    size = int.from_bytes(all[at:at + 4], 'little')
    at += 4
    unpacker = zlib.decompressobj(-15)
    try:
        out = unpacker.decompress(all[at:at + size])
        print(1 + zlib.crc32(out) if unpacker.eof else 0)
    except zlib.error:
        print(0)
    at += size",
    );
    let theirs: Vec<u64> = theirs.lines().map(|line| line.parse().unwrap()).collect();
    assert_eq!(theirs.len(), results.len());
    let good = results.iter().filter(|&&result| result != 0).count();
    assert!(good > 20 && good < 3000, "{good}");
    for (i, (ours, theirs)) in results.iter().zip(&theirs).enumerate() {
        assert_eq!(ours, theirs, "{i}");
    }
}

// ---- Whole archives ----

/// Files, a machine, and what it said.
struct Desk {
    files: Box<Files>,
    packer: Box<Packer>,
    said: Vec<String>,
}

const ZONE: i32 = 120;

impl Desk {
    fn new() -> Desk {
        let mut files: Box<Files> = zeroed();
        files.start(NOW);
        files.add_home(ME, b"me").unwrap();
        Desk { files, packer: zeroed(), said: Vec::new() }
    }

    fn find(&self, path: &str) -> Id {
        self.files.find(ROOT, Id::TOP, path.as_bytes()).unwrap_or_else(|_| panic!("{path}"))
    }

    fn put(&mut self, path: &str, contents: &[u8]) -> Id {
        let mut folder = Id::TOP;
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        for part in &parts[..parts.len() - 1] {
            let found = self.files.find(ME, folder, part.as_bytes());
            folder = found.unwrap_or_else(|_| {
                self.files.create(ME, folder, part.as_bytes(), crate::files::FOLDER).unwrap()
            });
        }
        let id = self.files.create(ME, folder, parts[parts.len() - 1].as_bytes(), FILE).unwrap();
        self.files.write(ME, id, 0, contents).unwrap();
        id
    }

    /// Runs to the end. Accepts everything if `take`. Returns true if it got there.
    fn go(&mut self, take: bool) -> bool {
        self.said.clear();
        for _ in 0..3_000_000 {
            let step = self.packer.step(&mut self.files);
            let name = String::from_utf8_lossy(self.packer.name.bytes()).into_owned();
            let why = String::from_utf8_lossy(step.why).into_owned();
            match step.what {
                What::Busy => {}
                What::Found if take => self.packer.accept(),
                What::Found => {
                    self.said.push(format!("{name} {}", self.packer.length));
                    self.packer.skip();
                }
                What::Made => self.said.push(name),
                What::Trouble => self.said.push(format!("! {name}: {why}")),
                What::Failed => {
                    self.said.push(format!("FAILED {why}"));
                    return false;
                }
                What::Done => {
                    self.files.assert_sound();
                    return true;
                }
                What::Wants => panic!("nothing was asked for"),
            }
        }
        panic!("this never ends");
    }

    /// Unpacks an archive with these contents into a new folder, `/home/me/out`.
    fn unpack(&mut self, archive: &[u8]) -> bool {
        self.open(archive, Aim::All, false)
    }

    fn open(&mut self, archive: &[u8], aim: Aim, replace: bool) -> bool {
        self.try_remove("/home/me/out");
        self.try_remove("/home/me/archive");
        let id = self.put("/home/me/archive", archive);
        let home = self.find("/home/me");
        let into = self.files.create(ME, home, b"out", crate::files::FOLDER).unwrap();
        self.packer.open(&self.files, ME, ZONE, id, into, aim, replace).unwrap();
        let done = self.go(aim != Aim::List);
        self.files.assert_sound();
        done
    }

    fn try_remove(&mut self, path: &str) {
        if let Ok(id) = self.files.find(ROOT, Id::TOP, path.as_bytes()) {
            self.files.remove_tree(ROOT, id).unwrap();
        }
    }

    /// Packs these, called by what they are called in `/home/me`.
    fn make(&mut self, kind: Kind, names: &[&str]) -> Vec<u8> {
        self.try_remove("/home/me/made");
        let id = self.put("/home/me/made", b"");
        self.packer.make(ME, ZONE, id, kind);
        let mut names = names.iter();
        self.said.clear();
        for _ in 0..3_000_000 {
            let step = self.packer.step(&mut self.files);
            let name = String::from_utf8_lossy(self.packer.name.bytes()).into_owned();
            match step.what {
                What::Busy => {}
                What::Wants => match names.next() {
                    Some(name) => {
                        let id = self.find(&format!("/home/me/{name}"));
                        self.packer.add(id, name.as_bytes());
                    }
                    None => self.packer.end(),
                },
                What::Made => self.said.push(name),
                What::Trouble => {
                    self.said.push(format!("! {name}: {}", String::from_utf8_lossy(step.why)));
                }
                What::Done => {
                    self.files.assert_sound();
                    return contents(&self.files, id);
                }
                What::Failed => panic!("{}", String::from_utf8_lossy(step.why)),
                What::Found => panic!(),
            }
        }
        panic!("this never ends");
    }

    /// Every file below a folder with its contents, and every folder with nothing.
    fn tree(&self, path: &str) -> Vec<(String, Option<Vec<u8>>)> {
        let top = self.find(path);
        let (mut at, mut all) = (top, Vec::new());
        loop {
            at = self.files.walk(ROOT, top, at, true).unwrap();
            if !at.exists() {
                return all;
            }
            let mut name = Text::<600>::new();
            self.files.path_below(top, at, b'/', &mut name).unwrap();
            let name = String::from_utf8_lossy(&name.bytes()[1..]).into_owned();
            let folder = self.files.is_folder(at);
            all.push((name, (!folder).then(|| contents(&self.files, at))));
        }
    }
}

/// The same for a real folder.
fn real_tree(top: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let mut all = Vec::new();
    let mut waiting = vec![top.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(top).unwrap().to_str().unwrap().to_owned();
            if path.is_dir() {
                waiting.push(path);
                all.push((name, None));
            } else {
                all.push((name, Some(std::fs::read(path).unwrap())));
            }
        }
    }
    all.sort();
    all
}

fn sorted<T: Ord>(mut all: Vec<T>) -> Vec<T> {
    all.sort();
    all
}

/// A folder with all sorts of things in it.
fn fill(desk: &mut Desk) {
    let samples = samples();
    desk.put("/home/me/work/notes.txt", b"Hello.\n");
    desk.put("/home/me/work/empty", b"");
    desk.put("/home/me/work/deep/er/still/text", &samples[6]);
    desk.put("/home/me/work/deep/noise", &samples[5]);
    desk.put("/home/me/work/Gr\u{fc}\u{df}e \u{6771}\u{4eac}.txt", b"hi");
    let long = "a long name that takes up a lot of room ";
    let long = format!("/home/me/work/{long}1/{long}2/{long}3/{long}4/end");
    desk.put(&long, &samples[4]);
    let work = desk.find("/home/me/work");
    desk.files.create(ME, work, b"nothing in it", crate::files::FOLDER).unwrap();
    let id = desk.find("/home/me/work/notes.txt");
    desk.files.set_mode(ME, id, 0o700).unwrap();
    desk.files.set_changed(ME, id, 1_700_000_000).unwrap();
}

#[test]
fn zip_files_can_be_read_by_others() {
    let place = Place::new("make-zip");
    let mut desk = Desk::new();
    fill(&mut desk);
    let single = desk.put("/home/me/single.bin", &samples()[7]);
    desk.files.set_changed(ME, single, NOW).unwrap();
    // Something that is named twice is in it once.
    let archive = desk.make(Kind::Zip, &["work", "single.bin", "work/notes.txt"]);
    assert_eq!(desk.said.len(), 16, "{:?}", desk.said);
    place.put("a.zip", &archive);
    let told = place.python(
        "import zipfile
file = zipfile.ZipFile('a.zip')
assert file.testzip() is None
assert len(set(file.namelist())) == len(file.namelist()) == 16
info = file.getinfo('work/notes.txt')
print(info.date_time, oct(info.external_attr >> 16), info.create_system)
print(file.getinfo('work/deep/').is_dir(), oct(file.getinfo('work/deep/').external_attr >> 16))
file.extractall('out')",
    );
    // 1,700,000,000 is 22:13:20 UTC, and the clock here is two hours ahead.
    let expected = "(2023, 11, 15, 0, 13, 20) 0o100700 3\nTrue 0o40755\n";
    assert_eq!(told, expected);
    assert_eq!(sorted(desk.tree("/home/me/work")), real_tree(&place.0.join("out/work")));
    // And it comes back the same.
    let before = desk.tree("/home/me/work");
    assert!(desk.unpack(&archive), "{:?}", desk.said);
    assert_eq!(desk.tree("/home/me/out/work"), before);
    let info = desk.files.info(desk.find("/home/me/out/work/notes.txt")).unwrap();
    assert_eq!((info.changed, info.mode), (1_700_000_000, 0o700));
    assert_eq!(desk.packer.troubles, 0);
}

#[test]
fn tar_files_can_be_read_by_others() {
    for (kind, name) in [(Kind::Tar, "a.tar"), (Kind::TarGz, "a.tar.gz")] {
        let place = Place::new(name);
        let mut desk = Desk::new();
        fill(&mut desk);
        let archive = desk.make(kind, &["work"]);
        assert_eq!(desk.said.len(), 15, "{:?}", desk.said);
        place.put(name, &archive);
        std::fs::create_dir(place.0.join("out")).unwrap();
        place.run("tar", &["-xf", name, "-C", "out"]);
        let list = place.run("tar", &["-tvf", name]);
        let notes = list.lines().find(|line| line.ends_with("work/notes.txt")).unwrap();
        assert!(notes.starts_with("-rwx------ 1000/1000"), "{notes}");
        assert!(notes.contains("2023-11-14 22:13"), "{notes}");
        assert_eq!(sorted(desk.tree("/home/me/work")), real_tree(&place.0.join("out/work")));
        place.python(&format!("import tarfile; tarfile.open('{name}').getmembers()"));
        let before = desk.tree("/home/me/work");
        assert!(desk.unpack(&archive), "{:?}", desk.said);
        assert_eq!(desk.tree("/home/me/out/work"), before);
        let info = desk.files.info(desk.find("/home/me/out/work/notes.txt")).unwrap();
        assert_eq!((info.changed, info.mode), (1_700_000_000, 0o700));
    }
}

#[test]
fn archives_made_by_others_can_be_unpacked() {
    let place = Place::new("theirs");
    let samples = samples();
    place.put("in/notes.txt", b"Hello.\n");
    place.put("in/empty", b"");
    place.put("in/deep/er/text", &samples[6]);
    place.put("in/deep/noise", &samples[5]);
    let long = "another long name that takes up a lot of room";
    place.put(&format!("in/{long}/{long}/{long}/end"), &samples[4]);
    place.put("in/Gr\u{fc}\u{df}e", b"hi");
    std::fs::create_dir(place.0.join("in/bare")).unwrap();
    place.python(
        "import zipfile, shutil, io
shutil.make_archive('plain', 'zip', '.', 'in')
import os
names = []
for folder, folders, files in os.walk('in'):
    names += [os.path.join(folder, name) for name in folders + files]
with zipfile.ZipFile('stored.zip', 'w') as file:
    for name in names: file.write(name)
with zipfile.ZipFile('best.zip', 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as file:
    for name in names: file.write(name)
    file.comment = b'PK\\x05\\x06 a comment that looks like the end' * 100
# Written without going back, so the sizes come after the contents.
class Pipe(io.RawIOBase):
    def __init__(self): self.out = b''
    def writable(self): return True
    def write(self, data): self.out += bytes(data); return len(data)
pipe = Pipe()
with zipfile.ZipFile(pipe, 'w', zipfile.ZIP_DEFLATED) as file:
    for name in names: file.write(name)
open('piped.zip', 'wb').write(pipe.out)
open('program.zip', 'wb').write(b'#!/bin/sh\\n' * 100 + open('best.zip', 'rb').read())",
    );
    for format in ["v7", "ustar", "gnu", "pax", "posix"] {
        let name = format!("{format}.tar");
        // The oldest kind has no room for long names.
        let skip = if format == "v7" { "--exclude=another*" } else { "--exclude=-" };
        place.run("tar", &["-cf", &name, &format!("--format={format}"), skip, "in"]);
        place.run("tar", &["-czf", &format!("{format}.tgz"), skip, "./in"]);
    }
    place.run("sh", &["-c", "cat gnu.tar | gzip -n > one.gz; split -b 100000 gnu.tar part"]);
    // Several gzip files in a row are one.
    place.run("sh", &["-c", "for part in part*; do gzip -c $part; done > many.gz"]);

    let expected = real_tree(&place.0.join("in"));
    let short: Vec<_> =
        expected.iter().filter(|(name, _)| !name.starts_with("another")).cloned().collect();
    let mut desk = Desk::new();
    let zips = ["plain.zip", "stored.zip", "best.zip", "piped.zip", "program.zip"];
    let tars = ["ustar", "gnu", "pax", "posix", "v7"];
    let tars = tars.iter().flat_map(|name| [format!("{name}.tar"), format!("{name}.tgz")]);
    let more = ["one.gz", "many.gz"];
    let all = zips.iter().chain(&more).map(|name| name.to_string()).chain(tars);
    let mut count = 0;
    for name in all {
        let archive = place.get(&name);
        assert!(desk.unpack(&archive), "{name}: {:?}", desk.said);
        assert_eq!(desk.packer.troubles, 0, "{name}: {:?}", desk.said);
        let expected = if name.starts_with("v7") { &short } else { &expected };
        let tree = sorted(desk.tree("/home/me/out/in"));
        assert!(tree == *expected, "{name}: {:?}", desk.said);
        // A list says the same and unpacks nothing.
        assert!(desk.open(&archive, Aim::List, false), "{name}");
        assert!(desk.tree("/home/me/out").is_empty());
        assert!(desk.said.iter().any(|line| line == "in/notes.txt 7"), "{:?}", desk.said);
        count += 1;
    }
    assert_eq!(count, 17);
}

/// Makes ZIP and tar files with any names, however bad.
fn bad_names(place: &Place, names: &[&str]) {
    let list: Vec<String> =
        names.iter().map(|name| format!("bytes({:?}).decode()", name.as_bytes())).collect();
    place.python(&format!(
        "import zipfile, tarfile, io
names = [{}]
with zipfile.ZipFile('bad.zip', 'w') as file:
    for name in names:
        info = zipfile.ZipInfo('x')
        info.filename = name
        file.writestr(info, 'bad')
with tarfile.open('bad.tar', 'w') as file:
    for name in names:
        info = tarfile.TarInfo(name)
        info.size = 3
        file.addfile(info, io.BytesIO(b'bad'))",
        list.join(", ")
    ));
}

#[test]
fn nothing_lands_outside_the_folder() {
    let place = Place::new("climb");
    let bad = [
        "../up",
        "../../up",
        "a/../../up",
        "a/../b",
        "..",
        "/up",
        "/home/me/up",
        "//server/up",
        "C:/up",
        "c:up",
        "C:\\\\up",
        "..\\\\up",
        "a\\\\..\\\\..\\\\up",
        "\\\\up",
        "a/b\\\\c",
        "line\\nbreak",
        "bell\\x07",
        "dot.",
        "space ",
        "what?",
        "a/.../b",
        "x/ /y",
    ];
    let bad: Vec<String> = bad.iter().map(|name| name.replace("\\\\", "\\")).collect();
    let bad: Vec<String> =
        bad.iter().map(|name| name.replace("\\n", "\n").replace("\\x07", "\x07")).collect();
    let long = "n".repeat(65);
    let deep = "folder/".repeat(80) + "end";
    let mut names: Vec<&str> = bad.iter().map(String::as_str).collect();
    names.extend([long.as_str(), deep.as_str(), "good/./file", "good//other"]);
    bad_names(&place, &names);
    for name in ["bad.zip", "bad.tar"] {
        let mut desk = Desk::new();
        desk.put("/home/me/keep", b"safe");
        let before = desk.tree("/");
        assert!(desk.unpack(&place.get(name)), "{name}: {:?}", desk.said);
        let made: Vec<String> =
            desk.tree("/home/me/out").into_iter().map(|(name, _)| name).collect();
        let files: Vec<&str> =
            made.iter().map(String::as_str).filter(|name| !name.starts_with("folder")).collect();
        assert_eq!(files, ["good", "good/file", "good/other"], "{name}");
        assert_eq!(desk.packer.troubles as usize, names.len() - 2, "{name}: {:?}", desk.said);
        desk.try_remove("/home/me/out");
        desk.try_remove("/home/me/archive");
        assert_eq!(desk.tree("/"), before, "{name}");
    }
}

#[test]
fn folders_that_are_there_keep_their_rights() {
    let place = Place::new("rights");
    place.python(
        "import zipfile, tarfile
with zipfile.ZipFile('a.zip', 'w') as zip, tarfile.open('a.tar', 'w') as tar:
    for name in ['mine/', 'mine/new/']:
        info = zipfile.ZipInfo(name)
        info.external_attr = 0o40755 << 16
        zip.writestr(info, '')
        info = tarfile.TarInfo(name)
        info.type, info.mode = tarfile.DIRTYPE, 0o755
        tar.addfile(info)",
    );
    for name in ["a.zip", "a.tar"] {
        let mut desk = Desk::new();
        desk.put("/home/me/out/mine/secret", b"");
        let mine = desk.find("/home/me/out/mine");
        desk.files.set_mode(ME, mine, 0o700).unwrap();
        let (id, into) =
            (desk.put("/home/me/archive", &place.get(name)), desk.find("/home/me/out"));
        desk.packer.open(&desk.files, ME, ZONE, id, into, Aim::All, false).unwrap();
        assert!(desk.go(true), "{name}: {:?}", desk.said);
        let mode = |path| desk.files.info(desk.find(path)).unwrap().mode;
        assert_eq!(mode("/home/me/out/mine"), 0o700, "{name}");
        assert_eq!(mode("/home/me/out/mine/new"), 0o755, "{name}");
    }
}

#[test]
fn things_that_are_there_are_safe() {
    let place = Place::new("there");
    place.python(
        "import zipfile
with zipfile.ZipFile('a.zip', 'w', zipfile.ZIP_DEFLATED) as file:
    file.writestr('a.txt', 'new' * 100)
    file.writestr('A.TXT', 'again')
    file.writestr('folder', 'a file')
    file.writestr('file/inside', 'no')
    file.writestr('good', 'yes')",
    );
    let archive = place.get("a.zip");
    for replace in [false, true] {
        let mut desk = Desk::new();
        let id = desk.put("/home/me/archive", &archive);
        desk.put("/home/me/out/a.txt", b"old");
        desk.put("/home/me/out/folder/b", b"b");
        desk.put("/home/me/out/file", b"f");
        let into = desk.find("/home/me/out");
        desk.packer.open(&desk.files, ME, ZONE, id, into, Aim::Some, replace).unwrap();
        assert!(desk.go(true));
        let expected: &[u8] = if replace { b"again" } else { b"old" };
        assert_eq!(contents(&desk.files, desk.find("/home/me/out/a.txt")), expected);
        assert_eq!(desk.packer.troubles, if replace { 2 } else { 4 }, "{:?}", desk.said);
        assert_eq!(desk.tree("/home/me/out").len(), 5);
        // A damaged file does not replace a good one.
        let mut damaged = archive.clone();
        let at = archive.windows(3).position(|bytes| bytes == b"yes").unwrap_or(40);
        damaged[at] ^= 0x10;
        let place = desk.files.find(ME, into, b"a.txt").unwrap();
        let before = contents(&desk.files, place);
        damaged[35 + 3] ^= 0xff;
        desk.files.cut_to(ME, id, 0).unwrap();
        desk.files.write(ME, id, 0, &damaged).unwrap();
        desk.packer.open(&desk.files, ME, ZONE, id, into, Aim::Some, true).unwrap();
        desk.go(true);
        let after = contents(&desk.files, desk.find("/home/me/out/a.txt"));
        assert!(after == before || after == b"again", "{:?}", desk.said);
        assert!(desk.tree("/home/me/out").iter().all(|(name, _)| !name.contains("unpacking")));
    }
}

#[test]
fn an_archive_never_replaces_itself() {
    let mut from = Desk::new();
    from.put("/home/me/a.zip", b"not what is there");
    let archive = from.make(Kind::Zip, &["a.zip"]);
    let mut desk = Desk::new();
    let id = desk.put("/home/me/out/a.zip", &archive);
    let into = desk.find("/home/me/out");
    desk.packer.open(&desk.files, ME, ZONE, id, into, Aim::All, true).unwrap();
    desk.go(true);
    assert_eq!(desk.packer.troubles, 1, "{:?}", desk.said);
    assert!(desk.said.iter().any(|said| said.contains("It would replace the file")));
    assert!(contents(&desk.files, desk.find("/home/me/out/a.zip")) == archive);
}

#[test]
fn bombs_are_refused() {
    let place = Place::new("bombs");
    place.python(
        "import zipfile, zlib, struct, gzip, tarfile, io
# Honest, but it would fill the whole disk.
with zipfile.ZipFile('large.zip', 'w', zipfile.ZIP_DEFLATED) as file:
    for i in range(3): file.writestr(f'{i}', bytes(900_000))
with zipfile.ZipFile('huge.zip', 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as file:
    for i in range(10): file.writestr(f'{i}', bytes(10_000_000))
with zipfile.ZipFile('many.zip', 'w') as file:
    for i in range(300): file.writestr(f'{i}', '')
# One that says it is small.
data = open('large.zip', 'rb').read()
open('liar.zip', 'wb').write(data.replace(struct.pack('<I', 900_000), struct.pack('<I', 1000)))
# Many files that share their contents.
with zipfile.ZipFile('one.zip', 'w', zipfile.ZIP_DEFLATED) as file:
    file.writestr('x', bytes(100_000))
data = open('one.zip', 'rb').read()
at = data.index(b'PK\\x01\\x02')
end = data.index(b'PK\\x05\\x06')
line = data[at:end]
open('shared.zip', 'wb').write(data[:at] + line * 9
    + struct.pack('<4sHHHHIIH', b'PK\\x05\\x06', 0, 0, 9, 9, len(line) * 9, at, 0))
# A tar file that goes on for ever, nearly.
info = tarfile.TarInfo('zeros'); info.size = 200_000_000
with gzip.open('bomb.tgz', 'wb', 9) as file:
    file.write(info.tobuf())
    for i in range(200): file.write(bytes(1_000_000))
info.name = 'x'; info.type = b'x'; info.size = 60_000_000
with gzip.open('extra.tgz', 'wb', 9) as file:
    file.write(info.tobuf())
    for i in range(60): file.write(bytes(1_000_000))",
    );
    let check = |name: &str, why: &str| {
        let mut desk = Desk::new();
        let done = desk.unpack(&place.get(name));
        let said = desk.said.join("\n");
        assert!(!done && said.contains(why), "{name}: {said}");
        assert!(desk.tree("/home/me/out").is_empty(), "{name}: {said}");
    };
    check("large.zip", "The disk is full");
    check("huge.zip", "hundreds of times");
    check("many.zip", "too many files");
    check("shared.zip", "share their data");
    check("bomb.tgz", "The disk is full");
    check("extra.tgz", "hundreds of times");
    let mut desk = Desk::new();
    assert!(desk.unpack(&place.get("liar.zip")));
    assert_eq!(desk.packer.troubles, 3, "{:?}", desk.said);
    assert!(desk.said[0].contains("larger inside"), "{:?}", desk.said);
    assert!(desk.tree("/home/me/out").is_empty());
}

#[test]
fn what_cannot_be_opened_is_said() {
    let place = Place::new("cannot");
    place.python(
        "import zipfile, tarfile, io, struct
with zipfile.ZipFile('a.zip', 'w', zipfile.ZIP_BZIP2) as file:
    file.writestr('other', 'x' * 1000)
    link = zipfile.ZipInfo('link'); link.create_system = 3; link.external_attr = 0o120777 << 16
    file.writestr(link, '/etc/passwd')
    file.writestr('good', 'yes', zipfile.ZIP_STORED)
data = bytearray(open('a.zip', 'rb').read())
locked = bytearray(data)
at = locked.index(b'PK\\x01\\x02')
locked[at + 8] |= 1
open('locked.zip', 'wb').write(locked)
with zipfile.ZipFile('z64.zip', 'w') as file:
    for i in range(65_535): file.writestr('%x' % i, '')
open('z64.zip', 'ab').close()
data = open('z64.zip', 'rb').read()
open('z64.zip', 'wb').write(data[-200:])
with tarfile.open('a.tar', 'w') as file:
    for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.CHRTYPE, tarfile.FIFOTYPE, b'Q'):
        info = tarfile.TarInfo('kind' + kind.decode()); info.type = kind
        info.linkname = '/etc/passwd'
        file.addfile(info)
    info = tarfile.TarInfo('good'); info.size = 3
    file.addfile(info, io.BytesIO(b'yes'))",
    );
    let check = |name: &str, troubles: u32, why: &str| {
        let mut desk = Desk::new();
        desk.unpack(&place.get(name));
        let said = desk.said.join("\n");
        assert!(said.contains(why), "{name}: {said}");
        assert_eq!(desk.packer.troubles, troubles, "{name}: {said}");
        let tree = desk.tree("/home/me/out");
        if troubles > 1 {
            assert_eq!(tree, [("good".to_owned(), Some(b"yes".to_vec()))]);
        }
    };
    check("a.zip", 2, "! other: It is packed in a way that chos does not know.");
    check("a.zip", 2, "! link: This is a link.");
    check("locked.zip", 2, "locked with a password");
    check("z64.zip", 1, "ZIP64");
    check("a.tar", 5, "! kind2: This is a link.");
    check("a.tar", 5, "! kind3: This is not a file or folder");
    let mut desk = Desk::new();
    for noise in [&b""[..], b"PK", b"PK\x03\x04", b"Just some text.", &[0; 5000]] {
        assert!(!desk.unpack(noise), "{noise:?} {:?}", desk.said);
        assert!(desk.said[0].contains("not a ZIP or tar file"), "{:?}", desk.said);
    }
}

/// Whatever happens to an archive, what comes out is either right or not there, nothing
/// outside is touched, and it ends.
#[test]
fn damaged_archives_do_no_harm() {
    let mut desk = Desk::new();
    desk.put("/home/me/work/a.txt", b"some text, some text, some text, some text");
    desk.put("/home/me/work/b/c", &samples()[7]);
    desk.put("/home/me/work/b/d", &(0..900).map(|i| (i * i) as u8).collect::<Vec<u8>>());
    let all: Vec<Vec<u8>> =
        [Kind::Zip, Kind::Tar, Kind::TarGz].map(|kind| desk.make(kind, &["work"])).to_vec();
    let right = desk.tree("/home/me/work");
    in_parallel(6, |seed| {
        let mut random = Random(seed + 100);
        let mut desk = Desk::new();
        let before = desk.tree("/");
        for round in 0..1500 {
            let which = random.below(3);
            let mut archive = all[which].clone();
            match random.below(4) {
                0 => archive.truncate(random.below(archive.len())),
                1 => {
                    let at = random.below(archive.len());
                    archive.drain(at..(at + 1 + random.below(40)).min(all[which].len()));
                }
                _ => {
                    for _ in 0..1 + random.below(4) {
                        // Half of them in the headings.
                        let near = [0, archive.len().saturating_sub(400)][random.below(2)];
                        let at = if random.below(2) == 0 {
                            (near + random.below(400)).min(archive.len() - 1)
                        } else {
                            random.below(archive.len())
                        };
                        archive[at] = match random.below(3) {
                            0 => random.next() as u8,
                            1 => 0xff,
                            _ => archive[at] ^ 1 << random.below(8),
                        };
                    }
                }
            }
            desk.unpack(&archive);
            let tree = desk.tree("/home/me/out");
            for (name, contents) in &tree {
                assert!(!name.contains("unpacking"));
                // A plain tar file has no check number for the contents, so it cannot know.
                let Some(contents) = contents else { continue };
                // The damage can also turn a folder into a file with nothing in it.
                if which == 0 && !contents.is_empty() {
                    let known = right.iter().any(|(_, right)| right.as_ref() == Some(contents));
                    assert!(known, "{seed} {round} {name}: {:?}", desk.said);
                }
            }
            desk.try_remove("/home/me/out");
            desk.try_remove("/home/me/archive");
            assert_eq!(desk.tree("/"), before, "{seed} {round}");
        }
    });
}

#[test]
fn stopping_leaves_nothing_half_done() {
    let mut desk = Desk::new();
    fill(&mut desk);
    for kind in [Kind::Zip, Kind::Tar, Kind::TarGz] {
        let whole = desk.make(kind, &["work"]);
        for steps in [0, 1, 2, 5, 20, 100, 400] {
            desk.try_remove("/home/me/made");
            let id = desk.put("/home/me/made", b"");
            desk.packer.make(ME, ZONE, id, kind);
            desk.packer.step(&mut desk.files);
            let work = desk.find("/home/me/work");
            desk.packer.add(work, b"work");
            for _ in 0..steps {
                desk.packer.step(&mut desk.files);
            }
            desk.packer.stop(&mut desk.files);
            assert!(desk.files.find(ME, Id::TOP, b"/home/me/made").is_err());

            desk.try_remove("/home/me/archive");
            let id = desk.put("/home/me/archive", &whole);
            desk.try_remove("/home/me/out");
            let home = desk.find("/home/me");
            let into = desk.files.create(ME, home, b"out", crate::files::FOLDER).unwrap();
            desk.packer.open(&desk.files, ME, ZONE, id, into, Aim::All, false).unwrap();
            for _ in 0..steps {
                if desk.packer.step(&mut desk.files).what == What::Found {
                    desk.packer.accept();
                }
            }
            desk.packer.stop(&mut desk.files);
            let right = desk.tree("/home/me/work");
            for (name, contents) in desk.tree("/home/me/out") {
                let name = name.strip_prefix("work").unwrap().trim_start_matches('/').to_owned();
                assert!(name.is_empty() || right.contains(&(name.clone(), contents)), "{name}");
            }
        }
    }
}

#[test]
fn what_may_not_be_read_is_left_out() {
    let mut desk = Desk::new();
    desk.put("/home/me/work/open", b"yes");
    let file = desk.put("/home/me/work/secret", b"no");
    desk.put("/home/me/work/closed/inside", b"no");
    let closed = desk.find("/home/me/work/closed");
    desk.files.set_mode(ME, file, 0).unwrap();
    desk.files.set_mode(ME, closed, 0).unwrap();
    let archive = desk.make(Kind::Zip, &["work"]);
    assert_eq!(desk.packer.troubles, 2, "{:?}", desk.said);
    assert!(desk.unpack(&archive));
    let names: Vec<String> = desk.tree("/home/me/out").into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["work", "work/closed", "work/open"]);
    // The archive does not contain itself.
    let archive = desk.make(Kind::Tar, &["work/open", "made"]);
    assert_eq!(desk.packer.troubles, 1, "{:?}", desk.said);
    assert!(desk.unpack(&archive));
    assert_eq!(desk.tree("/home/me/out").len(), 2);
}
