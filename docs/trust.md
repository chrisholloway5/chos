# What we trust

Security work starts from being honest about this. If something here changes, change this page first.

## Trusted

If any of these is broken or hostile, chos cannot protect you.

| What | Why we have no choice |
|---|---|
| The PC's own firmware (UEFI) and the processor | They run before us |
| The boot loader and the helper | They can read and change all of video memory. **They must stay small** |
| The kernel on the GPU | It enforces the rules |
| NVIDIA's signed firmware on the card | The card will not start without it, and we cannot replace or inspect it |
| Whoever holds the signing keys | The loader starts whatever they sign. Where the master key lives is [still to be decided](forgotten.md#the-five-that-matter-most) |
| The program that runs virtual PCs, from Phase 5 | It controls the whole processor side. Not chosen yet |
| NVIDIA's compiler tools and `cuda-oxide` | They turn our code into GPU code. Needed for building only |

During Phases 2 to 4 we also trust Windows or Linux and NVIDIA's driver. Phase 5 removes them.

## Not trusted

| What | What we do about it |
|---|---|
| Every program, including ones we wrote | It starts with no access and reaches things only through handles |
| Every message from a program | Copied once, then checked, then used |
| Everything the GPU writes, as seen by the helper | The same. A hacked GPU must not be able to take over the PC |
| Drivers and services outside the kernel | Limited to the handles they need, and restarted if they crash |
| Drives, network and other machines | Contents are checked. Cluster messages will be signed and encrypted, from Phase 10 |

## Known gaps today

- The kernel checks every handle and the loader checks signatures, but only in tests. Nothing protects the real PC yet.
- Random numbers need two good sources. The PC's security chip is not connected yet, and nobody outside has reviewed the design.
- Programs sharing one GPU address space are not separated by hardware. Phase 3 tests whether they can be, and Phase 5 builds it.
- We do not protect against someone with physical access to the PC, or against secrets leaking through timing.
