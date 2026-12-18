# The kernel core

[`kernel/`](../kernel/src) decides who may touch what, who gets memory, and who runs next. The same code runs on the GPU and, for testing, on the processor.

- **One block of memory holds everything.** It has a fixed size and contains only numbers, so a byte-for-byte copy is a working kernel. That is how it carries on after each short GPU run.
- **Handles.** A copy remembers which handle it came from, and each use checks that whole chain, at most 8 steps. So cancelling a handle stops every copy at once, in every program. Freeing the rows happens later, a few at a time, in the order they were cancelled, so nobody can keep others waiting for their memory.
- **Limits.** Every program has limits for handles, pages, tasks, channels, waiting requests and time. Most of each table is kept for handles given by others, at most 8 from each giver.
- **Memory** comes in 64 KB pages. It is zeroed before anyone can get it again, and until then it counts towards its old owner's limit.
- **Tasks** run in pieces of about 20 microseconds and must stop by themselves. Each priority step (0 to 3) gets twice the time of the one below, and nobody starves. A piece is charged at least 5 microseconds, because even an empty one takes the GPU about 2. The kernel's own work on requests is not charged, but programs take turns there, 8 requests at a time.

## Using the calls

Arguments a call does not use must be zero. `Wait`, `ChannelSend` and `ChannelReceive` wait until their time limit. Zero means for ever.

| Call | Handle | Arguments | Answer |
|---|---|---|---|
| PageAlloc | | pages | handle, bytes |
| PageFree | from PageAlloc | | |
| HandleShare | what to give | program's handle, rights, label | |
| HandleNarrow | original | first byte, length, rights | handle |
| HandleRevoke | what to cancel | | |
| HandleClose | any handle of my own | | |
| TaskStart | memory with the code | first byte, any number, priority | handle |
| TaskEnd | task | exit code | |
| Wait | task, channel, or 0 for the inbox | | task: exit code, time used |
| ChannelOpen | other program | label | handle |
| ChannelSend | channel | three numbers | |
| ChannelReceive | channel | | three numbers |
| ChannelReceive | 0 for the inbox | | handle, label, giver, kind |
| ClockRead | | | microseconds |
| Log | | 24 bytes of text | |
| Random | | | 24 bytes nobody can guess |

A handle from another program arrives in the **inbox**. Kinds are 1 memory, 2 task, 3 channel, 4 program. Programs are started, ended and introduced to each other by the trusted side, not by a call. It must zero a program's two queues before starting it, and also the copies of them in GPU memory.

`HandleClose` needs no right, because everyone may let go of what is theirs. Copies made from that handle stop too.

## How a turn works

Requests and replies go through the [sealed queues](formats.md#queues). For the kernel, they always lie in GPU memory:

1. **A porter**, which is 32 GPU threads, carries the requests of programs on the PC into GPU memory. Programs on the GPU put theirs there directly.
2. **The kernel's 32 threads look at all 16 programs at once:** at the next 8 slots of the program that asked last, and at the next slot of each other one.
3. **One thread decides.** Every program that asked is served once. Others are served first, and whoever asked last turn gets the room that is left, up to 8 requests. Requests that wait for something are looked at again two at a time, one program in each turn, so programs that only wait hardly slow down the others.
4. **The replies are written whole,** straight to where the program reads them.

Looking costs the same for one program as for sixteen. No program can tell the kernel that another one is quiet, because the kernel looks for itself.

## Many kernels as one

Programs are divided into **groups** of up to 16. Each group has its own kernel, tables and part of the memory, on its own GPU threads. Nobody else writes in those tables. Only two things cross:

- **Boards.** Each group writes on its board which of the handles it gave away are still alive, and which of its programs are running. Anyone may read it. A handle from another group is checked against these boards at every use.
- **Mail.** To change something in another group, a kernel sends a letter and the request waits for the answer. The other group checks the handle again before it does the work. A letter can be late or overtaken by another group's, but is never taken half written.

**What cancelling promises.** Once the program that cancelled has its answer, every check that starts later is refused, in every group and for every copy. No letter is needed, only one write on the board. The same holds when a program is ended.

**What it does not promise.** A group that checked a handle just before may go on using that memory until its turn or its piece of a task ends, normally a few dozen microseconds. This is safe because the memory is not zeroed or given to anyone before every group has finished the turn it was in. A single kernel has the same gap, between checking and using.

**Limits of groups:**

- At most 1,024 groups. The mailboxes grow with the square: 2.3 GB for all of them, 9 MB for 64.
- A program can hold gifts from 8 programs of other groups at a time, 8 from each. One group can have 8 open questions to another. If all are in use, the next free one goes to whoever has been told to wait, so a greedy program cannot keep the others from asking.
- A task cannot sleep on a channel that belongs to another group. It is woken at once instead.
- Each group has its own memory. A full group cannot use the free pages of another.
- **Every group must keep taking turns.** If one stops, memory that was ever lent to another group is not freed. It stays counted towards its owner's limit, so nothing unsafe happens. Other memory is freed as usual.
- All groups must be saved and restored together. Restoring only one is not supported.
- A letter that introduces a program goes to whoever has that number when it arrives.

## Random numbers

The kernel makes them with the ChaCha20 block function of [RFC 8439](https://www.rfc-editor.org/rfc/rfc8439#section-2.3). Each block also replaces the key, as in [fast key erasure](https://blog.cr.yp.to/20170723-random.html), so stolen state does not reveal earlier numbers.

- **Seeds:** there are places for three sources. Each is mixed in, so a bad one does no harm if another is good. One whose 32-bit words are all the same is refused. `Random` waits until two sources have been heard, and the kernel asks for new randomness every 60 seconds.
- **Today** the test program passes the processor's and the operating system's randomness. Nothing passes the TPM's yet.
- **Saved copies:** a kernel cannot run without a `Run`, which holds a number never used before and is never part of a saved copy. Each block depends on it, so a restored kernel gives other numbers even if its key and seeds are the same. Whoever starts the kernel must really give a new number each time.
- The last 64 answers are kept for retries, random ones included. Someone who steals the kernel's memory can read those.

We tested the block function against the published examples and 300 random inputs to OpenSSL, and that restored copies do not repeat. We claim nothing more: nobody outside has reviewed this.

## Speed

Measured on 18 December 2026 under WSL, on an RTX PRO 6000 Blackwell with memory error correction off. `tools/check-kernel.sh gpu` repeats it. The targets are for native Linux, which we have not measured.

From sending an empty request to seeing its answer, in microseconds:

| Who asks | Others | Median | 99% | Samples |
|---|---|---|---|---|
| A program on the PC | none | 3.3 | 4.5 | 30,000 |
| A program on the PC | 7 silent ones | 3.5 | 4.4 | 30,000 |
| A program on the PC | 7 on the PC, 8 waiting requests each | 8.4 | 13 to 15 | 10,000 |
| A program on the PC | 7 on the GPU, 8 open requests each | 17.4 | 22.9 | 30,000 |
| A program on the GPU | none | 2.1 | 2.9 | 131,072 |
| A program on the GPU | 7 on the GPU, 8 open requests each | 8.6 | 9 to 16 | 50,869 |
| A program on the GPU | 15 on the GPU, 8 open requests each | 17.4 | 19.4 | 25,658 |

The medians differ by up to 0.4 between runs: the first row gave 3.2 to 3.7, and the fifth 2.1 to 2.5. Before this work, the first row was 7.5 and the second 21.5. The third row matters most in daily use, because most programs wait for something nearly always. It was 110 until the kernel stopped looking at every waiting request in every turn. The price is that a waiting request can be noticed some turns later.

**Two of the busy rows are still above the 10 microsecond line,** because one kernel needs almost 1 microsecond for each request and serves the others in between.

Where the time goes inside the kernel: 0.35 microseconds to look at all programs, about 1.1 to decide one request or 7.4 for eight from different programs, and 0.25 to write the replies. For a program on the PC, the rest is the trip to the card and back: a bare 64-byte message needs about 1.3 to 1.4.

Requests a second, every reply checked:

| Set-up | Requests a second |
|---|---|
| One kernel, one program on the PC, 48 open | 1.3 million |
| One kernel, 8 programs on the PC, 48 open each | 0.9 million |
| 1 group, nothing crosses | 0.25 million |
| 1,024 groups, nothing crosses | 101 million |
| 1 group, its programs deal with each other | 0.17 million |
| 8 groups that deal with their neighbours | 0.43 million |
| 64 groups | 3.3 million |
| 256 groups | 11.7 million |
| 1,024 groups | 37 million |
| 4,096 separate kernels | 502 million |

The rows with groups do all clean-up after every request, which makes them slower than normal use. They read their requests from a list in GPU memory, not from program queues.

**Tried and dropped:** reading the PC's queues directly, without a porter. It was no faster for programs on the PC, and programs on the GPU need queues in GPU memory anyway.

## Checks

`tools/check-kernel.sh` runs the tests and the disaster simulator, which compares the whole kernel with a simple model after every step. Half of its runs have two to four groups, with mail that arrives late, out of order and in pieces. A failure prints a seed that repeats it exactly. Add `planted` to put mistakes into copies and see them caught, `gpu` for the real card, or `proofs` for cuda-oxide's safety proofs.

## Not yet

- Handle numbers do run out: giving and cancelling one handle 4 billion times uses up one row in the receiver's table until a restart. At today's speed that takes hours for each row.
- The program queues reach only one kernel so far. Many groups are tested with requests from a list in GPU memory.
- Nothing decides yet which group a new program should join.
- Tasks do not run real program code, only pretend pieces.
- Nothing in the hardware stops a program from reading other memory. That needs separate address spaces.
- The proofs accept only simplified copies of the queue and handle code. They catch wrong indexes and races, not wrong logic.
