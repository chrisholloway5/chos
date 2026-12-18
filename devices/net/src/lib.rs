//! The wired network: drivers for network cards, and everything up to TCP. It compiles
//! for the GPU and for the processor, and does the same on both.
//!
//! From the cable upwards:
//!
//! - `virtio.rs` and `intel.rs` drive one kind of card each.
//! - [`card`] restarts a card that misbehaves, and gives up after a few tries.
//! - [`gate`] is the one place where the firewall judges every frame, both ways.
//! - `link.rs` joins the two to TCP/IP. No other code can reach the card.
//! - `packet.rs` reads and writes headers, and `hosts.rs` finds cards by their address.
//! - `setup.rs` gets IPv6 addresses, and `dhcp.rs` an IPv4 address.
//! - `tcp.rs` is one TCP connection. `visitors.rs` keeps those who only knocked away from
//!   the places in `connections.rs`.
//! - `datagrams.rs`, `dns.rs`, `clock.rs` and `echo.rs` do UDP, names, the time and pings.
//! - [`network`] is what the kernel uses on behalf of programs.
//! - [`lanes`] serves many TCP connections with many threads at once.
//! - [`text`] is what Terminal shows.
//!
//! Nothing here waits, allocates memory, keeps pointers or uses `unsafe`.
#![cfg_attr(not(test), no_std)]
// The tests need it once, to make a firewall that is all zero.
#![cfg_attr(not(test), forbid(unsafe_code))]

mod address;
mod bytes;
pub mod card;
mod clock;
mod connections;
mod datagrams;
mod dhcp;
mod dns;
mod echo;
pub mod gate;
mod handle;
mod hosts;
mod intel;
pub mod lanes;
mod link;
pub mod network;
mod packet;
mod random;
mod ranges;
mod setup;
mod tcp;
pub mod text;
mod virtio;
mod visitors;

// `gpu/src/replay.rs` is compiled into the tests too, and calls this crate by its name.
#[cfg(test)]
extern crate self as chos_net;
#[cfg(test)]
mod tests;

pub use card::{Card, Fault, MEMORY, State};
pub use network::{Error, Handle, Network, Secrets};
pub use virtio::{ONE_BYTE, TWO_BYTES};
