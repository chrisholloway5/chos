//! The chos firewall: decides which network packets may pass.
//!
//! It takes whole IP packets that the kernel has already copied to memory no
//! program can change, and says for each one: block, allow or ask. It does not
//! send, change or keep packets.
//!
//! The order of decisions never changes:
//!
//! 1. Damaged, fake or unknown packets are blocked. No rule can allow them.
//! 2. The few messages a network cannot work without are allowed.
//! 3. Packets of a connection that was allowed before are allowed. If any rule
//!    or setting has changed since, the connection is judged again first.
//! 4. A rule that blocks beats a rule that allows.
//! 5. With no rule, incoming is blocked, and outgoing is allowed or asked about.
//!
//! All state is one [`Firewall`] of fixed size. All zero bytes is a valid one
//! that blocks everything, so forgetting to start it is safe.
#![cfg_attr(not(test), no_std)]

mod address;
mod connection;
mod firewall;
mod hash;
mod log;
mod packet;
mod piece;
mod question;
mod rule;
mod tcp;

pub use address::{Address, End};
pub use connection::{CONNECTIONS, WAYS};
pub use firewall::{Access, Firewall, OWN, Outgoing, RULES, RULES_FOR_BLOCKING};
pub use log::{Answer, LOG, Line, Reason, Verdict};
pub use packet::{Facts, Packet, read};
pub use piece::DATAGRAMS;
pub use question::{ASK_MS, QUESTIONS, QUIET_MS, Question};
pub use rule::{Action, Direction, Network, Place, Program, Protocol, Remote, Rule};
