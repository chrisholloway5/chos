//! Reads and writes the headers of frames: Ethernet, IPv4, IPv6, TCP, UDP and ping.
//!
//! The firewall has read every frame before this does, and has refused damaged ones, so
//! checksums are not checked again. But nothing here relies on that to stay in bounds.

use crate::address::IpAddress;
use crate::gate::two;
use crate::tcp::{NO_SCALE, REPORTS, SYN, Segment};

/// Ethernet's own header.
pub(crate) const CABLE: usize = 14;
pub(crate) const TCP: u8 = 6;
pub(crate) const UDP: u8 = 17;
pub(crate) const ICMP: u8 = 1;
pub(crate) const ICMP_V6: u8 = 58;

/// The outside of an IP packet.
#[derive(Clone, Copy)]
pub(crate) struct Outer {
    pub from: IpAddress,
    pub to: IpAddress,
    pub protocol: u8,
    /// Where the contents start and end in the frame.
    pub at: usize,
    pub end: usize,
}

/// Reads the outside of a frame with an IP packet. `None` for everything else, and for
/// messages that come in pieces, which chos does not put together.
pub(crate) fn outer(frame: &[u8]) -> Option<Outer> {
    inner(frame, two_at(frame, 12)?, CABLE, frame.len())
}

/// The same for a packet that starts at `start`. `room` may cut off its end.
pub(crate) fn inner(frame: &[u8], kind: u32, start: usize, room: usize) -> Option<Outer> {
    if kind == 0x0800 && room >= start + 20 {
        let at = start + (frame[start] & 15) as usize * 4;
        let end = (start + two(frame, start + 2) as usize).min(room);
        if two(frame, start + 6) & 0x3fff != 0 || at > end || at < start + 20 {
            return None;
        }
        return Some(Outer {
            from: IpAddress::read_v4(frame, start + 12),
            to: IpAddress::read_v4(frame, start + 16),
            protocol: frame[start + 9],
            at,
            end,
        });
    }
    if kind == 0x86dd && room >= start + 40 {
        let end = (start + 40 + two(frame, start + 4) as usize).min(room);
        let (mut protocol, mut at) = (frame[start + 6], start + 40);
        // Options that the firewall found harmless say nothing that we need.
        let mut headers = 0;
        while matches!(protocol, 0 | 60) && headers < 4 && at + 8 <= end {
            protocol = frame[at];
            at += (frame[at + 1] as usize + 1) * 8;
            headers += 1;
        }
        if at > end {
            return None;
        }
        return Some(Outer {
            from: IpAddress::read_v6(frame, start + 8),
            to: IpAddress::read_v6(frame, start + 24),
            protocol,
            at,
            end,
        });
    }
    None
}

/// Two bytes as a number, if they are there.
pub(crate) fn two_at(bytes: &[u8], at: usize) -> Option<u32> {
    if at + 2 <= bytes.len() { Some(two(bytes, at)) } else { None }
}

pub(crate) fn four(bytes: &[u8], at: usize) -> u32 {
    two(bytes, at) << 16 | two(bytes, at + 2)
}

pub(crate) fn put_two(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at] = (value >> 8) as u8;
    bytes[at + 1] = value as u8;
}

pub(crate) fn put_four(bytes: &mut [u8], at: usize, value: u32) {
    put_two(bytes, at, value >> 16);
    put_two(bytes, at + 2, value);
}

/// The ports and the rest of a TCP packet.
pub(crate) fn read_tcp(frame: &[u8], ip: &Outer) -> Option<(u16, u16, Segment)> {
    let at = ip.at;
    if ip.end < at + 20 {
        return None;
    }
    let data = at + (frame[at + 12] >> 4) as usize * 4;
    if data < at + 20 || data > ip.end {
        return None;
    }
    let mut seg = Segment {
        sequence: four(frame, at + 4),
        acknowledged: four(frame, at + 8),
        flags: frame[at + 13] as u32 & 0x1f,
        window: two(frame, at + 14),
        at: data as u32,
        length: (ip.end - data) as u32,
        ..Segment::NOTHING
    };
    read_options(&frame[at + 20..data], &mut seg);
    Some((two(frame, at) as u16, two(frame, at + 2) as u16, seg))
}

fn read_options(options: &[u8], seg: &mut Segment) {
    let greets = seg.has(SYN);
    let mut at = 0;
    while at < options.len() {
        let kind = options[at];
        if kind == 0 {
            return;
        }
        if kind == 1 {
            at += 1;
            continue;
        }
        let size = if at + 1 < options.len() { options[at + 1] as usize } else { 0 };
        if size < 2 || at + size > options.len() {
            return;
        }
        match (kind, size) {
            (2, 4) if greets => seg.most = two(options, at + 2),
            (3, 3) if greets => seg.scale = (options[at + 2] as u32).min(14),
            (4, 2) if greets => seg.can_report = true,
            (5, _) => {
                let mut i = at + 2;
                while i + 8 <= at + size && (seg.report_count as usize) < REPORTS {
                    seg.reports[seg.report_count as usize] =
                        [four(options, i), four(options, i + 4)];
                    seg.report_count += 1;
                    i += 8;
                }
            }
            _ => {}
        }
        at += size;
    }
}

/// Who a frame goes to, on the cable and on the internet.
#[derive(Clone, Copy)]
pub(crate) struct Envelope {
    pub from_card: [u8; 6],
    pub to_card: [u8; 6],
    pub from: IpAddress,
    pub to: IpAddress,
}

impl Envelope {
    /// Where the contents start in the frame.
    pub fn start(&self) -> usize {
        if self.to.is_v4() { CABLE + 20 } else { CABLE + 40 }
    }

    /// Writes both headers around `length` bytes of contents, and the checksum over the
    /// contents at `sum_at` in them. Returns the length of the frame.
    pub fn seal(&self, frame: &mut [u8], protocol: u8, length: usize, sum_at: usize) -> usize {
        let start = self.start();
        frame[..6].copy_from_slice(&self.to_card);
        frame[6..12].copy_from_slice(&self.from_card);
        let total = (start - CABLE + length) as u32;
        put_two(frame, start + sum_at, 0);
        let mut sum = 0;
        if self.to.is_v4() {
            put_two(frame, 12, 0x0800);
            frame[14] = 0x45;
            frame[15] = 0;
            put_two(frame, 16, total);
            // No number, because it must not be cut into pieces on the way (RFC 6864).
            put_two(frame, 18, 0);
            put_two(frame, 20, 0x4000);
            frame[22] = 64;
            frame[23] = protocol;
            put_two(frame, 24, 0);
            frame[26..30].copy_from_slice(&self.from.v4_bytes());
            frame[30..34].copy_from_slice(&self.to.v4_bytes());
            let header = fold(add(&frame[14..34]));
            put_two(frame, 24, header);
            if protocol != ICMP {
                sum = add(&frame[26..34]) + protocol as u32 + length as u32;
            }
        } else {
            put_two(frame, 12, 0x86dd);
            put_four(frame, 14, 0x6000_0000);
            put_two(frame, 18, length as u32);
            frame[20] = protocol;
            // Messages to neighbours prove with this that no router passed them on.
            let is_neighbourly = protocol == ICMP_V6 && matches!(frame[start], 133 | 135 | 136);
            frame[21] = if is_neighbourly { 255 } else { 64 };
            frame[22..38].copy_from_slice(&self.from.v6_bytes());
            frame[38..54].copy_from_slice(&self.to.v6_bytes());
            sum = add(&frame[22..54]) + protocol as u32 + length as u32;
        }
        let mut sum = fold(sum + add(&frame[start..start + length]));
        if sum == 0 && protocol == UDP {
            // Zero would mean "no checksum".
            sum = 0xffff;
        }
        put_two(frame, start + sum_at, sum);
        start + length
    }

    /// Finishes a UDP message whose data is already in the frame, 8 bytes after `start`.
    pub fn udp(&self, frame: &mut [u8], from: u16, to: u16, length: usize) -> usize {
        let start = self.start();
        put_two(frame, start, from as u32);
        put_two(frame, start + 2, to as u32);
        put_two(frame, start + 4, length as u32 + 8);
        self.seal(frame, UDP, length + 8, 6)
    }

    /// Writes a TCP packet. `ring` holds its data.
    pub fn tcp(&self, frame: &mut [u8], ports: [u16; 2], seg: &Segment, ring: &[u8]) -> usize {
        let start = self.start();
        put_two(frame, start, ports[0] as u32);
        put_two(frame, start + 2, ports[1] as u32);
        put_four(frame, start + 4, seg.sequence);
        put_four(frame, start + 8, seg.acknowledged);
        let size = 20 + write_options(&mut frame[start + 20..start + 60], seg);
        frame[start + 12] = (size as u8 / 4) << 4;
        frame[start + 13] = seg.flags as u8;
        put_two(frame, start + 14, seg.window);
        put_two(frame, start + 18, 0);
        let data = start + size;
        let length = seg.length as usize;
        crate::bytes::take(ring, seg.at, &mut frame[data..data + length]);
        self.seal(frame, TCP, size + length, 16)
    }
}

/// Returns how many bytes it wrote, always a multiple of four.
fn write_options(options: &mut [u8], seg: &Segment) -> usize {
    let mut at = 0;
    if seg.most != 0 {
        put_four(options, 0, 0x0204_0000 | seg.most);
        at = 4;
    }
    if seg.scale != NO_SCALE {
        put_four(options, at, 0x0103_0300 | seg.scale);
        at += 4;
    }
    if seg.can_report {
        put_four(options, at, 0x0101_0402);
        at += 4;
    }
    if seg.report_count > 0 {
        let count = seg.report_count as usize;
        put_four(options, at, 0x0101_0500 | (2 + 8 * count as u32));
        at += 4;
        for report in &seg.reports[..count] {
            put_four(options, at, report[0]);
            put_four(options, at + 4, report[1]);
            at += 8;
        }
    }
    at
}

/// Adds up bytes the way internet checksums do. Enough room for 128 KB.
pub(crate) fn add(bytes: &[u8]) -> u32 {
    let mut sum = 0;
    let mut i = 0;
    while i + 1 < bytes.len() {
        sum += two(bytes, i);
        i += 2;
    }
    if i < bytes.len() {
        sum += (bytes[i] as u32) << 8;
    }
    sum
}

/// The checksum for such a sum.
pub(crate) fn fold(sum: u32) -> u32 {
    let once = (sum & 0xffff) + (sum >> 16);
    !((once & 0xffff) + (once >> 16)) & 0xffff
}
