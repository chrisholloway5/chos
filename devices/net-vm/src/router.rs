//! The pretend router on the cable. Written on its own, so that it cannot
//! share a mistake with our network code: DHCP, router messages, ping, a name server and a clock.
//!
//! The unit tests in `devices/net` use it too.

use std::net::Ipv6Addr;
use std::sync::Mutex;

pub const CARD: [u8; 6] = [2, 0, 0, 0, 0, 0x77];
const V4: [u8; 4] = [10, 77, 0, 1];
const LINK: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0x77);
const V6: Ipv6Addr = Ipv6Addr::new(0xfd77, 0, 0, 0, 0, 0, 0, 1);
/// The time it always says, in seconds since 1970.
const TIME: u64 = 2_000_000_000;

/// The IPv6 address of the second PC, learnt when it tests whether it is free.
static SERVER: Mutex<Option<Ipv6Addr>> = Mutex::new(None);

/// Remembers the address this PC wants to use, from its question whether it is free.
pub fn learn(frame: &[u8]) {
    let is_question = frame.len() >= 78 && frame[12..14] == [0x86, 0xdd] && frame[54] == 135;
    if is_question && frame[22..38] == [0; 16] && frame[62..64] == [0xfd, 0x77] {
        let address: [u8; 16] = frame[62..78].try_into().expect("16 bytes");
        *SERVER.lock().unwrap() = Some(address.into());
    }
}

fn two(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn sum(parts: &[&[u8]]) -> u16 {
    let mut total = 0u32;
    for part in parts {
        for pair in part.chunks(2) {
            total += (pair[0] as u32) << 8 | *pair.get(1).unwrap_or(&0) as u32;
        }
    }
    while total > 0xffff {
        total = (total & 0xffff) + (total >> 16);
    }
    !total as u16
}

/// What the router says to one frame.
pub fn answer(frame: &[u8]) -> Vec<Vec<u8>> {
    let (from, packet) = (&frame[6..12], &frame[14..]);
    let body = match two(frame, 12) {
        0x0806 if packet.len() >= 28 && packet[7] == 1 && packet[24..28] == V4 => {
            let mut arp = packet[..8].to_vec();
            arp[7] = 2;
            arp.extend(CARD);
            arp.extend(V4);
            arp.extend(&packet[8..18]);
            return vec![wrap(from, 0x0806, &arp)];
        }
        0x0800 if packet.len() >= 28 => v4(packet, from),
        0x86dd if packet.len() >= 48 => v6(packet),
        _ => None,
    };
    let kind = two(frame, 12);
    body.into_iter().map(|body| wrap(from, kind, &body)).collect()
}

fn wrap(to: &[u8], kind: u16, body: &[u8]) -> Vec<u8> {
    [to, &CARD, &kind.to_be_bytes(), body].concat()
}

fn v4(packet: &[u8], card: &[u8]) -> Option<Vec<u8>> {
    let total = two(packet, 2) as usize;
    let (from, to, body) = (&packet[12..16], &packet[16..20], packet.get(20..total)?);
    let (protocol, to, contents) = match packet[9] {
        1 if to == V4 && body[0] == 8 => (1, from, echo(body, 0, &[])),
        17 if body.len() > 8 => {
            let (asked, port) = (&body[8..], two(body, 2));
            let (data, to) = match port {
                // Whoever already has an address hears the answer there (RFC 2131, 4.1).
                67 if asked.get(12..16)? != [0; 4] => (dhcp(asked, card)?, &asked[12..16]),
                67 => (dhcp(asked, card)?, &[255; 4][..]),
                _ if to == V4 => (service(port, asked)?, from),
                _ => return None,
            };
            let mut udp = udp(port, two(body, 0), &data);
            let length = udp.len() as u16;
            let check = sum(&[&V4, to, &[0, 17], &length.to_be_bytes(), &udp]);
            udp[6..8].copy_from_slice(&check.to_be_bytes());
            (17, to, udp)
        }
        _ => return None,
    };
    let mut header = vec![0x45, 0];
    header.extend((20 + contents.len() as u16).to_be_bytes());
    header.extend([0, 0, 0, 0, 64, protocol, 0, 0]);
    header.extend(V4);
    header.extend(to);
    let check = sum(&[&header]);
    header[10..12].copy_from_slice(&check.to_be_bytes());
    header.extend(contents);
    Some(header)
}

/// A ping, sent back. `extra` is what the checksum covers besides the message.
fn echo(body: &[u8], kind: u8, extra: &[&[u8]]) -> Vec<u8> {
    let mut message = body.to_vec();
    message[0] = kind;
    message[2..4].fill(0);
    let check = sum(&[extra, &[&message[..]]].concat());
    message[2..4].copy_from_slice(&check.to_be_bytes());
    message
}

fn udp(from: u16, to: u16, data: &[u8]) -> Vec<u8> {
    let length = (8 + data.len() as u16).to_be_bytes();
    [&from.to_be_bytes()[..], &to.to_be_bytes(), &length, &[0, 0], data].concat()
}

fn v6(packet: &[u8]) -> Option<Vec<u8>> {
    let total = two(packet, 4) as usize;
    let body = packet.get(40..40 + total)?;
    let address = |at: usize| Ipv6Addr::from(<[u8; 16]>::try_from(&packet[at..at + 16]).unwrap());
    let (from, to) = (address(8), address(24));
    let for_us = to == V6 || to == LINK;
    let (mut own, mut hops) = (to, 64);
    let (protocol, mut contents) = match (packet[6], body[0]) {
        (58, 128) if for_us => (58, [&[129], &body[1..]].concat()),
        (58, 133) => {
            (own, hops) = (LINK, 255);
            (58, router())
        }
        (58, 135) if total >= 24 => {
            let target = Ipv6Addr::from(<[u8; 16]>::try_from(&body[8..24]).unwrap());
            if target != V6 && target != LINK {
                return None;
            }
            (own, hops) = (target, 255);
            let mut message = vec![136, 0, 0, 0, 0xe0, 0, 0, 0];
            message.extend(target.octets());
            message.extend([2, 1]);
            message.extend(CARD);
            (58, message)
        }
        (17, _) if for_us && total > 8 => {
            let data = service(two(body, 2), &body[8..])?;
            (17, udp(two(body, 2), two(body, 0), &data))
        }
        _ => return None,
    };
    if from.is_unspecified() {
        return None;
    }
    let at = if protocol == 58 { 2 } else { 6 };
    contents[at..at + 2].fill(0);
    let length = contents.len() as u16;
    let covers = [&own.octets()[..], &from.octets(), &length.to_be_bytes(), &[0, protocol]];
    let check = sum(&[&covers[..], &[&contents[..]]].concat());
    contents[at..at + 2].copy_from_slice(&check.to_be_bytes());
    let mut whole = vec![0x60, 0, 0, 0];
    whole.extend(length.to_be_bytes());
    whole.extend([protocol, hops]);
    whole.extend(own.octets());
    whole.extend(from.octets());
    whole.extend(contents);
    Some(whole)
}

/// "I am the router, this network is fd77::/64, and I know names."
fn router() -> Vec<u8> {
    let mut message = vec![134, 0, 0, 0, 64, 0];
    message.extend(1800u16.to_be_bytes());
    message.extend([0; 8]);
    message.extend([3, 4, 64, 0xc0]);
    message.extend(86400u32.to_be_bytes());
    message.extend(14400u32.to_be_bytes());
    message.extend([0; 4]);
    message.extend(Ipv6Addr::new(0xfd77, 0, 0, 0, 0, 0, 0, 0).octets());
    message.extend([25, 3, 0, 0]);
    message.extend(1800u32.to_be_bytes());
    message.extend(LINK.octets());
    message
}

/// Gives each PC the address that ends like its card.
fn dhcp(asked: &[u8], card: &[u8]) -> Option<Vec<u8>> {
    let options = asked.get(240..)?;
    let at = options.windows(2).position(|pair| pair == [53, 1])?;
    let kind = match options.get(at + 2)? {
        1 => 2, // looking for a server: an offer
        3 => 5, // asking for the address: yes
        _ => return None,
    };
    let mut message = vec![2, 1, 6, 0];
    message.extend(&asked[4..8]);
    message.extend([0, 0, 0x80, 0, 0, 0, 0, 0]);
    message.extend([10, 77, 0, card[5]]);
    message.extend(V4);
    message.extend([0; 4]);
    message.extend(&asked[28..44]);
    message.resize(236, 0);
    message.extend([99, 130, 83, 99, 53, 1, kind, 54, 4]);
    message.extend(V4);
    message.extend([51, 4, 0, 0, 14, 16, 1, 4, 255, 255, 255, 0, 3, 4]);
    message.extend(V4);
    message.extend([6, 4]);
    message.extend(V4);
    message.push(255);
    Some(message)
}

fn service(port: u16, asked: &[u8]) -> Option<Vec<u8>> {
    match port {
        53 => name(asked),
        123 if asked.len() >= 48 => {
            let mut message = vec![4 << 3 | 4, 1, 0, 0];
            message.resize(24, 0);
            message.extend(&asked[40..48]);
            let time = ((TIME + 2_208_988_800) << 32).to_be_bytes();
            message.extend(time);
            message.extend(time);
            Some(message)
        }
        _ => None,
    }
}

/// Knows `server.chos.test`, behind another name first, and nothing else.
fn name(asked: &[u8]) -> Option<Vec<u8>> {
    const NAME: &[u8] = b"\x06server\x04chos\x04test\x00";
    let question = asked.get(12..)?;
    let end = question.iter().position(|byte| *byte == 0)? + 5;
    let question = question.get(..end)?;
    let kind = two(question, end - 4);
    let server = *SERVER.lock().unwrap();
    let address = match (question.starts_with(NAME), kind, server) {
        (true, 1, _) => Some(vec![10, 77, 0, 11]),
        (true, 28, Some(server)) => Some(server.octets().to_vec()),
        _ => None,
    };
    let mut message = asked[..2].to_vec();
    let found = address.is_some();
    message.extend([0x81, if found { 0x80 } else { 0x83 }, 0, 1, 0]);
    message.extend([if found { 2 } else { 0 }, 0, 0, 0, 0]);
    message.extend(question);
    if let Some(address) = address {
        // "It is really called pc.chos.test", and then that one's address.
        let other = message.len() + 12;
        message.extend([0xc0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 5, 2, b'p', b'c', 0xc0, 19]);
        message.extend([0xc0, other as u8]);
        message.extend(kind.to_be_bytes());
        message.extend([0, 1, 0, 0, 0, 60, 0, address.len() as u8]);
        message.extend(address);
    }
    Some(message)
}
