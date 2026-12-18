//! Makes the first packet of a connection, so that the firewall can be asked about it. No
//! network ever sees these.

use chos_firewall::{Address, Protocol};

use crate::guard::Attempt;

/// The most bytes such a packet has: the longer kind of address, and TCP.
pub const MOST: usize = 60;

const TCP: u8 = 6;
const UDP: u8 = 17;

/// This PC has no address without a network card. These two are set aside for examples by the
/// people who give out addresses, so nobody can have them.
pub const EXAMPLE_V4: Address = Address::v4(0xc000_020a); // 192.0.2.10
pub const EXAMPLE_V6: Address = Address { high: 0x2001_0db8_0000_0001, low: 0x10 };

/// How many bits of the two are the same for the whole network around this PC.
pub const BITS_V4: u32 = 24;
pub const BITS_V6: u32 = 64;

/// A packet that is being written.
struct Writer<'a> {
    bytes: &'a mut [u8; MOST],
    len: usize,
}

impl Writer<'_> {
    /// Adds the last `count` bytes of a number, with the largest first.
    fn put(&mut self, value: u64, count: u32) {
        let mut left = count;
        while left > 0 {
            left -= 1;
            self.bytes[self.len] = (value >> (8 * left)) as u8;
            self.len += 1;
        }
    }

    fn address(&mut self, address: Address) {
        if address.is_v4() {
            self.put(address.low, 4);
        } else {
            self.put(address.high, 8);
            self.put(address.low, 8);
        }
    }

    /// Writes a checksum over everything after `from` at the place `at`. `more` is what else
    /// it covers.
    fn seal(&mut self, from: usize, at: usize, more: u32) {
        let (mut sum, mut i) = (more, from);
        while i < self.len {
            let shift = if (i - from).is_multiple_of(2) { 8 } else { 0 };
            sum += (self.bytes[i] as u32) << shift;
            i += 1;
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        let sum = !sum as u16;
        // Zero means "no checksum" in UDP, and the other way to write it means the same.
        let sum = if sum == 0 { 0xffff } else { sum };
        self.bytes[at] = (sum >> 8) as u8;
        self.bytes[at + 1] = sum as u8;
    }
}

/// Writes the packet and returns how long it is. `port` is the one on the side that asks,
/// which is different for each connection.
pub fn write(attempt: &Attempt, port: u32, bytes: &mut [u8; MOST]) -> usize {
    let other = attempt.address();
    let v4 = other.is_v4();
    let own = if v4 { EXAMPLE_V4 } else { EXAMPLE_V6 };
    let (from, to) = if attempt.out != 0 { (own, other) } else { (other, own) };
    let (number, length) = match attempt.protocol() {
        Protocol::Tcp => (TCP, 20),
        Protocol::Udp => (UDP, 8),
        _ => (if v4 { 1 } else { 58 }, 8),
    };
    let mut w = Writer { bytes, len: 0 };
    if v4 {
        w.put(0x4500, 2);
        w.put(20 + length, 2);
        // "Do not cut this up", and at most 64 stations on the way.
        w.put(0x0000_4000, 4);
        w.put(64, 1);
        w.put(number as u64, 1);
        w.put(0, 2);
    } else {
        w.put(0x6000_0000, 4);
        w.put(length, 2);
        w.put(number as u64, 1);
        w.put(64, 1);
    }
    let addresses = w.len;
    w.address(from);
    w.address(to);
    if v4 {
        w.seal(0, 10, 0);
    }
    let start = w.len;
    let (ports, also) = ((port as u64) << 16 | attempt.port as u64, number as u32 + length as u32);
    match number {
        TCP => {
            w.put(ports, 4);
            w.put(1 << 32, 8); // It counts its bytes from 1, and has seen none of ours.
            // "May I connect?", with room for 60,000 bytes.
            w.put(0x5002, 2);
            w.put(60_000, 2);
            w.put(0, 4);
            w.seal(addresses, start + 16, also);
        }
        UDP => {
            w.put(ports, 4);
            w.put(length, 2);
            w.put(0, 2);
            w.seal(addresses, start + 6, also);
        }
        _ => {
            w.put(if v4 { 8 } else { 128 }, 1);
            w.put(0, 3);
            w.put((port as u64) << 16 | 1, 4);
            // IPv4 leaves the addresses out here.
            let (from, more) = if v4 { (start, 0) } else { (addresses, also) };
            w.seal(from, start + 2, more);
        }
    }
    w.len
}
