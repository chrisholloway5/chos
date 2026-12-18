//! Internet addresses, old (IPv4) and new (IPv6), in one form.

/// An IPv6 address, or an IPv4 address written as `::ffff:a.b.c.d`. Packets that
/// carry that form themselves are refused, so the two can never be confused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Address {
    pub high: u64,
    pub low: u64,
}

const V4: u64 = 0xffff_0000_0000;

impl Address {
    /// `::`, which means "no address".
    pub const NONE: Address = Address { high: 0, low: 0 };
    /// `0.0.0.0`, used by a computer that has no address yet.
    pub const NONE_V4: Address = Address::v4(0);
    /// `255.255.255.255`, everyone on the local network.
    pub const EVERYONE_V4: Address = Address::v4(u32::MAX);

    pub const fn v4(number: u32) -> Address {
        Address { high: 0, low: V4 | number as u64 }
    }

    pub const fn is_v4(self) -> bool {
        self.high == 0 && self.low >> 32 == 0xffff
    }

    /// Compares them as numbers.
    pub const fn up_to(self, last: Address) -> bool {
        self.high < last.high || (self.high == last.high && self.low <= last.low)
    }

    /// The four bytes of an IPv4 address.
    const fn old(self) -> u32 {
        self.low as u32
    }

    pub const fn is_loopback(self) -> bool {
        if self.is_v4() { self.old() >> 24 == 127 } else { self.high == 0 && self.low == 1 }
    }

    pub const fn is_multicast(self) -> bool {
        if self.is_v4() { self.old() >> 28 == 14 } else { self.high >> 56 == 0xff }
    }

    /// Only valid on one cable or one Wi-Fi network.
    pub const fn is_link_local(self) -> bool {
        if self.is_v4() { self.old() >> 16 == 0xa9fe } else { self.high >> 54 == 0xfe80 >> 6 }
    }

    /// True if this can be the address of one other computer.
    pub const fn is_one_computer(self) -> bool {
        if self.is_v4() {
            let first = self.old() >> 24;
            first != 0 && first != 127 && first < 224
        } else {
            // `high == 0` covers "none", loopback and old forms of IPv4.
            self.high != 0 && !self.is_multicast()
        }
    }

    /// True if the first `bits` bits are equal and both are the same kind.
    /// `bits` counts from the start of the IPv4 or IPv6 address.
    pub const fn shares(self, other: Address, bits: u32) -> bool {
        if self.is_v4() != other.is_v4() {
            return false;
        }
        let bits = if self.is_v4() { bits + 96 } else { bits };
        let high = self.high ^ other.high;
        let low = self.low ^ other.low;
        if bits == 0 {
            true
        } else if bits <= 64 {
            high >> (64 - bits) == 0
        } else if bits < 128 {
            high == 0 && low >> (128 - bits) == 0
        } else {
            high == 0 && low == 0
        }
    }

    /// The first and last address that share `bits` bits with this one.
    pub const fn network(self, bits: u32) -> [Address; 2] {
        let bits = if self.is_v4() { bits + 96 } else { bits };
        let high = if bits >= 64 { 0 } else { u64::MAX >> bits };
        let low = if bits >= 128 {
            0
        } else if bits <= 64 {
            u64::MAX
        } else {
            u64::MAX >> (bits - 64)
        };
        [
            Address { high: self.high & !high, low: self.low & !low },
            Address { high: self.high | high, low: self.low | low },
        ]
    }

    /// The most bits [`Address::shares`] and [`Address::network`] can take.
    pub const fn size(self) -> u32 {
        if self.is_v4() { 32 } else { 128 }
    }
}

/// One end of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct End {
    pub address: Address,
    /// 0 to 65535. For a ping, its number on the asking end and [`End::PING`] on
    /// the answering end.
    pub port: u32,
}

impl End {
    /// Not a real port, so a ping we sent never looks like one we received.
    pub const PING: u32 = 1 << 16;
    pub const NONE: End = End { address: Address::NONE, port: 0 };
}

/// One of this computer's own addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Own {
    pub address: Address,
    /// How many of its first bits name the local network.
    pub bits: u32,
}

impl Own {
    /// The address that reaches everyone on this network. Only IPv4 has one.
    pub const fn everyone(&self) -> Address {
        if self.address.is_v4() && self.bits < 31 {
            self.address.network(self.bits)[1]
        } else {
            Address::EVERYONE_V4
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    fn v6(text: &str) -> Address {
        let n = u128::from(text.parse::<Ipv6Addr>().unwrap());
        Address { high: (n >> 64) as u64, low: n as u64 }
    }

    #[test]
    fn networks_match_a_plain_128_bit_calculation() {
        let number = |a: Address| (a.high as u128) << 64 | a.low as u128;
        for a in [v6("2001:db8:1234:5678:9abc:def0:1122:3344"), Address::v4(0xc0a8_0117)] {
            for bits in 0..=a.size() {
                let used = 128 - a.size() + bits;
                let rest = if used == 128 { 0 } else { u128::MAX >> used };
                let [first, last] = a.network(bits);
                assert_eq!(number(first), number(a) & !rest, "{bits}");
                assert_eq!(number(last), number(a) | rest, "{bits}");
                assert!(a.shares(first, bits) && a.shares(last, bits), "{bits}");
                assert!(first.up_to(a) && a.up_to(last));
                if bits > 0 {
                    // Change the last bit that counts.
                    let n = number(a) ^ (1 << (128 - used));
                    let other = Address { high: (n >> 64) as u64, low: n as u64 };
                    assert!(!a.shares(other, bits), "{bits}");
                }
            }
        }
        assert!(!v6("::").shares(Address::v4(0), 0));
    }

    #[test]
    fn special_addresses_are_recognised() {
        for text in ["::", "::1", "::1.2.3.4", "ff02::1"] {
            assert!(!v6(text).is_one_computer(), "{text}");
        }
        for text in ["fe80::1", "2001:db8::1", "64:ff9b::1.2.3.4", "fd00::1"] {
            assert!(v6(text).is_one_computer(), "{text}");
        }
        assert!(v6("febf::1").is_link_local() && !v6("fec0::1").is_link_local());
        for n in [0, 0x0001_0203, 0x7f00_0001, 0xe000_0001, 0xf000_0000, u32::MAX] {
            assert!(!Address::v4(n).is_one_computer(), "{n:x}");
        }
        assert!(Address::v4(0x7fff_ffff).is_loopback() && v6("::1").is_loopback());
        assert!(Address::v4(0xc0a8_0101).is_one_computer());
        let own = Own { address: Address::v4(0xc0a8_0105), bits: 24 };
        assert_eq!(own.everyone(), Address::v4(0xc0a8_01ff));
    }
}
