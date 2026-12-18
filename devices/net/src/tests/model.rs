//! Our TCP/IP against smoltcp, which somebody else wrote. The two share no code, so
//! they cannot share a mistake.

use std::collections::VecDeque;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::Instant;
use smoltcp::wire::{EthernetAddress, IpCidr, Ipv4Address, Ipv6Address};

use super::pretend::{Kind, Random};
use super::router;
use super::whole::{OPEN, Pc, SECOND, TESTER, firewall};
use crate::network::IpAddress;

const CARD: [u8; 6] = [2, 0, 0, 0, 0, 0x50];
const LENGTH: usize = 300_000;

#[derive(Default)]
struct Wire {
    inbox: VecDeque<Vec<u8>>,
    sent: Vec<Vec<u8>>,
}

struct Arrived(Vec<u8>);
struct Leaving<'a>(&'a mut Vec<Vec<u8>>);

impl RxToken for Arrived {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, read: F) -> R {
        read(&self.0)
    }
}

impl TxToken for Leaving<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, write: F) -> R {
        let mut frame = vec![0; length];
        let result = write(&mut frame);
        self.0.push(frame);
        result
    }
}

impl Device for Wire {
    type RxToken<'a> = Arrived;
    type TxToken<'a> = Leaving<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Arrived, Leaving<'_>)> {
        Some((Arrived(self.inbox.pop_front()?), Leaving(&mut self.sent)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Leaving<'_>> {
        Some(Leaving(&mut self.sent))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut can = DeviceCapabilities::default();
        can.medium = Medium::Ethernet;
        can.max_transmission_unit = 1514;
        can
    }
}

fn room<T: Default>(length: usize) -> &'static mut [T] {
    Vec::leak((0..length).map(|_| T::default()).collect())
}

/// A computer that runs smoltcp.
struct Model {
    wire: Wire,
    interface: Interface,
    sockets: SocketSet<'static>,
    tcp: SocketHandle,
}

impl Model {
    fn new(now: u64) -> Model {
        let mut wire = Wire::default();
        let mut config = Config::new(EthernetAddress(CARD).into());
        config.random_seed = 5;
        let mut interface = Interface::new(config, &mut wire, Instant::from_micros(now as i64));
        interface.update_ip_addrs(|list| {
            list.push(IpCidr::new(Ipv4Address::new(10, 77, 0, 50).into(), 24)).unwrap();
            let long = Ipv6Address::new(0xfd77, 0, 0, 0, 0, 0, 0, 0x50);
            list.push(IpCidr::new(long.into(), 64)).unwrap();
        });
        let mut sockets = SocketSet::new(room(1));
        let buffer = || tcp::SocketBuffer::new(room(128 * 1024));
        let mut socket = tcp::Socket::new(buffer(), buffer());
        socket.set_congestion_control(tcp::CongestionControl::Reno);
        let tcp = sockets.add(socket);
        Model { wire, interface, sockets, tcp }
    }

    fn socket(&mut self) -> &mut tcp::Socket<'static> {
        self.sockets.get_mut(self.tcp)
    }

    fn step(&mut self, now: u64) -> Vec<Vec<u8>> {
        let now = Instant::from_micros(now as i64);
        self.interface.poll(now, &mut self.wire, &mut self.sockets);
        std::mem::take(&mut self.wire.sent)
    }
}

/// Of 1000 frames, so many are lost, repeated, late and damaged.
#[derive(Clone, Copy)]
struct Cable {
    lost: u64,
    repeated: u64,
    late: u64,
    damaged: u64,
}

/// A frame on its way: when it arrives, whether it is for our PC, and its bytes.
type OnTheWay = (u64, bool, Vec<u8>);

struct World {
    pc: Pc,
    model: Model,
    cable: Cable,
    random: Random,
    way: Vec<OnTheWay>,
    /// One way, in microseconds.
    delay: u64,
}

impl World {
    fn new(kind: Kind, cable: Cable, seed: u64) -> World {
        let mut pc = Pc::new(kind, 0x0a, firewall());
        pc.join();
        let model = Model::new(pc.bus.now);
        World { pc, model, cable, random: Random(seed), way: Vec::new(), delay: 2000 }
    }

    fn carry(&mut self, to_us: bool, mut frame: Vec<u8>) {
        let mut happens = |share| self.random.below(1000) < share;
        if happens(self.cable.lost) {
            return;
        }
        let copies = 1 + happens(self.cable.repeated) as u32;
        let late = happens(self.cable.late);
        if happens(self.cable.damaged) {
            let at = self.random.below(frame.len() as u64) as usize;
            frame[at] ^= 1 << self.random.below(8);
        }
        let when = self.pc.bus.now + self.delay * if late { 3 } else { 1 };
        for _ in 0..copies {
            self.way.push((when, to_us, frame.clone()));
        }
    }

    fn step(&mut self) {
        for frame in self.pc.step(100) {
            for answer in router::answer(&frame) {
                self.pc.bus.inbox.push_back(answer);
            }
            self.carry(false, frame);
        }
        for frame in self.model.step(self.pc.bus.now) {
            self.carry(true, frame);
        }
        let now = self.pc.bus.now;
        for (_, to_us, frame) in self.way.extract_if(.., |(when, ..)| *when <= now) {
            if to_us {
                self.pc.bus.inbox.push_back(frame);
            } else {
                self.model.wire.inbox.push_back(frame);
            }
        }
    }

    /// Both send and both check. Returns when each had everything, in milliseconds.
    fn transfer(&mut self, we_call: bool, v6: bool, lengths: [usize; 2]) -> [u64; 2] {
        let mut random = Random(77);
        let data = lengths.map(|length| (0..length).map(|_| random.next() as u8).collect());
        let [ours, theirs]: [Vec<u8>; 2] = data;
        let net = &mut self.pc.net;
        let handle = if we_call {
            self.model.socket().listen(OPEN).unwrap();
            let long = IpAddress::v6(0xfd77, 0, 0, 0, 0, 0, 0, 0x50);
            let to = if v6 { long } else { IpAddress::v4(10, 77, 0, 50) };
            net.connect(TESTER, to, OPEN).unwrap()
        } else {
            let own = net
                .addresses()
                .iter()
                .find(|own| own.address.is_v4() != v6 && !own.address.wall().is_link_local());
            let to: core::net::IpAddr = own.unwrap().address.to_string().parse().unwrap();
            let handle = net.listen(TESTER, OPEN).unwrap();
            let model = &mut self.model;
            let socket = model.sockets.get_mut::<tcp::Socket>(model.tcp);
            socket.connect(model.interface.context(), (to, OPEN), 49_999).unwrap();
            handle
        };
        let start = self.pc.bus.now;
        let (mut we_sent, mut they_sent) = (0, 0);
        let (mut we_got, mut they_got) = (Vec::<u8>::new(), Vec::<u8>::new());
        let mut times = [0; 2];
        while times.contains(&0) {
            self.step();
            let now = self.pc.bus.now - start;
            assert!(now < 300 * SECOND, "{} and {} arrived", we_got.len(), they_got.len());
            let net = &mut self.pc.net;
            we_sent += net.send(TESTER, handle, &ours[we_sent..]).unwrap();
            let mut bytes = [0; 4096];
            let count = net.receive(TESTER, handle, &mut bytes).unwrap();
            we_got.extend(&bytes[..count]);
            let socket = self.model.socket();
            if socket.can_send() {
                they_sent += socket.send_slice(&theirs[they_sent..]).unwrap();
            }
            while socket.can_recv() {
                let count = socket.recv_slice(&mut bytes).unwrap();
                they_got.extend(&bytes[..count]);
            }
            for (time, done) in
                times.iter_mut().zip([they_got.len() == ours.len(), we_got.len() == theirs.len()])
            {
                if done && *time == 0 {
                    *time = (now / 1000).max(1);
                }
            }
        }
        assert!(they_got == ours && we_got == theirs, "something else arrived");
        // Both say goodbye, and everything is free again.
        self.pc.net.forget(TESTER, handle).unwrap();
        self.model.socket().close();
        let over = self.pc.bus.now + 70 * SECOND;
        while self.pc.net.connection(0).is_some() || self.model.socket().is_open() {
            self.step();
            assert!(self.pc.bus.now < over, "the goodbye never ended");
        }
        times
    }
}

const GOOD: Cable = Cable { lost: 0, repeated: 0, late: 0, damaged: 0 };
const BAD: Cable = Cable { lost: 20, repeated: 20, late: 50, damaged: 10 };

#[test]
fn we_understand_smoltcp_and_it_understands_us() {
    for (kind, cable, seed) in [(Kind::Virtio, GOOD, 1), (Kind::I82574, BAD, 2)] {
        for (we_call, v6) in [(true, false), (false, false), (true, true), (false, true)] {
            let mut world = World::new(kind, cable, seed);
            let times = world.transfer(we_call, v6, [LENGTH; 2]);
            println!("we call: {we_call}, IPv6: {v6}: {times:?} ms");
            world.transfer(we_call, v6, [1, 1]);
        }
    }
}

/// On the same bad cable, whoever sends has to repair what is lost.
#[test]
fn we_repair_losses_faster_than_smoltcp() {
    let mut sums = [0; 2];
    for seed in 0..8 {
        let cable = Cable { lost: 20, ..GOOD };
        sums[0] += World::new(Kind::Virtio, cable, seed).transfer(true, false, [LENGTH, 0])[0];
        sums[1] += World::new(Kind::Virtio, cable, seed).transfer(false, false, [0, LENGTH])[1];
    }
    let [ours, smoltcp] = sums.map(|sum| sum / 8);
    println!("300 KB with 2% lost: ours {ours} ms, smoltcp {smoltcp} ms");
    assert!(ours * 2 < smoltcp);
}
