# Feature list

What people use in Windows and Linux, and how chos gets each one. Facts were checked on 18 December 2026.

**No new OS matches every feature of two systems with more than 30 years of work behind them, and chos won't either.** Our route has two parts:

1. **Build** the parts you see and touch: the desktop, files, settings, security and recovery.
2. **Run** existing Windows and Linux programs for the rest, through the program runner.

Some things [can't be done at all](#what-cant-be-done), and many everyday features [have no phase yet](#features-with-no-phase-yet).

## Built so far

This is where things stood at the end of Phase 0. The [roadmap](../roadmap.md) has the latest. Nothing here is a feature you can use yet. Everything else on this page is planned, not built.

| Part | Status |
|---|---|
| Message formats | Fixed as version 1. Its tests pass |
| Boot loader | Starts in a virtual PC and prints one line. It doesn't load an OS yet |
| OS on the GPU | Answers one system call, `Nop`, which does nothing. A million requests came back correct |

## How to read the tables

- **Built:** we write it.
- **Runner:** an existing Windows or Linux program does it, inside the program runner.
- **No:** it can't be done, or we don't plan to.
- **Never:** chos won't do this itself. Some rows have a possible way round, listed under [what can't be done](#what-cant-be-done).
- **Phase:** the step in the [roadmap](../roadmap.md) that covers it. **None yet** means the roadmap doesn't mention it.
- **Linux:** what a full desktop such as Ubuntu or Fedora offers. Smaller versions have less.

## Start-up and updates

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Start from power-on | Yes | Yes | Built. The loader copies the OS from the drive to video memory | 1, 5 |
| Install from a USB stick | Yes | Yes | Built. Must refuse any drive you haven't approved | None yet |
| Share a PC with Windows | Yes | Yes | Built. chos gets its own drive, and you pick at power-on | 5 |
| Shut down and restart cleanly | Yes | Yes | Built. Saves everything first | 6 |
| Sleep and hibernate | Yes | [Yes](https://docs.kernel.org/admin-guide/pm/sleep-states.html) | Built, and hard. The OS lives in video memory, which [may not survive sleep unless saved](https://download.nvidia.com/XFree86/Linux-x86_64/580.95.05/README/powermanagement.html) | None yet |
| Updates that can be undone | Yes | Some versions | Built. Two full copies, so a bad update starts the old one | 7 |
| Finding and downloading updates | Yes | Yes | Built. Each update must be signed | None yet |
| Updates without a restart | [Some business licences](https://learn.microsoft.com/windows/deployment/windows-autopatch/manage/windows-autopatch-hotpatch-updates) | [Small kernel fixes](https://docs.kernel.org/livepatch/livepatch.html) | Built, in part. Services restart one at a time; a new kernel still needs a restart | 4, 7 |
| Secure Boot | Yes | Yes, on major versions | Built, using your own key. To start on other PCs unchanged, we'd need [Microsoft's signature](https://techcommunity.microsoft.com/blog/hardware-dev-center/updated-microsoft-uefi-signing-requirements/1062916). Open source can use a [public review](https://github.com/rhboot/shim-review), which checks for a legal organization | None yet |

## Desktop

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Taskbar, start menu, tray, window snapping and Alt+Tab | Yes | Yes | Built. Drawn by the GPU | 9 |
| Settings app | Yes | Yes | Built | 9 |
| Copy and paste between programs | Yes | Yes | Built. Includes programs in the runner | 8 |
| Notifications | Yes | Yes | Built | None yet |
| Search for programs, files and settings | Yes | Yes | Built | None yet |
| Task Manager | Yes | Yes | Built. Shows GPU and processor work | None yet |
| Several screens and virtual desktops | Yes | Yes | Built | None yet |
| Scaling for sharp screens | Yes | [Yes](https://release.gnome.org/50/) | Built | None yet |
| HDR colour and smooth motion (variable refresh rate) | Yes | Yes, newer: [HDR](https://release.gnome.org/48/), [smooth motion](https://release.gnome.org/50/) | Built, late. Our first screen output is the simplest one that works | None yet |
| Screenshots and screen recording | Yes | Yes | Built | None yet |
| Dark mode, themes and wallpaper | Yes | Yes | Built, with our own artwork | None yet |
| Night light, screen off and power saving | Yes | Yes | Built | None yet |
| Link to your phone | [Yes](https://support.microsoft.com/en-us/phone-link) | [Yes, with an added program](https://kdeconnect.kde.org/) | Runner, to be tested | None yet |

## Files and storage

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Save and open files | Yes | Yes | Built. The file system runs on the GPU | 6 |
| File manager | Yes | Yes | Built | 9 |
| File permissions | Yes | Yes | Built, Linux-style | 4 |
| Recycle bin | Yes | Yes | Built | None yet |
| ZIP files | Yes | Yes | Built | None yet |
| Format, check and repair drives | Yes | Yes | Built. Same rule: only drives you approve | None yet |
| Use the drive when memory is full | [Yes](https://learn.microsoft.com/troubleshoot/windows-client/performance/introduction-to-the-page-file) | [Yes](https://docs.kernel.org/admin-guide/mm/concepts.html) | Built. Video memory could spill into ordinary RAM first | None yet |
| USB sticks and external drives | Yes | Yes | Built | None yet |
| Read Windows drives (NTFS) | Yes | [Yes](https://docs.kernel.org/filesystems/ntfs3.html) | Runner, read-only at first | None yet |
| Backup | Yes, to [another drive](https://support.microsoft.com/en-us/windows/backup-and-restore-with-file-history-7bf065bf-f1ea-0a78-c1cf-7dcf51cc8bfc) or [OneDrive](https://support.microsoft.com/en-us/windows/back-up-and-restore-with-windows-backup-87a81f8a-78fa-456e-b521-ac0560e32338) | Yes, many tools | Built. Copies to a second drive | None yet |
| Go back to an earlier state | [Yes. The whole system for up to 3 days, system settings for longer](https://learn.microsoft.com/windows/configuration/point-in-time-restore) | [Some versions](https://btrfs.readthedocs.io/en/latest/Subvolumes.html) | Built, into the file system | None yet |
| Several drives acting as one | Yes | Yes | Built | None yet |
| Cloud storage | Yes, OneDrive built in | Yes, varies by service | Runner, or in a browser | 8 |

## Programs and games

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Web browser | Yes | Yes | Runner. Linux versions of the usual browsers | 8 |
| Email and calendar | Yes | Yes | Runner, or in a browser | 8 |
| Office documents | Yes | Yes | Runner. LibreOffice, or Office in a browser. Desktop Microsoft Office is not promised | 8 |
| Windows programs | Yes | Many, through Wine | Runner, through Wine and Proton. Target: 7 of your 10 | 8 |
| Linux programs | [Yes, through WSL](https://learn.microsoft.com/windows/wsl/tutorials/gui-apps) | Yes | Runner. Target: all 10 of yours | 8 |
| Text editor and image viewer | Yes | Yes | Built | 9 |
| Music and video | Yes | Yes | Runner. Getting the sound out has no phase | 8 |
| App store, and installing by command | Yes | Yes | Built, as one list for all kinds of program. Includes updating and removing them | None yet |
| Choose default and start-up programs | Yes | Yes | Built | None yet |
| Simple and older games | Yes | Many, through Proton | Runner. No NVIDIA 3D at first | 8 |
| Demanding 3D games | Yes | Many, through Proton | No, not at first. Needs a very large graphics driver | None yet |
| Games with lighter anti-cheat (Easy Anti-Cheat, BattlEye) | Yes | [Only if the game's maker turns it on](https://partner.steamgames.com/doc/steamhardware/proton) | Runner. Not tested inside a virtual machine, and most will need 3D too | 8 |
| Games with kernel-level anti-cheat | Yes | [No](https://partner.steamgames.com/doc/steamhardware/proton) | No. The anti-cheat needs the real Windows kernel | Never |
| Netflix and similar, up to 1080p | Yes | [Yes, not guaranteed](https://help.netflix.com/en/node/30081) | Runner, in a Linux browser | 8 |
| Netflix and similar in 4K | [Yes, on suitable PCs](https://help.netflix.com/en/node/30081) | [No](https://help.netflix.com/en/node/30081) | No. Needs locked-down, certified hardware and software | Never |

## Devices

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Keyboard and mouse | Yes | Yes | Built | 6 |
| Speakers and headphones (wired) | Yes | Yes | Built | 6 |
| Webcam and microphone | Yes | Yes | Built, starting with common USB models | None yet |
| Bluetooth | Yes | [Yes](https://github.com/bluez/bluez) | Runner. Linux's drivers, if we can hand it the device safely | None yet |
| Printing and scanning | [Yes, moving to driver-free](https://learn.microsoft.com/windows-hardware/drivers/print/end-of-servicing-plan-for-third-party-printer-drivers-on-windows) | [Yes, moving to driver-free](https://openprinting.github.io/cups/drivers.html) | Runner. Linux's printing system, for driver-free models | None yet |
| Game controllers, touchscreens and pens | Yes | Yes | Built | None yet |
| Laptops: battery, lid and touchpad | Yes | Yes | No plan. chos is being built for one desktop PC | None yet |
| Works with almost any hardware | Yes | Mostly | No. We support this PC first, then add devices one by one | Never |
| Devices that need their own Windows driver | Yes | Sometimes, with a Linux driver | No. Those drivers are written for Windows | Never |

## Network

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Wired network and internet | Yes | Yes | Built | 6 |
| Wi-Fi | Yes | [Yes, most cards](https://wireless.docs.kernel.org/) | Runner. Linux's drivers, if we can hand it the card safely | None yet |
| Firewall | Yes | Yes | Built. Blocks incoming connections by default | None yet |
| VPN | Yes | Yes | Built or Runner, to be decided | None yet |
| Shared folders with other PCs | Yes | [Yes](https://www.samba.org/) | Runner | None yet |
| Control this PC from another one | Yes. [Remote Desktop](https://learn.microsoft.com/windows-server/remote/remote-desktop-services/remotepc/remote-desktop-allow-access) not on Home, [Quick Assist](https://learn.microsoft.com/windows/client-management/client-tools/quick-assist) with someone at the PC | [Yes](https://release.gnome.org/50/) | Built, by screen or command line | None yet |

## Security

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Programs can't read each other's memory | Yes | Yes | Built, but unproven on this card without NVIDIA's driver | 3, 5 |
| Programs start with no access | Some programs only | Some programs only | Built, for every program. Access comes only through handles | 2 |
| One program can't use up all the memory | [If a limit is set](https://learn.microsoft.com/windows/win32/procthread/job-objects) | [If a limit is set](https://docs.kernel.org/admin-guide/cgroup-v2.html) | Built, with a limit for every program | 4 |
| Devices can't read all of memory | Yes, on suitable PCs | Yes, on suitable PCs | Built for the graphics card, using the PC's IOMMU. Other devices have no phase | 5 |
| Permission prompts (camera, files, location) | Yes, some programs | Yes, some programs | Built, on top of handles | None yet |
| Drive encryption | [Yes](https://learn.microsoft.com/windows/security/operating-system-security/data-protection/bitlocker/) | Yes, usually chosen at install | Built | None yet |
| Antivirus | Yes, built in | Optional | Runner for scanning files. Limiting each program comes first | None yet |
| Safe place to store passwords | Yes | Yes | Built for the system. Runner for password managers | None yet |

## Accounts

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Log in with a password | Yes | Yes | Built | 6 |
| Lock screen and several users | Yes | Yes | Built | None yet |
| Fingerprint, face or PIN | Yes | Fingerprint on some PCs | Built, starting with a PIN | None yet |
| Passkeys for websites | Yes | [Partly. Built-in support is in progress](https://archive.fosdem.org/2026/schedule/event/838A8N-credentials-for-linux-bringing-passkeys-to-linux/) | Runner, with a security key | None yet |
| Parental controls | Yes | [Yes, newer](https://release.gnome.org/50/) | Built | None yet |
| Active Directory: join a work network and log in with a work account | Yes, Pro and above | Yes, with added programs | Runner for the network side, built for the login screen. [Designed](work-network.md), not built. Entra ID may be possible | 8 |
| Work rules pushed to the PC (Group Policy, Intune) | Yes | Partly | Partly at best. [Designed](work-network.md), not built | 8 |

## Accessibility and languages

A screen reader can't read pixels. The desktop has to describe every button and label as text from its first version, because adding that later is much harder.

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Screen reader and braille | Yes, Narrator | Yes, [Orca](https://help.gnome.org/orca/) | Built for our desktop. Must also read programs in the runner | None yet |
| Full keyboard use, sticky keys and on-screen keyboard | Yes | Yes | Built | None yet |
| Magnifier, text size, high contrast | Yes | Yes | Built | None yet |
| Dictation, voice control and live captions | Yes | Limited. [Ubuntu is adding dictation](https://discourse.ubuntu.com/t/introducing-myna-speech-to-text-for-ubuntu-desktop/84251) | Built or Runner, to be decided | None yet |
| Your language: menus, keyboard layouts and accents | Yes | Yes | Built. English first | None yet |
| Typing Chinese, Japanese and Korean | Yes | [Yes](https://github.com/ibus/ibus/wiki) | Runner for its programs. Our desktop needs its own | None yet |
| Arabic, Hebrew, emoji and all scripts | Yes | Yes | Built, into how we draw text | None yet |
| Time zones, dates and automatic clock | Yes | Yes | Built | None yet |

## Command line

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Command line and terminal window | Yes | Yes | Built. The window comes with the desktop | 6, 9 |
| Linux commands and scripts | Yes, through WSL | Yes | Runner. [PowerShell](https://learn.microsoft.com/powershell/scripting/install/install-powershell-on-linux) runs there too | 8 |
| Run tasks on a schedule | Yes | Yes | Built | None yet |

## Developer tools

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Programming languages, editors and Git | Yes | Yes | Runner | 8 |
| NVIDIA's AI and CUDA tools | Yes | Yes | No. Running them [needs NVIDIA's driver](https://docs.nvidia.com/cuda/cuda-installation-guide-linux/), which chos removes | Never |
| Write and debug programs for this OS | Yes | Yes | Built. Needs a kit, samples and a guide | None yet |
| Virtual machines | Yes, [Pro for Hyper-V](https://learn.microsoft.com/windows/whats-new/windows-11-requirements) | Yes | Built. The runner is one, but you can't make your own | None yet |

## Servers and containers

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Websites, databases and Linux containers | Yes, some through WSL | Yes | Runner | 8 |
| Windows containers | [Yes, not on Home](https://learn.microsoft.com/virtualization/windowscontainers/deploy-containers/system-requirements) | No | No. They need the Windows kernel | Never |
| Services that run with nobody logged in | Yes | Yes | Built for chos services. Not yet for ones in the runner | 4 |

## Self-healing

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Restart a crashed service or driver | Services yes, drivers some | Services yes, drivers some | Built. Drivers sit outside the kernel | 4 |
| Recover when the OS itself freezes | By restarting the PC | By restarting the PC | Built. The helper restarts the OS from saved state, without a reboot | 7 |
| Repair a PC that won't start | [Yes](https://learn.microsoft.com/windows/configuration/quick-machine-recovery/) | Varies, often by hand | Built. Goes back to the previous copy | 7 |
| Reset to new, keeping your files | Yes | Rarely | Built | None yet |
| Crash reports you can read | Yes, technical | Yes, technical | Built, in plain words, and kept on the PC | None yet |

## Cluster

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| Several PCs share one job | With added software | With added software | Built in, for GPU and processor work | 10 |
| Work moves when a PC fails | [Windows Server](https://learn.microsoft.com/windows-server/failover-clustering/failover-clustering-overview) | [With added software](https://clusterlabs.org/) | Built in | 10 |
| Encrypted messages between PCs | Depends on setup | Depends on setup | Built in, always on | 10 |
| Any program runs faster on more PCs | No | No | No. A program must be written to share its work | Never |

## What neither has

These are goals. None is finished.

| Feature | Windows | Linux | How chos gets it | Phase |
|---|---|---|---|---|
| The kernel runs on the graphics card | No | No | Built. We found no published example of a complete one | 2, 3, 5 |
| The desktop is run by the graphics card | No, the card only draws | No, the card only draws | Built | 9 |
| A repeated request is never done twice | Left to each program | Left to each program | Built, into the message format. A program that restarts begins a new list | 2 |
| One kind of program permission across a cluster | No. [Company networks share accounts](https://learn.microsoft.com/windows/security/identity-protection/access-control/access-control), not this | No, the same | Built, into every handle | 10 |

## What can't be done

chos can't do these itself. The ways round are ideas, and **we haven't tested any of them**.

| What | Why | Possible way round |
|---|---|---|
| Games with kernel-level anti-cheat | It loads into the real Windows kernel, which chos doesn't have. Proton, which runs Windows games on Linux, [doesn't support this kind either](https://partner.steamgames.com/doc/steamhardware/proton) | None |
| 4K from Netflix and similar services | Top-quality video needs [protected hardware and a security review](https://learn.microsoft.com/playready/overview/developing-sl3000-products). An open, home-built OS can't offer that | None |
| Windows drivers, and devices that depend on them | They are written to load inside the Windows kernel | A copy of Windows in a window, for some USB devices |
| Windows containers | They share or bring a Windows kernel | A copy of Windows in a window |
| NVIDIA's AI and CUDA tools | Running them needs NVIDIA's driver. It can't share the card with an OS that has replaced it | A second NVIDIA card, given to the runner with NVIDIA's driver |
| Every device ever made | Windows gets drivers from the makers, and Linux has collected its own for decades | None |
| Speeding up any program by adding PCs | The program has to be written to split its work | None |

**Keep Windows for these.** chos goes on its own drive, so both can stay on the PC.

## Features with no phase yet

Each line matches rows marked **None yet** above. The placings are suggestions.

| Where it could go | Features |
|---|---|
| **Decide first**, because it shapes other work | Sleep and hibernate; Use the drive when memory is full; Drive encryption; Secure Boot; Screen reader and braille; Arabic, Hebrew, emoji and all scripts |
| **Phase 6:** devices and files | USB sticks and external drives; Webcam and microphone; Wi-Fi; Bluetooth; Firewall; Time zones, dates and automatic clock; Go back to an earlier state |
| **Phase 7:** recovery and updates | Install from a USB stick; Finding and downloading updates; Backup; Reset to new, keeping your files; Crash reports you can read; Format, check and repair drives |
| **Phase 8:** programs | App store, and installing by command; Choose default and start-up programs; Printing and scanning; Game controllers, touchscreens and pens; Read Windows drives (NTFS); Shared folders with other PCs; VPN; Antivirus; Passkeys for websites; Demanding 3D games |
| **Phase 9:** the desktop | Notifications; Search for programs, files and settings; Task Manager; Recycle bin; ZIP files; Dark mode, themes and wallpaper; Lock screen and several users; Permission prompts (camera, files, location); Safe place to store passwords; Several screens and virtual desktops; Scaling for sharp screens; Screenshots and screen recording; Full keyboard use, sticky keys and on-screen keyboard; Magnifier, text size, high contrast; Your language: menus, keyboard layouts and accents; Typing Chinese, Japanese and Korean |
| **After Phase 9** | HDR colour and smooth motion (variable refresh rate); Night light, screen off and power saving; Link to your phone; Fingerprint, face or PIN; Parental controls; Dictation, voice control and live captions; Control this PC from another one; Several drives acting as one; Run tasks on a schedule; Write and debug programs for this OS; Virtual machines |
| **Probably never** | Laptops: battery, lid and touchpad |

### Four gaps that matter most

1. **The runner has no sound, printer, camera or microphone link.** Phase 8 connects files, windows and the clipboard only. Without sound and a microphone, video calls and films won't work.
2. **Wi-Fi and Bluetooth need a decision.** Writing our own drivers would take a long time. The shortcut is to let the runner's Linux drive them, but Linux hands devices over [in groups](https://docs.kernel.org/driver-api/vfio.html), so we must first check how this PC groups them.
3. **3D for programs may have another route.** This PC also has AMD graphics built into the processor. The runner might be able to use them for lighter 3D. We haven't tested this.
4. **A real copy of Windows could run in a window.** If you could make your own virtual machines, one could hold Windows, with its own licence. That might cover desktop Microsoft Office. It might also cover Windows containers and some USB devices, though [QEMU](https://www.qemu.org/docs/master/system/devices/usb.html), a common virtual machine program, calls USB sharing experimental and says webcams don't work. It wouldn't help with demanding games. We haven't tested this either.

## Corrections, 18 December 2026

A second check against the makers' own pages changed these:

- **Secure Boot:** an open source loader doesn't always need an outside audit. There is a public review instead.
- **Windows backup:** it can also save to another drive, not only OneDrive.
- **Going back to an earlier state:** the 3-day limit covers the whole-system copy only. System Restore can keep system settings longer.
- **Remote control:** Windows Home can be controlled through Quick Assist, with someone at the PC.
- **Anti-cheat:** only the kernel kind is ruled out. Easy Anti-Cheat and BattlEye can work on Linux if the game's maker allows it.
- **CUDA, Windows containers and Windows-only devices:** chos can't do these itself, but there may be ways round.
- **Memory protection from devices:** Phase 5 covers the graphics card only.
- **Permissions across a cluster:** Windows networks do share accounts, so the claim is now narrower.
- **HDR on Linux:** the link now goes to the release that added it.
- **Added:** 10 missing rows, from clean shutdown to ZIP files.
