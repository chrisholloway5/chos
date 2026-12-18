//! What the virtual PC does. `opt/chos/role` says which part it plays:
//!
//! - `solo`: alone on QEMU's own little network. Checks the card and TCP against a
//!   program outside, through QEMU's TCP, which shares no code with ours.
//! - `asks` and `serves`: two virtual PCs on the cable that `hub.rs` pretends to be.

use chos_abi::capability::{Capability, Handle as Key, Issuer, Rights};
use chos_bus::Bus;
use chos_firewall::{
    Access, Action, Direction, Firewall, Outgoing, Program, Protocol, Reason, Rule,
};
use chos_net::network::{ANSWERS, IpAddress, Names, Ping};
use chos_net::{Card, Error, MEMORY, Network, Secrets, State, text};
use uefi::boot::{self, AllocateType, MemoryType};
use uefi::prelude::*;

use crate::pc::{self, CardBus, Settings, say};
use crate::transfer::{Client, Server};

const EXIT_OK: u8 = 0x10;
const EXIT_PANIC: u8 = 0x11;
const EXIT_FAILED: u8 = 0x12;

const MANAGER: Program = Program(9);
const TESTER: Program = Program(20);
/// Has a rule against it.
const NAUGHTY: Program = Program(21);

/// The port with a rule that lets visitors in, and one without.
const OPEN: u16 = 7000;
const SHUT: u16 = 7001;

const SECOND: u64 = 1_000_000;

#[entry]
fn main() -> Status {
    if !pc::is_qemu() {
        // Nothing has been touched. The firmware shows this and goes on.
        return Status::UNSUPPORTED;
    }
    let before = pc::ticks();
    boot::stall(core::time::Duration::from_millis(20));
    let ticks_per_us = ((pc::ticks() - before) / 20_000).max(1);

    let memory = pages(MEMORY as usize);
    let wall = pages(size_of::<Firewall>()).cast::<Firewall>();
    let net = pages(size_of::<Network>()).cast::<Network>();
    // From here on, none of the firmware's drivers run, so the card is ours alone.
    // SAFETY: nothing below uses the firmware.
    let _ = unsafe { boot::exit_boot_services(None) };

    let Some(settings) = Settings::find() else { fail("there is no network card") };
    let Some(card) = Card::recognise(&settings.words) else { fail("there is no driver for it") };
    say!("found: {}", card.name());
    // SAFETY: the pages are ours, and the firmware has let go of the card.
    let mut bus = unsafe { CardBus::new(&settings, memory, MEMORY, ticks_per_us) };
    // SAFETY: the pages are ours and all zero, which is a valid firewall and a valid
    // network.
    let (wall, net) = unsafe { (&mut *wall, &mut *net) };
    // Good enough for a test, where nobody tries to guess them.
    let seed = pc::ticks();
    let secrets = [1, 3, 5, 7].map(|i| seed.wrapping_mul(0x9e37_79b9_7f4a_7c15 * i + i));
    start_firewall(wall, seed);
    net.start(card, Secrets(secrets));
    let mut pc = Pc { net, bus: &mut bus, wall };

    let mut role = [0; 16];
    let length = pc::read_given("opt/chos/role", &mut role);
    match &role[..length] {
        b"solo" => pc.solo(),
        b"asks" => pc.asks(),
        b"serves" => pc.serves(),
        _ => fail("it was not given a role"),
    }
    pc.show_counts();
    if pc.net.card.restarts() > 0 {
        fail("a card that works was restarted");
    }
    say!("all good");
    pc::stop(EXIT_OK)
}

fn fail(what: &str) -> ! {
    say!("FAILED: {what}");
    pc::stop(EXIT_FAILED)
}

/// Zeroed memory, aligned to 4096 bytes, that is never given back.
fn pages(length: usize) -> *mut u8 {
    let count = length.div_ceil(boot::PAGE_SIZE);
    match boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, count) {
        Ok(start) => {
            // SAFETY: the firmware just gave us these pages.
            unsafe { start.write_bytes(0, count * boot::PAGE_SIZE) };
            start.as_ptr()
        }
        Err(_) => fail("there is not enough memory"),
    }
}

fn start_firewall(wall: &mut Firewall, seed: u64) {
    const ISSUER: Issuer = Issuer { machine: 0, boot: 1 };
    const KEY: Key = Key { index: 1, generation: 1 };
    let capability = Capability {
        issuer: ISSUER,
        object: 1,
        start: 0,
        length: 1,
        generation: 1,
        rights: Rights::READ.or(Rights::WRITE),
    };
    let access = Access { caller: MANAGER, handle: KEY, capability: &capability };
    wall.start(ISSUER, 1, MANAGER, [seed, !seed]);
    let visitors = |protocol| Rule {
        program: TESTER,
        protocol,
        first_port: OPEN,
        last_port: OPEN,
        ..Rule::new(Action::Allow, Direction::Incoming)
    };
    let pings = Rule { protocol: Protocol::Icmp, ..Rule::new(Action::Allow, Direction::Incoming) };
    let naughty = Rule { program: NAUGHTY, ..Rule::new(Action::Block, Direction::Outgoing) };
    for rule in [visitors(Protocol::Tcp), visitors(Protocol::Udp), pings, naughty] {
        if wall.add_rule(0, &access, &rule, 0).is_err() {
            fail("the firewall did not accept a rule");
        }
    }
    if wall.set_outgoing(&access, Outgoing::Allow).is_err() {
        fail("the firewall did not accept a setting");
    }
}

struct Pc<'a> {
    net: &'a mut Network,
    bus: &'a mut CardBus,
    wall: &'a mut Firewall,
}

impl Pc<'_> {
    fn poll(&mut self) {
        if let State::Failed(fault) = self.net.poll(self.bus, self.wall) {
            fail(fault.words());
        }
    }

    /// Keeps the network going until `done` gives something.
    fn wait<T>(
        &mut self,
        what: &str,
        limit: u64,
        mut done: impl FnMut(&mut Network) -> Option<T>,
    ) -> T {
        let start = self.bus.now_us();
        loop {
            self.poll();
            if let Some(result) = done(self.net) {
                return result;
            }
            if self.bus.now_us() - start > limit {
                self.show_counts();
                say!("too slow: {what}");
                fail("time is up");
            }
        }
    }

    fn show(&self, write: impl FnOnce(&mut text::Page)) {
        let mut bytes = [0; 2000];
        let mut page = text::Page::new(&mut bytes);
        write(&mut page);
        pc::write_text(page.bytes());
    }

    fn get_addresses(&mut self) {
        self.wait("an IPv4 address and two IPv6 addresses", 20 * SECOND, |net| {
            (net.lease().is_some() && net.addresses().len() >= 3).then_some(())
        });
        self.show(|page| text::addresses(self.net, page));
    }

    fn ping(&mut self, to: IpAddress) {
        // One may get lost on the way.
        for _ in 0..5 {
            if self.net.ping(TESTER, to).is_err() {
                fail("a ping could not be sent");
            }
            let result = self.wait("a ping", 5 * SECOND, |net| match net.ping_result(TESTER) {
                Ok(Ping::Waiting) => None,
                Ok(result) => Some(result),
                Err(_) => Some(Ping::NoAnswer),
            });
            self.show(|page| text::ping(to, result, page));
            if let Ping::Answer(_) = result {
                return;
            }
        }
        fail("nobody answered a ping");
    }

    fn look_up(&mut self, name: &str, v6: bool) -> Option<IpAddress> {
        let Ok(handle) = self.net.look_up(TESTER, name.as_bytes(), v6) else {
            fail("a name could not be looked up");
        };
        let mut found = [IpAddress::v4(0, 0, 0, 0); ANSWERS];
        let result =
            self.wait("a name", 12 * SECOND, |net| match net.names(TESTER, handle, &mut found) {
                Ok(Names::Waiting) => None,
                Ok(result) => Some(result),
                Err(_) => Some(Names::NotFound),
            });
        self.show(|page| text::names(name.as_bytes(), result, &found, page));
        if let Names::Found(1..) = result { Some(found[0]) } else { None }
    }

    /// Sends this many bytes there and back, and compares the hashes.
    fn transfer(&mut self, to: IpAddress, length: u64, limit: u64) {
        let mut client = match Client::new(self.net, TESTER, to, OPEN, length) {
            Ok(client) => client,
            Err(error) => fail(error.words()),
        };
        let start = self.bus.now_us();
        let mut shown = false;
        let right = self.wait("a transfer", limit, |net| {
            if !shown && net.connection(0).is_some_and(|c| c.other.is_some()) {
                shown = true;
                let mut bytes = [0; 2000];
                let mut page = text::Page::new(&mut bytes);
                text::connections(net, &mut page);
                pc::write_text(page.bytes());
            }
            match client.run(net) {
                Ok(result) => result,
                Err(error) => fail(error.words()),
            }
        });
        if !right {
            fail("the hashes differ");
        }
        let ms = (self.bus.now_us() - start) / 1000;
        say!("{length} bytes each way, both hashes correct, {ms} ms");
    }

    fn expect_blocked(&mut self, to: IpAddress) {
        let Ok(handle) = self.net.connect(NAUGHTY, to, OPEN) else {
            fail("a connection could not be tried");
        };
        let error = self.wait("the firewall's no", 4 * SECOND, |net| {
            net.receive(NAUGHTY, handle, &mut [0; 8]).err()
        });
        if error != Error::Blocked {
            fail("the firewall did not stop a blocked program");
        }
        let _ = self.net.forget(NAUGHTY, handle);
        say!("the firewall stopped a program that has a rule against it");
    }

    fn length(&self) -> u64 {
        let mut text = [0; 16];
        let length = pc::read_given("opt/chos/bytes", &mut text);
        let text = core::str::from_utf8(&text[..length]).unwrap_or("");
        match text.parse() {
            Ok(length) => length,
            Err(_) => fail("it was not told how much to send"),
        }
    }

    fn solo(&mut self) {
        self.get_addresses();
        self.ping(IpAddress::v4(10, 0, 2, 2));
        self.ping(IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 2));
        let outside = IpAddress::v4(10, 0, 2, 100);
        self.expect_blocked(outside);
        let length = self.length();
        self.transfer(outside, length, 60 * SECOND);
    }

    fn asks(&mut self) {
        self.get_addresses();
        self.ping(IpAddress::v4(10, 77, 0, 1));
        self.ping(IpAddress::v6(0xfd77, 0, 0, 0, 0, 0, 0, 1));
        let Some(old) = self.look_up("server.chos.test", false) else {
            fail("the server's IPv4 address was not found");
        };
        // The other PC may need a moment before it has its address.
        let mut new = None;
        for _ in 0..40 {
            new = self.look_up("server.chos.test", true);
            if new.is_some() {
                break;
            }
            let start = self.bus.now_us();
            while self.bus.now_us() - start < SECOND / 4 {
                self.poll();
            }
        }
        let Some(new) = new else { fail("the server's IPv6 address was not found") };
        if self.look_up("nobody.chos.test", false).is_some() {
            fail("a name that does not exist was found");
        }

        if self.net.ask_time(IpAddress::v4(10, 77, 0, 1)).is_err() {
            fail("the time could not be asked");
        }
        self.wait("the time", 7 * SECOND, |net| (!net.is_asking_time()).then_some(()));
        let now = self.bus.now_us();
        // The pretend time server always says this.
        match self.net.time(now) {
            Some(time) if time.abs_diff(2_000_000_000 * SECOND) < SECOND => {}
            _ => fail("the time is wrong"),
        }
        say!("the time is right");

        // Only once the other PC really listens.
        self.ping(old);
        self.ping(new);
        self.expect_blocked(old);
        let length = self.length();
        self.transfer(old, length, 120 * SECOND);
        self.transfer(new, length / 10, 60 * SECOND);
        self.knock_on_shut_port(old);
        self.say_goodbye(old);
    }

    /// The other PC has a program on this port, but no rule that lets us in.
    fn knock_on_shut_port(&mut self, to: IpAddress) {
        let Ok(handle) = self.net.connect(TESTER, to, SHUT) else {
            fail("a connection could not be tried");
        };
        let start = self.bus.now_us();
        while self.bus.now_us() - start < SECOND * 3 / 2 {
            self.poll();
            if !matches!(self.net.send(TESTER, handle, b"hello"), Ok(0)) {
                fail("the other PC's firewall let us in");
            }
        }
        let _ = self.net.forget(TESTER, handle);
        say!("the other PC's firewall kept us out of a port without a rule");
    }

    /// Over UDP, which may get lost, so ask again until there is an answer.
    fn say_goodbye(&mut self, to: IpAddress) {
        let Ok(port) = self.net.open_port(TESTER, 0) else { fail("no UDP port") };
        for _ in 0..20 {
            let _ = self.net.send_to(TESTER, port, to, OPEN, b"goodbye");
            let start = self.bus.now_us();
            while self.bus.now_us() - start < SECOND / 5 {
                self.poll();
                let mut bytes = [0; 16];
                let answer = self.net.receive_from(TESTER, port, &mut bytes);
                if matches!(answer, Ok(Some((7, _)))) && bytes[..7] == *b"goodbye" {
                    say!("a UDP message came back");
                    return;
                }
            }
        }
        fail("no UDP message came back");
    }

    fn serves(&mut self) {
        self.get_addresses();
        let first = Server::new(self.net, TESTER, OPEN);
        let shut = self.net.listen(TESTER, SHUT);
        let port = self.net.open_port(TESTER, OPEN);
        let (Ok(mut server), Ok(_), Ok(port)) = (first, shut, port) else {
            fail("it could not listen");
        };
        let mut visitors = 0;
        let mut goodbye = None;
        self.wait("the other PC", 200 * SECOND, |net| {
            match server.run(net) {
                Ok(true) => visitors += 1,
                Ok(false) => {}
                Err(error) => fail(error.words()),
            }
            let mut bytes = [0; 16];
            if let Ok(Some((length, from))) = net.receive_from(TESTER, port, &mut bytes) {
                let _ = net.send_to(TESTER, port, from.addr, from.port, &bytes[..length]);
                goodbye = Some(());
            }
            goodbye
        });
        // The answer may get lost, so wait for more questions.
        let start = self.bus.now_us();
        while self.bus.now_us() - start < SECOND {
            self.poll();
            let mut bytes = [0; 16];
            if let Ok(Some((length, from))) = self.net.receive_from(TESTER, port, &mut bytes) {
                let _ = self.net.send_to(TESTER, port, from.addr, from.port, &bytes[..length]);
            }
        }
        if visitors != 2 {
            fail("it did not serve two visitors");
        }
        if self.wall.count(Direction::Incoming, Reason::NotRequested) == 0 {
            fail("the firewall never kept anybody out");
        }
    }

    fn show_counts(&self) {
        for (name, direction) in [("in", Direction::Incoming), ("out", Direction::Outgoing)] {
            let (passed, dropped) = self.net.gate.counts(direction);
            say!("frames {name}: {passed} passed, {dropped} dropped");
            for reason in Reason::ALL {
                let count = self.wall.count(direction, *reason);
                if count > 0 {
                    say!("  {count} {reason:?}");
                }
            }
        }
        let restarts = self.net.card.restarts();
        if restarts > 0 {
            say!("the card was restarted {restarts} times: {:?}", self.net.card.last_fault());
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    say!("stopped by a bug: {info}");
    pc::stop(EXIT_PANIC)
}
