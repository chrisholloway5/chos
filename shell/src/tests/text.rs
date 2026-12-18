use super::*;
use crate::clock::{date, day_name, format, month_name};
use crate::pattern::{Pattern, PatternError, Reading, wildcard};
use crate::text::{self, decode, encode, order, parse_number};

/// Every date from 1970 to 2400, against a calendar that counts one day at a time.
#[test]
fn dates_match_a_calendar() {
    let (mut year, mut month, mut day, mut day_of_year, mut weekday) = (1970, 1, 1, 1, 4);
    for days in 0..157_000u64 {
        let second = days * 7919 % 86_400;
        let d = date(days * 86_400 + second, 0);
        assert_eq!((d.year, d.month, d.day), (year, month, day), "day {days}");
        assert_eq!((d.weekday, d.day_of_year), (weekday, day_of_year), "day {days}");
        let time = (d.hour * 3600 + d.minute * 60 + d.second) as u64;
        assert_eq!(time, second);
        assert!(d.minute < 60 && d.second < 60);

        let leap = year % 4 == 0 && year % 100 != 0 || year % 400 == 0;
        let length = match month {
            2 => 28 + leap as u32,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        weekday = (weekday + 1) % 7;
        day += 1;
        day_of_year += 1;
        if day > length {
            (month, day) = (month + 1, 1);
        }
        if month > 12 {
            (year, month, day_of_year) = (year + 1, 1, 1);
        }
    }
    assert!(year > 2390);
}

#[test]
fn date_formats() {
    let show = |code: &str, seconds, zone| {
        let mut out = Text::<200>::new();
        let good = format(code.as_bytes(), seconds, zone, &mut out);
        good.then(|| String::from_utf8(out.bytes().to_vec()).unwrap())
    };
    let check = |code, expected: &str| assert_eq!(show(code, NOW, 0).unwrap(), expected, "{code}");
    check("%F %T", "2026-12-18 05:10:52");
    check("%Y|%y|%m|%d|%e|%H|%I|%M|%S|%p", "2026|26|12|18|18|05|05|10|52|AM");
    check("%A %a %B %b %j %s %Z %%%n", "Friday Fri December Dec 352 1797570652 UTC %\n");
    assert_eq!(show("%I %p %Z", 0, 13 * 60 + 45).unwrap(), "01 PM UTC+13:45");
    assert_eq!(show("%I %p", 0, 0).unwrap(), "12 AM");
    // Nonsense does not break anything.
    assert_eq!(show("%F", u64::MAX, 0).unwrap(), "9999-12-31");
    assert_eq!(show("%F %T", 0, -60).unwrap(), "1970-01-01 00:00:00");
    assert_eq!(show("%", 0, 0), None);
    assert_eq!(show("%Q", 0, 0), None);
    for i in 0..7 {
        assert!(day_name(i).ends_with(b"day"));
    }
    assert_eq!(month_name(9), b"September");
}

#[test]
fn unicode_matches_the_standard_library() {
    for code in (0..0x11_0100).chain([u32::MAX]) {
        let mut bytes = [0; 4];
        let length = encode(code, &mut bytes);
        let mut right = [0; 4];
        match char::from_u32(code) {
            Some(letter) => {
                assert_eq!(&bytes[..length], letter.encode_utf8(&mut right).as_bytes());
                let back = decode(&bytes[..length]);
                assert_eq!((back.code, back.len as usize), (code, length));
            }
            None => assert_eq!(length, 0),
        }
    }
    let mut random = Random(5);
    for _ in 0..300_000 {
        // Bytes that are likely to look like the start of something.
        let bytes: Vec<u8> = (0..random.below(5) + 1)
            .map(|_| {
                *random
                    .pick(&[&b'a', &0x80, &0xbf, &0xc3, &0xe0, &0xed, &0xf0, &0xf4, &0xa0, &0xff])
            })
            .collect();
        let first = decode(&bytes);
        let right = (1..=bytes.len().min(4)).find_map(|n| {
            let text = std::str::from_utf8(&bytes[..n]).ok()?;
            Some((text.chars().next()? as u32, n as u32))
        });
        assert_eq!((first.code, first.len), right.unwrap_or((text::UNKNOWN, 1)), "{bytes:x?}");
    }
}

#[test]
fn numbers() {
    let show = |add: &dyn Fn(&mut Text<40>)| {
        let mut out = Text::new();
        add(&mut out);
        String::from_utf8(out.bytes().to_vec()).unwrap()
    };
    for value in [0, 7, 10, 999, 1000, 123_456, 1_000_000, u64::MAX] {
        assert_eq!(show(&|o| o.number(value)), value.to_string());
        assert_eq!(show(&|o| o.number_right(value, 9, b'0')), format!("{value:09}"));
        let mut grouped = value.to_string();
        for at in
            (1..grouped.len()).rev().filter(|at| (grouped.len() - at) % 3 == 0).collect::<Vec<_>>()
        {
            grouped.insert(at, ',');
        }
        assert_eq!(show(&|o| o.grouped(value, 12)), format!("{grouped:>12}"));
    }
    for (bytes, text) in
        [(0, "0"), (999, "999"), (1024, "1.0K"), (1536, "1.5K"), (10_240, "10K"), (3 << 30, "3.0G")]
    {
        assert_eq!(show(&|o| o.size(bytes, 6)), format!("{text:>6}"));
    }
    for value in [0, 7, 1_000_000, 10u64.pow(19)] {
        assert_eq!(parse_number(value.to_string().as_bytes()), Some(value));
    }
    for bad in ["", "-1", "1x", " 1", "18446744073709551616", "99999999999999999999999"] {
        assert_eq!(parse_number(bad.as_bytes()), None, "{bad}");
    }
}

#[test]
fn text_that_does_not_fit_is_cut_off() {
    let mut text = Text::<5>::new();
    text.add(b"abc");
    text.add(b"defg");
    text.push(b'x');
    text.number(123);
    assert_eq!(text.bytes(), b"abcde");
    text.pad_to(100);
    text.resize(100);
    assert_eq!(text.len(), 5);
    assert!(order(b"abc", b"ABD") < 0 && order(b"ab", b"A") > 0 && order(b"a", b"A") == 0);
}

/// The plainest way to say what `*` and `?` mean.
fn simple_wildcard(pattern: &[char], name: &[char]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some('*') => (0..=name.len()).any(|n| simple_wildcard(&pattern[1..], &name[n..])),
        Some('?') => !name.is_empty() && simple_wildcard(&pattern[1..], &name[1..]),
        Some(c) => name.first() == Some(c) && simple_wildcard(&pattern[1..], &name[1..]),
    }
}

fn random_text(random: &mut Random, from: &[&str], most: usize) -> String {
    (0..random.below(most + 1)).map(|_| random.pick(from)).collect()
}

#[test]
fn wildcards_match_a_simple_model() {
    in_parallel(10, |seed| {
        let mut random = Random(seed);
        let mut found = 0;
        for _ in 0..100_000 {
            let pattern = random_text(&mut random, &["a", "b", "\u{e9}", "*", "?", "*"], 7);
            let name = random_text(&mut random, &["a", "b", "\u{e9}", "a"], 8);
            let chars = |text: &str| text.chars().collect::<Vec<_>>();
            let right = simple_wildcard(&chars(&pattern), &chars(&name));
            assert_eq!(
                wildcard(pattern.as_bytes(), name.as_bytes(), false),
                right,
                "{pattern} {name}"
            );
            let upper = name.replace('a', "A");
            assert_eq!(wildcard(pattern.as_bytes(), upper.as_bytes(), true), right);
            found += right as u32;
        }
        assert!((10_000..90_000).contains(&found));
    });
    // A pattern made to be slow is not.
    let before = std::time::Instant::now();
    assert!(!wildcard(&b"*a".repeat(250), &[b'a'; 200], false));
    assert!(before.elapsed().as_millis() < 100);
}

/// One part of a pattern, with how often it can come.
#[derive(Clone, Debug)]
struct Part {
    text: &'static str,
    accepts: &'static [char],
    repeat: &'static str,
}

/// All lengths of the start of `text` that the parts can take, tried one by one.
fn take(parts: &[Part], text: &[char]) -> Vec<usize> {
    let Some(part) = parts.first() else { return vec![0] };
    let (least, most) = match part.repeat {
        "*" => (0, usize::MAX),
        "+" => (1, usize::MAX),
        "?" => (0, 1),
        _ => (1, 1),
    };
    let mut lengths = Vec::new();
    let mut count = 0;
    loop {
        if count >= least {
            lengths.extend(take(&parts[1..], &text[count..]).iter().map(|n| n + count));
        }
        if count == most || count == text.len() || !part.accepts.contains(&text[count]) {
            return lengths;
        }
        count += 1;
    }
}

#[test]
fn patterns_match_a_simple_model() {
    const PARTS: [(&str, &[char]); 8] = [
        ("a", &['a']),
        ("b", &['b']),
        (".", &['a', 'b', 'C', ' ', '7', '-']),
        ("[ab]", &['a', 'b']),
        ("[^a-c]", &['C', ' ', '7', '-']),
        ("\\w", &['a', 'b', 'C', '7']),
        ("[[:digit:]-]", &['7', '-']),
        ("\\.", &[]),
    ];
    in_parallel(10, |seed| {
        let mut random = Random(seed);
        let mut pattern: Box<Pattern> = zeroed();
        let mut found_count = 0;
        for _ in 0..50_000 {
            // Alternatives, each with parts, and perhaps fixed to the start or end.
            let mut written = String::new();
            let mut alternatives = Vec::new();
            for i in 0..random.below(2) + 1 {
                let parts: Vec<Part> = (0..random.below(4) + 1)
                    .map(|_| {
                        let (text, accepts) = PARTS[random.below(PARTS.len())];
                        Part { text, accepts, repeat: random.pick(&["", "", "*", "+", "?"]) }
                    })
                    .collect();
                let (start, end) = (random.below(4) == 0, random.below(4) == 0);
                written += if i > 0 { "|" } else { "" };
                written += if start { "^" } else { "" };
                parts.iter().for_each(|part| written += &format!("{}{}", part.text, part.repeat));
                written += if end { "$" } else { "" };
                alternatives.push((parts, start, end));
            }
            let how = Reading { extended: true, ..Reading::default() };
            pattern.read(written.as_bytes(), how).unwrap_or_else(|e| panic!("{written} {e:?}"));
            for _ in 0..4 {
                let line = random_text(&mut random, &["a", "b", "C", " ", "7", "-"], 6);
                let chars: Vec<char> = line.chars().collect();
                let right = alternatives.iter().any(|(parts, start, end)| {
                    let last = if *start { 0 } else { chars.len() };
                    (0..=last).any(|from| {
                        let lengths = take(parts, &chars[from..]);
                        lengths.iter().any(|n| !end || from + n == chars.len())
                    })
                });
                let mut search = pattern.begin();
                line.bytes().for_each(|byte| pattern.feed(&mut search, byte));
                assert_eq!(pattern.finish(&search), right, "{written} in {line:?}");
                found_count += right as u32;
            }
        }
        assert!((20_000..180_000).contains(&found_count), "{found_count}");
    });
}

#[test]
fn other_kinds_of_patterns() {
    let mut pattern: Box<Pattern> = zeroed();
    let mut search = |text: &str, line: &str, how: Reading| {
        pattern.read(text.as_bytes(), how).map(|()| {
            let mut search = pattern.begin();
            line.bytes().for_each(|byte| pattern.feed(&mut search, byte));
            pattern.finish(&search)
        })
    };
    let basic = Reading::default();
    let extended = Reading { extended: true, ..basic };
    let plain = Reading { plain: true, ..basic };
    let windows = Reading { split_at_spaces: true, ..basic };
    for (text, line, how, right) in [
        ("a+", "xa+x", basic, true),
        ("a+", "aa", basic, false),
        ("a\\+b", "aab", basic, true),
        ("a\\|b", "b", basic, true),
        ("*a", "*a", basic, true),
        ("a|b", "a|b", basic, true),
        ("a.c", "abc", plain, false),
        ("[x", "a[x", plain, true),
        ("", "", basic, true),
        ("^$", "", basic, true),
        ("^$", "a", basic, false),
        ("one two", "two", windows, true),
        ("one  two", "three", windows, false),
        ("caf.s", "caf\u{e9}s", basic, true),
        ("^.$", "\u{e9}", basic, true),
        ("[]x]", "]", basic, true),
        ("\\s", "a b", basic, true),
        ("a\\$", "a$", basic, true),
    ] {
        assert_eq!(search(text, line, how), Ok(right), "{text} in {line:?}");
    }
    let big = Reading { ignore_case: true, ..basic };
    assert_eq!(search("AbC[d-f]", "xaBcEx", big), Ok(true));
    for (text, how, error) in [
        ("(a)", extended, PatternError::Groups),
        ("a{2}", extended, PatternError::Groups),
        ("[a", basic, PatternError::OpenBracket),
        ("+", extended, PatternError::NothingToRepeat),
        ("\\q", basic, PatternError::UnknownEscape),
        (&"x".repeat(65), basic, PatternError::TooLong),
    ] {
        assert_eq!(search(text, "", how), Err(error), "{text}");
    }
}
