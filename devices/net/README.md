# The wired network, and this PC's two network cards

This crate drives three cards, virtio-net and Intel's 82574 and 82576, and does all of
TCP/IP: ARP, IPv4, IPv6, UDP, TCP, DHCP, DNS, NTP and ping. The same code compiles for the
GPU and for the processor. The cards were only ever tested in QEMU, never on a real chip,
and no frame has gone from a real card to the GPU yet.

`tools/check-net.sh` runs the tests: plain for the quick ones, `long`, `planted` for
mistakes put in on purpose, and `gpu`.

## Our own TCP/IP, and what smoltcp is for

Until 18 December 2026 the open library smoltcp 0.14 did most of TCP/IP. The GPU compiler,
cuda-oxide v0.5.0, refuses it. The smallest examples that fail the same way:

| Rust | What the compiler stops at |
|---|---|
| `u16::from_be_bytes(s[..2].try_into().unwrap())` | the error text inside `unwrap` needs `&dyn Debug` |
| any `&dyn Trait` or function pointer | a call through a pointer |
| `slice_a == slice_b` | `compare_bytes` |
| `[u8; 6] == [u8; 6]` | `raw_eq` |
| `slice.fill(0)` | `write_bytes` |
| a `&str` chosen while running | a pointer to text |

smoltcp reads and writes every field in the first way. A patched copy had changes in 32
files and then stopped in one of its dependencies. Two more things were against it: its
state holds pointers, so it cannot simply stay in video memory, and one thread at a time
has to do everything. So TCP/IP here is our own, written from the RFCs.

smoltcp is now only a partner in the tests (`src/tests/model.rs`), and so is the TCP/IP in
Linux (`src/tests/linux.rs`). Both transfer data with ours in both directions over IPv4
and IPv6, with lost, repeated and late packets, and for smoltcp damaged ones too.

## What TCP does

- The checks on numbers of RFC 9293, with exact numbers for RST as in RFC 5961. The first
  number comes from a clock and a secret hash (RFC 6528), and so do ports. The secrets come
  from outside: see `Secrets`. They must be truly random, and new after a saved state is
  continued (`Network::renew`).
- Waiting times from RFC 6298, with at least 200 ms instead of 1 second. Lost packets are
  found earlier with SACK (RFC 2018, 6675) and a question about the last packet
  (RFC 8985). With 2 of 100 packets lost and a 4 ms round trip, 300 KB take about
  240 ms. smoltcp takes about 4,250 ms as the sender on the same cable.
- Congestion control as in RFC 5681, window scaling, questions about a closed window, and
  smaller packets when a network on the way says so.
- A visitor gets one of 256 small places until he has answered our answer. Only then
  does he take one of the places that programs wait with. So visitors who then say nothing
  do not block a port. In a full row, the oldest goes, so a large enough flood does keep
  others out. In a test, a visitor 40 ms away still got in beside 5,000 forged ones a
  second, but not beside 10,000.
- If all places are taken, a new connection gets that of one that only waits for the other
  side's goodbye.
- When a program ends, the others hear it at once: `Network::program_ended` sends the last
  packets and tells the firewall only after that. Do not tell the firewall yourself. What
  the program sent before it closed a connection still arrives, if that takes no more than
  a few seconds.
- Strangers can name neighbours that do not exist, and then we look for those. They only
  get places in the list of neighbours that nobody needs, and are forgotten after seconds.
- A closed UDP port, or one that waited for visitors, rests for 240 seconds before another
  program can have it, because the firewall still remembers it. It is free at once when
  its program ends. If all 48 lines of the list are used, the one that rested longest
  goes early.

## On the GPU

`gpu/` runs it there and compares everything with the processor. Measured on the RTX PRO
6000 on 18 December 2026, with frames in video memory and no card:

- **One thread, everything:** two PCs get addresses, look up names, ping, ask the time
  and send 200 KB each way over a bad cable. A unit test writes down every question to
  their cards, and the GPU repeats both lives, about 20,000 turns each, with the same
  366,000 questions. One turn takes about 17 microseconds.
- **Many lanes** (`lanes.rs`): a hash puts each connection into a lane with its own
  connections, gate and firewall. One thread works on a lane, so nobody waits, and the
  packets of a connection keep their order. Every answer was the same as on the processor,
  also when a hostile network loses frames and adds changed ones.

| Lanes | Short visits a second | Frames a second | Uploads |
|---|---|---|---|
| 32 | 36,000 | 0.2 million | 1 Gbit/s |
| 256 | 250,000 | 1.5 million | 8 Gbit/s |
| 1024 | 960,000 | 5.7 million | 26 Gbit/s |
| 2048 | 1,400,000 | 8.4 million | 34 Gbit/s |

A visit is 3 frames in and 3 out: 200 bytes are asked and 1000 answered. One processor
core does about 115,000 to 235,000 visits a second, so only many lanes are faster. The
numbers include starting the GPU for every batch, but not copying frames to and from it.
While other programs used the GPU too, they were up to three times lower.

A lane takes 1521 KB of video memory, and 1345 KB of that are its firewall.

## What is missing

- `Network`, which programs use, still runs on one thread and has 16 connections. The
  lanes are ready and tested, but not joined to it or to a card.
- With lanes, every lane has its own firewall. Each must get every change of the rules,
  and limits such as "connections of one program" count for each lane alone. A lane does
  not hear yet when a program ends.
- Nothing answers without keeping a place for the visitor (SYN cookies), which would help
  against larger floods. The firewall's own list also drops the oldest when it is full.
- No timestamps (RFC 7323), so a transfer faster than 4 GB in the life of an old packet is
  not protected against that packet. No pacing and no ECN.
- Messages that come in pieces are dropped, for IPv4 and IPv6. DNS uses UDP only.
- An offered IPv4 address is not tested with ARP before it is used.
- A closed UDP port stays silent. A closed TCP port refuses, if the firewall lets the
  visitor get that far.
- When many frames arrive for one lane, it takes 64 of them in one call. The caller has to
  call again with the same frames (`Lane::hear` says so).
- The GPU still needs the processor to start each batch, and to pass on what a real card
  writes.

## This PC's two cards

This PC has none of the three cards above, but these two. There is no driver for them
here, because QEMU cannot pretend to be either one, so nobody could test it. The rest of
this page is what a driver needs. It was checked on 18 December 2026.

## Marvell AQtion AQC113CS (PCI 1d6a:94c0), up to 10 Gbit/s

- **Public documents:** only short product brochures. Marvell gives the description of
  the registers to partners under a confidentiality agreement.
- **Drivers we may learn from:** OpenBSD `sys/dev/pci/if_aq_pci.c` (ISC and BSD), NetBSD
  `sys/dev/pci/if_aq.c` (BSD) and, since 2026, FreeBSD `sys/dev/aq` (BSD). All three list
  this model. It belongs to the second generation, "Atlantic 2" or "AQ2".
- **Firmware:** it is on the card. The OpenBSD driver restarts it and waits. If the card
  asks for firmware from the PC instead, that driver gives up, and ours would too.
- **Work:** restart the firmware, agree on a speed through its shared memory, set up one
  queue in each direction with 16-byte entries, and set the address filter.

## Realtek RTL8126 (PCI 10ec:8126), up to 5 Gbit/s

- **Public documents:** none found. Datasheets of its predecessor, the RTL8125, carry
  the mark "confidential", so do not use copies from the internet.
- **Drivers we may learn from:** `if_rge.c` by Kevin Lo (ISC), in OpenBSD and NetBSD under
  `sys/dev/pci`, and in FreeBSD under `sys/dev/rge`.
- **Firmware:** needed. There are two versions of the chip, and each gets its own patches
  and long lists of settings at every start. OpenBSD reads them from the files
  `rge-rtl8126-1` and `rge-rtl8126-2`. Realtek's licence lets anyone pass these on
  together with its copyright notice. OpenBSD stops without them.
- **Work:** load the patches, set up the part that drives the cable, then one queue in
  each direction with 16-byte entries (the newer form, "v2").

## Before writing either one

1. Start with the Marvell card: it needs no files, and three drivers can be compared.
2. Read the permissive drivers to understand the card, then write our own and name them
   in the file. Never use the Linux drivers (`atlantic`, `r8169`): they are GPL.
3. Give the card to chos only when the owner agrees, with a network cable to a spare
   router and not to the home network. Windows loses the card for that time.
4. First only read: the version, the address and whether a cable is in. Then receive,
   then send.
5. Limit the card's access to memory with the IOMMU before it may use any. A mistake in
   a driver could otherwise overwrite anything.
6. Add it to `card.rs`, beside the others. The restarts, the firewall and TCP/IP then
   work without changes, and so do the tests with a pretend card that misbehaves.

`chos_bus` also needs two additions: reading and writing one or two bytes of a register
(virtio and Realtek's cards need it; see `ONE_BYTE` in `virtio.rs`), and the card's PCI
settings.
