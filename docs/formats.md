# Shared formats, version 1

The code in [`abi/`](../abi/src) is the definition. This page explains the reasons. Any change to a layout or a number means raising `ABI_VERSION`.

## Messages

A message is 56 bytes: an id, a call number (or a result), flags, one handle, three arguments and a time limit.

- **There is no sender field.** Each queue belongs to one program, so the kernel already knows who is asking and does not have to believe the message.
- **The same id never does the work twice.** Ids on a queue must go up. A lower or equal id is a retry, and gets the first answer again. The kernel remembers the last 64 requests and refuses older ones as `Forgotten`. A restarted program gets a new queue and starts its ids again.
- **Flags must be zero.** Anything else is refused, so each flag can be given a meaning later.
- **Time limits are lengths, not clock times,** because clocks on different machines do not agree.

## Queues

A queue goes one way and has 64 slots. Each side assumes the other may be hostile: messages are copied once before being checked, and impossible positions are detected.

## Handles and capabilities

A program holds a **handle**: a row number and a generation number. The kernel holds the matching **capability**: what it refers to, which bytes, and which rights.

- Making up a handle gains nothing, because the kernel only looks in the caller's own table.
- A copy can be weaker than the original, never stronger.
- Cancelling raises the row's generation, so old handles stop working. If the numbers run out, the row is retired rather than starting again at 1.
- A copy cannot be used until the table gives it a row of its own.
- Each capability records the machine and the boot that issued it. A restart makes older ones stale, and a cluster needs no new format.

Not built yet: the table, cancelling every copy at once, and remembering past requests (all Phase 2). Checking that both sides use the same `ABI_VERSION` comes in Phase 1, when the parts become separate files.

## System calls

| No. | Call | No. | Call |
|---|---|---|---|
| 0 | Nop | 7 | TaskEnd |
| 1 | PageAlloc | 8 | Wait |
| 2 | PageFree | 9 | ChannelOpen |
| 3 | HandleShare | 10 | ChannelSend |
| 4 | HandleNarrow | 11 | ChannelReceive |
| 5 | HandleRevoke | 12 | ClockRead |
| 6 | TaskStart | 13 | Log |

Only `Nop` works today. Files, network, screen and input are services outside the kernel, reached through channels. That is what keeps the kernel small.
