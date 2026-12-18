//! Reads one packet, as if its sender wanted to break us.
//!
//! This looks at nothing but the packet, so a GPU can read many at the same time.
//! Anything that is not completely understood is refused here.

use crate::address::{Address, End};
use crate::log::Reason;
use crate::rule::{Direction, Program, Protocol};

/// Where one packet is and who it belongs to. Comes from the kernel, not from
/// the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Packet {
    /// First byte of the IP header, counted from the start of the batch's bytes.
    pub start: u32,
    /// May include padding after the packet. See [`Facts::length`].
    pub length: u32,
    /// Outgoing: the sender. Incoming: the program waiting on that port, if any.
    pub program: Program,
    pub direction: Direction,
}

/// What a packet turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Kind {
    Tcp = 0,
    Udp = 1,
    /// Ping, or the answer to one.
    Echo = 2,
    /// An ICMP message saying that an earlier packet had a problem.
    Error = 3,
    /// How IPv6 computers on one network find each other and their router.
    Neighbour = 4,
    /// A piece of a UDP message, but not the first.
    Piece = 5,
}

/// Everything the firewall needs to know about one packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Facts {
    /// `Ok` if the packet can be understood. Until it is read, it cannot.
    pub(crate) problem: Reason,
    pub(crate) kind: Kind,
    pub(crate) protocol: Protocol,
    /// How many bytes of the packet count. Pass on only these.
    pub length: u32,
    pub(crate) from: End,
    pub(crate) to: End,

    // TCP only.
    pub(crate) flags: u32,
    pub(crate) sequence: u32,
    pub(crate) acknowledged: u32,
    pub(crate) window: u32,
    /// How far the window is shifted, or [`NO_SCALE`].
    pub(crate) scale: u32,
    /// Bytes of data.
    pub(crate) data: u32,

    // Pieces only.
    pub(crate) piece: Piece,

    // ICMP only.
    pub(crate) message: u32,
    /// For `Neighbour`: the address it is about.
    pub(crate) target: Address,
    /// For `Error`: the packet it complains about.
    pub(crate) about_from: End,
    pub(crate) about_to: End,
    pub(crate) about_protocol: Protocol,
    pub(crate) about_sequence: u32,
}

/// Where a piece belongs in the whole message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Piece {
    /// False if the message came whole.
    pub is_cut: bool,
    pub is_last: bool,
    pub id: u32,
    pub start: u32,
    pub length: u32,
    /// Length of the whole message. Only the first piece knows.
    pub total: u32,
}

/// `problem` when there is none. The firewall always replaces it.
pub(crate) const FINE: Reason = Reason::Connection;
pub(crate) const NO_SCALE: u32 = u32::MAX;

pub(crate) const FIN: u32 = 1;
pub(crate) const SYN: u32 = 2;
pub(crate) const RST: u32 = 4;
pub(crate) const ACK: u32 = 16;

impl Facts {
    /// What an unread packet looks like. It is blocked.
    pub const UNREAD: Facts = Facts {
        problem: Reason::NotChecked,
        kind: Kind::Tcp,
        protocol: Protocol::Any,
        length: 0,
        from: End::NONE,
        to: End::NONE,
        flags: 0,
        sequence: 0,
        acknowledged: 0,
        window: 0,
        scale: 0,
        data: 0,
        piece: Piece { is_cut: false, is_last: false, id: 0, start: 0, length: 0, total: 0 },
        message: 0,
        target: Address::NONE,
        about_from: End::NONE,
        about_to: End::NONE,
        about_protocol: Protocol::Any,
        about_sequence: 0,
    };
}

/// IPv6 puts extra headers in a chain. Real packets use one or two.
const MAX_HEADERS: u32 = 4;
/// Only the last piece may be smaller. Attackers use tiny pieces to hide the
/// part a firewall needs to see.
const MIN_PIECE: u32 = 512;
/// The longest message that still fits in a packet with the smallest header.
const MAX_MESSAGE: u32 = 65_515;

const HOP_OPTIONS: u32 = 0;
const ICMP: u32 = 1;
const TCP: u32 = 6;
const UDP: u32 = 17;
const ROUTING: u32 = 43;
const FRAGMENT: u32 = 44;
const ICMP_V6: u32 = 58;
const END_OPTIONS: u32 = 60;

/// Reads one byte. Every caller checks the length first. If one of them were
/// wrong, the tests stop here, and the real thing reads a zero but never crashes.
fn byte(bytes: &[u8], at: u32) -> u32 {
    debug_assert!((at as usize) < bytes.len());
    if (at as usize) < bytes.len() { bytes[at as usize] as u32 } else { 0 }
}

fn two(bytes: &[u8], at: u32) -> u32 {
    byte(bytes, at) << 8 | byte(bytes, at + 1)
}

fn four(bytes: &[u8], at: u32) -> u32 {
    two(bytes, at) << 16 | two(bytes, at + 2)
}

fn eight(bytes: &[u8], at: u32) -> u64 {
    (four(bytes, at) as u64) << 32 | four(bytes, at + 4) as u64
}

/// Adds up the bytes from `at` to `end` the way internet checksums do.
fn sum(bytes: &[u8], at: u32, end: u32) -> u32 {
    let mut total = 0;
    let mut i = at;
    while i + 1 < end {
        total += two(bytes, i);
        i += 2;
    }
    if i < end {
        total += byte(bytes, i) << 8;
    }
    total // At most 32768 times 65535, so this fits.
}

/// True if a sum that includes the checksum itself comes out right.
fn adds_up(total: u32) -> bool {
    let once = (total & 0xffff) + (total >> 16);
    (once & 0xffff) + (once >> 16) == 0xffff
}

/// The outer part of a packet: where it comes from and goes to.
struct Outer {
    old: bool,
    from: Address,
    to: Address,
    protocol: u32,
    /// Where the contents start and end.
    at: u32,
    end: u32,
    hops: u32,
    /// Came with the header for pieces, even if it is whole.
    has_piece_header: bool,
    piece: Piece,
}

/// `quoted` is true for the start of an older packet inside an error message.
/// That is cut off, so its length cannot be checked.
fn outer(bytes: &[u8], start: u32, quoted: bool, outer: &mut Outer) -> Result<(), Reason> {
    let length = bytes.len() as u32;
    if length < start + 20 {
        return Err(Reason::Damaged);
    }
    match byte(bytes, start) >> 4 {
        4 => outer_v4(bytes, start, quoted, outer),
        6 => outer_v6(bytes, start, quoted, outer),
        _ => Err(Reason::Damaged),
    }
}

fn outer_v4(bytes: &[u8], start: u32, quoted: bool, outer: &mut Outer) -> Result<(), Reason> {
    let room = bytes.len() as u32 - start;
    let header = (byte(bytes, start) & 15) * 4;
    let total = two(bytes, start + 2);
    if header < 20 || header > room || total < header || (total > room && !quoted) {
        return Err(Reason::Damaged);
    }
    outer.hops = byte(bytes, start + 8);
    if !quoted {
        if !adds_up(sum(bytes, start, start + header)) {
            return Err(Reason::BadChecksum);
        }
        if outer.hops == 0 {
            return Err(Reason::Damaged);
        }
    }
    let mut at = start + 20;
    while at < start + header {
        match byte(bytes, at) {
            0 => break,
            1 => at += 1,
            // Router alert. The others reveal or choose the route.
            148 if at + 4 <= start + header && byte(bytes, at + 1) == 4 => at += 4,
            _ => return Err(Reason::UnsafeOptions),
        }
    }
    let cut = two(bytes, start + 6);
    if cut & 0x8000 != 0 {
        return Err(Reason::Damaged);
    }
    outer.old = true;
    outer.from = Address::v4(four(bytes, start + 12));
    outer.to = Address::v4(four(bytes, start + 16));
    outer.protocol = byte(bytes, start + 9);
    outer.at = start + header;
    outer.end = start + if total > room { room } else { total };
    if cut & 0x3fff != 0 {
        outer.has_piece_header = true;
        outer.piece.id = two(bytes, start + 4);
        outer.piece.start = (cut & 0x1fff) * 8;
        outer.piece.is_last = cut & 0x2000 == 0;
        return check_piece(outer, quoted);
    }
    Ok(())
}

fn outer_v6(bytes: &[u8], start: u32, quoted: bool, outer: &mut Outer) -> Result<(), Reason> {
    let room = bytes.len() as u32 - start;
    if room < 40 {
        return Err(Reason::Damaged);
    }
    let total = 40 + two(bytes, start + 4);
    outer.hops = byte(bytes, start + 7);
    if !quoted && (total > room || outer.hops == 0) {
        return Err(Reason::Damaged);
    }
    outer.old = false;
    outer.from = Address { high: eight(bytes, start + 8), low: eight(bytes, start + 16) };
    outer.to = Address { high: eight(bytes, start + 24), low: eight(bytes, start + 32) };
    // These would be taken for real IPv4 addresses.
    if outer.from.is_v4() || outer.to.is_v4() {
        return Err(Reason::FakeSender);
    }
    let end = start + if total > room { room } else { total };
    let mut next = byte(bytes, start + 6);
    let mut at = start + 40;
    let mut headers = 0;
    while matches!(next, HOP_OPTIONS | END_OPTIONS | ROUTING | FRAGMENT) {
        headers += 1;
        if headers > MAX_HEADERS || next == ROUTING || (next == HOP_OPTIONS && headers > 1) {
            return Err(Reason::UnsafeOptions);
        }
        if at + 8 > end {
            return Err(Reason::Damaged);
        }
        let following = byte(bytes, at);
        if next == FRAGMENT {
            if outer.has_piece_header {
                return Err(Reason::BadPiece);
            }
            let cut = two(bytes, at + 2);
            outer.has_piece_header = true;
            outer.piece.id = four(bytes, at + 4);
            outer.piece.start = cut & 0xfff8;
            outer.piece.is_last = cut & 1 == 0;
            at += 8;
            outer.at = at;
            outer.end = end;
            check_piece(outer, quoted)?;
            if outer.piece.start > 0 {
                next = following;
                break; // What follows is the middle of something.
            }
        } else {
            let size = (byte(bytes, at + 1) + 1) * 8;
            if at + size > end {
                return Err(Reason::Damaged);
            }
            check_options(bytes, at + 2, at + size)?;
            at += size;
        }
        next = following;
    }
    outer.protocol = next;
    outer.at = at;
    outer.end = end;
    Ok(())
}

/// The options inside an IPv6 header.
fn check_options(bytes: &[u8], mut at: u32, end: u32) -> Result<(), Reason> {
    while at < end {
        let kind = byte(bytes, at);
        if kind == 0 {
            at += 1; // One byte of padding.
            continue;
        }
        if at + 2 > end || at + 2 + byte(bytes, at + 1) > end {
            return Err(Reason::Damaged);
        }
        // Padding and router alert.
        if kind != 1 && kind != 5 {
            return Err(Reason::UnsafeOptions);
        }
        at += 2 + byte(bytes, at + 1);
    }
    Ok(())
}

/// Expects `at` and `end` to be around the contents of this piece.
fn check_piece(outer: &mut Outer, quoted: bool) -> Result<(), Reason> {
    let piece = &mut outer.piece;
    piece.length = outer.end - outer.at;
    // Some senders add the header for pieces to a message that is whole.
    piece.is_cut = piece.start != 0 || !piece.is_last;
    if quoted || !piece.is_cut {
        return Ok(());
    }
    let tiny = !piece.is_last && (piece.length < MIN_PIECE || !piece.length.is_multiple_of(8));
    if tiny || piece.length == 0 || piece.start + piece.length > MAX_MESSAGE {
        return Err(Reason::BadPiece);
    }
    Ok(())
}

/// Reads `packet` out of `bytes` and fills in `facts`. Never fails: a packet that
/// makes no sense gives facts that the firewall blocks.
pub fn read(bytes: &[u8], packet: &Packet, facts: &mut Facts) {
    *facts = Facts::UNREAD;
    let (start, length) = (packet.start as usize, packet.length as usize);
    // Nothing on a network is longer, and this keeps all sums below small.
    let fits = start <= bytes.len() && length <= bytes.len() - start && length <= 1 << 17;
    facts.problem = if !fits {
        Reason::Damaged
    } else {
        match contents(&bytes[start..start + length], facts) {
            Ok(()) => FINE,
            Err(reason) => reason,
        }
    };
}

fn contents(bytes: &[u8], facts: &mut Facts) -> Result<(), Reason> {
    let mut ip = Outer {
        old: false,
        from: Address::NONE,
        to: Address::NONE,
        protocol: 0,
        at: 0,
        end: 0,
        hops: 0,
        has_piece_header: false,
        piece: Facts::UNREAD.piece,
    };
    let found = outer(bytes, 0, false, &mut ip);
    facts.from.address = ip.from;
    facts.to.address = ip.to;
    found?;
    facts.length = ip.end;
    facts.piece = ip.piece;
    if ip.piece.is_cut {
        // Nothing else needs to be sent in pieces. TCP picks a size that fits.
        // Later IPv6 pieces may name any header, and only the first one counts.
        if ip.protocol != UDP && (ip.old || ip.piece.start == 0) {
            return Err(Reason::BadPiece);
        }
        if ip.piece.start > 0 {
            facts.kind = Kind::Piece;
            facts.protocol = Protocol::Udp;
            return Ok(());
        }
    }
    match ip.protocol {
        TCP => tcp(bytes, &ip, facts),
        UDP => udp(bytes, &ip, facts),
        ICMP if ip.old => icmp(bytes, &ip, facts),
        ICMP_V6 if !ip.old => icmp(bytes, &ip, facts),
        _ => Err(Reason::UnknownProtocol),
    }
}

/// The checksum of TCP, UDP and ICMPv6 also covers the addresses.
fn contents_add_up(bytes: &[u8], ip: &Outer) -> bool {
    let addresses = if ip.old { sum(bytes, 12, 20) } else { sum(bytes, 8, 40) };
    adds_up(sum(bytes, ip.at, ip.end) + addresses + ip.protocol + (ip.end - ip.at))
}

fn tcp(bytes: &[u8], ip: &Outer, facts: &mut Facts) -> Result<(), Reason> {
    facts.kind = Kind::Tcp;
    facts.protocol = Protocol::Tcp;
    let at = ip.at;
    if ip.end - at < 20 {
        return Err(Reason::Damaged);
    }
    facts.from.port = two(bytes, at);
    facts.to.port = two(bytes, at + 2);
    let header = (byte(bytes, at + 12) >> 4) * 4;
    if header < 20 || header > ip.end - at || facts.from.port == 0 || facts.to.port == 0 {
        return Err(Reason::Damaged);
    }
    if !contents_add_up(bytes, ip) {
        return Err(Reason::BadChecksum);
    }
    facts.sequence = four(bytes, at + 4);
    facts.acknowledged = four(bytes, at + 8);
    facts.window = two(bytes, at + 14);
    facts.data = ip.end - at - header;
    facts.flags = byte(bytes, at + 13) & (FIN | SYN | RST | ACK);
    // Combinations that only attack tools send.
    match facts.flags {
        SYN | RST | ACK => {}
        flags if flags & ACK != 0 && (flags & (FIN | SYN | RST)).count_ones() <= 1 => {}
        _ => return Err(Reason::Damaged),
    }
    facts.scale = NO_SCALE;
    let (mut option, end) = (at + 20, at + header);
    while option < end {
        match byte(bytes, option) {
            0 => break,
            1 => option += 1,
            kind => {
                let size = if option + 2 <= end { byte(bytes, option + 1) } else { 0 };
                if size < 2 || option + size > end {
                    return Err(Reason::Damaged);
                }
                if kind == 3 && size == 3 && facts.flags & SYN != 0 {
                    let scale = byte(bytes, option + 2);
                    facts.scale = if scale > 14 { 14 } else { scale };
                }
                option += size;
            }
        }
    }
    Ok(())
}

fn udp(bytes: &[u8], ip: &Outer, facts: &mut Facts) -> Result<(), Reason> {
    facts.kind = Kind::Udp;
    facts.protocol = Protocol::Udp;
    let room = ip.end - ip.at;
    if room < 8 {
        return Err(Reason::Damaged);
    }
    facts.from.port = two(bytes, ip.at);
    facts.to.port = two(bytes, ip.at + 2);
    let length = two(bytes, ip.at + 4);
    if facts.from.port == 0 || facts.to.port == 0 || length < 8 {
        return Err(Reason::Damaged);
    }
    let has_checksum = two(bytes, ip.at + 6) != 0;
    if !has_checksum && !ip.old {
        return Err(Reason::BadChecksum);
    }
    if ip.piece.is_cut {
        // The checksum covers pieces that are not here yet.
        facts.piece.total = ip.at - (ip.end - ip.piece.length) + length;
        if facts.piece.total <= ip.piece.length || facts.piece.total > MAX_MESSAGE {
            return Err(Reason::BadPiece);
        }
        return Ok(());
    }
    if length != room {
        return Err(Reason::Damaged);
    }
    if has_checksum && !contents_add_up(bytes, ip) {
        return Err(Reason::BadChecksum);
    }
    Ok(())
}

/// Both versions of ICMP. They do the same jobs with different numbers.
fn icmp(bytes: &[u8], ip: &Outer, facts: &mut Facts) -> Result<(), Reason> {
    facts.protocol = Protocol::Icmp;
    let at = ip.at;
    if ip.end - at < 8 {
        return Err(Reason::Damaged);
    }
    let right = if ip.old { adds_up(sum(bytes, at, ip.end)) } else { contents_add_up(bytes, ip) };
    if !right {
        return Err(Reason::BadChecksum);
    }
    facts.message = byte(bytes, at);
    let code = byte(bytes, at + 1);
    match (ip.old, facts.message) {
        (true, 0 | 8) | (false, 128 | 129) => {
            if code != 0 {
                return Err(Reason::Damaged);
            }
            facts.kind = Kind::Echo;
            let number = two(bytes, at + 4);
            let asks = matches!(facts.message, 8 | 128);
            facts.from.port = if asks { number } else { End::PING };
            facts.to.port = if asks { End::PING } else { number };
            Ok(())
        }
        (true, 3 | 11 | 12) | (false, 1..=4) => {
            facts.kind = Kind::Error;
            // "Send smaller packets". Absurdly small sizes are an attack.
            let too_small = match (ip.old, facts.message, code) {
                (true, 3, 4) => two(bytes, at + 6) < 576,
                (false, 2, _) => four(bytes, at + 4) < 1280,
                _ => false,
            };
            if too_small { Err(Reason::Damaged) } else { about(bytes, ip, facts) }
        }
        (false, 130..=136 | 143) => {
            facts.kind = Kind::Neighbour;
            neighbour(bytes, ip, code, facts)
        }
        // Among others "redirect", which can send our traffic to an attacker.
        _ => Err(Reason::NotNeeded),
    }
}

/// Reads the start of the older packet inside an error message.
fn about(bytes: &[u8], ip: &Outer, facts: &mut Facts) -> Result<(), Reason> {
    let mut old = Outer { piece: Facts::UNREAD.piece, ..*ip };
    old.has_piece_header = false;
    outer(&bytes[..ip.end as usize], ip.at + 8, true, &mut old)?;
    if old.old != ip.old || old.piece.start > 0 || old.end - old.at < 8 {
        return Err(Reason::Damaged);
    }
    let at = old.at;
    facts.about_from = End { address: old.from, port: two(bytes, at) };
    facts.about_to = End { address: old.to, port: two(bytes, at + 2) };
    match (old.old, old.protocol) {
        (_, TCP) => {
            facts.about_protocol = Protocol::Tcp;
            facts.about_sequence = four(bytes, at + 4);
        }
        (_, UDP) => facts.about_protocol = Protocol::Udp,
        (true, ICMP) | (false, ICMP_V6) => {
            // Only about a ping. Errors about errors could go on for ever.
            if byte(bytes, at) != if old.old { 8 } else { 128 } {
                return Err(Reason::NotNeeded);
            }
            facts.about_protocol = Protocol::Icmp;
            facts.about_from.port = two(bytes, at + 4);
            facts.about_to.port = End::PING;
        }
        _ => return Err(Reason::UnknownProtocol),
    }
    Ok(())
}

fn neighbour(bytes: &[u8], ip: &Outer, code: u32, facts: &mut Facts) -> Result<(), Reason> {
    let room = ip.end - ip.at;
    // Where the options start. Messages about multicast groups have none.
    let options = match facts.message {
        130..=132 => 24,
        133 | 143 => 8,
        134 => 16,
        _ => 24,
    };
    if code != 0 || room < options || ip.has_piece_header {
        return Err(Reason::Damaged);
    }
    // These numbers prove that the sender is on this network, because every
    // router on the way would have made them smaller.
    let groups = matches!(facts.message, 130..=132 | 143);
    if ip.hops != if groups { 1 } else { 255 } {
        return Err(Reason::FakeSender);
    }
    if groups {
        return Ok(());
    }
    if facts.message >= 135 {
        facts.target = Address { high: eight(bytes, ip.at + 8), low: eight(bytes, ip.at + 16) };
        if !facts.target.is_one_computer() {
            return Err(Reason::Damaged);
        }
    }
    let mut at = ip.at + options;
    while at < ip.end {
        let size = if at + 2 <= ip.end { byte(bytes, at + 1) * 8 } else { 0 };
        if size == 0 || at + size > ip.end {
            return Err(Reason::Damaged);
        }
        at += size;
    }
    Ok(())
}
