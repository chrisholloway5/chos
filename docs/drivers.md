# Drivers

A driver is the program that knows how to talk to one device. This page covers how chos manages them: what Device Manager does in Windows, and modules do in Linux. The code is in [`drivers/`](../drivers/src).

**Nothing drives real hardware yet.** What exists is the part that decides: which driver a device gets, what that driver may touch, and what happens when it fails. It has been tested with recorded and made-up devices, on the processor and on the GPU. The drivers themselves come in Phase 6.

## How it works

1. **Each device gets its own driver program,** outside the kernel. If it crashes, it is started again. The rest keeps running, except devices that hang on it: if the driver of a USB controller crashes, whatever is plugged in there drops out for a moment.
2. **The best match wins.** A driver made for exactly your device beats one for that kind of device. If two match equally well, the one installed first stays.
3. **A driver must be signed by a maker you trust, and you must approve that version.** The file is checked again in memory before every start. A changed file never runs.
4. **A driver can only touch its own device,** plus a piece of memory to share with it. It is never given memory of the kernel, the NVIDIA card or another driver. Some devices can't be kept apart from each other, though: see below.
5. **A bad update undoes itself.** If a new version doesn't start, or fails three times within ten minutes, the old one comes back. Once a version has worked for ten minutes in a row, it counts as good and is no longer undone by itself. You can still go back by hand.

A device without a driver is still listed, with its ids, what kind of device it is, and the reason.

## What is safer than in Windows and Linux

- Most of their drivers run inside the kernel, where one mistake can stop the whole PC. Ours don't.
- If the PC can't limit which memory a device reaches, chos says so and won't start its driver unless you allow it. This limit needs the IOMMU, a part of the processor. So far it is only planned for the NVIDIA card, in Phase 5.
- A device that lies about itself, or claims another device's memory, gets no driver.

**Windows `.sys` and Linux `.ko` drivers won't load.** They only work inside their own kernel. [hardware.md](hardware.md) suggests running Linux's drivers in a small Linux beside chos. That isn't built, and Windows drivers stay out.

## What this PC needs in Phase 6

| Device | Chip | What we can learn from |
|---|---|---|
| Two NVMe drives | Micron/Crucial `c0a9:542b` | [Public standard](https://nvmexpress.org/specifications/), [Linux driver](https://github.com/torvalds/linux/tree/master/drivers/nvme/host) |
| USB | AMD `1022:43fd`, `15b6`, `15b7`, `15b8`; ASMedia `1b21:2426` | [Public standard (xHCI)](https://www.intel.com/content/www/us/en/content-details/868296/extensible-host-controller-interface-for-universal-serial-bus-xhci-requirements-specification-r2-0.html), [Linux driver](https://github.com/torvalds/linux/tree/master/drivers/usb/host) |
| Keyboard and mouse | Any USB model | [Public standard (HID)](https://www.usb.org/document-library/device-class-definition-hid-111) |
| Sound on the board | Realtek, connected by USB, `0db0:e5c3` | [Public standard](https://www.usb.org/document-library/audio-devices-rev-20-and-adopters-agreement), [Linux driver](https://github.com/torvalds/linux/tree/master/sound/usb) |
| Wired network, 10 Gbit | Marvell AQtion `1d6a:94c0` | [Linux driver](https://github.com/torvalds/linux/tree/master/drivers/net/ethernet/aquantia/atlantic) |
| Wired network, 5 Gbit | Realtek `10ec:8126` | [Linux driver](https://github.com/torvalds/linux/blob/master/drivers/net/ethernet/realtek/r8169_main.c) |
| Wi-Fi 7 | Qualcomm FastConnect 7800 `17cb:1107` | [Linux driver](https://github.com/torvalds/linux/tree/master/drivers/net/wireless/ath/ath12k). Also needs closed firmware from Qualcomm |
| Bluetooth | Same Qualcomm chip, `0489:e10a` | [Linux driver](https://github.com/torvalds/linux/blob/v6.18/drivers/bluetooth/btusb.c). Also needs closed firmware |
| SATA | AMD `1022:43f6` | [Public standard (AHCI)](https://www.intel.com/content/www/us/en/io/serial-ata/serial-ata-ahci-spec-rev1-3-1.html) |
| Built-in graphics | AMD `1002:13c0` | [Linux driver](https://docs.kernel.org/gpu/amdgpu/index.html), one of the largest there is |

NVMe, USB and SATA follow public standards, so one driver covers many models. Wi-Fi is the hardest. The order, and what can be tested in a virtual PC first, are in [hardware.md](hardware.md).

Linux drivers are mostly under the GPL licence. We can learn from them, but copying code from them would put chos under the same licence.

## Still missing

- Installed drivers and your choices are forgotten at a restart, because there is no file system yet.
- **Some devices can only be limited together, as a group.** Their drivers could then read and change the memory each shares with its own device. chos shows this for each device, but doesn't ask you first. We don't know yet which devices on this PC are in one group, because Windows doesn't show it.
- A device that is unplugged, or that unplugs itself, comes back turned on, even if you had turned it off.
- A driver can reach its device's own interrupt table, if that lies in the device's memory. The IOMMU has to limit what a driver can do with it.
