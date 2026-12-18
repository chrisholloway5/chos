# How chos starts

Today this works in a virtual PC only. The loader checks the OS, copies it into a stand-in for video memory, and stops. It does not start the OS, and it does not know a real graphics card yet.

## What the loader does

1. Reads the list of approved drives from the partition it started from.
2. Finds the NVMe drives and picks the **one** that is on the list.
3. Reads the header of the OS image, and checks both signatures and the version.
4. Reads the OS into ordinary memory and checks its hash.
5. Copies it into video memory, reads it back, and checks it again.

If anything is wrong it shows why and stops. It never guesses and never tries another drive.

**The approved list** is a text file, `EFI\chos\approved.txt`. You can name a drive by its serial number (`serial=`), its disk ID (`disk=`), or both. A copied drive has the same disk ID as the original, so the serial number is safer.

```
# my test drive
serial=ABC123 partition=12345678-1234-1234-1234-123456789abc
```

## The signed OS image

An image is a 4096-byte header, then the OS. The signatures cover the first 512 bytes of the header, which hold the hash of the OS. The rest of the header can only be signatures or zeros, so nothing goes unchecked. The exact layout is in [`image.rs`](../abi/src/image.rs). The partition must have the chos type, `af837cf2-3497-42e7-beb2-04241c4b6094`.

**Both signatures must be right.** ML-DSA-65 is built to resist quantum computers, but it is new. Ed25519 is well tested, but a quantum computer could break it. We combine them as [RFC 10073](https://www.rfc-editor.org/rfc/rfc10073.html) describes (`id-MLDSA65-Ed25519-SHA512`, with the purpose `chos OS image`). Our code agrees with the examples printed in it.

**The layout has its own version number,** now 2. Changing it does not change the version of every other chos format. The header also says which version of those the OS was built for.

| To do this | Run |
|---|---|
| Make a key | `chos-pack make-key PRIVATE PUBLIC` |
| Sign an OS | `chos-pack sign PRIVATE VERSION CONTENTS IMAGE` |
| Check an image | `chos-pack check PUBLIC LOWEST_VERSION IMAGE` |
| Build a loader that trusts your keys | Set `CHOS_PUBLIC_KEYS` (full file names, with `:` in between) and `CHOS_LOWEST_VERSION` (the oldest OS version to allow), then use `build_efi` from [`flags.sh`](../loader/flags.sh) |

- **Replacing a key:** the loader has room for four. Build one that knows the old and the new key, sign with the new one, then build one without the old.
- **Private keys** are refused inside a project folder, or if other people on the PC could read the file. The file has no password. There is no real chos key yet: the tests make their own and throw them away.

## What is safe, and what is not yet

- **Someone who replaces the loader can skip every check here.** Only Secure Boot, the PC's own check on the loader, can stop that. We don't use it yet, and have to decide before Phase 5.
- **Old versions are refused, but only by the loader itself.** The lowest allowed version is built into the loader file. That file sits on the start-up partition, and anyone who can write there can put back an older loader. Real protection needs Secure Boot, plus a number that can only go up, for example in the PC's security chip (TPM). That is undecided too.
- **The signature code is not fully reviewed.** [`ml-dsa`](https://docs.rs/ml-dsa) has never had an independent audit, and early versions [accepted some bad signatures](https://nvd.nist.gov/vuln/detail/CVE-2026-24850). `ed25519-dalek` got [only a quick look in 2019](https://blog.quarkslab.com/security-audit-of-dalek-libraries.html), in an older version. We found no audit of `sha2`.
- **The loader has no code that writes to a drive.** The tests also list every command the virtual drives receive, and allow only reads and the firmware's own setup.
- **The PC's own firmware can write.** In our tests it repaired a damaged partition table when asked to look at the partitions, so the loader never asks. A real PC may still do this before the loader starts. That is one more reason to unplug other drives for early tests.

## Testing it

| Command, after `wsl -d Ubuntu-24.04 --` | What it does |
|---|---|
| `./tools/check-loader.sh` | Good starts, everything the loader must refuse, and a million damaged headers. About a minute |
| `./tools/check-loader-100.sh` | 100 good starts, each with a different image |
| `./tools/check-repeatable.sh` | Builds everything twice, in different folders, and compares the files |

**Repeatable builds:** the same code gives exactly the same loader, packer and GPU queue test, in any folder at any time. The GPU desktop does not yet: NVIDIA's compiler writes a few constants in a random order, so for now that check ends with an error. The GPU programs also need the small compiler wrapper from that script, which our normal GPU build does not use yet.

Each reason for stopping has its own exit code, listed in [`stop.rs`](../loader/src/stop.rs). QEMU, the virtual PC, reports it as twice the code plus one.
