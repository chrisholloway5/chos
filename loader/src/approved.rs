//! The list of approved drives, and the choice of the one to start from.
//!
//! One line per drive. Lines starting with `#` are comments.
//!
//! ```text
//! serial=ABC123 partition=12345678-1234-1234-1234-123456789abc
//! disk=12345678-1234-1234-1234-123456789abc partition=...
//! ```
//!
//! With both `serial` and `disk`, both must match.

use crate::stop::Stop;
use alloc::string::String;
use alloc::vec::Vec;
use uguid::Guid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub serial: Option<String>,
    pub disk: Option<Guid>,
    pub partition: Guid,
}

/// What a drive says about itself. A part that could not be read is `None` and
/// matches nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub serial: Option<String>,
    pub disk: Option<Guid>,
}

pub fn parse(text: &[u8]) -> Result<Vec<Rule>, Stop> {
    let mut rules = Vec::new();
    for (index, line) in text.split(|&byte| byte == b'\n').enumerate() {
        let bad = Stop::BadList(index + 1);
        let line = core::str::from_utf8(line).map_err(|_| bad)?.trim();
        if !line.is_empty() && !line.starts_with('#') {
            rules.push(parse_line(line).ok_or(bad)?);
        }
    }
    Ok(rules)
}

/// Anything unknown, repeated or missing makes the whole line invalid.
fn parse_line(line: &str) -> Option<Rule> {
    let (mut serial, mut disk, mut partition) = (None, None, None);
    for word in line.split_whitespace() {
        let (name, value) = word.split_once('=')?;
        let repeated = match name {
            "serial" => serial.replace(clean_serial(value.as_bytes())?).is_some(),
            "disk" => disk.replace(Guid::try_parse(value).ok()?).is_some(),
            "partition" => partition.replace(Guid::try_parse(value).ok()?).is_some(),
            _ => return None,
        };
        if repeated {
            return None;
        }
    }
    if serial.is_none() && disk.is_none() {
        return None;
    }
    Some(Rule { serial, disk, partition: partition? })
}

/// Drives pad their serial number with spaces. One that is empty or has odd
/// characters cannot be approved, or safely shown on screen.
pub fn clean_serial(raw: &[u8]) -> Option<String> {
    let text = core::str::from_utf8(raw).ok()?.trim_matches([' ', '\0']);
    let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic());
    plain.then(|| String::from(text))
}

/// Finds the one approved drive. Returns its position and the partition to use.
pub fn choose(rules: &[Rule], drives: &[Identity]) -> Result<(usize, Guid), Stop> {
    if drives.is_empty() {
        return Err(Stop::NoDrives);
    }
    let mut found = None;
    for (index, drive) in drives.iter().enumerate() {
        for rule in rules.iter().filter(|rule| rule.matches(drive)) {
            let this = (index, rule.partition);
            if found.is_some_and(|other| other != this) {
                return Err(Stop::SeveralApproved);
            }
            found = Some(this);
        }
    }
    found.ok_or(Stop::NotApproved)
}

impl Rule {
    fn matches(&self, drive: &Identity) -> bool {
        let named = self.serial.is_some() || self.disk.is_some();
        named
            && (self.serial.is_none() || self.serial == drive.serial)
            && (self.disk.is_none() || self.disk == drive.disk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "11111111-2222-3333-4444-555555555555";
    const B: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

    fn guid(text: &str) -> Guid {
        Guid::try_parse(text).unwrap()
    }

    fn drive(serial: &str, disk: &str) -> Identity {
        Identity { serial: Some(serial.into()), disk: Some(guid(disk)) }
    }

    fn list(text: &str) -> Vec<Rule> {
        parse(text.as_bytes()).unwrap()
    }

    #[test]
    fn reads_every_form_and_windows_line_ends() {
        let rules = list(&format!(
            "# drives\r\n\r\nserial=X1 partition={A}\r\n  disk={B}   partition={A}\n\
             serial=X1 disk={B} partition={A}"
        ));
        let serial = Some(String::from("X1"));
        assert_eq!(
            rules,
            [
                Rule { serial: serial.clone(), disk: None, partition: guid(A) },
                Rule { serial: None, disk: Some(guid(B)), partition: guid(A) },
                Rule { serial, disk: Some(guid(B)), partition: guid(A) },
            ]
        );
    }

    #[test]
    fn refuses_anything_unclear() {
        for line in [
            "serial=X1".into(),
            format!("partition={A}"),
            format!("serial= partition={A}"),
            format!("serial=X1 serial=X2 partition={A}"),
            format!("serial=X1 partition={A} partition={A}"),
            format!("serial=X1 partition={A} extra"),
            format!("serial=X1 partition={A} size=5"),
            format!("Serial=X1 partition={A}"),
            format!("serial=X1 partition={}", &A[1..]),
            format!("disk=X1 partition={A}"),
            format!("\u{feff}serial=X1 partition={A}"),
        ] {
            assert_eq!(parse(format!("#\n{line}").as_bytes()), Err(Stop::BadList(2)), "{line}");
        }
        assert_eq!(parse(b"# fine\n\n\xff\n"), Err(Stop::BadList(3)));
    }

    #[test]
    fn serial_numbers_are_cleaned() {
        assert_eq!(clean_serial(b"ABC-1       \0"), Some("ABC-1".into()));
        for bad in [&b"    "[..], b"", b"A B", b"A\x1b[2J", b"\xff\xfe", b"A\0B"] {
            assert_eq!(clean_serial(bad), None);
        }
    }

    #[test]
    fn picks_the_approved_drive_wherever_it_is() {
        let rules = list(&format!("serial=X1 partition={A}"));
        assert_eq!(choose(&rules, &[drive("X1", B), drive("X2", B)]), Ok((0, guid(A))));
        assert_eq!(choose(&rules, &[drive("X2", B), drive("X1", B)]), Ok((1, guid(A))));
    }

    #[test]
    fn never_falls_back_to_another_drive() {
        let rules = list(&format!("serial=X1 partition={A}"));
        assert_eq!(choose(&rules, &[]), Err(Stop::NoDrives));
        for other in [drive("X", B), drive("X11", B), drive("x1", B), Identity::default()] {
            assert_eq!(choose(&rules, &[other]), Err(Stop::NotApproved));
        }
        assert_eq!(choose(&[], &[drive("X1", B)]), Err(Stop::NotApproved));
    }

    #[test]
    fn both_names_must_match_when_both_are_given() {
        let rules = list(&format!("serial=X1 disk={A} partition={A}"));
        assert_eq!(choose(&rules, &[drive("X1", B)]), Err(Stop::NotApproved));
        assert_eq!(choose(&rules, &[drive("X2", A)]), Err(Stop::NotApproved));
        assert_eq!(choose(&rules, &[drive("X1", A)]), Ok((0, guid(A))));
    }

    #[test]
    fn refuses_when_more_than_one_fits() {
        let copies = [drive("X1", A), drive("X2", A)];
        let by_disk = list(&format!("disk={A} partition={A}"));
        assert_eq!(choose(&by_disk, &copies), Err(Stop::SeveralApproved));
        let two = list(&format!("serial=X1 partition={A}\nserial=X2 partition={A}"));
        assert_eq!(choose(&two, &copies), Err(Stop::SeveralApproved));
        let unsure = list(&format!("serial=X1 partition={A}\ndisk={A} partition={B}"));
        assert_eq!(choose(&unsure, &copies[..1]), Err(Stop::SeveralApproved));
        let same_twice = list(&format!("serial=X1 partition={A}\ndisk={A} partition={A}"));
        assert_eq!(choose(&same_twice, &copies[..1]), Ok((0, guid(A))));
    }
}
