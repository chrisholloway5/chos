# Best of every system

What chos takes from other systems, what is on trial, and what we left out. Checked on 18 December 2026.

**These are goals,** and the numbers are ours. chos is not the best at anything yet. Nothing here delays the two biggest steps in the [roadmap](../roadmap.md), Phases 3 and 5. **Now** means we can build and test it before real hardware. The number is the phase where it becomes real.

## What would set chos apart

| Goal | Elsewhere today | We may claim it when |
|---|---|---|
| **1. Undo a bad update, program or setting,** and keep your newer files | Windows' newest restore covers [72 hours and takes your files back too](https://learn.microsoft.com/en-us/windows/configuration/point-in-time-restore). NixOS, a Linux system, already [undoes system changes](https://nixos.org/manual/nixos/stable/#sec-rollback) | 50 of 50 bad changes are undone with no file lost, and 1,000 simulated power cuts lose no saved file |
| **2. Programs reach only what you hand them** | On PCs, [Qubes OS](https://doc.qubes-os.org/en/latest/introduction/getting-started.html) keeps programs apart, but you organise the boxes yourself | 100 hostile test programs reach nothing extra, and a normal day needs 5 prompts or fewer |
| **3. A crash costs seconds, not your work** | After a freeze you restart the PC. A Mac can then [reopen your programs](https://support.apple.com/en-us/102318). Linux's GNOME desktop [can't yet](https://lwn.net/Articles/1083750/) | 95 of 100 forced crashes recover without a reboot, and chos programs reopen within 10 seconds, losing 15 seconds of work at most |
| **4. Find words inside your files, at once** | Windows already [lists the words in text files](https://support.microsoft.com/en-us/topic/da061c83-af6b-095c-0f7a-4dfecda4d15a), and [its search is getting faster](https://support.microsoft.com/en-us/servicing/os/windows-11/2026/11/kb5132057-windows-11-25h2-26h2-update) | It searches inside a million text files in 0.2 seconds, and beats Windows on the same PC |

Goal 4 is where the graphics card might help most. We haven't measured it, and the processor may turn out just as quick.

## Adopted

| Idea | Taken from | What you get | Phase |
|---|---|---|---|
| Signed OS image | [macOS](https://support.apple.com/guide/security/signed-system-volume-security-secd698747c9/web) | A tampered OS won't start. Two signatures must pass, one built to resist quantum computers. [Both fit](https://www.rfc-editor.org/rfc/rfc10073.html#appendix-A) the space we set aside | **Now**, 5 |
| Disaster simulator | [TigerBeetle](https://tigerbeetle.com/blog/2026-08-20-protocol-aware-dst) | Crashes are rehearsed over and over, and any failure can be replayed | **Now**, 2 |
| Builds anyone can repeat | [Debian](https://lwn.net/Articles/1072314/), since May 2026 | The same code always makes the same OS image, so secret changes show up | **Now** |
| Every button described in words | [AccessKit](https://github.com/AccessKit/accesskit), a free toolkit | Screen readers can use the desktop. Very hard to add later | **Now**, 9 |
| Restarts that know when to stop | [Erlang](https://www.erlang.org/doc/system/sup_princ.html) | A broken service is restarted a few times, then reported | **Now**, 4 |
| Settings in one plain file | [NixOS](https://nixos.org/manual/nixos/stable/#sec-changing-config) | Copy your set-up to a new PC. The Settings app writes the file for you | **Now**, 9 |
| One box that finds and does things | [macOS](https://support.apple.com/guide/mac-help/find-what-you-need-with-spotlight-mchlp1008/mac) | One shortcut for programs, files, settings and actions. Pressing Space previews a file | **Now**, 9 |
| Separate desktops for each screen, and live progress | [KDE](https://kde.org/announcements/plasma/6/6.7.0/), [Android](https://developer.android.com/design/ui/mobile/guides/home-screen/live-updates) | Switch projects on one screen only. See copies and timers on the taskbar, never adverts | **Now**, 9 |
| Choosing is the permission | Android: [picker](https://developer.android.com/training/data-storage/shared/photo-picker), [one-time access](https://developer.android.com/training/permissions/requesting) | The program gets only the file you pick. Camera access can be "only this time" | **Now**, 8 |
| Thin layer around NVIDIA's messages | [Nova, a new Linux driver](https://lpc.events/event/20/contributions/2346/attachments/2154/4758/Nova%20%E2%80%94%20Building%20an%20NVIDIA%20GPU%20Driver%20in%20Rust%20Upstream.pdf) | New NVIDIA firmware breaks less. NVIDIA plans a stable version, with no firm date | 5 |
| File history and damage checks | [macOS](https://support.apple.com/en-us/102154), [ZFS](https://docs.freebsd.org/en/books/handbook/zfs/) | Hourly older versions. Damage is found, and repaired if there is a second copy | 6 |
| Folders that fill themselves | [Haiku](https://www.haiku-os.org/docs/userguide/en/queries.html) | One file shows under both "Invoices" and "This month" | 6 |
| Security key login | [Linux](https://www.freedesktop.org/software/systemd/man/latest/systemd-cryptenroll.html) | A USB key unlocks an encrypted drive, with a recovery code as a spare | 6 |
| Quantum-safe connections | [Internet standard](https://www.rfc-editor.org/rfc/rfc10024.html) | Traffic recorded today should stay private later | 6, 10 |
| Restore points with automatic fallback | [NixOS](https://nixos.org/manual/nixos/stable/release-notes) | A version that won't start gives way to the last good one | 7 |
| Throwaway boxes | [Qubes OS](https://doc.qubes-os.org/en/latest/user/how-to-guides/how-to-use-disposables.html) | Open a strange attachment in a virtual PC that is then deleted | 8 |

- **Build first:** the signature, the simulator, the button descriptions and a trial of the safety check below.
- **Decide before Phase 5:** Secure Boot, the PC's own check on the loader. Without it, someone who swaps the loader can skip our signatures.
- **Decide before Phase 6:** drive encryption, and a drive layout that keeps the system apart from your files, with old versions, damage checks and labels. All are hard to add later.

## Bleeding edge, on trial

| New technology | Phase | Must pass | If it fails |
|---|---|---|---|
| [Mathematical safety check](https://nvidia.github.io/cuda-rust/cuda-oxide/gpu-safety/verified-kernels.html) of our GPU code. Early preview. Checks memory use, not whether answers are right | **Now**, 2 | Accepts our queue and handle code, and catches 20 of 20 planted bugs | Tests and the simulator, which we keep anyway |
| [Software fences](https://arxiv.org/abs/2401.09290) between programs in video memory, if the card can't separate them | 3, if needed | No leaks in a million attempts, and under 10% slower | The AMD fallback in the roadmap |
| Guaranteed screen time, by [cutting up long jobs](https://arxiv.org/abs/2611.08720). Programs must be built for it | 4, 6 | 99.9% of screen updates on time in a fully busy hour | Keep part of the card for the desktop. So far that has needed NVIDIA's driver |
| [File system run by the GPU](https://par.nsf.gov/servlets/purl/10635794). Shown in research on an older card, with NVIDIA's driver | 6 | Beats the processor on large batches, and loses nothing in 1,000 power cuts. So far it loses nothing in simulated cuts, but [is about 13 times slower](files.md#speed) | The processor does this work, and we change the roadmap |
| Private AI: search by meaning, and [dictation](https://huggingface.co/mistralai/Voxtral-Mini-4B-Realtime-2602). Needs our own AI engine | After 9 | Right file in the top 5 for 90 of 100 questions. Nothing leaves the PC. Desktop stays smooth | Ordinary search, and dictation on the processor |
| AI helper that acts for you, [limited by permissions](https://arxiv.org/abs/2503.18813) | After 9 | 200 hidden-instruction attacks reach nothing extra. Asks before sending, paying or deleting | No AI helper |

## Looked good, but not taken

| Idea | Why not |
|---|---|
| Confidential computing | NVIDIA lists only the [Server Edition](https://docs.nvidia.com/confidential-computing/release-notes/r595-trd1) of your card |
| Splitting the card in hardware | Your card [supports it, as MIG](https://docs.nvidia.com/datacenter/tesla/mig-user-guide/latest/deployment-considerations.html), but the parts can't show a picture, and it needs Linux and NVIDIA's driver |
| CHERI chips | This year's is a small [250 MHz chip on a test board](https://cheriot.org/silicon/2026/03/04/cheriot-first-silicon.html). We found none for desktops or graphics cards, so we follow the rules in software |
| Mathematical proof of the whole OS | Even with AI helpers, a tiny 6,657-line OS took [1.6 million lines and 102 days](https://people.csail.mit.edu/nickolai/papers/kaashoek-machcsl.pdf). We prove small, vital parts |
| The newest [network-flow method](https://arxiv.org/abs/2203.00671), for spreading work over a cluster | Almost as fast as theory allows, on very large networks. The one [partial version](https://arxiv.org/abs/2407.10034) we found says it was never designed to be fast in practice. Older flow methods already [place work on over 10,000 machines in under a second](https://www.usenix.org/conference/osdi16/technical-sessions/presentation/gog) |
| Fast cluster link over a USB4 cable | Apple offers it [between Macs only](https://developer.apple.com/documentation/technotes/tn3205-low-latency-communication-with-rdma-over-thunderbolt). On Linux it is a [proof of concept](https://blog.hellas.ai/blog/thunderbolt-ibverbs/5-closing/) |

## The rule for new technology

1. **It goes in behind a switch,** and the older way stays ready. AI features start switched off.
2. **It must beat what it replaces in a measurement** on this PC. A maker's claim doesn't count.
3. **Nothing new is trusted alone for security or your files.** So the OS needs two signatures: one [free version of the new kind](https://docs.rs/ml-dsa/latest/ml_dsa/) has never had an outside check.
4. **If it fails its test, it comes out,** and this page says so.
