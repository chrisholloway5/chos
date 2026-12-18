//! Internet addresses, and which of them this computer has.

use core::fmt;

use chos_firewall::Address;

/// An IPv4 or IPv6 address. Inside, it is the firewall's own form, so the two never
/// disagree about which computer is meant.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct IpAddress(Address);

impl IpAddress {
    /// `::`, which stands for "no address".
    pub const NONE: IpAddress = IpAddress(Address::NONE);

    pub const fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddress {
        IpAddress::from_v4([a, b, c, d])
    }

    #[allow(clippy::too_many_arguments)]
    pub const fn v6(a: u16, b: u16, c: u16, d: u16, e: u16, f: u16, g: u16, h: u16) -> IpAddress {
        IpAddress(Address { high: join(a, b, c, d), low: join(e, f, g, h) })
    }

    pub const fn from_v4(bytes: [u8; 4]) -> IpAddress {
        IpAddress(Address::v4(u32::from_be_bytes(bytes)))
    }

    /// Reads 16 bytes from `at`. The caller checks the length.
    pub fn read_v6(bytes: &[u8], at: usize) -> IpAddress {
        IpAddress(Address { high: eight(bytes, at), low: eight(bytes, at + 8) })
    }

    /// Reads 4 bytes from `at`. The caller checks the length.
    pub fn read_v4(bytes: &[u8], at: usize) -> IpAddress {
        IpAddress::from_v4([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    /// The address in the firewall's form.
    pub const fn wall(self) -> Address {
        self.0
    }

    pub const fn is_v4(self) -> bool {
        self.0.is_v4()
    }

    /// The four bytes of an IPv4 address.
    pub const fn v4_bytes(self) -> [u8; 4] {
        (self.0.low as u32).to_be_bytes()
    }

    /// The sixteen bytes of an IPv6 address.
    pub const fn v6_bytes(self) -> [u8; 16] {
        ((self.0.high as u128) << 64 | self.0.low as u128).to_be_bytes()
    }

    /// Two numbers that differ for every two addresses.
    pub const fn words(self) -> [u64; 2] {
        [self.0.high, self.0.low]
    }

    /// True for `::` and `0.0.0.0`.
    pub fn is_none(self) -> bool {
        self.0 == Address::NONE || self.0 == Address::NONE_V4
    }
}

const fn join(a: u16, b: u16, c: u16, d: u16) -> u64 {
    (a as u64) << 48 | (b as u64) << 32 | (c as u64) << 16 | d as u64
}

pub(crate) fn eight(bytes: &[u8], at: usize) -> u64 {
    let mut value = 0;
    let mut i = 0;
    while i < 8 {
        value = value << 8 | bytes[at + i] as u64;
        i += 1;
    }
    value
}

impl fmt::Display for IpAddress {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.is_v4() {
            core::net::Ipv4Addr::from(self.v4_bytes()).fmt(f)
        } else {
            core::net::Ipv6Addr::from(self.v6_bytes()).fmt(f)
        }
    }
}

impl fmt::Debug for IpAddress {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// One end of a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Endpoint {
    pub addr: IpAddress,
    pub port: u16,
}

/// An address of this computer. Its first `bits` bits name the network it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Cidr {
    pub address: IpAddress,
    pub bits: u32,
    /// Its router wants it used only for conversations that have already begun.
    pub retiring: bool,
}

/// Addresses that TCP/IP can use at the same time.
pub(crate) const OWN: usize = 4;

const NO_CIDR: Cidr = Cidr { address: IpAddress::NONE, bits: 0, retiring: false };

/// This computer's place in the network: its addresses, and who passes packets on.
/// All zero is a computer without any.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Own {
    pub(crate) card: [u8; 6],
    count: u32,
    list: [Cidr; OWN],
    /// [`IpAddress::NONE`] if there is none.
    pub(crate) routers: [IpAddress; 2],
}

impl Own {
    pub(crate) const fn new(card: [u8; 6]) -> Own {
        Own { card, count: 0, list: [NO_CIDR; OWN], routers: [IpAddress::NONE; 2] }
    }

    pub(crate) fn add(&mut self, cidr: Cidr) {
        if (self.count as usize) < OWN {
            self.list[self.count as usize] = cidr;
            self.count += 1;
        }
    }

    pub(crate) fn list(&self) -> &[Cidr] {
        &self.list[..self.count as usize]
    }

    pub(crate) fn has(&self, address: IpAddress) -> bool {
        for own in self.list() {
            if own.address == address {
                return true;
            }
        }
        false
    }

    /// Which of our addresses to use towards `to`, or `NONE` if none can reach it.
    ///
    /// The rules of RFC 6724 that matter here: an address that only works on this cable
    /// goes with another of that kind, then one that is not retiring, then one on the
    /// same network.
    pub(crate) fn source(&self, to: IpAddress) -> IpAddress {
        let (mut found, mut best) = (IpAddress::NONE, 0);
        for own in self.list() {
            if own.address.is_v4() != to.is_v4() {
                continue;
            }
            let local = own.address.wall().is_link_local() == to.wall().is_link_local();
            // Any IPv4 address can talk to any other, but IPv6 keeps the two apart.
            if !local && !to.is_v4() {
                continue;
            }
            let near = own.address.wall().shares(to.wall(), own.bits);
            let points = 1 + near as u32 + 2 * !own.retiring as u32;
            if points > best {
                (found, best) = (own.address, points);
            }
        }
        found
    }

    /// Who to hand a packet for `to`: that computer itself if it is on this cable, or
    /// the router. `NONE` if there is no way.
    pub(crate) fn next_hop(&self, to: IpAddress) -> IpAddress {
        if !to.is_v4() && to.wall().is_link_local() {
            return to;
        }
        for own in self.list() {
            if own.address.wall().shares(to.wall(), own.bits) {
                return to;
            }
        }
        self.routers[!to.is_v4() as usize]
    }
}
