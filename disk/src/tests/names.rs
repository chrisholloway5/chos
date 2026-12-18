use crate::error::Error;
use crate::names::{NAME_MAX, check_name, fold, order, same_name};
use crate::sim::Random;

fn same(a: &str, b: &str) -> bool {
    same_name(a.as_bytes(), b.as_bytes())
}

#[test]
fn capitals_are_the_same_in_every_language() {
    for (a, b) in [
        ("Notes.TXT", "notes.txt"),
        ("ÉTÉ", "été"),
        ("ДОМ", "дом"),
        ("ΣΊΣΥΦΟΣ", "σίσυφοσ"),
        ("σίσυφος", "σίσυφοσ"),
        ("ԵՐԵՎԱՆ", "երեվան"),
        ("ẞ", "ß"),
        ("𐐀", "𐐨"),
    ] {
        assert!(same(a, b), "{a} and {b}");
    }
    for (a, b) in
        [("ß", "ss"), ("é", "e"), ("é", "e\u{301}"), ("İ", "i"), ("写", "真"), ("a", "ab")]
    {
        assert!(!same(a, b), "{a} and {b}");
    }
}

/// The library of Rust knows small and large letters too, from another table.
#[test]
fn folding_agrees_with_the_library() {
    let mut checked = 0;
    let mut different = Vec::new();
    for letter in '\u{0}'..=char::MAX {
        let code = letter as u32;
        assert_eq!(fold(fold(code)), fold(code), "{letter} folds twice");
        let (mut lower, mut upper) = (letter.to_lowercase(), letter.to_uppercase());
        // One letter that becomes two is not a matter of simple folding.
        if lower.len() == 1 && lower.next() != Some(letter) {
            let small = letter.to_lowercase().next().unwrap();
            checked += 1;
            if fold(code) != fold(small as u32) {
                different.push(code);
            }
        }
        if upper.len() == 1 && upper.next() != Some(letter) {
            let large = letter.to_uppercase().next().unwrap();
            checked += 1;
            if fold(code) != fold(large as u32) {
                different.push(code);
            }
        }
    }
    different.dedup();
    // ı, which is only the small letter of I in Turkish, and letters that came to Unicode
    // after our table was made. The table must never change, or names on a drive would be in
    // the wrong order.
    let newer = |code: &u32| {
        matches!(code, 0x19b | 0x264 | 0x1c89 | 0x1c8a | 0xa7cb..=0xa7dc)
            || (0x1_0d50..=0x1_0d85).contains(code)
            || (0x1_6ea0..=0x1_6ed3).contains(code)
    };
    different.retain(|code| *code != 0x131 && !newer(code));
    assert!(different.is_empty(), "{different:x?}");
    assert!(checked > 2700, "{checked}");
}

#[test]
fn names_that_windows_and_linux_allow() {
    for name in ["a", ".profile", "..a", "a b", " a", "con", "é", "写真", "😀", "a'b!#%&{}$@^~`"]
    {
        assert_eq!(check_name(name.as_bytes()), Ok(()), "{name}");
    }
    let mut bad: Vec<Vec<u8>> = Vec::new();
    for byte in (0..b' ').chain([0x7f]).chain(*b"/\\:*?\"<>|") {
        bad.push(vec![b'a', byte, b'b']);
    }
    for name in ["", ".", "..", "a.", "a ", " "] {
        bad.push(name.as_bytes().to_vec());
    }
    // Not valid text: cut off, too long a form, half of a pair, and no such character.
    for name in [&b"\xc3"[..], b"a\xff", b"\xc0\xaf", b"\xed\xa0\x80", b"\xf4\x90\x80\x80", b"\x80"]
    {
        bad.push(name.to_vec());
    }
    for name in bad {
        assert_eq!(check_name(&name), Err(Error::BadName), "{name:x?}");
    }
    assert_eq!(check_name(&[b'x'; NAME_MAX]), Ok(()));
    assert_eq!(check_name(&[b'x'; NAME_MAX + 1]), Err(Error::NameTooLong));
}

/// A tree only works if the order never contradicts itself, even for bytes that are no text.
#[test]
fn the_order_is_an_order() {
    let mut random = Random::new(3);
    let mut name = || {
        let mut name = Vec::new();
        for _ in 0..random.below(4) {
            match random.below(3) {
                0 => name.push(random.number() as u8),
                1 => name.extend("ÉéKkKſsS".chars().nth(random.below(8) as usize).map(|letter| {
                    let mut bytes = [0; 4];
                    letter.encode_utf8(&mut bytes);
                    bytes[0]
                })),
                _ => name.extend(
                    "ÉéKkKſsSж写"
                        .chars()
                        .nth(random.below(10) as usize)
                        .unwrap()
                        .to_string()
                        .bytes(),
                ),
            }
        }
        name
    };
    for _ in 0..300_000 {
        let (a, b, c) = (name(), name(), name());
        assert_eq!(order(&a, &b).signum(), -order(&b, &a).signum(), "{a:x?} {b:x?}");
        if order(&a, &b) <= 0 && order(&b, &c) <= 0 {
            assert!(order(&a, &c) <= 0, "{a:x?} {b:x?} {c:x?}");
        }
    }
}
