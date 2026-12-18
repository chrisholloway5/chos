//! What Terminal shows for network commands. Each function serves both the Windows and
//! the Linux name of a command, because there is one tool for each job:
//!
//! | Typed | Function |
//! |---|---|
//! | `ipconfig`, `ip addr` | [`addresses`] |
//! | `netstat`, `ss` | [`connections`] |
//! | `ping` | [`ping`] |
//! | `nslookup` | [`names`] |

use chos_firewall::Program;

use crate::card::State;
use crate::gate::two;
use crate::network::{CONNECTIONS, IpAddress, Names, Network, PORTS, Ping};
use crate::packet::put_two;
use crate::tcp;

/// Text being written. What does not fit is left out.
pub struct Page<'a> {
    bytes: &'a mut [u8],
    len: usize,
}

impl<'a> Page<'a> {
    pub fn new(bytes: &'a mut [u8]) -> Page<'a> {
        Page { bytes, len: 0 }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn add(&mut self, text: &[u8]) {
        let mut i = 0;
        while i < text.len() && self.len < self.bytes.len() {
            self.bytes[self.len] = text[i];
            self.len += 1;
            i += 1;
        }
    }

    /// Adds spaces until this many characters after `from`.
    fn pad(&mut self, from: usize, width: usize) {
        while self.len - from < width && self.len < self.bytes.len() {
            self.add(b" ");
        }
        // Columns never touch.
        self.add(b" ");
    }

    fn number(&mut self, value: u64) {
        let mut digits = [0; 20];
        let mut at = digits.len();
        let mut left = value;
        loop {
            at -= 1;
            digits[at] = b'0' + (left % 10) as u8;
            left /= 10;
            if left == 0 {
                break;
            }
        }
        self.add(&digits[at..]);
    }

    fn hex(&mut self, value: u32, least: u32) {
        let mut place = 8;
        while place > 0 {
            place -= 1;
            let digit = value >> (place * 4) & 15;
            if value >> (place * 4) != 0 || place < least {
                self.add(&[b"0123456789abcdef"[digit as usize]]);
            }
        }
    }

    /// Writes an address the usual way. The longest row of zeros in an IPv6 address
    /// becomes `::`, as RFC 5952 recommends.
    pub fn address(&mut self, address: IpAddress) {
        if address.is_v4() {
            for (i, part) in address.v4_bytes().iter().enumerate() {
                if i > 0 {
                    self.add(b".");
                }
                self.number(*part as u64);
            }
            return;
        }
        let bytes = address.v6_bytes();
        let (mut best, mut best_length) = (8, 1);
        let mut i = 0;
        while i < 8 {
            let start = i;
            while i < 8 && two(&bytes, i * 2) == 0 {
                i += 1;
            }
            if i - start > best_length {
                (best, best_length) = (start, i - start);
            }
            i += 1;
        }
        let mut i = 0;
        while i < 8 {
            if i == best {
                self.add(b"::");
                i += best_length;
                continue;
            }
            if i > 0 && i != best + best_length {
                self.add(b":");
            }
            self.hex(two(&bytes, i * 2), 1);
            i += 1;
        }
    }

    /// An address with a port. IPv6 needs brackets, because it is full of colons.
    fn end(&mut self, address: IpAddress, port: u16) {
        let new = !address.is_v4();
        self.add(if new { b"[" } else { b"" });
        self.address(address);
        self.add(if new { b"]:" } else { b":" });
        self.number(port as u64);
    }

    fn label(&mut self, name: &[u8]) {
        let from = self.len;
        self.add(b"  ");
        self.add(name);
        self.add(b":");
        self.pad(from, 18);
    }

    fn line(&mut self, name: &[u8], value: &[u8]) {
        self.label(name);
        self.add(value);
        self.add(b"\n");
    }
}

/// Reads an address that somebody typed.
pub fn read_address(text: &[u8]) -> Option<IpAddress> {
    if let Some(old) = read_old(text) {
        return Some(IpAddress::from_v4(old));
    }
    let mut bytes = [0; 16];
    // How many bytes are there, and how many of them come before the `::`.
    let (mut count, mut gap) = (0, usize::MAX);
    let mut at = 0;
    if text.len() >= 2 && text[0] == b':' && text[1] == b':' {
        (gap, at) = (0, 2);
    }
    while at < text.len() {
        // The last four bytes may be written the old way.
        if count <= 12
            && let Some(old) = read_old(&text[at..])
        {
            bytes[count..count + 4].copy_from_slice(&old);
            count += 4;
            break;
        }
        let (mut value, start) = (0, at);
        while at < text.len()
            && at - start < 4
            && let Some(digit) = hex_digit(text[at])
        {
            value = value << 4 | digit;
            at += 1;
        }
        if at == start || count == 16 {
            return None;
        }
        put_two(&mut bytes, count, value);
        count += 2;
        if at == text.len() {
            break;
        }
        // Something has to follow after each colon, unless there are two.
        if text[at] != b':' || at + 1 == text.len() {
            return None;
        }
        at += 1;
        if text[at] == b':' {
            if gap != usize::MAX {
                return None;
            }
            gap = count;
            at += 1;
        }
    }
    if gap == usize::MAX {
        return if count == 16 { Some(IpAddress::read_v6(&bytes, 0)) } else { None };
    }
    if count == 16 {
        return None;
    }
    // Move what comes after the `::` to the end.
    let after = count - gap;
    for i in 1..=after {
        bytes[16 - i] = bytes[count - i];
        if 16 - i != count - i {
            bytes[count - i] = 0;
        }
    }
    Some(IpAddress::read_v6(&bytes, 0))
}

/// Four numbers with dots in between, and no zero in front of another digit: some
/// programs would read that as octal.
fn read_old(text: &[u8]) -> Option<[u8; 4]> {
    let mut bytes = [0; 4];
    let mut at = 0;
    for (i, byte) in bytes.iter_mut().enumerate() {
        if i > 0 {
            if at == text.len() || text[at] != b'.' {
                return None;
            }
            at += 1;
        }
        let (mut value, start) = (0, at);
        while at < text.len() && text[at].is_ascii_digit() && value < 256 {
            value = value * 10 + (text[at] - b'0') as u32;
            at += 1;
        }
        if at == start || value > 255 || (text[start] == b'0' && at - start > 1) {
            return None;
        }
        *byte = value as u8;
    }
    if at == text.len() { Some(bytes) } else { None }
}

fn hex_digit(letter: u8) -> Option<u32> {
    match letter {
        b'0'..=b'9' => Some((letter - b'0') as u32),
        b'a'..=b'f' => Some((letter - b'a') as u32 + 10),
        b'A'..=b'F' => Some((letter - b'A') as u32 + 10),
        _ => None,
    }
}

/// For `ipconfig` and `ip addr`.
pub fn addresses(network: &Network, page: &mut Page) {
    page.add(b"Wired network\n");
    page.line(b"Card", network.card.name().as_bytes());
    let status = match network.card.state() {
        State::Starting => "The card is starting",
        State::NoCable => "No cable is connected",
        State::Failed(fault) => fault.words(),
        State::Ready if network.addresses().is_empty() => "Connected, waiting for an address",
        State::Ready => "Connected",
    };
    page.line(b"Status", status.as_bytes());
    let card = network.card.address();
    if card != [0; 6] {
        page.label(b"Card number");
        for (i, part) in card.iter().enumerate() {
            if i > 0 {
                page.add(b":");
            }
            page.hex(*part as u32, 2);
        }
        page.add(b"\n");
    }
    for cidr in network.addresses() {
        let old = cidr.address.is_v4();
        page.label(if old { b"IPv4 address" } else { b"IPv6 address" });
        page.address(cidr.address);
        page.add(b"/");
        page.number(cidr.bits as u64);
        page.add(b"\n");
    }
    let mut routers = [IpAddress::NONE; 2];
    if let Some(lease) = network.lease() {
        routers[0] = lease.router;
    }
    if let Some(router) = network.router_v6() {
        routers[1] = router;
    }
    for router in &routers {
        if *router != IpAddress::NONE {
            page.label(b"Router");
            page.address(*router);
            page.add(b"\n");
        }
    }
    let mut servers = [IpAddress::NONE; 3];
    let count = network.name_servers(&mut servers);
    for server in &servers[..count] {
        page.label(b"Name server");
        page.address(*server);
        page.add(b"\n");
    }
}

/// For `netstat` and `ss`. The caller turns program numbers into names.
pub fn connections(network: &Network, page: &mut Page) {
    heading(page, [b"Type", b"This PC", b"Other PC", b"State"]);
    page.add(b"Program\n");
    let mut none = true;
    for index in 0..CONNECTIONS {
        let Some(connection) = network.connection(index) else { continue };
        none = false;
        let mut from = page.len;
        page.add(b"TCP");
        page.pad(from, WIDTHS[0]);
        from = page.len;
        match connection.own {
            Some(own) => page.end(own.addr, own.port),
            None => {
                page.add(b"port ");
                page.number(connection.listening as u64);
            }
        }
        page.pad(from, WIDTHS[1]);
        from = page.len;
        match connection.other {
            Some(other) => page.end(other.addr, other.port),
            None => page.add(b"-"),
        }
        page.pad(from, WIDTHS[2]);
        from = page.len;
        page.add(match connection.state {
            tcp::State::Closed => b"Closed",
            tcp::State::Listen => b"Listening",
            tcp::State::SynSent | tcp::State::SynReceived => b"Connecting",
            tcp::State::Established => b"Connected",
            _ => b"Closing",
        });
        page.pad(from, WIDTHS[3]);
        program(page, connection.program);
    }
    for index in 0..PORTS {
        let Some((owner, port)) = network.port(index) else { continue };
        none = false;
        let mut from = page.len;
        page.add(b"UDP");
        page.pad(from, WIDTHS[0]);
        from = page.len;
        page.add(b"port ");
        page.number(port as u64);
        page.pad(from, WIDTHS[1]);
        for width in &WIDTHS[2..] {
            from = page.len;
            page.add(b"-");
            page.pad(from, *width);
        }
        program(page, owner);
    }
    if none {
        page.add(b"No program is using the network.\n");
    }
}

const WIDTHS: [usize; 4] = [4, 26, 26, 10];

fn heading(page: &mut Page, names: [&[u8]; 4]) {
    for (name, width) in names.iter().zip(WIDTHS) {
        let from = page.len;
        page.add(name);
        page.pad(from, width);
    }
}

fn program(page: &mut Page, program: Program) {
    if program == Program::SYSTEM {
        page.add(b"chos");
    } else {
        page.number(program.0 as u64);
    }
    page.add(b"\n");
}

/// One line for `ping`.
pub fn ping(to: IpAddress, result: Ping, page: &mut Page) {
    match result {
        Ping::Waiting => page.add(b"Waiting for "),
        Ping::Answer(_) => page.add(b"Answer from "),
        Ping::NoAnswer => page.add(b"No answer from "),
    }
    page.address(to);
    if let Ping::Answer(time) = result {
        page.add(b" in ");
        page.number(time / 1000);
        page.add(b".");
        page.number(time / 100 % 10);
        page.add(b" ms");
    }
    page.add(b"\n");
}

/// For `nslookup`. `found` holds the addresses that [`Network::names`] wrote.
pub fn names(name: &[u8], result: Names, found: &[IpAddress], page: &mut Page) {
    match result {
        Names::Waiting => {
            page.add(b"Looking up ");
            page.add(name);
            page.add(b"\n");
        }
        Names::NotFound => {
            page.add(b"No address was found for ");
            page.add(name);
            page.add(b". Check the spelling, or try again later.\n");
        }
        Names::Found(count) => {
            page.add(name);
            page.add(b"\n");
            for address in found.iter().take(count) {
                page.add(b"  ");
                page.address(*address);
                page.add(b"\n");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::pretend::Random;

    fn show(write: impl FnOnce(&mut Page)) -> String {
        let mut bytes = [0; 400];
        let mut page = Page::new(&mut bytes);
        write(&mut page);
        String::from_utf8(page.bytes().to_vec()).unwrap()
    }

    #[test]
    fn addresses_look_the_usual_way() {
        for text in [
            "0.0.0.0",
            "192.168.1.255",
            "::",
            "::1",
            "1::",
            "fe80::1:0:0:1",
            "2001:db8::1:0:0:1",
            "2001:db8:0:1:1:1:1:1",
            "1:2:3:4:5:6:7:8",
            "1:0:0:2::3",
        ] {
            let address = read_address(text.as_bytes()).unwrap();
            assert_eq!(show(|page| page.address(address)), text);
        }
        for wrong in ["", "1.2.3", "1.2.3.256", "1::2::3", "example.org", "\u{ff}"] {
            assert_eq!(read_address(wrong.as_bytes()), None);
        }
    }

    #[test]
    fn addresses_are_read_as_the_standard_library_reads_them() {
        let mut random = Random(3);
        let mut read = 0;
        for _ in 0..1_000_000 {
            let letters = [&b"0123456789abF:.::."[..], b"01:.:", b"12."][random.below(3) as usize];
            let length = 1 + random.below(18);
            let text: Vec<u8> =
                (0..length).map(|_| letters[random.below(letters.len() as u64) as usize]).collect();
            let parsed = core::str::from_utf8(&text).unwrap().parse::<core::net::IpAddr>();
            let expected = parsed.ok().map(|address| match address {
                core::net::IpAddr::V4(address) => IpAddress::from_v4(address.octets()),
                core::net::IpAddr::V6(address) => IpAddress::read_v6(&address.octets(), 0),
            });
            read += expected.is_some() as u32;
            assert_eq!(read_address(&text), expected, "{}", text.escape_ascii());
        }
        assert!(read > 1000, "{read}");
    }

    #[test]
    fn results_are_plain_sentences() {
        let to = IpAddress::v4(10, 0, 0, 1);
        assert_eq!(
            show(|page| ping(to, Ping::Answer(12_345), page)),
            "Answer from 10.0.0.1 in 12.3 ms\n"
        );
        assert_eq!(show(|page| ping(to, Ping::NoAnswer, page)), "No answer from 10.0.0.1\n");
        let found = [to, to];
        assert_eq!(
            show(|page| names(b"a.test", Names::Found(1), &found, page)),
            "a.test\n  10.0.0.1\n"
        );
    }

    #[test]
    fn a_small_page_only_loses_the_end() {
        let mut bytes = [0; 5];
        let mut page = Page::new(&mut bytes);
        page.add(b"1234567");
        page.pad(0, 20);
        assert_eq!(page.bytes(), b"12345");
    }
}
