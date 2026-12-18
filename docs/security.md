# Security, in full

How chos is meant to protect a PC, what of that exists, how we test it, and what happens when somebody finds a hole.

**Today chos protects nothing.** It runs in a window, in virtual PCs and in tests. "Works in tests" below means exactly that.

| To do this | Go to |
|---|---|
| Report a hole | [SECURITY.md](../SECURITY.md) |
| See what has to be trusted, and the known gaps | [trust.md](trust.md) |
| See what GitHub checks, and how it is set up | [github.md](github.md) |

## Four ideas behind it

1. **A program starts with no access.** It can use only what it was given, through a permission that can't be made up. Most programs in Windows and Linux work the other way round: they may do nearly everything the person who started them may do.
2. **The trusted part is small.** Drivers, files, network and desktop are meant to run outside the kernel, so a hole in one of them doesn't open everything.
3. **Nothing that comes in is believed.** Messages, drives, devices and packets are copied once, then checked, then used. Checking first and copying later would let them change in between.
4. **If in doubt, no.** When a part runs out of room or doesn't understand something, it refuses.

## Who might attack, and what stops them

| Attacker | What should stop them | State |
|---|---|---|
| A harmful program | Handles, limits for memory and time, the firewall | Works in tests with pretend programs. **The hardware doesn't keep programs apart yet, and nothing can interrupt one that doesn't stop** |
| A harmful file or website | The program that opens it has few permissions | Planned. Nothing runs separate programs yet |
| Someone on the network | The firewall, and network code that expects lies | Works in tests |
| A harmful USB device or drive | Drivers that check every answer | Works in tests |
| A device that reads memory directly | The IOMMU, the part of the PC that limits it | Planned for the graphics card, Phase 5. **Not planned yet for other devices** |
| Someone who changes the OS on the drive | Two signatures and a lowest version | Works in virtual PCs |
| Someone who replaces the boot loader | Secure Boot | **Not decided.** Must be settled before Phase 5 |
| Someone who steals the PC | Encryption of the drive | **Not built.** The file format has room for it |
| Someone with the PC open in front of them | Nothing | Not a goal for now |
| Someone who measures tiny differences in time | Nothing | Not a goal for now |
| Someone who plants something in our code, or in code we use | Checks on GitHub, fixed versions, builds that can be repeated | Partly. See [below](#keeping-our-own-code-safe) |

## From power on to the desktop

### Starting

The [boot loader](boot.md) can't start an OS yet. It checks one, copies it into pretend video memory, and stops. It accepts an OS only if:

- the drive is on a list of approved drives. It never guesses and never tries another one
- **both** signatures are right. Ed25519 is well tested. ML-DSA-65 is new and made to resist quantum computers. An attacker has to break both, or find a mistake in the code that checks them, which is [not fully reviewed](boot.md#what-is-safe-and-what-is-not-yet)
- the version isn't older than the lowest one allowed, so an old version with known holes is refused
- the copy in memory still has the right hash, before and after it goes to video memory

The loader has no code that writes to a drive. **Its own weak spot:** whoever can replace the loader, or put back an older one, gets round all of this.

### Permissions

A **handle** is a permission for one thing: a piece of memory, a task, a channel to another program. The [kernel](kernel.md) keeps the real permission in its own table. The program only has a number for it.

| Rule | Why |
|---|---|
| A made-up number gains nothing | The kernel looks only in the caller's own table |
| A copy can be weaker than the original, never stronger | Nobody can give away more than they have |
| Cancelling stops every copy at once, in every program | You can take something back for certain |
| Numbers are never used again for something else | An old handle can't suddenly open something new |
| Memory is wiped before somebody else gets it | No leftovers to read |
| Every program has limits, and a fair turn | One program can't take everything, as long as each piece of its work stops by itself. Nothing can interrupt it yet |

**After cancelling, a program that was just using the memory may go on for a few dozen microseconds.** The memory goes to nobody else before that has ended.

### Messages

Programs talk to the kernel through queues. Each queue belongs to one program, so a message doesn't say who sent it: the kernel already knows. A stamp that depends on a secret key shows whether a message is complete. It notices half-written messages. It is not a signature. Details are in [formats.md](formats.md#queues).

### Files

The [file system](files.md) checks every block against a checksum kept somewhere else, so damaged, old or misplaced data is noticed. Only the first block, the head, holds its own. So a whole drive put back to an older state is not noticed. A drive made to do harm can't crash it, hang it, or make it write over its own records.

- **A checksum finds damage, not a clever attacker.** Someone who can write to the drive can make new checksums. Only encryption with a key will stop that.
- **A file can be opened by its number** without rights to the folders above it. So the system must not accept such numbers from programs.

### Network

The [firewall](firewall.md) sees every packet, in and out, and no driver can be reached without passing it. Incoming traffic is blocked unless it answers something, a rule allows it, or the network can't work without it. No program can change rules about itself. The log says why, for the last 128 blocked packets in each direction. What isn't proper network traffic at all is only counted. Traffic itself is not encrypted by us yet.

### Drivers

[Drivers](drivers.md) get a handle for one device, and must be signed by a maker you trust. They ask for a register or a place in their own memory, and somebody else checks that place. **This stops mistakes, not a harmful driver.** A driver tells its device where to read and write, and nobody checks that yet. Only the IOMMU can. Every drive starts read-only, and writing has to be unlocked for one drive by its serial number and for certain blocks.

### Random numbers

The keys of the queues and the numbers of network connections must be numbers nobody can guess. The kernel mixes at least two sources and gives nothing out until it has them. A saved copy that is started again gives different numbers. **The design has not been reviewed by outsiders,** and the PC's security chip isn't connected yet.

## How we test it

| Test | Where |
|---|---|
| Drives, USB devices and network cards that lie, break off or answer nonsense | `tools/check-storage.sh`, `check-usb.sh`, `check-net.sh` |
| A million damaged OS headers, wrong signatures, old versions, drives nobody approved | `tools/check-loader.sh` |
| Made-up and cancelled handles, crashes, lost and doubled messages | `tools/check-kernel.sh` |
| Harmful drives whose checksums are all right | `tools/check-disk.sh` |
| **Mistakes put in on purpose.** Each must be caught by a test | `check-kernel.sh`, `check-disk.sh` and `check-net.sh` with `planted`. `check-storage.sh`, `check-usb.sh` and `check-sound.sh` always do it. **Not yet for the loader, the firewall and the driver manager** |
| The same results on the processor and on the card | `check-kernel.sh`, `check-net.sh` and `check-disk.sh` with `gpu` |

**What these tests can't show:** that programs are kept apart on the card, that real hardware behaves like the virtual kind, and whatever we didn't think of. Nobody outside the project has looked yet.

## Keeping our own code safe

- **Fixed versions.** Every Rust package we use is written down with its exact version and hash, in the `Cargo.lock` files. The compilers, NVIDIA's tools and the virtual PCs are not: they come from their makers, and we trust those. The tools we download for checking must have the right hash.
- **Few sources.** Only crates.io and NVIDIA's `cuda-rust`. Anything else fails the check. So does a licence nobody has looked at.
- **Known holes** are looked up at every change and every night. What to do when one is found is in [github.md](github.md#when-a-check-fails).
- **Passwords and keys** are looked for in every version of every file, and GitHub refuses an upload that holds one it knows.
- **Builds that can be repeated.** The loader and the signing tool come out the same in any folder at any time, so anyone can compare. We tested it on one PC only, and `tools/check-repeatable.sh` has to be started by hand. The desktop doesn't yet: see [boot.md](boot.md#testing-it).
- **Only what passed the checks gets into `main`,** and its history can't be rewritten. Only the owner can switch those rules off.

## The signing keys

Whoever holds them can make an OS that every chos PC starts. **There is no real key yet.** The tests make their own and throw them away.

Before the first real key is made, the owner has to decide where it lives. Our advice:

- Two USB sticks that are never left in a PC, in two different places. **Encrypt them, with a Linux file system:** the key file has no password and holds both signing keys, so whoever finds a stick could sign. The signing tool usually refuses a key on a stick formatted for Windows, because others could read it.
- Sign on a PC without a network.
- Never put a key on GitHub, in a project folder, or in a backup that goes online. The signing tool refuses a project folder. **No scanner would notice a key of ours on GitHub:** it is 64 random bytes and looks like nothing.

The loader has room for four keys, so a key can be replaced: [boot.md](boot.md#the-signed-os-image) says how.

**If a key is stolen:** build a loader that doesn't know it and allows only newer versions, sign the OS with the new key, and tell everyone. A PC that still has the old loader stays in danger until it is updated.

## When somebody reports a hole

This is for the owner, and whoever helps.

1. **It arrives** under [Security, Advisories](https://github.com/chrisholloway5/chos/security/advisories), marked Triage. Only you and the reporter can see it. Say that you got it. If it is real, press **Accept and open as draft**. It stays private.
2. **See it happen.** Write a test that fails because of it. If you can't make it happen, ask for more.
3. **Judge how bad it is,** with the table below.
4. **Fix it out of sight.** The advisory has a button, **Start a temporary private fork**, for a private copy of the project. Put the fix there in one pull request. Checks don't run there, and the rules for `main` don't stop a bad merge. So run `./check.sh` and `tools/check-security.sh` yourself. Look for the same mistake elsewhere.
5. **Merge, then publish at once.** Merge in the advisory first: publishing deletes the private copy. From the merge on, everyone can see the fix, so publish the advisory right after it. Say what was wrong, since when, what people should do, and who found it, if they agree.
6. **Learn from it.** The test stays. If the mistake belongs to a kind that the planted mistakes don't cover, add one. If a page here said something untrue, correct it.

| How bad | Means | Do |
|---|---|---|
| **Critical** | Somebody else can take over a PC, or start an OS we didn't sign | Drop everything else |
| **High** | A program reaches what it wasn't given, or saved files are lost | Next thing to do |
| **Medium** | Somebody can stop the PC or a service from working | Before the next version |
| **Low** | Needs something unlikely, or helps only together with another hole | With the normal work |

How quickly fixes must come once people use chos is [still to be decided](forgotten.md#the-five-that-matter-most).

**If a password or key gets onto GitHub:** make it useless first, where it was issued. Deleting it from the code is not enough, because copies and old versions remain.

## Still to do

| What | When |
|---|---|
| Show that programs can be kept apart on the card, also without NVIDIA's driver | Phase 3 |
| Limit the card with the IOMMU | Phase 5 |
| Limit other devices with the IOMMU | No phase yet |
| Decide on Secure Boot, and on a version number that can only go up | Before Phase 5 |
| Decide where the signing keys live | Before the first real key |
| Connect the security chip as a source of random numbers | Phase 5 |
| Passwords, and encryption of the drive | Phase 6 |
| Signed updates | Phase 7 |
| A review by outside experts | Before anyone relies on chos |
