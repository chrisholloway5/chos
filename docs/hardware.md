# Hardware: how chos reaches your devices

A plan, checked on 18 December 2026. **No chos driver runs a real device yet.**

Drivers come with chos, so you don't hunt for them. They run outside the kernel, the small core that enforces the rules, because the plan asks for a lean, secure one. A faulty driver can then be restarted on its own, where a fault inside the kernel could stop the whole PC.

## Three routes

1. **Standard.** One driver for each public standard, which covers most products: [NVMe](https://nvmexpress.org/specifications/) and AHCI drives, [USB](https://www.usb.org/defined-class-codes) (xHCI) with keyboards, mice, storage, sound, webcams and network adapters, [HD Audio](https://www.intel.com/content/www/us/en/standards/high-definition-audio-specification.html), [Bluetooth](https://www.bluetooth.com/specifications/specs/core-specification/) controllers, and [driver-free printing](https://www.pwg.org/ipp/everywhere.html).
2. **Own.** Our own driver for a chosen chip with public information. An openly licensed driver counts, and we credit it.
3. **Driver VM.** A small, separate Linux in a virtual PC (VM) on the processor, controlled by chos. It lends chos Linux's drivers for everything else.

The **program runner** is another Linux VM, for your Windows and Linux programs. [features.md](features.md#devices) still has it running Wi-Fi, Bluetooth and printers. We suggest keeping drivers apart from it, so that a virus in a program doesn't also control your network card.

**Suggested order:** keyboard, mouse, drives, sound and one network cable socket in Phase 6, then USB sticks and webcams. Wi-Fi and everything else that needs the driver VM can't start before Phase 5, and probably comes with Phase 8.

### How the driver VM works

Others do this already. [Qubes OS](https://doc.qubes-os.org/en/latest/user/how-to-guides/how-to-use-pci-devices.html) gives its network cards to one virtual PC and USB to another. Researchers using Xen, a program that runs virtual PCs, [crashed network drivers on purpose and got the network back](https://web.cs.ucla.edu/~tamir/papers/nca09.pdf) by restarting only the driver's VM, in seconds. [Genode](https://genode.org/documentation/release-notes/22.05) runs Linux's Intel Wi-Fi and screen drivers as separate programs, without a whole Linux.

| Question | Answer |
|---|---|
| What must be true first? | The IOMMU, the hardware that limits which memory a device can reach, must be on. Devices come in [groups](https://docs.kernel.org/driver-api/vfio.html), and **a whole group must be handed over together**. Each device must also reset cleanly, and some, like your Wi-Fi, can still fail |
| What does it protect? | A hacked Wi-Fi driver can't read chos's memory. It can still see, change or block network traffic, so that must stay encrypted. If it also ran Bluetooth, it could see everything typed on a Bluetooth keyboard, passwords included |
| What does it cost? | Memory, a slower start, a little speed, and a second system to keep updated. None of it is measured |
| What is missing? | **The program that runs virtual PCs.** Nobody has planned it: see [forgotten.md](forgotten.md), item 1 |

## This PC

"Yes" means a virtual copy of that kind of device exists, so we can test the driver's logic. **Passing there does not prove the real chip works.**

| Part | Chip | Route | Test in a virtual PC now? | Open question |
|---|---|---|---|---|
| Two NVMe drives | Crucial T705 | Standard | Yes | Both hold your files. Real tests need a blank drive, with these two unplugged |
| SATA ports | AMD 43f6 | Standard (AHCI) | Yes | None known |
| USB ports | AMD 15b6, 15b7, 15b8, 43fd; ASMedia 2426 | Standard (xHCI) | Yes | Which ports belong to which controller? |
| USB4 ports | ASMedia 2425 | Not at first | No | Ordinary USB devices should work through the row above. USB4 docks may not |
| 10 Gbit network | Marvell AQC113CS | Own | No, only similar cards | We found no public manual. [OpenBSD's openly licensed driver](https://github.com/openbsd/src/blob/master/sys/dev/pci/if_aq_pci.c) lists this exact chip |
| 5 Gbit network | Realtek RTL8126 | Own | No, only similar cards | No public manual found. [OpenBSD](https://man.openbsd.org/rge) supports it. May need Realtek's firmware file |
| Wi-Fi 7 | Qualcomm FastConnect 7800 | Driver VM | No | **May not work.** See below |
| Bluetooth | The same card, over USB | Standard, or driver VM | No | Needs [Qualcomm's firmware files](https://gitlab.com/kernel-firmware/linux-firmware). Can we pass on this one USB device and not the whole controller? |
| USB sound | Realtek | Standard (USB audio) | Yes | Does it follow the standard fully? |
| Sound on the board and through screens | AMD, NVIDIA HD Audio | Standard | Yes | Sound through a screen also needs that graphics card's display running |
| Processor graphics | AMD Radeon 13c0 | Driver VM, or the program runner, for 3D | No | One owner [got it working in a VM](https://forum.proxmox.com/posts/802557/), but had to restart the whole PC after every 3 to 5 restarts of the VM. It is also our spare screen, so it may be needed elsewhere |
| Main graphics card | NVIDIA RTX PRO 6000 | Own. chos lives on it | No | Phases 3 and 5 of the [roadmap](../roadmap.md) |
| Liquid cooler with a screen | ASUS ROG Ryujin III, over USB | Not at first | No | **Does it cool properly with no ASUS program running?** Linux's notes say the pump [can follow the motherboard](https://docs.kernel.org/hwmon/asus_rog_ryujin.html) instead. Check before Phase 5 |
| Fans and temperature sensors | Not identified yet | Not decided | No | The PC's own firmware normally runs the fans. Check this before Phase 5 too |
| Security chip (TPM) | Version 2.0 | Standard | Not until we add a pretend one | Only the processor can reach it, so the helper, our small program on the processor, must do the asking |

**Your Wi-Fi is the biggest doubt.** With this exact chip, a [Qubes OS user](https://forum.qubes-os.org/t/kernel-7-0-14-qualcomm-wcn785x-wi-fi-7-ath12k-pci-passthrough-fails-qmi-dma-allocation-failed-works-on-bare-metal/42785) found that it works in ordinary Linux but fails in a virtual PC. [Linux changes proposed in September](https://lwn.net/Articles/1097865/) are reported to solve it on a different virtual PC system, but we couldn't confirm that they were accepted. With a related Qualcomm chip, one attempt [restarted the whole PC](https://lists.infradead.org/pipermail/ath12k/2026-May/009231.html), so we'd test it only with your two drives unplugged. The fallbacks are a network cable or a different Wi-Fi card.

**First step:** when Linux starts from the external SSD in Phase 3, list this PC's IOMMU groups. It takes minutes and only reads a list. It shows which devices **can't** be handed over alone. The others still need a real test. The IOMMU may first need switching on in the PC's start-up settings. WSL can't show the groups.

## Other common hardware

| Hardware | Route | Notes |
|---|---|---|
| Intel wired network | Own | Two older kinds can be tested now. The manual for the newer I225 and I226 [is not public](https://community.intel.com/t5/Ethernet-Products/Request-for-I226-Datasheet-and-Related-Documentation/m-p/1676784), but [FreeBSD's openly licensed driver](https://github.com/freebsd/freebsd-src/tree/main/sys/dev/igc) covers them |
| Broadcom and other network cards; server RAID cards; TV and video capture cards | Driver VM | If Linux supports them |
| USB network adapters | Standard | Only those that follow the USB network standard. Others: driver VM |
| Intel, MediaTek and Realtek Wi-Fi | Driver VM | Genode already runs Linux's drivers for Intel and [one MediaTek chip](https://genode.org/documentation/release-notes/26.08) outside its kernel |
| Printers | Standard | Network and USB models with AirPrint or IPP Everywhere. Older ones: Linux's printing system in the program runner, if it knows them |
| Scanners | Standard | Models that work [without a driver](https://github.com/alexpevzner/sane-airscan) (the box says eSCL, AirScan or WSD). Older ones: the program runner |
| Webcams | Standard | Our virtual PC has no webcam, so we need a pretend one |
| Game controllers | Standard | Newer Xbox ones use [Microsoft's published format](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-gipusb/ccd65dff-c522-41a4-a94f-e493024d1cc8) |
| Touchscreens and pens | Standard | USB models. Ones built into laptops: no |
| Security keys, smart card readers, and phones as file storage | Standard | Over USB |
| Fingerprint readers | Not at first | Linux [supports only some models](https://wiki.archlinux.org/title/Fprint). Use a PIN or a security key |
| RAID from the motherboard's settings | No | chos sees separate drives, and must refuse to write to a set it doesn't understand |
| Other NVIDIA cards | Later, one model at a time | chos must run on the card, so each needs its own Phase 3 |
| AMD and Intel graphics cards | Driver VM, for 3D only | chos can't live on them today. If the NVIDIA card fails Phase 3, we consider moving chos to an AMD one |

## What will not be supported

- Anything that works only with its maker's Windows driver.
- Laptops and tablets: batteries, lids and built-in touchpads.
- USB4 and Thunderbolt docks at first, and adapters that send a screen over ordinary USB.
- NVIDIA's CUDA tools, or the NVIDIA card in the driver VM while chos is running on it.
- FireWire, floppy, IDE and other old ports.

Device Manager should name an unsupported device and say why. It should never sit there silently.
