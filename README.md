# chos

[![Check](https://github.com/chrisholloway5/chos/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/chrisholloway5/chos/actions/workflows/check.yml) [![Security](https://github.com/chrisholloway5/chos/actions/workflows/security.yml/badge.svg?branch=main)](https://github.com/chrisholloway5/chos/actions/workflows/security.yml)

**An operating system that runs on the graphics card instead of the processor.** It should feel like Windows, be built like Linux, and run programs from both.

![The chos desktop with its start menu open](docs/images/desktop-start-menu.png)

> **This is research, and it can't replace Windows or Linux yet.** You can open the desktop in a window and use it. The other parts are built and tested one by one, mostly in virtual PCs. **Nothing has started on a real PC yet**, and the parts are not joined into one system.

**Contents:** [What works today](#what-works-today) · [Why the graphics card](#why-the-graphics-card) · [How it fits together](#how-it-fits-together) · [The parts](#the-parts) · [Security](#security) · [Speed](#speed) · [Try it](#try-it) · [Test it](#test-it) · [Find your way in the code](#find-your-way-in-the-code) · [What comes next](#what-comes-next) · [What chos won't do](#what-chos-wont-do) · [Common questions](#common-questions) · [Words used here](#words-used-here) · [All documents](#all-documents)

## What works today

As of 18 December 2026:

| Part | What works | What is missing |
|---|---|---|
| **Desktop** | Runs on the graphics card, with 30 programs and system tools | It is a window inside Windows. Its files are lost when you close it |
| **Boot loader** | Finds the right drive, checks the signatures, copies an OS image into pretend video memory | It stops after the copy, and works only in a virtual PC. So far it has only loaded test data, not chos |
| **Kernel** | Runs on the card: permissions, memory, scheduling, messages, random numbers | Its tasks do test work, not real programs |
| **File system** | Runs on the card. In tests it loses nothing saved in a power cut | Not connected to the desktop or a drive, and slow |
| **Network** | Our own network code, up to TCP, runs on the card | It has never touched a real network |
| **Drivers** | NVMe and SATA drives, USB, sound and wired network | Tested with virtual hardware only |
| **Firewall** | Its rules work, with a window to change and try them. Our network code obeys it in tests | It guards nothing yet, because no real network is connected |
| **Services** | Start, stop, scheduled tasks and the system log work on the desktop | They are parts of the desktop, not separate programs |
| **Driver manager** | Makes the right decisions in tests | Nothing carries them out |
| **Windows and Linux programs** | Nothing yet | Planned for [Phase 8](roadmap.md#phase-8-windows-and-linux-programs) |

## Why the graphics card

A normal operating system runs on the processor and treats the graphics card as a helper. chos turns that around. The operating system lives in the card's own memory and makes its decisions there. The processor starts the PC, does small jobs the card can't do alone, and will run your Windows and Linux programs.

- **What we hope to gain:** a card works on thousands of things at once. That suits work that comes in large amounts, such as drawing, searching, checking files and handling many requests.
- **What makes it hard:** one thread on a card is slow, [about 1,000 times slower](https://arxiv.org/abs/2609.16182) than a processor core in one test. So an operating system written in the usual way would crawl. Work has to be shared out or done in batches.
- **Has it been done?** We found no published example of a complete operating system kernel running on a graphics card. It may turn out not to be worth it. Our plan has [tests that would tell us so](roadmap.md#phase-3-prove-it-on-the-real-card).

## How it fits together

This is the finished design. Today the parts run separately.

```
 PROCESSOR                                    GRAPHICS CARD
 ─────────                                    ─────────────
 1. Boot loader
    reads the OS from the NVMe drive
    into RAM, checks its signatures
    and copies it into video memory ───────►  2. chos
                                                 kernel: permissions, memory,
 3. Helper                                              scheduling, messages
    carries out hardware requests   ◄──────►     files, network, firewall,
    and decides almost nothing                   services, driver logic
                                                 desktop and its programs
 4. Program runner                  ◄──────►
    runs Windows and Linux programs,
    under the control of chos
```

| Part | Runs on | Job |
|---|---|---|
| **Boot loader** | Processor | Starts the card, and copies the OS from the drive through RAM into video memory |
| **chos** | Graphics card | Everything that makes it an operating system |
| **Helper** | Processor | Reads, writes and passes signals on for the OS. The one thing it does by itself is restart the OS after a freeze |
| **Program runner** | Processor | A small Linux virtual PC for Windows and Linux programs. They are made for processors, so they can't run on the card |

**The card can't do without the processor.** The processor has to start it, and NVIDIA's own firmware keeps running underneath chos. We can't replace either.

### The design in seven rules

1. **What you see follows Windows. How it works underneath follows Linux.**
2. **One tool for each job,** and everything can be done by clicking or by typing.
3. **A small kernel.** Drivers and services run outside it, so one that crashes can be restarted without stopping the PC.
4. **A program starts with no access,** and gets only what it is given.
5. **Trust nothing that comes in:** not messages, drives, devices or the network.
6. **Nothing fake.** If something doesn't work yet, it isn't shown.
7. **Plain words.** An error says what happened and what to do next.

More in [design rules](docs/design-rules.md) and [best of every system](docs/best-of.md).

## The parts

### Desktop and programs

![Files and Terminal side by side](docs/images/files-and-terminal.png)

The desktop is drawn by the card. It has a taskbar, a start menu with search, window snapping, a window switcher, light and dark themes, accent colours, wallpapers and larger sizes for sharp screens. The icons and artwork are our own.

| For | Programs |
|---|---|
| **Every day** | Files with a Recycle Bin, Text Editor, Calculator, Clock, Calendar, Sticky Notes |
| **Pictures** | Photos, Paint, Screenshot |
| **Looking after the PC** | Settings, Task Manager, Performance, Storage, Security, Users and Permissions, About this PC |
| **Behind the scenes** | Terminal, Run, Services, System Log, Scheduled Tasks, Start-up Programs, System Information, Settings Editor |
| **Reading and typing** | Magnifier, On-Screen Keyboard, Character Map |
| **And** | ZIP Files, and two games: Patience and Mine Finder |

![Calendar, Clock, a sticky note and Calculator](docs/images/programs-everyday.png)

**The Terminal understands both habits.** `dir` and `ls`, `copy` and `cp`, `type` and `cat`, `findstr` and `grep`, `tasklist` and `ps` all work, and so do `C:\Users\me` and `/home/me`. It knows about 50 commands, also `systemctl`, `schtasks`, `tar` and `ufw`. Type `help` for the list, or `help ls` for one command. It can't run other programs.

**What to know before you use it:** there are no passwords and there is no sound, so alarms only show a message. The Text Editor can't search in the text yet, and files can be up to 256 KB in it. Only about 135 different letters and signs can be shown. Nobody has tested it for a day of real work: so far, scripts did the clicking and typing.

More about each program, and what comes next, is in [programs](docs/programs.md).

### Boot loader

It starts straight from the PC's own firmware (UEFI), with no other loader before it. It uses only a drive you have put on an approved list, and it contains no code that writes to a drive. It starts nothing unless **two signatures** are right, one of them made to resist quantum computers. Read [how chos starts](docs/boot.md).

### Kernel

The kernel decides who may touch what, who gets memory, and who runs next. Programs ask it through 15 calls, such as "give me memory", "share this" and "send a message".

- **Handles:** a program can only use something if the kernel gave it a handle for it. Cancelling a handle stops every copy of it at once.
- **Many small kernels work as one.** Programs are spread over groups, each with its own small kernel, so many can be served at the same time.
- **It can be saved and carried on,** because its state is plain numbers in memory blocks of a fixed size. They must all be copied together, between two runs of the card.

Read [the kernel](docs/kernel.md) and [the shared formats](docs/formats.md).

### File system

- **Power cuts:** once a save is confirmed, a power cut doesn't lose it, as long as the drive is honest about what it has stored. No change is ever left half done, except that deleting a full folder goes in steps. Both were tested with hundreds of thousands of simulated power cuts.
- **Damage is always noticed,** because everything has a checksum. chos repairs its own records from a second copy. It can't repair the contents of your files, because there is one copy of those.
- **Snapshots** let you go back to an earlier state. Copies take almost no space until you change them.
- **Encryption** has its place in the format, but nothing is encrypted yet.

Read [the file system](docs/files.md).

### Network and firewall

We wrote the network code ourselves: IPv4, IPv6, TCP, UDP, DNS, and getting an address automatically. Every packet, in or out, has to pass the firewall. Incoming traffic is blocked unless you asked for it. The first time a program wants to connect, the firewall asks you. The Security program shows its rules and its log, and lets you try what would happen. It guards only test networks so far. Read [the firewall](docs/firewall.md) and, for programmers, [the network code](devices/net/README.md).

### Drivers

The plan: drivers come with chos but run **outside** the kernel. Each one can reach only its own device, as far as the PC can keep devices apart. If a new version keeps failing, the old one comes back by itself. Today these rules are only decided in tests, and each driver runs in a test program of its own, on the processor.

| Tested in virtual PCs | Not started |
|---|---|
| NVMe and SATA drives; USB keyboards, mice, sticks and speakers; Intel HD Audio; two Intel network cards and one virtual one | Wi-Fi, Bluetooth, printers, cameras, and the network cards of the PC we are building on |

Read [the driver manager](docs/drivers.md) and [how chos reaches your hardware](docs/hardware.md).

### Services

Services are programs that work in the background. Each has one short text file that says when it starts, what it needs and what it may touch. Crashed services are restarted, but not for ever. This part also plans scheduled tasks and keeps the system log. The Terminal takes the common forms of `systemctl`, `journalctl`, `crontab`, `sc`, `net` and `schtasks`. **So far a service is a part of the desktop, or a line for the Terminal,** because the kernel can't run separate programs yet. Read [services and scheduled tasks](docs/services.md).

### Work networks

Active Directory, shared folders and Microsoft Entra ID are **designed but not built**. Active Directory is realistic. Entra ID may be possible, but not in a way Microsoft supports. You won't need either to use chos. Read [work networks](docs/work-network.md).

## Security

**Today chos protects nothing,** because it isn't running a real PC. These parts work in tests:

- The loader refuses an OS that was changed, is unsigned, or is too old.
- The kernel checks every handle each time it is used. Made-up and cancelled ones are refused.
- Drivers, drives and network packets that lie are part of the tests.

**The biggest gaps:**

- **Programs are not kept apart by the hardware yet.** Whether the card can do that without NVIDIA's driver is the main question of Phase 3.
- **Someone who replaces the loader gets round its checks.** Stopping that needs Secure Boot, which we haven't decided on.
- **There are no passwords and no encryption.**
- **Nobody outside the project has reviewed any of it.**

The whole picture is in [security](docs/security.md), and what we have to trust in [trust](docs/trust.md). **Found a hole?** Please report it [privately](SECURITY.md).

## Speed

Measured on one PC, inside Windows, while it was also doing other work. The real test comes on Linux, without Windows in between.

| What | Result | Is that good? |
|---|---|---|
| Drawing the desktop at 2560×1440 with 7 windows | 1.7 milliseconds a picture | Yes. A 60 Hz screen allows 16.7 |
| A program asks the kernel something, on a quiet PC | 3.5 microseconds | Nearly. The target is 3 |
| The same, beside 7 busy programs | 4.2 microseconds | Nearly |
| The same, with 16 equal programs always asking one small kernel | 40 microseconds | **No.** Our limit is 10. Spread over enough groups, it is 3.5 to 4.4 |
| All kernels together: 128 groups, with 127 programs on the card sending empty requests | 86 million requests a second | Yes |
| Making new files of 500 bytes, without waiting for a real drive | 6,200 to 7,000 a second | **No.** One processor thread does about 13 times more |

We are working on the two bad ones. Details are in [the kernel](docs/kernel.md#speed) and [the file system](docs/files.md#speed).

## Try it

### What you need

- Windows 11 with WSL 2 and **Ubuntu 24.04**. If you don't have them, run `wsl --install -d Ubuntu-24.04` in PowerShell, restart the PC if it asks, and choose a name and password for Ubuntu
- The project itself: `git clone https://github.com/chrisholloway5/chos.git`. Or click **Code** on its GitHub page, then **Download ZIP**, and unpack it
- An NVIDIA card with a recent driver in Windows. We use version 621.47. Don't install a driver in Ubuntu. **We have only tried an RTX PRO 6000 Blackwell with 96 GB.** Others may not work
- About 20 GB of free space for the tools and the build, and an internet connection to download them

It runs as an ordinary program. It does not change your drives, your start-up settings or your drivers.

### Set up, once

Open PowerShell in the project folder: right-click the folder in File Explorer and choose **Open in Terminal**. If your Ubuntu is new, update it first, or the next step may stop:

```powershell
wsl -d Ubuntu-24.04 -u root -- bash -c "apt-get update && apt-get upgrade -y"
```

Then:

```powershell
wsl -d Ubuntu-24.04 -u root -- ./tools/setup.sh
```

This installs the tools that turn our code into programs (Rust, Clang and NVIDIA's CUDA toolkit) and a virtual PC program (QEMU) inside Ubuntu. It adds two package sources, NVIDIA's and LLVM's. It only adds packages, and stops if it would have to change or remove one you already have. Run it on an Ubuntu you are happy to add things to. **Keep `-u root` in every command,** also where another page leaves it out: the tools are installed for that user only.

### Open the desktop

```powershell
wsl -d Ubuntu-24.04 -u root -- ./tools/desktop.sh
```

Add a size at the end if you like: `wsl -d Ubuntu-24.04 -u root -- ./tools/desktop.sh 1920 1080`. The first time takes several minutes, because it has to be built. Nothing appears until that is done. Close it with **Shut down** in its start menu.

**Your files in it are gone when you close it.** Don't keep anything there. There is room for about 250 files and folders, and 128 MB in all.

| Keys | What they do |
|---|---|
| Alt+Tab, or Alt+` | Switch windows |
| Win, or Ctrl+Esc | Start menu |
| Win+arrow keys | Snap, maximise or shrink a window |
| Win+D, Win+E, Win+I | Show the desktop, open Files, open Settings |
| Ctrl+Shift+Esc | Task Manager |
| Alt+F4 | Close a window |

**Windows keeps some of these for itself:** everything with the Windows key, Ctrl+Esc, Ctrl+Shift+Esc and Alt+Tab. Use Alt+` (the key above Tab) to switch windows, and the mouse for the rest: click the start button, or drag a window to an edge to snap it.

## Test it

```powershell
wsl -d Ubuntu-24.04 -u root -- ./check.sh
wsl -d Ubuntu-24.04 -u root -- ./check.sh full
```

The first builds everything and runs 14 groups of tests, in about 12 minutes on our PC. `full` adds six slow ones and takes about 50 minutes.

- **The same answers twice:** the kernel, desktop, file system, and network code with its firewall run on both the processor and the card, and the results must match. Device drivers, the driver manager and services are tested on the processor only.
- **Simulated disasters:** crashes, power cuts, lost messages and lying devices, millions of times. The random tests of the kernel and the file system print a number that repeats a failure exactly.
- **Planted mistakes:** we put bugs in on purpose and check that the tests notice.
- **Real drives are never touched.** Every drive in the tests is a file, or a pretend one in memory.

One group can be run alone, for example `wsl -d Ubuntu-24.04 -u root -- ./tools/check-kernel.sh`. It then shows its results on the screen. The start of most scripts says what they can do. The logs of `check.sh` are in `/root/chos-build` inside Ubuntu.

### Checks on GitHub

GitHub repeats part of this by itself, on its own computers. They have no graphics card, so **only `./check.sh` on our PC tests the code on the card.**

| When | What |
|---|---|
| Each change | Style, unit tests, simulated disasters, and virtual PCs for the loader and the drivers |
| Each change, and every night | Looks for passwords and keys left in the code, known security holes, unwanted licences in the code we use, and mistakes in our scripts |
| Every night | Longer random tests. Most use new numbers each time |
| Every week | Compares how the project is run with the advice of the Open Source Security Foundation |
| Every month | Suggests newer versions of the code we use |

Everything that is switched on there is in [how the project is set up on GitHub](docs/github.md). How changes are made is in [CONTRIBUTING.md](CONTRIBUTING.md).

## Find your way in the code

chos is written in Rust, a programming language: about 172,000 lines with tests. The scripts that build and test it are Bash, with a little Python. The code for the card is built with NVIDIA's [cuda-oxide](https://github.com/NVIDIA/cuda-rust), an early version, fixed at 0.5.0.

| Folder | What is in it |
|---|---|
| [`abi`](abi) | The formats every part shares: messages, queues, handles, the OS image |
| [`loader`](loader), [`pack`](pack) | The boot loader, and the tool that makes keys and signs an OS |
| [`kernel`](kernel) | The kernel, its simulator, and its test program for the card |
| [`disk`](disk) | The file system |
| [`desktop`](desktop), [`shell`](shell) | The desktop and its programs; the Terminal, its commands and its files in memory |
| [`gpu`](gpu) | Runs the desktop on the card and shows it in a window |
| [`devices`](devices) | Drivers for drives, USB, sound and network, and the network code. Folders ending in `-vm` are their tests in virtual PCs |
| [`drivers`](drivers), [`firewall`](firewall), [`services`](services) | The parts that decide: which driver, which packet, which service |
| [`tools`](tools), [`check.sh`](check.sh) | Setting up, building and testing |
| [`docs`](docs) | One page for each subject |
| [`.github`](.github) | The checks on GitHub, and the forms for reports |

**Most of it follows the same rules:** no memory is requested while running, everything has a fixed size, and every step has a limit. That is what lets the same code run on the card and the processor.

**Before you change something,** read [design rules](docs/design-rules.md) and the page on that part. If you change a layout or a number in `abi`, raise `ABI_VERSION`. The layout of the OS image has its own version number, in [`image.rs`](abi/src/image.rs).

## What comes next

| Phase | Goal | State |
|---|---|---|
| 0 | Set up, shared formats | Done |
| 1 | Boot loader in a virtual PC | Done |
| 2 | First kernel on the card | Done |
| **3** | **Prove it on the real card.** Decides whether the idea holds | **Next.** Needs a separate drive with Linux |
| 4 | The full kernel | Parts built early |
| 5 | First real start: from power on to chos, without Linux or NVIDIA's driver | |
| 6 | Devices and files on real hardware | Parts built early |
| 7 | Repairing itself, and safe updates | |
| 8 | Windows and Linux programs | |
| 9 | The full Windows feel | Parts built early |
| 10 | Several PCs working as one | |

There are no dates, because Phases 3 and 5 hold too many unknowns. The [roadmap](roadmap.md) has every step and the test that ends each phase.

## What chos won't do

- **Games whose anti-cheat runs inside the Windows kernel** won't work.
- **Programs that need their own Windows driver** won't work, and neither Windows nor Linux driver files will load.
- **Demanding 3D games** won't work at first. NVIDIA's 3D support needs a very large driver.
- **It won't match everything** two systems have gained in over 30 years. The [feature list](docs/features.md) says what chos builds itself, what it leaves to Windows and Linux programs, and what it skips.

The plan is for chos to have its own drive, so you can keep Windows beside it.

## Common questions

**Can I install it?** No. There is no installer, and it can't start a real PC yet.

**Is it safe to try the desktop?** It is an ordinary program in a window. Each piece of work on the card is kept under a tenth of a second, because Windows resets a card that doesn't answer for two seconds.

**Is it a version of Linux, or a skin on Windows?** Neither. The kernel, desktop, file system and network code are our own. During development it runs inside Windows and WSL, and uses NVIDIA's driver. Later, a small Linux will run beside it, only to run programs and perhaps some drivers.

**Will it work with AMD or Intel cards?** Not now. AMD is our second choice if NVIDIA's card can't be started without NVIDIA's driver.

**Who decides what it becomes?** The project's owner. The [roadmap](roadmap.md) is built from the owner's plan.

**May I use or copy it?** No licence has been chosen yet, so you may read it here, but you don't have permission to use it in your own work or pass it on. Please [ask first](https://github.com/chrisholloway5/chos/discussions). The two fonts in [`desktop/assets`](desktop/assets), Selawik and Cascadia Mono, are by Microsoft and have their own open licence. chos has no connection with Microsoft or NVIDIA.

## Words used here

| Word | Meaning |
|---|---|
| **GPU, or card** | The graphics card. It does thousands of small jobs at once |
| **VRAM, or video memory** | The memory on the card. chos lives there |
| **NVMe** | The fast kind of drive in modern PCs |
| **Kernel** | The core of an operating system. It enforces the rules |
| **Driver** | A program that knows how to talk to one device |
| **Handle** | A permission that can't be faked. It says what a program may touch, and how |
| **Group** | One small kernel with its own programs and memory, on its own part of the card |
| **Virtual PC** | A pretend PC inside a real one |
| **UEFI** | The PC's built-in software, which runs before any operating system |
| **WSL** | Linux inside Windows. We use it for building and testing |
| **Microsecond** | A millionth of a second |
| **Processor, or CPU** | The main chip of a PC. It does a few things at once, each very fast |
| **RAM** | The PC's ordinary memory. It is empty after the power goes off |
| **Thread** | One line of work. A processor runs a few dozen at once, a card many thousands |
| **Firmware** | Software built into a device by its maker |
| **Signature** | A code that proves who made something, and that nobody changed it |
| **Checksum** | A short number worked out from data. If the data changes, it no longer fits |
| **Packet** | A small piece of what is sent over a network |
| **Secure Boot** | The PC's own check that a boot loader may start |
| **Phase** | One of the eleven steps of our plan, 0 to 10. See [what comes next](#what-comes-next) |

## All documents

| Page | What it covers |
|---|---|
| [Roadmap](roadmap.md) | Every phase, its tests and results, the risks |
| [Feature list](docs/features.md) | What Windows and Linux can do, and how chos will |
| [Programs](docs/programs.md) | The programs and tools that come with chos |
| [What is still missing](docs/missing.md) | What people know from Windows and Linux and don't find in chos yet |
| [Design rules](docs/design-rules.md) | How Windows and Linux habits become one system |
| [Best of every system](docs/best-of.md) | Ideas taken from others, and new ones on trial |
| [How chos starts](docs/boot.md) | The boot loader, signatures and keys |
| [Kernel](docs/kernel.md) | Calls, handles, groups and speed |
| [Shared formats](docs/formats.md) | Messages, queues and handles |
| [File system](docs/files.md) | How files are kept safe |
| [Network code](devices/net/README.md) | Our own TCP/IP and its tests, for programmers |
| [Firewall](docs/firewall.md) | What gets in and out |
| [Fonts](desktop/assets/README.md) | Where the letters come from, and their licence |
| [Services](docs/services.md) | Background programs, scheduled tasks and the log |
| [Driver manager](docs/drivers.md) | Which driver a device gets, and its limits |
| [Hardware](docs/hardware.md) | Which devices chos will support, and how |
| [Work networks](docs/work-network.md) | Active Directory, Entra ID and shared folders |
| [Security](docs/security.md) | How chos protects a PC, how that is tested, and what happens when a hole is found |
| [Security policy](SECURITY.md) | How to report a hole |
| [GitHub](docs/github.md) | The checks and settings there |
| [Contributing](CONTRIBUTING.md) | How changes are made |
| [Trust](docs/trust.md) | What has to be trusted, and the known gaps |
| [What we had forgotten](docs/forgotten.md) | Open decisions, and things a full system also needs |
