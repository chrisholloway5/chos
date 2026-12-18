//! Our TCP/IP against the one in Linux, on a pretend cable.
//!
//! The far end is a TAP device: a network card that Linux sees and that is really this
//! test. It must only ever exist in a network namespace of its own, where nothing else
//! is, so `tools/check-net.sh` starts this with `unshare -n`. Without that, it is not
//! run.

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::process::Command;
use std::time::{Duration, Instant};

use super::pretend::{Kind, Random};
use super::router;
use super::whole::{OPEN, Pc, TESTER, firewall};
use crate::network::{Error, IpAddress};

const LENGTH: usize = 2_000_000;

unsafe extern "C" {
    fn ioctl(file: i32, request: u64, ...) -> i32;
    fn fcntl(file: i32, command: i32, ...) -> i32;
}

/// Makes the card `chos0` in this namespace. It is gone when the file is closed.
fn tap() -> File {
    let file = File::options().read(true).write(true).open("/dev/net/tun").unwrap();
    let mut request = [0u8; 40];
    request[..5].copy_from_slice(b"chos0");
    // IFF_TAP and IFF_NO_PI: whole frames, and nothing in front of them.
    request[16..18].copy_from_slice(&0x1002u16.to_ne_bytes());
    // SAFETY: TUNSETIFF reads and writes the 40 bytes of `request`.
    let made = unsafe { ioctl(file.as_raw_fd(), 0x4004_54ca, request.as_mut_ptr()) };
    assert_eq!(made, 0, "no TAP device: {}", std::io::Error::last_os_error());
    // SAFETY: F_SETFL with O_NONBLOCK only changes how this file is read.
    assert_eq!(unsafe { fcntl(file.as_raw_fd(), 4, 0o4000) }, 0);
    file
}

fn ip(arguments: &str) {
    let done = Command::new("ip").args(arguments.split(' ')).status().unwrap();
    assert!(done.success(), "ip {arguments}");
}

fn noise(seed: u64) -> Vec<u8> {
    let mut random = Random(seed);
    (0..LENGTH).map(|_| random.next() as u8).collect()
}

/// What Linux does with a connection: sends all, reads all, and hangs up.
fn linux_side(stream: TcpStream) {
    let mut writer = stream.try_clone().unwrap();
    let sender = std::thread::spawn(move || {
        writer.write_all(&noise(2)).unwrap();
        writer.shutdown(Shutdown::Write).unwrap();
    });
    let mut got = Vec::new();
    (&stream).read_to_end(&mut got).unwrap();
    sender.join().unwrap();
    assert!(got == noise(1), "Linux got {} bytes, and not the right ones", got.len());
}

struct Cable {
    pc: Pc,
    tap: File,
    began: Instant,
    random: Random,
    /// Of 1000 frames, so many are lost. Others are repeated or late.
    bad: u64,
    late: Vec<(bool, Vec<u8>)>,
}

impl Cable {
    fn carry(&mut self, to_us: bool, frame: Vec<u8>) {
        let what = self.random.below(1000);
        let mut now = Vec::new();
        if what < self.bad {
            return;
        } else if what < self.bad * 2 {
            now.push((to_us, frame.clone()));
        } else if what < self.bad * 4 {
            self.late.push((to_us, frame));
            return;
        }
        now.push((to_us, frame));
        // Whatever was late comes after this one.
        now.append(&mut self.late);
        for (to_us, frame) in now {
            if to_us {
                self.pc.bus.inbox.push_back(frame);
            } else if let Err(error) = self.tap.write_all(&frame) {
                // Linux sends back pressure that way, and then a frame is lost.
                assert_eq!(error.kind(), ErrorKind::WouldBlock);
            }
        }
    }

    fn step(&mut self) {
        let now = self.began.elapsed().as_micros() as u64;
        let passed = now.saturating_sub(self.pc.bus.now);
        for frame in self.pc.step(passed) {
            let answers = router::answer(&frame);
            let is_for_router = !answers.is_empty();
            self.pc.bus.inbox.extend(answers);
            if !is_for_router {
                self.carry(false, frame);
            }
        }
        for _ in 0..64 {
            let mut frame = [0; 2048];
            match self.tap.read(&mut frame) {
                Ok(length) => self.carry(true, frame[..length].to_vec()),
                Err(_) => break,
            }
        }
        if self.pc.bus.inbox.is_empty() {
            std::thread::sleep(Duration::from_micros(50));
        }
    }

    fn transfer(&mut self, we_call: bool, v6: bool) {
        let (there, net) = (if v6 { "[fd77::50]" } else { "10.77.0.50" }, &mut self.pc.net);
        let began = Instant::now();
        let (handle, linux) = if we_call {
            let listener = TcpListener::bind(format!("{there}:{OPEN}")).unwrap();
            let linux = std::thread::spawn(move || linux_side(listener.accept().unwrap().0));
            let long = IpAddress::v6(0xfd77, 0, 0, 0, 0, 0, 0, 0x50);
            let to = if v6 { long } else { IpAddress::v4(10, 77, 0, 50) };
            (net.connect(TESTER, to, OPEN).unwrap(), linux)
        } else {
            let own = net
                .addresses()
                .iter()
                .find(|own| own.address.is_v4() != v6 && !own.address.wall().is_link_local());
            let to: core::net::IpAddr = own.unwrap().address.to_string().parse().unwrap();
            let handle = net.listen(TESTER, OPEN).unwrap();
            let to = SocketAddr::new(to, OPEN);
            (handle, std::thread::spawn(move || linux_side(TcpStream::connect(to).unwrap())))
        };
        let data = noise(1);
        let (mut sent, mut got) = (0, Vec::<u8>::new());
        let mut is_over = false;
        while !is_over {
            self.step();
            assert!(began.elapsed() < Duration::from_secs(40), "{sent} sent, {} got", got.len());
            let net = &mut self.pc.net;
            if sent < data.len() {
                sent += net.send(TESTER, handle, &data[sent..]).unwrap();
                if sent == data.len() {
                    net.close(TESTER, handle).unwrap();
                }
            }
            let mut room = [0; 16384];
            match net.receive(TESTER, handle, &mut room) {
                Ok(count) => got.extend(&room[..count]),
                // Linux has sent everything and said goodbye.
                Err(error) => is_over = error == Error::Closed && sent == data.len(),
            }
        }
        assert!(got == noise(2), "we got {} bytes, and not the right ones", got.len());
        while !linux.is_finished() {
            self.step();
            assert!(began.elapsed() < Duration::from_secs(40), "Linux never had everything");
        }
        linux.join().expect("Linux had something else");
        let _ = self.pc.net.forget(TESTER, handle);
        println!(
            "we call: {we_call}, IPv6: {v6}, lost: {} in 1000: 2 MB each way in {:?}",
            self.bad,
            began.elapsed()
        );
    }
}

#[test]
fn we_understand_linux_and_it_understands_us() {
    if std::env::var_os("CHOS_NET_LINUX").is_none() {
        println!("not run: it needs a network namespace of its own");
        return;
    }
    // Other cards mean that this is the real network. Then nothing may be touched.
    let cards = std::fs::read_to_string("/proc/net/dev").unwrap();
    let cards: Vec<_> = cards.lines().skip(2).map(|line| line.trim().split(':').next()).collect();
    assert_eq!(cards, [Some("lo")], "this is not an empty network namespace");
    let tap = tap();
    ip("addr add 10.77.0.50/24 dev chos0");
    ip("addr add fd77::50/64 dev chos0 nodad");
    ip("link set chos0 up");
    for bad in [0, 10] {
        let mut pc = Pc::new(Kind::I82576, 0x0a, firewall());
        pc.join();
        let began = Instant::now() - Duration::from_micros(pc.bus.now);
        let tap = tap.try_clone().unwrap();
        let mut cable = Cable { pc, tap, began, random: Random(3), bad, late: Vec::new() };
        for (we_call, v6) in [(true, false), (false, false), (true, true), (false, true)] {
            cable.transfer(we_call, v6);
        }
    }
}
