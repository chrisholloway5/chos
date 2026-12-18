use super::*;
use std::collections::HashSet;

const COMMANDS: &[&str] = &[
    "ls",
    "ls -la",
    "ls -lhtr",
    "ls -RF",
    "dir",
    "dir /s /b",
    "dir /a /o-s",
    "cd",
    "cd ..",
    "cd -",
    "pwd",
    "cat",
    "cat -n",
    "type",
    "echo",
    "echo -n",
    "mkdir",
    "mkdir -p",
    "md",
    "rm",
    "rm -rf",
    "del /q",
    "rmdir",
    "rd /s",
    "cp",
    "cp -r",
    "cp -rv",
    "copy",
    "copy /y",
    "mv",
    "move /y",
    "ren",
    "touch",
    "find",
    "find -name",
    "find -type f",
    "find /i",
    "grep",
    "grep -rin",
    "grep -vc",
    "grep -E",
    "findstr /s",
    "head",
    "head -n 3",
    "tail",
    "tail -c 9",
    "tail -n +2",
    "wc",
    "wc -l",
    "sort",
    "sort -nr",
    "sort -fu",
    "clear",
    "date",
    "date +%F",
    "uname -a",
    "ver",
    "whoami",
    "chmod",
    "chmod 755",
    "chmod -R u+rwX",
    "chmod 000",
    "open",
    "start",
    "ps aux",
    "tasklist",
    "kill",
    "kill -9",
    "taskkill /f /im",
    "free -h",
    "df",
    "history",
    "help",
    "man",
    "trash",
    "trash -e",
    "restore",
    "export",
    "set",
    "env",
    "unset",
    "true",
    "false",
    "nonsense",
    "describe",
    "notify",
    "A=b",
    "zip -r a.zip",
    "zip big",
    "unzip -l",
    "unzip -o a.zip -d",
    "tar cf b.tar",
    "tar -czf c.tgz",
    "tar xvf",
    "tar -xkf b.tar -C",
    "tar tf",
];

const WORDS: &[&str] = &[
    "*",
    "?",
    "*.txt",
    "D*/*",
    "a?",
    "a",
    "b",
    "a/b",
    "a\\b",
    "c.txt",
    "notes.txt",
    "a.zip",
    "big.zip",
    "b.tar",
    "c.tgz",
    "Documents",
    "Music/a",
    ".",
    "..",
    "../..",
    "/",
    "\\",
    "C:\\",
    "C:\\Users\\me",
    "/home/me/a",
    "/tmp",
    "/tmp/a",
    "~",
    "~/a",
    "nul",
    "'a b'",
    "\"a $A\"",
    "\u{e9}",
    "7",
    "99",
    "0",
    "big",
    "$A",
    "%A%",
    "${A}",
    "$?",
    "[a-c]",
    "^a.*b$",
    "a",
    "b",
    "notes.txt",
    "Documents",
    "Pictures",
    "a",
    "big",
];

const JOINERS: &[&str] = &["|", "|", "|", "&&", "||", ";", "&"];

const REDIRECTS: &[&str] =
    &["> a", ">b", ">> c.txt", "< a", "<notes.txt", "2>&1", "2>/dev/null", "> /tmp/a", "> nul"];

const ODD: &[&str] = &[
    "'", "\"", "x:", "#", "--", "-", "-x", "/?", "--help", "-1", "%", "$", "(", "`", "\t", "^",
    ">", "<", ">>",
];

/// A line that mostly makes sense, which reaches much further into the code than random
/// letters do.
fn likely_line(random: &mut Random) -> String {
    let mut line = String::new();
    for i in 0..[1, 1, 2, 3, 7][random.below(5)] {
        if i > 0 {
            line += random.pick(JOINERS);
            line += " ";
        }
        line += random.pick(COMMANDS);
        for _ in 0..random.below(4) {
            line += " ";
            let words = if random.below(40) == 0 { ODD } else { WORDS };
            line += random.pick(words);
        }
        if random.below(5) == 0 {
            line += " ";
            line += random.pick(REDIRECTS);
        }
        line += " ";
    }
    line
}

const LETTERS: &[&str] = &[
    "a", "b", " ", " ", "/", "\\", "*", "?", "'", "\"", "$", "%", "|", "&", ";", "<", ">", ">>",
    "ls", "cat", "echo", "rm", "..", "-r", "~", "=", "{", "}", "(", "1", "2>", "\u{e9}", "^", "#",
];

/// 1,000,000 random command lines. Each must come to an end, stay within its time, keep
/// the files in order, and never reach a state that should not exist.
#[test]
fn a_million_random_command_lines() {
    const THREADS: u64 = 25;
    let totals = std::sync::Mutex::new((0u64, 0u32, HashSet::new()));
    in_parallel(THREADS, |seed| {
        let mut random = Random(seed + 1000);
        let mut pc = Pc::new();
        let (mut good, mut worst) = (0, 0);
        let mut messages = HashSet::new();
        for step in 0..1_000_000 / THREADS {
            // Start again now and then, and sometimes with a nearly full disk.
            if step % 100 == 0 {
                pc = Pc::new();
                pc.put("/home/me/notes.txt", b"one\ntwo\n\nthree b\nno end");
                pc.put("/home/me/a", b"a\nb\nA\n10\n9\n");
                pc.put("/home/me/big", &vec![b'x'; [50, 9_000, 130_000][random.below(3)]]);
                if random.below(8) == 0 {
                    for i in 0..150 + random.below(80) {
                        pc.put(&format!("/tmp/{i}"), b"");
                    }
                }
                pc.terminal.shell.who = [ME, ME, ME, ROOT, STRANGER][random.below(5)];
            }
            let line = match random.below(10) {
                0..=6 => likely_line(&mut random),
                // Anything after anything.
                7 | 8 => (0..random.below(9) + 1)
                    .map(|_| {
                        let from = [COMMANDS, WORDS, JOINERS, REDIRECTS, ODD][random.below(5)];
                        random.pick(from)
                    })
                    .fold(String::new(), |line, piece| line + piece + " "),
                _ => (0..random.below(25)).map(|_| random.pick::<str>(LETTERS)).collect(),
            };
            pc.work = [1, 20, 64, 500][random.below(4)];
            let text = pc.run(&line);
            assert!(!text.contains("got stuck"), "seed {seed} step {step}: {line}");
            good += (pc.status() == 0) as u64;
            worst = worst.max(pc.worst);
            if pc.status() != 0 {
                // Count the kinds of messages, to see that the lines get around.
                messages
                    .extend(text.lines().filter_map(|l| Some(l.rsplit_once(": ")?.1.to_string())));
            }
            if step % 10 == 0 {
                pc.files.assert_sound();
            }
        }
        let mut totals = totals.lock().unwrap();
        totals.0 += good;
        totals.1 = totals.1.max(worst);
        totals.2.extend(messages.into_iter().filter(|m| m.ends_with('.')));
    });
    let (good, worst, messages) = totals.into_inner().unwrap();
    println!("{good} lines worked, {} messages, at most {worst} over", messages.len());
    assert!((200_000..900_000).contains(&good), "{good} worked");
    assert!(messages.len() > 40, "{messages:?}");
    assert!(worst <= crate::shell::OVER, "a step went {worst} over");
}

/// Random text through each filter, against the same thing written with the standard
/// library.
#[test]
fn filters_match_the_standard_library() {
    in_parallel(20, |seed| {
        let mut random = Random(seed);
        let mut pc = Pc::new();
        for step in 0..1500 {
            let pieces = ["a", "b", "B", " ", "\n", "\n", "10", "9", "-", ".5", "zebra ", "\u{e9}"];
            let most = [5, 60, 3000][random.below(3)];
            let text: String =
                (0..random.below(most)).map(|_| random.pick::<str>(&pieces)).collect();
            pc.put("/tmp/t", text.as_bytes());
            pc.work = [3, 64, 1000][random.below(3)];
            let lines: Vec<&str> = text.split_terminator('\n').collect();
            let n = random.below(12);
            let join = |lines: &[&str]| lines.iter().map(|l| format!("{l}\n")).collect::<String>();
            // If the last line does not end, it does not end here either.
            let as_is = |part: std::ops::Range<usize>| {
                let mut all = join(&lines[part.clone()]);
                if !text.ends_with('\n') && !part.is_empty() && part.end == lines.len() {
                    all.pop();
                }
                all
            };
            let mut sorted = lines.clone();
            sorted.sort();
            let mut unique = sorted.clone();
            unique.dedup();
            let mut folded = lines.clone();
            folded.sort_by_key(|line| line.to_ascii_lowercase());
            // In thousandths. More decimals do not count.
            let number = |line: &str| -> i64 {
                let line = line.trim_start_matches(' ');
                let (sign, line) = line.strip_prefix('-').map_or((1, line), |rest| (-1, rest));
                let digits = |text: &str| -> String {
                    text.chars().take_while(char::is_ascii_digit).take(15).collect()
                };
                let whole = digits(line);
                let part = line[whole.len()..].strip_prefix('.').map_or(String::new(), digits);
                format!("{whole}{:0<3.3}", part).parse::<i64>().unwrap() * sign
            };
            let mut by_number = lines.clone();
            by_number.sort_by_key(|line| (number(line), *line));
            let with_b: Vec<&str> = lines.iter().copied().filter(|l| l.contains('b')).collect();
            let without: Vec<&str> =
                lines.iter().copied().filter(|l| !l.to_ascii_lowercase().contains("b")).collect();
            let words = text.split_ascii_whitespace().count();
            let first = n.min(lines.len());
            let from_end = lines.len().saturating_sub(n);
            let bytes = text.as_bytes();

            let mut check = |line: String, right: Vec<u8>| {
                pc.run(&format!("{line} > /tmp/out"));
                let out = pc.contents("/tmp/out");
                let show = String::from_utf8_lossy;
                assert!(
                    out == right,
                    "seed {seed} step {step} {line}\n{text:?}\n{:?}\n{:?}",
                    show(&out),
                    show(&right)
                );
            };
            check("cat /tmp/t".into(), bytes.to_vec());
            check("cat /tmp/t | cat | cat -".into(), bytes.to_vec());
            check("sort /tmp/t".into(), join(&sorted).into());
            check(
                "sort -r /tmp/t".into(),
                join(&sorted.iter().rev().copied().collect::<Vec<_>>()).into(),
            );
            check("sort -u < /tmp/t".into(), join(&unique).into());
            check("sort -f /tmp/t".into(), join(&folded).into());
            check("sort -n /tmp/t".into(), join(&by_number).into());
            check("grep b /tmp/t".into(), join(&with_b).into());
            check("cat /tmp/t | grep -vi B".into(), join(&without).into());
            check("grep -c b /tmp/t".into(), format!("{}\n", with_b.len()).into());
            check(format!("head -n {n} /tmp/t"), as_is(0..first).into());
            check(format!("tail -n {n} /tmp/t"), as_is(from_end..lines.len()).into());
            check(format!("cat /tmp/t | tail -{n}"), as_is(from_end..lines.len()).into());
            check(format!("tail -n +{} /tmp/t", n + 1), as_is(first..lines.len()).into());
            check(format!("head -c {n} /tmp/t"), bytes[..n.min(bytes.len())].to_vec());
            check(format!("tail -c {n} /tmp/t"), bytes[bytes.len().saturating_sub(n)..].to_vec());
            let news = bytes.iter().filter(|&&b| b == b'\n').count();
            check(
                "cat /tmp/t | wc".into(),
                format!("{news:7} {words:7} {:7}\n", bytes.len()).into(),
            );
        }
    });
}

/// Any words come through the command line unharmed when they are in quotes.
#[test]
fn quotes_protect_everything() {
    in_parallel(10, |seed| {
        let mut random = Random(seed);
        let mut pc = Pc::new();
        for _ in 0..10_000 {
            let mut line = String::from("echo --");
            let mut right = String::from("--");
            for _ in 0..random.below(5) {
                line += random.pick(&[" ", "  "]);
                right += " ";
                for _ in 0..random.below(3) + 1 {
                    let specials = [
                        "a", "b c", "*", "|", "&&", ";", ">", "<", "?", "#", "\\", "~", "`", "(",
                        "1",
                    ];
                    let inside: String =
                        (0..random.below(4)).map(|_| random.pick::<str>(&specials)).collect();
                    match random.below(3) {
                        0 => {
                            line += &format!("'{inside}$HOME%A%\"'");
                            right += &format!("{inside}$HOME%A%\"");
                        }
                        1 => {
                            line += &format!("\"'{}\"", inside.replace('`', ""));
                            right += &format!("'{}", inside.replace('`', ""));
                        }
                        _ => {
                            line += "word";
                            right += "word";
                        }
                    }
                }
            }
            assert_eq!(pc.run(&format!("{line} | cat")), right + "\n", "{line}");
        }
    });
}

/// Shows how long the slowest step of heavy commands takes on this processor. Not a
/// check, because that depends on the processor. Run it with `--ignored --nocapture`.
#[test]
#[ignore]
fn how_long_the_slowest_step_takes() {
    let long = "n".repeat(60);
    let zigzag = format!("/tmp/{}", "zz/../".repeat(80));
    let lines = [
        "ls -laR /".to_string(),
        "ls -t /tmp".into(),
        "dir /s /".into(),
        "echo /tmp/* /tmp/*".into(),
        format!("echo /tmp/*{long}*{long}*{long}x"),
        format!("mkdir /tmp/zz; cd {zigzag}; cat {zigzag} {zigzag}; touch {zigzag}/x"),
        format!("mkdir /tmp/zz; rm {zigzag}a"),
        format!("mkdir /tmp/zz; A={zigzag}; cat $A $A $A $A $A $A $A $A $A $A $A $A $A $A $A"),
        format!("mkdir /tmp/zz; A={zigzag}; cp -r $A $A $A $A $A $A $A $A"),
        "cp -r /tmp /home/me/copy".into(),
        "cp /home/me/big /home/me/big2; rm /home/me/big2".into(),
        "sort /home/me/big | wc".into(),
        "sort -f /home/me/one | wc".into(),
        "grep -r 'x*y*z*x*q' / | wc".into(),
        "cat /home/me/big | cat | cat | cat | tail -n 3".into(),
        "cat /home/me/big".into(),
        "cat /home/me/one".into(),
        "find / -name *a*b*c*".into(),
        "rm -rf /tmp/*".into(),
        "trash /home/me/big; trash -e".into(),
    ];
    for work in [1, 64] {
        for line in &lines {
            let mut fastest: Vec<u128> = Vec::new();
            for round in 0..7 {
                let mut pc = Pc::new();
                for i in 0..230 {
                    pc.put(&format!("/tmp/{long}{i}"), if i < 40 { b"a" } else { b"" });
                }
                let text: String = (0..9000).map(|i| format!("{}\n", i * 7919 % 10_007)).collect();
                pc.put("/home/me/big", text.as_bytes());
                pc.put("/home/me/one", &vec![b'x'; 60_000]);
                let terminal = &mut *pc.terminal;
                let console = &mut terminal.console;
                let mut world = World { files: &mut pc.files, system: &mut pc.system, console };
                terminal.shell.run(line.as_bytes(), &mut world);
                for step in 0.. {
                    let before = std::time::Instant::now();
                    let state = terminal.shell.step(&mut world, work);
                    let time = before.elapsed().as_nanos();
                    if round == 0 {
                        fastest.push(time);
                    } else {
                        fastest[step] = fastest[step].min(time);
                    }
                    if state != State::Busy {
                        break;
                    }
                }
            }
            let worst = fastest.iter().max().unwrap();
            let all: u128 = fastest.iter().sum();
            let name: String = line.chars().take(40).collect();
            println!(
                "work {work:3}: {worst:6} ns at most, {:7} steps, {:6} us: {name}",
                fastest.len(),
                all / 1000
            );
        }
    }
}

/// What the desktop has to make room for in video memory.
#[test]
fn sizes_are_what_the_notes_say() {
    let mib = |bytes: usize| bytes.div_ceil(1 << 20);
    println!("{} {}", size_of::<Files>(), size_of::<Terminal>());
    // The contents of files have a size of their own, see `BLOCKS`.
    assert_eq!((mib(crate::files::CONTENTS), mib(size_of::<Terminal>())), (1, 4));
}
