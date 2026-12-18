# chos roadmap

Built from the owner's plan. Facts were checked on 18 December 2026.

**Goal:** a new operating system that lives and runs on the GPU. A boot loader reads it from an NVMe partition, puts it in video memory (VRAM) and starts it. It feels like Windows, is built like Linux, runs programs from both, and can grow into a cluster.

**Who does what:** The owner makes the decisions and does anything that needs hands on the PC.

**Status, 18 December 2026:** Phases 0 to 2 pass in virtual PCs and in short runs on the card. Parts of Phases 4, 6 and 9 were built early, because they can be tested without touching the real PC. The parts are not joined into one system yet, and **nothing has started on the real PC**. Phase 3 is next, and it needs [things from the owner](#what-we-need-from-the-owner).

| Built and tested | What is missing |
|---|---|
| [Boot loader](docs/boot.md), which checks signatures | It stops after the copy, and works in a virtual PC only |
| [Kernel core](docs/kernel.md) on the GPU | Its tasks run test work, not real programs |
| Desktop with 30 [programs](docs/programs.md) and system tools on the GPU | It is a window in Windows. Files are lost when it closes |
| [File system](docs/files.md) on the GPU that survives power cuts | Tested on plain files only. Slow, and not connected to the desktop or a drive |
| Drivers for NVMe, SATA, USB, sound and wired network | Virtual hardware only. This PC's own network cards have none |
| Our own network code on the GPU | No real network yet |
| [Firewall](docs/firewall.md), with a window for its rules | No real network to guard yet |
| [Services](docs/services.md), scheduled tasks and the system log, on the desktop | They are parts of the desktop, not separate programs |
| [Driver manager](docs/drivers.md) | It decides, but nothing carries it out yet |

## How it fits together

```
NVMe partition --> RAM --> VRAM --> OS running on the GPU
      (the boot loader does this)
```

| Part | Runs on | Job |
|---|---|---|
| **Boot loader** | Processor | Starts the card, copies the OS from NVMe through RAM into VRAM, starts it |
| **The OS** | GPU | Everything that makes it an OS: security, memory, scheduling, system calls, files, driver logic, desktop |
| **Helper** | Processor | A small piece the loader leaves behind. It carries out hardware requests for the OS and makes no OS decisions, apart from restarting it after a freeze |
| **Program runner** | Processor | Runs Windows and Linux programs, under the control of the OS |

### What it is written in

Rust, on both the GPU and the processor. The GPU code uses NVIDIA's [cuda-oxide](https://github.com/NVIDIA/cuda-rust), pinned to version 0.5.0 because it is still alpha. CUDA C++ is the fallback if it lets us down.

### Limits we have to design around

1. **The processor must start the card.** The card waits for a signed start-up message from it ([Linux docs](https://www.kernel.org/doc/html/v7.4-rc2/gpu/nova/core/fsp.html)). NVIDIA's signed firmware also stays active underneath our OS and [cannot be replaced](https://docs.kernel.org/gpu/nova/core/fsp.html).
2. **A helper stays behind after boot.** NVIDIA documents no way for ordinary GPU code to receive hardware interrupts or finish a change to its own memory map. [NVIDIA's open driver code](https://github.com/NVIDIA/open-gpu-kernel-modules) suggests our own loader could open up some of this, though nobody has shown it working. We move work from the helper to the GPU wherever tests show it can be done. For example, [GPU code can already issue its own NVMe reads](https://github.com/tinygrad/tinygrad/blob/master/tinygrad/runtime/ops_nvme.py) once the processor has set the drive up.
3. **Windows and Linux programs run on the processor.** They are x86 code, which a GPU cannot run directly. Emulation is far too slow: one demo took [minutes just to boot Linux](https://dmitryduka.github.io/linux-on-gpu-presentation).
4. **One GPU thread is slow; thousands together are fast.** In one test, a simple serial loop ran [about 1,000 times slower](https://arxiv.org/abs/2609.16182) on one GPU thread than on a processor core. The OS must handle work in batches.

We found no published example of a complete OS kernel running natively on a GPU, so this is research. The encouraging part is that a [program that never exits and accepts its own work](https://arxiv.org/abs/2611.08720) has already run on this model of card.

## The PC we are building on

| Part | What it means for us |
|---|---|
| NVIDIA RTX PRO 6000 Blackwell, 96 GB | The OS lives here |
| AMD graphics built into the Ryzen | Keeps a screen working while the NVIDIA card is under test |
| Ryzen 9 9950X, 192 GB RAM | Loader, helper, programs, and saved copies of OS state |
| Two 2 TB NVMe drives | **Both are fully allocated (Windows and D:). We never test on them** |
| Ubuntu under WSL | Enough for Phases 0 to 2 |

## Phases

Each phase ends with a test. We don't move on until it passes. The target numbers are our own and can change. There are no dates, because the hardware unknowns in Phases 3 and 5 decide the pace.

### Phase 0: Set up

- [x] Install Rust, Clang, QEMU and the CUDA toolkit inside WSL
- [x] Set up folders for the loader, the OS and the tests
- [x] Write a one-page trust statement: what we trust and what we don't ([trust.md](docs/trust.md))
- [x] Fix the formats everything depends on: messages, capability handles and a first list of system calls ([formats.md](docs/formats.md))
- [x] Prove that Rust on the GPU can answer system calls
- [x] Agree what "built like Linux" means: the best of both, as one system ([design-rules.md](docs/design-rules.md))

**Done when:** one command builds everything and runs an empty test. From Windows: `wsl -d Ubuntu-24.04 -- ./check.sh`

**Result, 18 December 2026:** passed. The GPU answered one million requests correctly. Under WSL, a single request took 5.0 microseconds (median). This is an early figure with both queues in ordinary RAM and no tuning. The 3 microsecond target applies to Phase 3, on native Linux with requests kept in VRAM.

### Phase 1: Boot loader in a virtual PC

No risk to the real machine.

- [x] Start from UEFI with our own loader. We skipped Limine, because ours worked from the start
- [x] Read the OS image from an NVMe partition on a virtual disk
- [x] Copy it through RAM into a stand-in for VRAM and check it arrived intact
- [x] Refuse any drive that is not on an approved list
- [x] Refuse any image without two valid signatures, or older than the lowest version allowed

**Done when:** it loads a correct image 100 times in a row and refuses the wrong drive.

**Result, 18 December 2026:** passed. 100 of 100 images loaded correctly, and all 43 good and bad starts ended as they should.

### Phase 2: First OS core on the GPU

Short runs only, because Windows [resets a GPU that looks frozen for two seconds](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/timeout-detection-and-recovery).

- [x] Message queues in and out of the GPU
- [x] A memory allocator for VRAM
- [x] A simple scheduler that works in small, batched steps
- [x] Capabilities: unforgeable handles that say exactly what a program may touch
- [x] Random numbers that nobody can guess
- [x] A first rough speed measurement, with the PC idle and busy
- [x] A simulator that tests the message and capability rules under crashes and lost messages

**Done when:** one million requests complete with none lost, and made-up or expired handles are all refused.

**Result, 18 December 2026:** passed. 1.2 million requests gave the same replies on the GPU as on the processor, and made-up, cancelled and expired handles were refused.

Since then, programs can be spread over up to 128 groups, which are small kernels working as one. Median wait for an empty request, sent one at a time by a program on the processor, under WSL and with memory error correction off:

| Programs | Groups | What the others do | Median |
|---|---|---|---|
| 8 | 1 | Nothing | 3.5 microseconds |
| 8 | 1 | Keep 8 requests open each | 4.2 microseconds (was about 17.5) |
| 8 | 1 | One request at a time, like the one measured | **19.7 microseconds** |
| 16 | 1 | The same | **40.2 microseconds** |
| 128 | 64 | The same | 4.4 microseconds |
| 128 | 128 | The same | 3.5 microseconds |

- **The 3 microseconds of Phase 3 are not reached.** The best is 3.5.
- **The limit of 10 holds only with enough groups.** At most about 4 programs that ask all the time can share one. The card has room for about 150 groups.
- **A running task makes its whole group wait**, because the thread that decides also does the task's work. That must change before Phase 3 is judged.

The full table is in [kernel.md](docs/kernel.md#speed).

### Phase 3: Prove it on the real card

**This is the make-or-break phase.** It uses Linux on a separate drive as a temporary test bench, which Phase 5 removes.

- [ ] Run the OS core without stopping, using NVIDIA's driver
- [ ] Measure how quickly it answers a request
- [ ] Separately, start the card with no NVIDIA driver, using open code such as [tinygrad](https://github.com/tinygrad/tinygrad)
- [ ] Run two programs side by side and check that neither can read the other's memory, with and without NVIDIA's driver. We found nobody who has shown this without the driver
- [ ] Turn on the card's memory error correction before measuring
- [ ] Practise clean shutdowns and restarts
- [x] Let programs use many kernel groups, so a busy PC stays fast
- [ ] Run the work of tasks on other GPU threads than the one that decides
- [ ] Start programs while the kernel runs, instead of between two runs
- [ ] Measure the electricity used when nothing is happening. The kernel never stops, so it may have to learn to rest

**Done when:**
- an empty request takes 3 microseconds or less (a [server card manages 2.2](https://github.com/NVIDIA/gdrcopy))
- the core runs for 24 hours without a fault
- the card computes correctly without NVIDIA's driver after 10 cold starts
- two programs stay separated while the core keeps answering

**If it fails:** between 3 and 10 microseconds, the OS handles requests only in batches. Above 10, we stop and decide together before building more. If the card won't start without NVIDIA's driver, or programs can't be kept apart, we consider an AMD card. Driver-free computing has worked on [the server version of this card](https://github.com/nvdriver/nvdriver/pull/1104), but we found no report of it on yours.

### Phase 4: The full kernel

- [ ] Memory management with limits for each program
- [ ] Process scheduling with priorities. Running GPU work can't be interrupted quickly, so long jobs are cut into [pieces of 20 microseconds or less](https://arxiv.org/abs/2611.08720)
- [ ] System calls, with Linux-style files, processes and permissions
- [ ] Microkernel layout: drivers and services sit outside the kernel and can be restarted
- [ ] Saved copies of kernel state in RAM
- [ ] Join the [services](docs/services.md) and [driver manager](docs/drivers.md) to the kernel
- [ ] Decide what gives way when memory runs out

**Done when:** several GPU programs run together, each stays within its limits, and a crashed service restarts without stopping the rest.

### Phase 5: First real boot

**The milestone that matches the plan:** power on, load from NVMe, and the OS runs from VRAM with no Linux and no NVIDIA driver.

- [ ] Our own loader starts the card, first in a virtual machine, then on the bare PC
- [ ] The helper fences the GPU with the IOMMU, the hardware that limits which memory a device can reach
- [ ] Choose what runs virtual PCs, because Phase 8 and some drivers need it ([forgotten.md](docs/forgotten.md))
- [ ] Look after the processor: temperatures, fans, power button
- [ ] Each program gets its own GPU address space, using what Phase 3 proved
- [ ] Move to newer NVIDIA firmware before running anyone else's code. The open start-up code we would learn from uses an older version

**Done when:** 20 cold boots in a row reach the OS, and your two existing drives are unchanged.

### Phase 6: Devices and files

- [ ] NVMe: the GPU issues its own reads and writes
- [x] File system, running on the GPU, tested on plain files ([files.md](docs/files.md))
- [ ] Make the file system faster. The same code on one processor thread handles small files about 13 times faster
- [ ] Connect the file system to the desktop and to our drive drivers
- [ ] Separate file systems for the OS and for your files, so undoing an update keeps your newer files
- [ ] Keyboard, mouse, wired network and sound, with the driver logic on the GPU where possible
- [ ] Screen: the GPU draws the picture and the simplest working output shows it
- [ ] A command line
- [ ] Drivers for this PC's own parts ([hardware.md](docs/hardware.md))
- [ ] The [firewall](docs/firewall.md) judges every packet from the first one
- [ ] Passwords, and encryption of the drive
- [ ] File sharing with Windows and Linux PCs

**Done when:** you can boot, log in, edit and save a file, restart, and find it still there.

### Phase 7: Self-healing and safe updates

A frozen GPU can't restart itself, so the helper watches for a heartbeat.

- [ ] Recover in order: restart the service, restart the OS from saved state, reload the firmware cleanly, reboot, cut the power
- [ ] Avoid the normal PCI reset, because a [known firmware bug](https://lkml.iu.edu/2605.3/09508.html) can leave this generation of card dead until a reboot
- [ ] Keep two full copies of the OS, so a failed update boots the old one
- [ ] Signed updates, with the master key kept off this PC
- [ ] Secure Boot, installing, removing and backing up

**Done when:** at least 95 of 100 forced crashes recover without a reboot, no saved data is lost, a broken update never stops the PC booting, and the OS runs for 7 days without a hang.

### Phase 8: Windows and Linux programs

- [ ] The program runner: a small Linux virtual machine on the processor, started, limited and stopped by the OS. Microsoft [took the same route with WSL 2](https://learn.microsoft.com/en-us/windows/wsl/compare-versions)
- [ ] Windows programs through Wine and Proton inside it
- [ ] Their files, windows and clipboard connected to our desktop
- [ ] One place to install and remove programs
- [ ] Work networks: Active Directory and Entra ID ([work-network.md](docs/work-network.md))

**Done when:** your 10 chosen Linux programs work, and at least 7 of your 10 Windows programs do.

**Won't work:** games with kernel-level anti-cheat and programs that need their own Windows driver. Programs also won't get NVIDIA 3D at first, because that needs a very large driver. Keep Windows for those.

### Phase 9: The Windows feel

- [x] Taskbar, start menu, window snapping, Alt+Tab and settings, drawn by the GPU
- [x] File manager, terminal, text editor, calculator and task manager
- [x] The second set of [programs](docs/programs.md): 23 more, such as Paint, Photos, Calendar, Security and Services
- [ ] What people still miss from Windows and Linux: 192 things that can be built now, in 21 parts ([missing.md](docs/missing.md))
- [ ] The programs and tools that wait for real hardware
- [x] A text description for everything on screen
- [ ] A screen reader that reads it aloud
- [ ] Icons for what runs in the background, beside the clock
- [x] Our own icons and artwork. We copy how Windows behaves, not its logos, icons or fonts

**Done when:** a regular Windows user completes 12 everyday tasks without help, and you can use it for a full day.

### Phase 10: Cluster

The message and capability formats allow for more than one machine from Phase 0, so this doesn't need a rewrite.

- [ ] Three virtual machines acting as one cluster
- [ ] Two real PCs, sharing both GPU and processor work, plus a small third machine to settle disagreements
- [ ] Every message between machines is signed and encrypted
- [ ] Work moves to another machine when one fails

**Done when:** two PCs finish a job faster than one, and the job still finishes if one is switched off.

### Last step: the wiki

- [ ] A wiki on GitHub, written once all features are done and the system works. Until then, everything is in [`docs`](docs)

### Side track: CHERI

We found no GPU or desktop processor on sale with CHERI. The OS follows the same rules in software from Phase 2. Separately, we can run that code on [SIMTight](https://github.com/CTSRD-CHERI/SIMTight), a free simulated GPU with real CHERI. Nothing else waits for this.

## Where each part of the plan is covered

| Plan | Phase |
|---|---|
| OS on the GPU, loaded from NVMe | 1, 3, 5 |
| Windows feel, Linux-like construction | 9, 4 |
| 1. Security and isolation | 0, 2, 3, 5 |
| 2. Device and I/O control | 6 |
| 3. Memory management | 2, 4 |
| 4. Process scheduling | 2, 4 |
| 5. Lean microkernel, faster and more secure | 4 |
| 6. System calls | 0, 4 |
| 7. CHERI | 2, side track |
| 8. Security focused | Every phase |
| 9. Windows and Linux programs | 8 |
| 10. Hardware-based protection | 5 |
| 11. Everything Windows and Linux have | 6, 8, 9. Daily-use features first, then we extend the list |
| Breaking the cycle of old problems | 4 (no outside code in the kernel, crashes contained), 7 (safe updates) |
| Cluster and supercomputing | 10 |
| Reliable and self-healing | 4, 7 |

## Biggest risks

| Risk | What we do |
|---|---|
| The OS answers too slowly from the GPU | Measure in Phase 3, before building on it |
| The file system is too slow on the GPU | Let many threads share the work. If it still loses to the processor, we [decide together](docs/best-of.md#bleeding-edge-on-trial) |
| The card won't start without NVIDIA's driver, or can't keep programs apart | Test in Phase 3; AMD is the fallback |
| The card freezes. [Some owners of this model report it](https://forums.developer.nvidia.com/t/deterministic-xid-120-gsp-kernel-panic-on-rtx-pro-6000-blackwell-under-sustained-cublas-workload-595-84/376750) | Keep saved state in RAM and on NVMe; recover as in Phase 7 |
| A bug damages your files | Never test on the two existing drives; disconnect them for early real boots |
| The card attacks the PC through its memory. [Researchers did this on an older card](https://gputhor.com) | IOMMU and memory error correction on; the helper checks every message from the GPU |

## What we need from the owner

| When | What |
|---|---|
| Before Phase 3 | An external SSD for the Linux test bench, a backup of both drives, and your second screen moved from the NVIDIA card to the motherboard. Your main screen is already there |
| Before Phase 5 | A blank NVMe drive for the OS partition. A cheap second PC to record what happened after a crash would also help |
| Before Phase 8 | The 10 Windows and 10 Linux programs that matter most |
| Before sharing the OS with anyone | A licence choice. [NVIDIA's firmware licence](https://gitlab.com/kernel-firmware/linux-firmware/-/blob/main/LICENSES/LICENCE.nvidia) appears to allow passing on its firmware only with an open source OS. Check with a lawyer first |
