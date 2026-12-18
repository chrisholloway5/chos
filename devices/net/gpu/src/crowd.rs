//! How many visitors can a server on the GPU take at once?
//!
//! The visitors are made up here, from their own small piece of TCP that shares nothing
//! with ours. The processor serves them first, and that gives the right answers. Then the
//! GPU gets exactly the same frames, and every frame it sends is compared.

use std::error::Error;
use std::rc::Rc;
use std::time::{Duration, Instant};

use chos_abi::capability::{Capability, Handle as Key, Issuer, Rights};
use chos_firewall::{Access, Action, Direction, Firewall, Program, Protocol, Rule};
use chos_net::Secrets;
use chos_net::lanes::{Common, FRAMES, Frame, Lane, Marks};
use chos_net::network::{Cidr, IpAddress};
use cuda_core::{CudaContext, DeviceBuffer, LaunchConfig};

use crate::kernels::gpu;
use crate::server::{OUTPUT, PORT, Plan, SERVER, Server, place, reply_byte, work};

const CARD: [u8; 6] = [2, 0, 0, 0, 0, 1];
const US: [u8; 4] = [10, 77, 0, 10];
/// Visitors come from this many computers.
const COMPUTERS: u32 = 16;
/// On average. A lane has room for 16 at once, and the hash does not share out evenly.
const VISITORS_PER_LANE: usize = 8;
const MOST_DATA: usize = 1460;

fn firewall() -> Box<Firewall> {
    // SAFETY: the firewall's own description says that all zero is a valid one.
    let mut wall: Box<Firewall> = unsafe { Box::new_zeroed().assume_init() };
    let issuer = Issuer { machine: 0, boot: 1 };
    let rights = Rights::READ.or(Rights::WRITE);
    let capability = Capability { issuer, object: 1, start: 0, length: 1, generation: 1, rights };
    let handle = Key { index: 1, generation: 1 };
    let access = Access { caller: Program(9), handle, capability: &capability };
    wall.start(issuer, 1, Program(9), [3, 4]);
    let rule = Rule {
        program: SERVER,
        protocol: Protocol::Tcp,
        first_port: PORT,
        last_port: PORT,
        ..Rule::new(Action::Allow, Direction::Incoming)
    };
    wall.add_rule(0, &access, &rule, 0).expect("a rule");
    wall.add_address(IpAddress::from_v4(US).wall(), 24).expect("an address");
    wall
}

fn sum(parts: &[&[u8]]) -> u16 {
    let pairs = parts.iter().flat_map(|part| part.chunks(2));
    let mut sum: u32 = pairs.map(|p| (p[0] as u32) << 8 | *p.get(1).unwrap_or(&0) as u32).sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !sum as u16
}

/// Somebody who connects, sends a request, reads the reply, and leaves.
struct Visitor {
    computer: u8,
    port: u16,
    next: u32,
    expects: u32,
    sent: usize,
    got: usize,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Knocks,
    Talks,
    Leaves,
    Gone,
}

impl Visitor {
    fn frame(&self, flags: u8, data: &[u8]) -> Frame {
        let greets = flags & 2 != 0;
        let options: &[u8] = if greets { &[2, 4, 5, 0xb4] } else { &[] };
        let length = 20 + options.len() + data.len();
        let from = [10, 77, 0, 100 + self.computer];
        let mut tcp = Vec::with_capacity(length);
        tcp.extend(self.port.to_be_bytes());
        tcp.extend(PORT.to_be_bytes());
        tcp.extend(self.next.to_be_bytes());
        tcp.extend(self.expects.to_be_bytes());
        tcp.extend([(5 + options.len() as u8 / 4) << 4, flags, 0xff, 0xff, 0, 0, 0, 0]);
        tcp.extend(options);
        tcp.extend(data);
        let check = sum(&[&from, &US, &[0, 6], &(length as u16).to_be_bytes(), &tcp]);
        tcp[16..18].copy_from_slice(&check.to_be_bytes());
        let mut ip = vec![0x45, 0];
        ip.extend((20 + length as u16).to_be_bytes());
        ip.extend([0, 0, 0x40, 0, 64, 6, 0, 0]);
        ip.extend(from);
        ip.extend(US);
        let check = sum(&[&ip]);
        ip[10..12].copy_from_slice(&check.to_be_bytes());
        let whole =
            [&CARD[..], &[2, 0, 0, 0, 1, self.computer], &[8, 0], &ip[..], &tcp[..]].concat();
        let mut frame = Frame { length: whole.len() as u32, bytes: [0; 1514] };
        frame.bytes[..whole.len()].copy_from_slice(&whole);
        frame
    }

    /// Sends the next part of the request, as much as the other side has room for.
    fn talk(&mut self, request: usize, room: usize, out: &mut Vec<Frame>) {
        let mut room = room;
        while self.sent < request && room > 0 {
            let count = (request - self.sent).min(MOST_DATA).min(room);
            let data: Vec<u8> = (self.sent..self.sent + count).map(|at| at as u8).collect();
            out.push(self.frame(0x18, &data));
            self.next = self.next.wrapping_add(count as u32);
            (self.sent, room) = (self.sent + count, room - count);
        }
    }

    /// Takes one frame from the server, checks it, and answers.
    fn hear(&mut self, plan: &Plan, frame: &[u8], out: &mut Vec<Frame>) -> Result<(), String> {
        let (ip, tcp) = (&frame[14..34], &frame[34..]);
        let four = |at: usize| u32::from_be_bytes(tcp[at..at + 4].try_into().expect("4 bytes"));
        let length = (tcp.len() as u16).to_be_bytes();
        if sum(&[ip]) != 0 || sum(&[&ip[12..20], &[0, 6], &length, tcp]) != 0 {
            return Err("a wrong checksum".into());
        }
        let flags = tcp[13];
        let data = &tcp[(tcp[12] >> 4) as usize * 4..];
        if flags & 4 != 0 {
            // Refused.
            self.stage = Stage::Gone;
            return Ok(());
        }
        let room = u16::from_be_bytes([tcp[14], tcp[15]]) as usize;
        if self.stage == Stage::Knocks {
            if flags & 0x12 != 0x12 || four(8) != self.next {
                return Err(format!("not an answer to a knock: flags {flags:x}"));
            }
            self.expects = four(4).wrapping_add(1);
            self.stage = Stage::Talks;
            self.talk(plan.request as usize, room, out);
            return Ok(());
        }
        if four(4) != self.expects {
            return Err(format!("number {} instead of {}", four(4), self.expects));
        }
        for byte in data {
            if *byte != reply_byte(self.got as u32) {
                return Err("wrong data".into());
            }
            self.got += 1;
        }
        self.expects = self.expects.wrapping_add(data.len() as u32);
        if flags & 1 != 0 {
            self.expects = self.expects.wrapping_add(1);
            out.push(self.frame(0x11, &[]));
            self.next = self.next.wrapping_add(1);
            self.stage = Stage::Leaves;
        } else if self.stage == Stage::Leaves {
            if four(8) == self.next {
                self.stage = Stage::Gone;
            }
        } else if four(8) == self.next {
            self.talk(plan.request as usize, room, out);
        }
        Ok(())
    }
}

/// Not random at all, so that every run is the same.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % n
    }
}

/// What a hostile network makes of some frames: some are gone, and before or after others
/// comes a changed copy. Most of those have right checksums, so the firewall reads them.
fn spoil(dice: &mut Dice, frames: &[Frame]) -> Vec<Frame> {
    let mut all = Vec::new();
    for frame in frames {
        let mut copy = *frame;
        for _ in 0..1 + dice.below(3) {
            // The headers, and above all the numbers, flags and options of TCP.
            let from = [12, 34, 46][dice.below(3) as usize];
            let at = from + dice.below(22) as usize;
            copy.bytes[at] = match dice.below(3) {
                0 => copy.bytes[at] ^ 1 << dice.below(8),
                1 => copy.bytes[at].wrapping_add(1),
                _ => dice.below(256) as u8,
            };
        }
        if dice.below(10) == 0 {
            copy.length = dice.below(copy.length as u64 + 1) as u32;
        }
        if dice.below(10) > 0 {
            repair(&mut copy);
        }
        let place = dice.below(4);
        if place == 0 {
            all.push(copy);
        }
        if dice.below(30) > 0 {
            all.push(*frame);
        }
        if place == 1 {
            all.push(copy);
        }
    }
    all.truncate(FRAMES);
    all
}

/// Makes the checksums of an IPv4 frame with TCP right again.
fn repair(frame: &mut Frame) {
    let length = (frame.length as usize).min(frame.bytes.len());
    let bytes = &mut frame.bytes[..length];
    if length < 54 || bytes[14] != 0x45 {
        return;
    }
    let end = 14 + u16::from_be_bytes([bytes[16], bytes[17]]) as usize;
    if end < 54 || end > length {
        return;
    }
    bytes[24..26].fill(0);
    let check = sum(&[&bytes[14..34]]);
    bytes[24..26].copy_from_slice(&check.to_be_bytes());
    bytes[50..52].fill(0);
    let size = (end as u16 - 34).to_be_bytes();
    let check = sum(&[&bytes[26..34], &[0, 6], &size, &bytes[34..end]]);
    bytes[50..52].copy_from_slice(&check.to_be_bytes());
}

/// One half: all lanes with what belongs to them.
struct Half {
    lanes: Vec<Lane>,
    walls: Vec<Firewall>,
    servers: Vec<Server>,
    marks: Vec<Marks>,
}

/// SAFETY: only for types that are valid when they are all zero.
unsafe fn zeros<T>(count: usize) -> Vec<T> {
    let mut list = Vec::with_capacity(count);
    // SAFETY: the caller promises it, and there is room.
    unsafe {
        std::ptr::write_bytes::<T>(list.as_mut_ptr(), 0, count);
        list.set_len(count);
    }
    list
}

fn bytes_of<T>(list: &[T]) -> &[u8] {
    // SAFETY: only copied to the GPU, which uses it as the same type.
    unsafe { std::slice::from_raw_parts(list.as_ptr().cast(), size_of_val(list)) }
}

/// One round: the frames for the GPU, when it is, and the right answers of each lane.
struct Round {
    plan: Plan,
    frames: Rc<Vec<Frame>>,
    /// False if a lane had so many frames that this only goes on with the same ones.
    is_new: bool,
    answers: Vec<Vec<Frame>>,
}

/// Plays it through on the processor. If `hostile`, the network changes what it carries.
fn rehearse(
    common: &Common,
    half: &mut Half,
    plans: &[Plan],
    hostile: bool,
) -> Result<(Vec<Round>, u64, Duration), Box<dyn Error>> {
    let lanes = half.lanes.len();
    let mut rounds = Vec::new();
    let (mut served, mut busy) = (0, Duration::ZERO);
    let mut now = 1_000_000;
    let mut dice = Dice(1);
    for (cycle, plan) in plans.iter().enumerate() {
        // The first cycle finds no server that listens yet, so this round is empty.
        let mut visitors: Vec<Visitor> = (0..(lanes * VISITORS_PER_LANE) as u32)
            .map(|i| Visitor {
                computer: (i % COMPUTERS) as u8,
                port: 1024 + (i / COMPUTERS) as u16 + cycle as u16 * 4096,
                next: i.wrapping_mul(0x9e37_79b1),
                expects: 0,
                sent: 0,
                got: 0,
                stage: Stage::Knocks,
            })
            .collect();
        let mut frames = Vec::new();
        for step in 0..100 {
            if step == 1 {
                for visitor in &mut visitors {
                    frames.push(visitor.frame(2, &[]));
                    visitor.next = visitor.next.wrapping_add(1);
                }
            }
            if step > 1 && frames.is_empty() {
                break;
            }
            if hostile {
                frames = spoil(&mut dice, &frames);
            }
            if frames.len() > FRAMES {
                return Err(format!("{} frames are too many", frames.len()).into());
            }
            now += 1000;
            let plan = Plan { now, ..*plan };
            let batch = Rc::new(std::mem::take(&mut frames));
            let start = Instant::now();
            for index in 0..batch.len() {
                place(common, &batch, index, &half.marks);
            }
            busy += start.elapsed();
            let mut is_new = true;
            while is_new || half.servers.iter().any(|server| server.unfinished != 0) {
                let mut answers = vec![Vec::<Frame>::new(); lanes];
                let start = Instant::now();
                let mut output = [Frame { length: 0, bytes: [0; 1514] }; OUTPUT];
                for (lane, answers) in answers.iter_mut().enumerate() {
                    let sent = work(
                        common,
                        &plan,
                        &mut half.lanes[lane],
                        &mut half.walls[lane],
                        &mut half.servers[lane],
                        &batch,
                        &mut half.marks[lane],
                        &mut output,
                    );
                    answers.extend(&output[..sent]);
                }
                busy += start.elapsed();
                for frame in answers.iter().flatten() {
                    let bytes = &frame.bytes[..frame.length as usize];
                    let (computer, port) =
                        (bytes[33] - 100, u16::from_be_bytes([bytes[36], bytes[37]]));
                    let i = port.wrapping_sub(1024) as u32 % 4096 * COMPUTERS + computer as u32;
                    // Not for those of the cycle before, who are gone, or for nobody.
                    let Some(visitor) = visitors.get_mut(i as usize) else { continue };
                    if visitor.port != port || visitor.stage == Stage::Gone {
                        continue;
                    }
                    let result = visitor.hear(&plan, bytes, &mut frames);
                    if result.is_err() && hostile {
                        // This visitor is too simple for a network that loses frames.
                        visitor.stage = Stage::Gone;
                    } else {
                        result?;
                    }
                }
                rounds.push(Round { plan, frames: batch.clone(), is_new, answers });
                is_new = false;
            }
        }
        served += visitors
            .iter()
            .filter(|v| v.stage == Stage::Gone && v.got == plan.reply as usize)
            .count() as u64;
        // Until then, the places of the visitors who left are not free again.
        now += 15_000_000;
    }
    Ok((rounds, served, busy))
}

pub fn run(lanes: usize) -> Result<(), Box<dyn Error>> {
    if !(1..=2048).contains(&lanes) {
        return Err("1 to 2048 lanes, or the uploads do not fit into one batch".into());
    }
    let cidr = Cidr { address: IpAddress::from_v4(US), bits: 24, retiring: false };
    let neighbours: Vec<_> = (0..COMPUTERS as u8)
        .map(|i| (IpAddress::v4(10, 77, 0, 100 + i), [2, 0, 0, 0, 1, i]))
        .collect();
    let common = Common::fixed(CARD, cidr, Secrets([1, 2, 3, 4]), &neighbours);
    println!(
        "{lanes} lanes: {} KB of video memory each, {} KB of that for the firewall",
        (size_of::<Lane>() + size_of::<Firewall>() + size_of::<Marks>()) / 1024,
        size_of::<Firewall>() / 1024
    );
    let wall = firewall();
    for (name, request, reply, cycles, hostile) in [
        ("short visits", 200, 1000, 6, false),
        ("large uploads", 60_000, 100, 2, false),
        ("over a hostile network", 5000, 1000, 8, true),
    ] {
        // SAFETY: each of these says about itself that all zero is valid.
        let mut half = unsafe {
            Half {
                lanes: zeros(lanes),
                walls: zeros(lanes),
                servers: zeros(lanes),
                marks: zeros(lanes),
            }
        };
        for copy in &mut half.walls {
            // SAFETY: the firewall is plain numbers, and both are whole.
            unsafe { std::ptr::copy_nonoverlapping(&*wall, copy, 1) };
        }
        let context = CudaContext::new(0)?;
        let stream = context.default_stream();
        let module = gpu::load(&context)?;
        let walls = DeviceBuffer::from_host(&stream, bytes_of(&half.walls))?;
        let gpu_lanes = DeviceBuffer::<u8>::zeroed(&stream, lanes * size_of::<Lane>())?;
        let servers = DeviceBuffer::<u8>::zeroed(&stream, lanes * size_of::<Server>())?;
        let marks = DeviceBuffer::<u8>::zeroed(&stream, lanes * size_of::<Marks>())?;
        let output = DeviceBuffer::<u8>::zeroed(&stream, lanes * OUTPUT * size_of::<Frame>())?;
        let sent = DeviceBuffer::<u32>::zeroed(&stream, lanes)?;
        let shared = DeviceBuffer::from_host(&stream, bytes_of(std::slice::from_ref(&common)))?;

        let plans = vec![Plan { request, reply, now: 0 }; cycles];
        let (rounds, served, on_processor) = rehearse(&common, &mut half, &plans, hostile)?;

        let (mut busy, mut longest) = (Duration::ZERO, Duration::ZERO);
        let (mut heard, mut answered, mut bytes, mut starts) = (0, 0, 0, 0);
        for (number, round) in rounds.iter().enumerate() {
            // An empty batch still needs one frame's worth of memory.
            let none = [Frame { length: 0, bytes: [0; 1514] }];
            let frames = if round.frames.is_empty() { &none[..] } else { &round.frames[..] };
            let count = round.frames.len() as u32;
            let input = DeviceBuffer::from_host(&stream, bytes_of(frames))?;
            let plan =
                DeviceBuffer::from_host(&stream, bytes_of(std::slice::from_ref(&round.plan)))?;
            let (shared, input) = (shared.cu_deviceptr(), input.cu_deviceptr());
            let marks = marks.cu_deviceptr() as *mut Marks;
            let blocks = |threads: u32, block: u32| LaunchConfig {
                grid_dim: (threads.div_ceil(block), 1, 1),
                block_dim: (block, 1, 1),
                shared_mem_bytes: 0,
            };
            stream.synchronize()?;
            let start = Instant::now();
            if round.is_new {
                // SAFETY: there is room for every thread, and the waits come before
                // anything is freed.
                unsafe {
                    module.sort(
                        &stream,
                        blocks(count.max(1), 256),
                        shared as *const Common,
                        input as *const Frame,
                        count,
                        marks,
                        lanes as u32,
                    )?;
                }
                heard += round.frames.len();
                bytes += round.frames.iter().map(|frame| frame.length as u64).sum::<u64>();
                starts += 1;
            }
            stream.synchronize()?;
            let sorted = start.elapsed();
            // SAFETY: as above.
            unsafe {
                module.run(
                    &stream,
                    blocks(lanes as u32, 1),
                    shared as *const Common,
                    plan.cu_deviceptr() as *const Plan,
                    gpu_lanes.cu_deviceptr() as *mut Lane,
                    walls.cu_deviceptr() as *mut Firewall,
                    servers.cu_deviceptr() as *mut Server,
                    input as *const Frame,
                    count,
                    marks,
                    output.cu_deviceptr() as *mut Frame,
                    sent.cu_deviceptr() as *mut u32,
                )?;
            }
            stream.synchronize()?;
            let took = start.elapsed();
            (busy, longest) = (busy + took, longest.max(sorted).max(took - sorted));
            let (counts, output) = (sent.to_host_vec(&stream)?, output.to_host_vec(&stream)?);
            for (lane, right) in round.answers.iter().enumerate() {
                if counts[lane] as usize != right.len() {
                    return Err(format!(
                        "round {number}, lane {lane}: the GPU sent {} frames and not {}",
                        counts[lane],
                        right.len()
                    )
                    .into());
                }
                for (i, right) in right.iter().enumerate() {
                    let at = (lane * OUTPUT + i) * size_of::<Frame>();
                    let length = right.length as usize;
                    if output[at..at + 4 + length]
                        != bytes_of(std::slice::from_ref(right))[..4 + length]
                    {
                        return Err(
                            format!("round {number}, lane {lane}: frame {i} differs").into()
                        );
                    }
                }
                answered += right.len();
            }
            starts += 1;
        }
        let end = servers.to_host_vec(&stream)?;
        if end != bytes_of(&half.servers) {
            return Err("the servers on the GPU read something else".into());
        }
        let visitors = lanes * VISITORS_PER_LANE * cycles;
        let (gpu, cpu) = (busy.as_secs_f64(), on_processor.as_secs_f64());
        let frames = (heard + answered) as f64;
        println!("{name}: {served} of {visitors} visitors served, all {answered} answers right");
        println!(
            "    GPU: {:.2} million frames and {:.0} visits a second, {:.1} Gbit/s in. Longest \
             start {:.1} ms, {} starts",
            frames / gpu / 1e6,
            served as f64 / gpu,
            bytes as f64 * 8.0 / gpu / 1e9,
            longest.as_secs_f64() * 1e3,
            starts
        );
        println!(
            "    one processor core: {:.2} million frames and {:.0} visits a second",
            frames / cpu / 1e6,
            served as f64 / cpu
        );
    }
    Ok(())
}
