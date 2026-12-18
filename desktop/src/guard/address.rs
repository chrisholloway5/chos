//! Reads and writes internet addresses and ports the way people write them.

use chos_firewall::Address;
use chos_shell::text::{Text, find_byte, lower, parse_number};

/// The most bits an address has.
fn size(address: Address) -> u32 {
    address.size()
}

/// An IPv4 address such as `203.0.113.80`, or an IPv6 one such as `2001:db8::80`.
pub fn parse(text: &[u8]) -> Option<Address> {
    if find_byte(text, b':') < text.len() { parse_v6(text) } else { parse_v4(text) }
}

fn parse_v4(text: &[u8]) -> Option<Address> {
    let (mut number, mut from, mut part) = (0, 0, 0);
    while part < 4 {
        if from > text.len() {
            return None;
        }
        let rest = &text[from..];
        let end = if part < 3 { find_byte(rest, b'.') } else { rest.len() };
        // `010` means 8 in some programs and 10 in others, so it means nothing here.
        if end == 0 || end > 3 || end > 1 && rest[0] == b'0' {
            return None;
        }
        match parse_number(&rest[..end]) {
            Some(value) if value < 256 => number = number << 8 | value as u32,
            _ => return None,
        }
        from += end + 1;
        part += 1;
    }
    Some(Address::v4(number))
}

fn digit(byte: u8) -> Option<u64> {
    match lower(byte) {
        b'0'..=b'9' => Some((byte - b'0') as u64),
        b'a'..=b'f' => Some((lower(byte) - b'a') as u64 + 10),
        _ => None,
    }
}

fn parse_v6(text: &[u8]) -> Option<Address> {
    const NO_GAP: usize = 9;
    // Eight groups of up to four digits. `::` stands for as many zeros as are missing.
    let mut groups = [0u64; 8];
    let (mut count, mut gap) = (0, NO_GAP);
    let mut at = 0;
    if text.len() >= 2 && text[0] == b':' && text[1] == b':' {
        gap = 0;
        at = 2;
    }
    while at < text.len() {
        let (mut value, mut digits) = (0, 0);
        while at < text.len() && text[at] != b':' {
            value = value << 4 | digit(text[at])?;
            digits += 1;
            at += 1;
        }
        if digits == 0 || digits > 4 || count == 8 {
            return None;
        }
        groups[count] = value;
        count += 1;
        if at == text.len() {
            break;
        }
        at += 1; // The colon.
        if at == text.len() {
            return None;
        }
        if text[at] == b':' {
            if gap != NO_GAP {
                return None;
            }
            gap = count;
            at += 1;
        }
    }
    if gap == NO_GAP && count != 8 || gap != NO_GAP && count == 8 {
        return None;
    }
    let (mut all, mut i) = ([0u64; 2], 0);
    while i < 8 {
        let value = if i < gap {
            groups[i]
        } else if i >= gap + 8 - count {
            groups[i + count - 8]
        } else {
            0
        };
        all[i / 4] = all[i / 4] << 16 | value;
        i += 1;
    }
    let address = Address { high: all[0], low: all[1] };
    // That form is how the firewall itself writes IPv4.
    if address.is_v4() { None } else { Some(address) }
}

/// One address, `address/bits` for a whole network, or `first-last`. Gives the first and the
/// last address.
pub fn parse_range(text: &[u8]) -> Option<[Address; 2]> {
    let slash = find_byte(text, b'/');
    if slash < text.len() {
        let address = parse(&text[..slash])?;
        let bits = parse_number(&text[slash + 1..])?;
        if bits > size(address) as u64 {
            return None;
        }
        return Some(address.network(bits as u32));
    }
    let dash = find_byte(text, b'-');
    if dash < text.len() {
        let (first, last) = (parse(&text[..dash])?, parse(&text[dash + 1..])?);
        let fits = first.is_v4() == last.is_v4() && first.up_to(last);
        return if fits { Some([first, last]) } else { None };
    }
    let one = parse(text)?;
    Some([one, one])
}

/// `80`, or `80-90`.
pub fn parse_ports(text: &[u8]) -> Option<[u32; 2]> {
    let dash = find_byte(text, b'-');
    let first = parse_number(&text[..dash])?;
    let last = if dash < text.len() { parse_number(&text[dash + 1..])? } else { first };
    // Port 0 does not exist.
    let fits = first > 0 && first <= last && last <= u16::MAX as u64;
    if fits { Some([first as u32, last as u32]) } else { None }
}

pub fn say<const N: usize>(address: Address, out: &mut Text<N>) {
    if address.is_v4() {
        let mut shift = 32;
        while shift > 0 {
            shift -= 8;
            out.number(address.low >> shift & 255);
            if shift > 0 {
                out.push(b'.');
            }
        }
        return;
    }
    let group = |i: u32| {
        let half = if i < 4 { address.high } else { address.low };
        half >> (48 - i % 4 * 16) & 0xffff
    };
    // The longest row of zeros becomes `::`. One zero alone is written.
    let (mut gap, mut longest, mut i) = (8, 1, 0);
    while i < 8 {
        let mut end = i;
        while end < 8 && group(end) == 0 {
            end += 1;
        }
        if end - i > longest {
            (gap, longest) = (i, end - i);
        }
        i = end + 1;
    }
    let mut i = 0;
    while i < 8 {
        if i == gap {
            out.add(b"::");
            i += longest;
            continue;
        }
        if i > 0 && i != gap + longest {
            out.push(b':');
        }
        let mut shift = 16;
        let mut started = false;
        while shift > 0 {
            shift -= 4;
            let digit = (group(i) >> shift & 15) as u8;
            started |= digit != 0 || shift == 0;
            if started {
                out.push(if digit < 10 { b'0' + digit } else { b'a' + digit - 10 });
            }
        }
        i += 1;
    }
}

/// A range in the shortest of the ways that [`parse_range`] reads.
pub fn say_range<const N: usize>(first: Address, last: Address, out: &mut Text<N>) {
    say(first, out);
    if first == last {
        return;
    }
    let mut bits = 0;
    while bits < size(first) {
        let [a, b] = first.network(bits);
        if a == first && b == last {
            out.push(b'/');
            out.number(bits as u64);
            return;
        }
        bits += 1;
    }
    out.push(b'-');
    say(last, out);
}

pub fn say_ports<const N: usize>(ports: [u32; 2], out: &mut Text<N>) {
    out.number(ports[0] as u64);
    if ports[1] != ports[0] {
        out.push(b'-');
        out.number(ports[1] as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> String {
        let [first, last] = parse_range(text.as_bytes()).unwrap_or_else(|| panic!("{text}"));
        let mut out = Text::<96>::new();
        say_range(first, last, &mut out);
        String::from_utf8(out.bytes().to_vec()).unwrap()
    }

    #[test]
    fn addresses_are_read_and_written_like_the_standard_library_does() {
        let v4 = ["0.0.0.0", "203.0.113.80", "255.255.255.255", "10.0.0.1"];
        let v6 = [
            "::",
            "::1",
            "1::",
            "2001:db8::80",
            "2001:db8:0:1::10",
            "1:0:0:2:0:0:0:3",
            "1:2:3:4:5:6:7:8",
            "fe80::1:0:0:1",
            "0:1:2:3:4:5:6:7",
            "1:2:3:4:5:6:0:0",
            "2001:0DB8::00ff",
            "1:2:3:4::5:6:7",
        ];
        for text in v4.into_iter().chain(v6) {
            let expected: std::net::IpAddr = text.parse().unwrap();
            let number = match expected {
                std::net::IpAddr::V4(a) => Address::v4(a.into()),
                std::net::IpAddr::V6(a) => {
                    let n = u128::from(a);
                    Address { high: (n >> 64) as u64, low: n as u64 }
                }
            };
            assert_eq!(parse(text.as_bytes()), Some(number), "{text}");
            assert_eq!(said(text), expected.to_string(), "{text}");
        }
        for text in [
            "",
            ".",
            "1.2.3",
            "1.2.3.4.5",
            "1.2.3.256",
            "1.2.3.04",
            "1..2.3",
            "a.b.c.d",
            " 1.2.3.4",
            "1.2.3.4 ",
            ":",
            ":::",
            "1:2",
            "1:2:3:4:5:6:7:8:9",
            "1::2::3",
            "12345::",
            "g::",
            "1:",
            "1:2:3:4:5:6:7:8::",
            "::ffff:1.2.3.4",
            "::ffff:102:304",
            "1.2.3.",
            "1:2:3:4:5:6:7:",
        ] {
            assert_eq!(parse(text.as_bytes()), None, "{text}");
        }
    }

    #[test]
    fn ranges_keep_their_shortest_form() {
        for text in ["203.0.113.0/24", "10.0.0.1-10.0.0.9", "2001:db8::/32", "0.0.0.0/0", "::/0"] {
            assert_eq!(said(text), text);
        }
        assert_eq!(said("203.0.113.7/24"), "203.0.113.0/24");
        assert_eq!(said("10.0.0.0-10.255.255.255"), "10.0.0.0/8");
        assert_eq!(said("10.0.0.1/32"), "10.0.0.1");
        for text in ["1.2.3.4/33", "1.2.3.4/", "/8", "2.0.0.0-1.0.0.0", "1.2.3.4-::1", "1.2.3.4-"] {
            assert_eq!(parse_range(text.as_bytes()), None, "{text}");
        }
    }

    #[test]
    fn ports_are_numbers_that_exist() {
        let ports = |text: &str| parse_ports(text.as_bytes());
        assert_eq!(ports("443"), Some([443, 443]));
        assert_eq!(ports("80-90"), Some([80, 90]));
        assert_eq!(ports("65535"), Some([65535, 65535]));
        for text in ["", "0", "65536", "90-80", "-5", "5-", "http", "1-2-3"] {
            assert_eq!(ports(text), None, "{text}");
        }
    }
}
