# Shared formats, version 3

The code in [`abi/`](../abi/src) is the definition. This page explains the reasons. Any change to a layout or a number means raising `ABI_VERSION`.

## Messages

A message is 56 bytes: an id, a call number (or a result), flags, one handle, three arguments and a time limit.

- **There is no sender field.** Each queue belongs to one program, so the kernel already knows who is asking and does not have to believe the message.
- **The same id never does the work twice.** Ids on a queue must go up. A lower or equal id is a retry, and gets the first answer again. The kernel remembers the last 64 requests and refuses older ones as `Forgotten`. A restarted program gets a new queue and starts its ids again.
- **Flags must be zero.** Anything else is refused, so each flag can be given a meaning later.
- **Time limits are lengths, not clock times,** because clocks on different machines do not agree.

## Queues

A queue goes one way and has 64 slots. Each side assumes the other may be hostile: messages are copied once before being checked, and impossible positions are detected.

There are two ways to use the same queue, and both sides must use the same one:

- **Stamped** ([`ring.rs`](../abi/src/ring.rs)): the stamp is the position, and it is written last. The reader must see the stamp before it fetches the words.
- **Sealed** ([`ring/sealed.rs`](../abi/src/ring/sealed.rs)): the stamp is worked out from the position, all words and a secret key. The reader takes all 64 bytes in one look, in any order, and if the stamp is wrong the message is not complete yet. This saves the GPU a slow trip to far memory, so **the kernel uses this one**.

The stamp notices messages that are half written. It does not stop a program from lying in its own queue, and it does not need to.

**Each sealed queue has a key** since version 3, a random number that only its program and the kernel know. Others choose some of the words in a reply, such as a label. When everybody could work out the stamp, they could choose them so that half of one reply and half of the next looked whole. Without the key, they can only guess. The key lies in the queue itself, so a program that can read another's queue knows it too. Keeping programs out of each other's memory is a separate job.

The stamp is the sum of four products. Each one multiplies two 64-bit numbers, to 128 bits, and joins both halves with "exclusive or". The numbers are the position and the seven words in order, each first mixed with the key and a fixed number. It is fast and made for this one purpose. It is not a signature, and nobody outside has reviewed it.

Letters between groups do not rely on a sum alone: each also has a number that is written last.

`send` also promises that the reader sees everything written before the message. `send_alone` does not, and saves a GPU about 0.4 microseconds. The kernel gives this promise for every call that another program can notice.

## Handles and capabilities

A program holds a **handle**: a row number and a generation number. The kernel holds the matching **capability**: what it refers to, which bytes, and which rights.

- Making up a handle gains nothing, because the kernel only looks in the caller's own table.
- A copy can be weaker than the original, never stronger.
- Cancelling raises the row's generation, so old handles stop working. If the numbers run out, the row is retired rather than starting again at 1.
- A copy cannot be used until the table gives it a row of its own.
- Each capability records the machine and the boot that issued it. A restart makes older ones stale, and a cluster needs no new format.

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
| 14 | HandleClose | 15 | Random |

[The kernel core](kernel.md#using-the-calls) says how to use them. Files, network, screen and input are services outside the kernel, reached through channels. That is what keeps the kernel small.
