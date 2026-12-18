# The kernel core

[`kernel/`](../kernel/src) decides who may touch what, who gets memory, and who runs next. The same code runs on the GPU and, for testing, on the processor.

- **One block of memory holds everything.** It has a fixed size and contains only numbers, so a byte-for-byte copy is a working kernel. That is how it carries on after each short GPU run.
- **Handles.** A copy remembers which handle it came from, and each use checks that whole chain, at most 8 steps. So cancelling a handle stops every copy at once, in every program. Freeing the rows happens later, a few at a time, in the order they were cancelled, so nobody can keep others waiting for their memory.
- **Limits.** Every program has limits for handles, pages, tasks, channels, waiting requests and time. Most of each table is kept for handles given by others, at most 8 from each giver.
- **Memory** comes in 64 KB pages. It is zeroed before anyone can get it again, and until then it counts towards its old owner's limit.
- **Tasks** run in pieces of about 20 microseconds and must stop by themselves. Each priority step (0 to 3) gets twice the time of the one below, and nobody starves. A piece is charged at least 5 microseconds, because even an empty one takes the GPU about 2. The kernel's own work on requests is not charged, but programs take turns there: see below.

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

A handle from another program arrives in the **inbox**. Kinds are 1 memory, 2 task, 3 channel, 4 program. Programs are started, ended and introduced to each other by the trusted side, not by a call. The kernel empties the two queues of a new program and gives them a new key.

`HandleClose` needs no right, because everyone may let go of what is theirs. Copies made from that handle stop too.

## How a turn works

Requests and replies go through the [sealed queues](formats.md#queues). Each kernel runs on a block of 160 GPU threads, and **only one of them decides**. The others bring and fetch:

1. **96 threads do nothing but look at the queues**, 64 of them at those in the PC's memory and 32 at those in GPU memory. What they find they put on a desk in the block's own memory.
2. **The deciding thread serves one program per turn** from that desk, so it never waits for far memory there. It takes up to 8 requests from a program that is alone in its group, and otherwise one. Cleaning up waits while others ask, but for at most 8 turns.
3. **32 threads write the replies**, whole, straight to where the program reads them.

**Quiet programs go first.** A program that asks, and had nothing more to ask after its last turn, goes before the busy ones. After at most three such early turns comes a regular one, so nobody waits for more than 64 turns.

**Waiting requests are not looked at in every turn.** Whoever changes something, such as sending a message, marks the requests that wait for it. Each waiting request also has a time for its next look, for time limits and for changes in other groups. A busy kernel may put that off for up to 16 microseconds.

**The busy part of the kernel lives in the block's own memory while it runs.** Those 58 KB change all the time, and whatever was written in GPU memory takes 120 nanoseconds to read again, against 20 here. The big tables stay in GPU memory. At the end of every run, all of it is copied back. **If the GPU dies in the middle of a run, the state in GPU memory is useless**, because the big tables are newer than the rest. `saved_together` refuses it. The only way on is the last copy of all groups, and whatever was done since then is lost.

## Many kernels as one

Programs are divided into **groups** of up to 16, and each program's queues lead to the kernel of its group, whether it runs on the PC or on the GPU. Each group has its own kernel, tables and part of the memory, on its own GPU threads. Nobody else writes in those tables. Only two things cross:

- **Boards.** Each group writes on its board which of the handles it gave away are still alive, and which of its programs are running. Anyone may read it. A handle from another group is checked against these boards at every use.
- **Mail.** To change something in another group, a kernel sends a letter and the request waits for the answer. The other group checks the handle again before it does the work. A letter can be late or overtaken by another group's, but is never taken half written.

**Where a new program goes:** to the least busy group that has room. The kernels decide this from how much each has worked lately, how many programs it has and how much memory is free. This and introductions happen between two runs of the GPU. So programs spread evenly, and waits are short as long as there are groups enough: see [Speed](#speed).

**A program cannot move to another group later.** Its handles, channels, tasks and memory are in that group's tables, and copies of its handles in other groups say which group to ask. All of those would have to change at the same moment. So a group whose programs all become busy stays busy until one of them ends.

**What cancelling promises.** Once the program that cancelled has its answer, every check that starts later is refused, in every group and for every copy. No letter is needed, only one write on the board. The same holds when a program is ended.

**What it does not promise.** A group that checked a handle just before may go on using that memory until its turn or its piece of a task ends, normally a few dozen microseconds. This is safe because the memory is not zeroed or given to anyone before every group has finished the turn it was in. A single kernel has the same gap, between checking and using.

**Limits of groups:**

- **About 150 groups with program queues.** Such a kernel needs one of the card's 188 processors to itself, because of the memory it uses there, and programs need some as well. The test program refuses more. The 1,024 groups in the speed table have their state in GPU memory and no program queues.
- At most 1,024 groups in the tables. The mailboxes grow with the square: 2.3 GB for all of them, 9 MB for 64.
- A program can hold gifts from 8 programs of other groups at a time, 8 from each. One group can have 8 open questions to another. If all are in use, the next free one goes to whoever has been told to wait, so a greedy program cannot keep the others from asking.
- A task cannot sleep on a channel that belongs to another group. It is woken at once instead.
- Each group has its own memory. A full group cannot use the free pages of another.
- **Memory that was ever lent to another group** is freed only after every running group has finished its turn. A group that stops in the normal way says so, and nobody waits for it until it comes back. After a crash, whoever is certain that none of its threads still runs can say it instead. Until then that memory stays counted towards its owner's limit, so nothing unsafe happens.
- **All groups must be saved and restored together.** Each kernel, board and mailbox notes the run after which it stopped, so a mixture of copies from different runs can be recognised (`saved_together`). The test program checks this before it uses a copy. It can make one only straight after a whole run, not after starting or introducing programs. The pool and the queues carry no such number. Restoring only one group is not supported.
- A letter that introduces a program names exactly that program. If it has ended and another has its number, the letter does nothing.

## Random numbers

The kernel makes them with the ChaCha20 block function of [RFC 8439](https://www.rfc-editor.org/rfc/rfc8439#section-2.3). Each block also replaces the key, as in [fast key erasure](https://blog.cr.yp.to/20170723-random.html), so stolen state does not reveal earlier numbers.

- **Seeds:** there are places for three sources. Each is mixed in, so a bad one does no harm if another is good. One whose 32-bit words are all the same is refused. `Random` waits until two sources have been heard, and the kernel asks for new randomness every 60 seconds.
- **Today** the test program passes the processor's and the operating system's randomness. Nothing passes the TPM's yet.
- **Saved copies:** a kernel cannot run without a `Run`, which holds a number never used before and is never part of a saved copy. Each block depends on it, so a restored kernel gives other numbers even if its key and seeds are the same. Whoever starts the kernel must really give a new number each time.
- The last 64 answers are kept for retries, random ones included. Someone who steals the kernel's memory can read those.

We tested the block function against the published examples and 300 random inputs to OpenSSL, and that restored copies do not repeat. We claim nothing more: nobody outside has reviewed this.

## Speed

Measured on 18 December 2026 under WSL, on an RTX PRO 6000 Blackwell with memory error correction off, while other work also used the PC and the card. `tools/check-kernel.sh gpu` repeats it. The targets are for native Linux, which we have not measured.

One program sends empty requests, one at a time, and every reply is checked. From sending a request to seeing its answer, in microseconds:

| Programs | Groups | The others | On the PC: median | 99% | On the GPU: median | 99% |
|---|---|---|---|---|---|---|
| 8 | 1 | silent | 3.5 | 4.9 | 3.4 | 4.9 |
| 8 | 1 | waiting | 5.3 | 12.3 | 4.7 | 9.4 |
| 8 | 1 | busy | 4.2 | 6.4 | 3.7 | 5.6 |
| 8 | 1 | memory | 5.8 | 12.5 | 5.1 | 10.4 |
| 8 | 1 | **alike** | **19.7** | 24.6 | **17.5** | 18.6 |
| 16 | 1 | **alike** | **40.2** | 45.2 | **36.2** | 38.1 |
| 16 | 4 | alike | 9.2 | 13.3 | 8.1 | 9.7 |
| 64 | 4 | waiting | 7.0 | 12.9 | 6.0 | 10.3 |
| 64 | 4 | **alike** | **40.1** | 61.2 | **36.3** | 38.2 |
| 64 | 64 | busy | 3.5 | 5.0 | 3.3 | 4.8 |
| 128 | 16 | **alike** | **19.8** | 27.4 | **17.9** | 19.3 |
| 128 | 64 | busy | 4.2 | 6.3 | 3.8 | 5.4 |
| 128 | 64 | memory | 5.9 | 11.9 | 5.2 | 9.6 |
| 128 | 64 | alike | 4.4 | 6.6 | 3.9 | 5.6 |
| 128 | 128 | busy | 3.5 | 5.2 | 3.2 | 4.8 |
| 128 | 128 | alike | 3.5 | 5.1 | 3.2 | 4.3 |

Each row is the middle of three runs, with 20,000 times on the PC and 5,000 to 50,000 on the GPU in each run. What the others do:

- *Waiting:* 8 requests each that wait 1 millisecond for something that never comes, then start again.
- *Busy:* 8 empty requests always open.
- *Memory:* 8 requests always open that take a page of memory or give one back.
- *Alike:* one empty request at a time without a pause, just like the program we look at.

What this means:

- **The limit of 10 holds only while a group has few programs that ask all the time.** In 81 of 85 cases the median is below 10. The other four are all *alike* with 8 or 16 programs in each group, with medians of 20 to 40. Every turn takes about 2.2 microseconds, and nobody can be preferred when all are the same. Four in each group give 9. So there must be enough groups: 128 programs need at least 32, and with 128 groups they wait 3.5.
- **Against busy programs the short wait is a preference, not speed.** A program that asks one thing at a time goes first. Beside 7 busy programs it was 17.3 before.
- **The target of 3 is not met.** Even on a quiet PC the median is about 3.5 microseconds.
- **The 99% is 10 to 13** beside programs of the same group that wait or take memory. When something else uses the card or the PC, single runs are much worse.
- **A running task makes everybody in its group wait.** The thread that decides runs the pretend pieces itself. Beside a task with pieces of 7 microseconds the median is 12.6. Real pieces, up to 20, must run on other threads.
- **Every 50 milliseconds the GPU starts anew.** A request at that moment waits about 400 microseconds. That is one in 10,000, so neither column shows it.
- **A quiet GPU program now waits longer than before:** 3.4 instead of 2.1, because its request first goes to the desk. One kernel also does fewer small requests in all. We chose this for the short waits on a busy PC, since more groups bring back the total.
- **A request from one group to another** takes 10 to 11 microseconds (median of 88,000) and 60 for the 99%, with 8 busy programs beside it. While something else used the card, that 99% was over 500.

Where the time goes: deciding one empty request takes 1.7 microseconds from the start of the turn until its reply can be written, and four at once 3.6. For a program on the PC, the rest is the trip to the card and back: a bare 64-byte message needs about 1.3 to 1.4. A turn with nothing to do takes 0.4.

Requests a second, every reply checked:

| Set-up | Requests a second |
|---|---|
| One kernel, one program on the PC, 48 open | 0.65 million (was 1.3) |
| One kernel, 8 programs on the PC, 48 open each | 0.42 million (was 0.9) |
| One kernel, one program on the GPU, 48 open | 0.83 million |
| One kernel, 16 programs on the GPU, 48 open each | 0.48 million |
| 64 groups, 64 programs on the GPU, 48 open each | 56 million |
| 128 groups, 127 programs on the GPU, 8 open each | 86 million |
| 1,024 groups, nothing crosses, requests from a list | 91 million (was 101) |
| 1,024 groups that deal with their neighbours, requests from a list | 30 million (was 37) |
| 4,096 separate kernels, requests from a list | 500 million |

**Why 4,096 separate kernels are slower than the first version's 611 million:** 1,024 of them already reach 388 million, and four times as many add only a third. By then the kernels on one GPU processor stand in each other's way, so any extra work for each request costs speed. Requests have more to check since there are groups. The size of the state is not the reason: doubling the page table changed nothing. Which of the extra checks costs most, we have not measured.

**Tried and dropped:**

- A porter that copies the PC's requests into GPU memory first. The desk does the same job without that extra trip.
- The whole state in GPU memory, with the same helpers: 35 microseconds beside 7 busy programs.
- One common word that tells all groups to stop. The GPU reads the same place in the PC's memory only about once a microsecond, so 64 groups waited 50 microseconds for each other. Each group now has its own.

## Checks

`tools/check-kernel.sh` runs the tests and the disaster simulator, which compares the whole kernel with a simple model after every step. Half of its runs have two to four groups, with mail that arrives late, out of order and in pieces, sleeping tasks, groups that stop and come back, and copies of all groups. A failure prints a seed that repeats it exactly. Add `planted` to put mistakes into copies and see them caught, `gpu` for the real card, or `proofs` for cuda-oxide's safety proofs.

## Not yet

- Handle numbers do run out: giving and cancelling one handle 4 billion times uses up one row in the receiver's table until a restart. At today's speed that takes hours for each row.
- **Starting and introducing programs waits for the end of a GPU run**, up to 50 milliseconds.
- A request that waits for a channel in another group is looked at again after an eighth of the time it has waited, and at the latest after 1 millisecond. So it can notice late that the other end was closed.
- The kernels never rest, even if nobody asks for anything.
- Tasks do not run real program code, only pretend pieces, and those still run on the thread that decides.
- No test notices if the fence before a reply is missing. Why it is there follows only from NVIDIA's rules for memory.
- Nothing in the hardware stops a program from reading other memory. That needs separate address spaces.
- The proofs accept only simplified copies of the queue and handle code. They catch wrong indexes and races, not wrong logic.
