//! Can cuda-oxide prove our queue and handle code safe while it builds?
//!
//! `#[verify]` asks Lean for a proof that no index is out of range and no two threads
//! race. Without a proof, the build fails. Each feature in Cargo.toml is one question;
//! `tools/check-kernel.sh proofs` asks them all. Only building matters: this program
//! never runs anything.

/// The queue exactly as the kernel uses it.
#[cfg(feature = "real_queue")]
#[cuda_device::cuda_module]
mod real_queue {
    use chos_abi::ring::Ring;
    use chos_abi::ring::sealed::Receiver;
    use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU64};
    use cuda_device::{kernel, launch_bounds, launch_contract, verify};

    #[launch_bounds(1)]
    #[launch_contract(domain = 1, block = (1, 1, 1), requires = (out.len() >= 1, rings.len() >= 1))]
    #[verify(no_oob_idx(out), disjoint_writes(out))]
    #[kernel]
    pub fn real_queue(rings: &[Ring], taken: u64, out: &mut [DeviceAtomicU64]) {
        let mut receiver = Receiver::new(&rings[0], taken);
        if let Some(message) = receiver.receive() {
            out[0].store(message.id, AtomicOrdering::Relaxed);
        }
    }
}

/// The handle table exactly as it is.
#[cfg(feature = "real_handles")]
#[cuda_device::cuda_module]
mod real_handles {
    use chos_abi::capability::Rights;
    use chos_kernel::Kernel;
    use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU64};
    use cuda_device::{kernel, launch_bounds, launch_contract, verify};

    #[launch_bounds(1)]
    #[launch_contract(domain = 1, block = (1, 1, 1), requires = (out.len() >= 1, kernels.len() >= 1))]
    #[verify(no_oob_idx(out), disjoint_writes(out))]
    #[kernel]
    pub fn real_handles(kernels: &[Kernel], handle: u64, out: &mut [DeviceAtomicU64]) {
        if let Ok(position) = kernels[0].check_access(0, handle, 0, 8, Rights::READ) {
            out[0].store(position, AtomicOrdering::Relaxed);
        }
    }
}

/// The queue again, with every slot as eight numbers in one long list: a stamp and
/// seven words. Thread 0 sends, and thread 1 receives.
#[cfg(feature = "queue")]
#[cuda_device::cuda_module]
mod queue {
    use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU64};
    use cuda_device::{kernel, launch_bounds, launch_contract, thread, verify};

    const SLOTS: u32 = if cfg!(feature = "bug_slot") { 65 } else { 64 };

    #[launch_bounds(2)]
    #[launch_contract(
        domain = 1,
        block = (2, 1, 1),
        requires = (slots.len() >= 512, got.len() >= 7),
    )]
    #[verify(no_oob_idx(slots, got), no_data_race(slots, got))]
    #[kernel]
    pub fn queue(slots: &mut [DeviceAtomicU64], got: &mut [DeviceAtomicU64], at: u32) {
        let slot = (at % SLOTS) as usize * 8;
        let stamp = at as u64 + 1;
        if thread::threadIdx_x() == 0 {
            if cfg!(feature = "bug_order") {
                slots[slot].store(stamp, AtomicOrdering::Release);
            }
            let mut i = 0usize;
            while i < 7 {
                slots[slot + 1 + i].store(i as u64, AtomicOrdering::Relaxed);
                i += 1;
            }
            slots[slot].store(stamp, AtomicOrdering::Release);
        } else if slots[slot].load(AtomicOrdering::Acquire) == stamp {
            let mut i = 0usize;
            while i < 7 {
                let word = slots[slot + 1 + i].load(AtomicOrdering::Relaxed);
                got[i].store(word, AtomicOrdering::Relaxed);
                i += 1;
            }
        }
    }
}

/// The handle check again, with each column of the table as a list of its own, and
/// the answer either as an atomic or, for one mistake, as a plain number.
#[cfg(feature = "handles")]
#[cuda_device::cuda_module]
mod handles {
    use cuda_device::atomic::{AtomicOrdering, DeviceAtomicU64};
    use cuda_device::{kernel, launch_bounds, launch_contract, verify};

    #[launch_bounds(1)]
    #[launch_contract(
        domain = 1,
        block = (1, 1, 1),
        requires = (generations.len() >= 4096, parents.len() >= 4096, answer.len() >= 1),
    )]
    #[verify(no_oob_idx(generations, parents, answer), no_data_race(answer))]
    #[kernel]
    pub fn handles(
        generations: &[u32],
        parents: &[u32],
        answer: &mut [DeviceAtomicU64],
        program: u32,
        index: u32,
        generation: u32,
    ) {
        let first = (program % 16) as usize * 256;
        let mut good = 0u64;
        if index < 256 || cfg!(feature = "bug_index") {
            let mut row = first + index as usize;
            if generations[row] == generation || cfg!(feature = "bug_generation") {
                good = 1;
                let mut depth = 0u32;
                while depth < 8 {
                    // The proof cannot follow "row < 4096" round a loop, but this it can.
                    let mask = if cfg!(feature = "bug_parent") { 8191 } else { 4095 };
                    row = parents[row & mask] as usize;
                    if generations[row & 4095] == 0 {
                        good = 0;
                    }
                    depth += 1;
                }
            }
        }
        answer[0].store(good, AtomicOrdering::Relaxed);
    }
}

/// Two threads fill one slot. With plain numbers that is a race.
#[cfg(feature = "bug_race")]
#[cuda_device::cuda_module]
mod race {
    use cuda_device::{kernel, launch_bounds, launch_contract, verify};

    #[launch_bounds(2)]
    #[launch_contract(domain = 1, block = (2, 1, 1), requires = (slots.len() >= 512))]
    #[verify(no_oob_idx(slots), disjoint_writes(slots))]
    #[kernel]
    pub fn race(slots: &mut [u64], at: u32) {
        slots[(at % 64) as usize * 8] = at as u64 + 1;
    }
}

fn main() {}
