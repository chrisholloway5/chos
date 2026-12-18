//! Repeats on the GPU what two PCs did on the processor, question by question.

use std::error::Error;
use std::time::{Duration, Instant};

use chos_firewall::Firewall;
use chos_net::Network;
use cuda_core::{CudaContext, DeviceBuffer, LaunchConfig};

use crate::kernels::gpu;
use crate::replay::{App, Line, Place};

const ONE: LaunchConfig =
    LaunchConfig { grid_dim: (1, 1, 1), block_dim: (1, 1, 1), shared_mem_bytes: 0 };

/// Turns in one start of the GPU: at first, and at most.
const FEW: u32 = 4;
const MANY: u32 = 64;
/// How long one start should take.
const GOAL: Duration = Duration::from_millis(10);

fn read(folder: &str, name: &str, pc: usize, size: usize) -> Result<Vec<u8>, Box<dyn Error>> {
    let bytes = std::fs::read(format!("{folder}/{name}{pc}"))?;
    if size != 0 && bytes.len() != size {
        return Err(format!("{name}{pc} has {} bytes and not {size}", bytes.len()).into());
    }
    Ok(bytes)
}

pub fn run(folder: &str) -> Result<(), Box<dyn Error>> {
    let context = CudaContext::new(0)?;
    let stream = context.default_stream();
    let module = gpu::load(&context)?;
    for pc in 0..2 {
        let load = |name, size| -> Result<DeviceBuffer<u8>, Box<dyn Error>> {
            Ok(DeviceBuffer::from_host(&stream, &read(folder, name, pc, size)?)?)
        };
        let net = load("net", size_of::<Network>())?;
        let wall = load("wall", size_of::<Firewall>())?;
        let app = load("app", size_of::<App>())?;
        let lines = load("lines", 0)?;
        let count = (lines.len() / size_of::<Line>()) as u64;
        let place = DeviceBuffer::<u64>::zeroed(&stream, size_of::<Place>() / 8)?;
        let (mut polls, mut longest, mut busy) = (FEW, Duration::ZERO, Duration::ZERO);
        let (mut at, mut starts) = (0, 0);
        while at < count {
            let start = Instant::now();
            // SAFETY: one thread, and the files hold exactly these types, written by a
            // program for the same kind of processor. The wait comes before anything is
            // freed.
            unsafe {
                module.repeat(
                    &stream,
                    ONE,
                    net.cu_deviceptr() as *mut Network,
                    wall.cu_deviceptr() as *mut Firewall,
                    app.cu_deviceptr() as *mut App,
                    lines.cu_deviceptr() as *const Line,
                    count,
                    place.cu_deviceptr() as *mut Place,
                    polls,
                )?;
            }
            stream.synchronize()?;
            let took = start.elapsed();
            (longest, busy, starts) = (longest.max(took), busy + took, starts + 1);
            let words = place.to_host_vec(&stream)?;
            if words[1] != 0 {
                let line = words[1] as usize - 1;
                return Err(format!(
                    "PC {pc}: after {} turns, the GPU disagrees at line {line} of {count}",
                    words[2]
                )
                .into());
            }
            if words[0] == at {
                return Err("the GPU got no further".into());
            }
            at = words[0];
            if took * 2 < GOAL && polls < MANY {
                polls *= 2;
            } else if took > GOAL && polls > 1 {
                polls /= 2;
            }
        }
        if app.to_host_vec(&stream)? != read(folder, "end", pc, size_of::<App>())? {
            return Err(format!("PC {pc}: the program on the GPU ended differently").into());
        }
        let turns = place.to_host_vec(&stream)?[2];
        println!(
            "PC {pc}: {turns} turns with {count} questions to the card, all as on the processor. \
             {starts} starts, the longest {:.1} ms, {:.0} us for a turn",
            longest.as_secs_f64() * 1e3,
            busy.as_secs_f64() * 1e6 / turns as f64
        );
    }
    Ok(())
}
