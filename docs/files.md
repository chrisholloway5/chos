# The file system

The code is in [`disk/`](../disk/src). All decisions are made on the GPU. The processor only starts GPU runs and carries out reads, writes and flushes: it is told which block goes where, and nothing else.

It works on a plain file in tests. It is **not connected yet** to the desktop, which still keeps its files in memory, or to [our drive drivers](../devices/storage).

## What it promises

- **After `save` says yes, a power cut loses nothing of it.** Before that, a cut takes you back to the last save.
- **It is never half changed.** Each call happens completely or not at all. Only deleting a full folder goes in steps, deepest things first. All calls between two saves come back together or not at all.
- **Damaged data is never passed off as good.** Reading it gives an error.
- **A full drive can still be cleaned up.**
- **A hostile drive cannot hang it, crash it, or make it use memory or blocks that are not its own.**

This holds if the drive keeps its own promise: what was written before a completed flush stays. A drive that lies about flushing can lose the last saves. Damage is still noticed.

## How a save works

Nothing that the last save needs is ever written over. Changed blocks go to free places, then the blocks that point to them, up to one block that knows where everything begins: the **head**.

1. Write all changed blocks. Wait for them.
2. Flush.
3. Write the new head beside the old ones.
4. Flush. Now it is safe.

After a power cut, the newest whole head counts. If both copies of the head after it are damaged, `older` says that the newest save may be missing. Blocks that became free are used again only after step 4, because the last save still needs them until then.

**Why not a journal,** as in NTFS and ext4? A journal writes things twice, and normally protects only the structure, not what is in your files. Writing to new places also gives snapshots and cheap copies for free. ZFS, Btrfs and APFS made the same choice.

## What is on the drive

Everything is in blocks of 4,096 bytes.

| Where | What |
|---|---|
| Blocks 0 to 3 | The head. Each save writes the next of the four places |
| Blocks 4 to 15 | Free, for the keys of an encrypted drive |
| Then | The space map: one bit for each block |
| The middle | Nodes of the trees, and contents of files |
| The end | Second copies of the map and of the first 16 blocks |

**Checksums.** Every block is checked with 16 bytes of BLAKE3. The checksum is not in the block but in the one that points to it. So an old block, or one that was written to the wrong place, is noticed too. Only the head holds its own.

**Two copies** of everything that belongs to the file system, as far apart as possible. A bad copy is written again from the good one, when it is read or when you run a check. **Contents of files have one copy.** Damage to them is found, but cannot be repaired. Two copies of everything would cost half the drive. It can be added later for single folders, because each item says itself how it is stored.

**Two trees** (B+trees, where each node is one block):

- *Files*: all that belongs to a file lies together, under its number: its record (owner, rights, dates, size, name), then the names in it if it is a folder, or where its contents are. The number of a saved file is never used again, also not after it is deleted. Numbers of files that a power cut took away are.
- *Books*: the snapshots, which blocks are shared, and which are only still needed by a snapshot.

**Contents** are in runs of up to 60 blocks, each block with its own checksum. Up to 960 bytes at the end of a file stay in the tree itself. So a small file takes no block of its own, only about 210 bytes in the tree plus its contents and twice its name. A gap that was never written takes no space.

**Space map:** each part covers 128 MB. Levels above it say how much is free where, so looking for space on a 16 TB drive reads a few blocks. A part that was never used does not exist, so a new file system of any size is ready at once.

| Limit | |
|---|---|
| Drive | 8 MB to 256 TB |
| File | 1,125,899,906,842,624 bytes (1 PB) |
| Name | 255 bytes, as on Linux. Windows counts letters, and allows 255 of them |
| Path | 4,096 bytes, and 64 folders deep |
| Files, files in one folder, snapshots | Only the space |

## Snapshots and cheap copies

- **A snapshot keeps the root of the files tree.** It takes no time and no space until something changes. Each block remembers which save wrote it, so it is clear whether a snapshot still needs it. If one does, the block goes on that snapshot's list and not back to the free space.
- **Going back** makes everything as it was then. Newer changes and newer snapshots are lost. To get back one file or folder, copy it out of the snapshot.
- **A copy shares its blocks with the original** until one of them changes. The books count the users of shared blocks. A folder is copied in a hidden place and gets its name when it is complete, so nobody can see or change half of it. One folder is copied at a time. Whoever asks for a second one waits.
- **Deleting is quick for any size.** The thing moves to a hidden folder, which is cleared bit by bit, also after a power cut.

Snapshots and going back cover the whole file system. To undo a bad update and keep your newer files, the system and your files must be two file systems on two parts of the drive. The installer has to make them so.

## Names, rights and the Recycle Bin

These are the [design rules](design-rules.md), and the same as in the desktop's file tree. A test compares the two, call by call.

- Capitals are kept but not distinguished, in any language. The table is Unicode 15.1, and **it must never change**: names on a drive are in its order.
- An é that is one character and an e followed by an accent are different names. Windows and Linux do the same.
- Characters that Windows forbids are refused.
- Each person has a Recycle Bin. Administrators see all of them.

## Space kept back

1/64 of the drive, but at least 1 MB and at most 1 GB, is not for new files. Deleting may use half of it, and clearing away three quarters. So on a full drive you can always delete, unless snapshots still need everything. Then delete a snapshot.

There is no limit per person yet.

## Encryption later

Nothing is encrypted today. The format is ready:

- **A key number** beside every pointer to a block, 0 for none. Keys belong in blocks 4 to 15, locked with a password, a recovery code or the PC's security chip.
- **A number used once** beside every pointer: 8 bytes that count up, and 4 random ones from each start. Each save reserves 4 billion numbers in the head before it uses any. So a save that was cut off never has its numbers used again. A test looks at every block that reaches the drive.
- **The tag** takes the place of the checksum. Both have 16 bytes, so AES-256-GCM fits.
- **A list of features** in the head that a program must know. An older version refuses such a drive and does not write to it.

Adding it means encrypting a block where it is now hashed. A single run should always use one key. Shared blocks keep their number and key in each copy. The head and the space map stay readable: they show how full the drive is and where, but no names and no contents. The head needs a check that depends on the key, and it has room for one.

## On the GPU

`Disk` is one block of numbers without pointers. It includes the memory for blocks, 64 MB in the tests.

1. **One thread decides** (`turn`). It looks at the answers of the drive, goes on with a save, and lists blocks to hash. Programs make their calls here too.
2. **Many threads hash** all listed blocks at once, four for each block.
3. **Many threads copy** blocks between video memory and the PC's memory, and fill or check large files.
4. **The helper** reads, writes and flushes, and gives the answers to the next turn.

**A call never waits.** If a block is not in memory, the answer is `Later`, and nothing has changed. The same call works some turns later. So every call first looks at all it needs and only then changes anything. If a change ever stopped half way, the file system would stop too, and never save it.

**A save begins by itself** when half of the memory has changed. Whoever runs it should also call `save` every few seconds, and when a program asks for it.

**Opening promises nothing yet.** If only the program was stopped, the drive may not have flushed what was found. So nothing counts as safe until the first save, which begins by itself. Before the same memory is used to open a drive again, all older requests must have ended.

**Answers are kept for 30 seconds.** A snapshot, or going back, is asked for once and the answer fetched later. After 30 seconds the same call asks for a new one.

**Work per turn is bounded.** Clearing away, copying and checking go in small steps. Every walk through a tree has a limit, also if the drive has been made to lead in circles.

Why one thread? Most calls change the same few nodes, so many threads would mostly wait for each other. It is also what limits the speed: see below. Several file systems can run side by side.

## Checking and repairing

`start_check` reads both copies of everything while the file system is in use. It repairs bad copies from good ones, and reports:

- `repaired`: there was a good copy
- `damaged`: contents of a file, and which file it was last
- `lost`: both copies of a node are bad. What was below it cannot be reached
- `wrong`: things do not fit together, although the checksums are right

It does not guess. Wrong and lost things are only reported.

## Tests

`tools/check-disk.sh` runs these. All of them use a pretend drive or a plain file.

| Test | What it does |
|---|---|
| Model | Random calls by several people, compared with a simple model. The drive carries out requests in any order, and a crash loses, keeps or tears what was not flushed. After it, everything is compared, and an independent reader checks every block |
| Deep folders | Begins with about 64 folders inside each other, and most happens in the deepest |
| Several programs | Four programs make calls in turn, each before the others have finished. Files move while they are copied |
| Restart without a power cut | The program stops and the drive keeps running. Nothing may be promised that a later power cut can take away |
| Power cut at every write | A copy of the drive after each single write is opened and compared with the last promise |
| Little memory | Half of the memory is forgotten again and again |
| Full drive | Nearly always full |
| Bad drive | Reads and writes fail, bits flip, old data comes back, writes go astray |
| Lying drive | Ignores flushes. **This test must fail** |
| Harmful drive | Contents are changed at random, and then all checksums are made right. Nothing may crash, hang, leave the drive or write over a head or the space map |
| Missing head | Both copies of the newest head are damaged or cannot be read. `older` must say so, and only then |
| Single bad block | One bit is changed in a block. The check must find it, and repair it if there is a second copy |
| Desktop | The same calls to the desktop's file tree give the same answers |
| `gpu` | The GPU and the processor write the same bytes, with good and harmful drives. Then a helper program is killed at random moments, and everything promised must be there |
| `planted` | Mistakes put in on purpose must be caught |

## Speed

`tools/check-disk.sh speed`, seven runs, on a plain file. Other work was running on the same PC, so expect differences between runs.

| | GPU | One thread of the processor, same code |
|---|---|---|
| New files of 500 bytes | 6,200 to 7,000 a second | 77,000 to 96,000 a second |
| New files of 4,000 bytes | 3,200 to 3,600 a second | 45,000 to 55,000 a second |
| Write one file of 2 GB | 0.3 to 0.4 GB/s | Not measured |
| Read it again | 0.3 to 0.6 GB/s | Not measured |

Here Linux kept the file in the PC's memory. When each write had to reach the drive first, small files took up to 2.5 times as long, and large ones about the same.

**The GPU is about 13 times slower for small files.** About 95% of the time goes to the one thread that decides. One GPU thread is slow: it waits long for each piece of memory. Hashing and copying by many threads is not what holds it up.

[Best of every system](best-of.md) says that a file system on the GPU must beat the processor on large batches. **It does not do that yet.** Ways to get there, none of them tried:

- Decide about whole runs of blocks, and not about each one.
- Let many threads look up names and read, and only one change things.
- Split the tree over several deciding threads, which meet at each save.

The longest decision took 9.4 ms, and the longest turn 45 ms, while other work ran on the PC. Windows resets a card after 2 seconds.

## Not yet

- Connected to the desktop, to our drivers, or to a real drive.
- Encryption, a limit per person, a second copy of contents, and repair of lost nodes.
- Hard and symbolic links, and permission lists as in Windows. There is room for new kinds of items.
- Giving a drive a hint about free blocks (TRIM), and changing the size of a file system.
- A drive that was pulled out: it has to be opened again.
- Going round a place that can no longer be written. A save that meets one stops the file system. What was saved before stays.
- Keeping numbers secret. A file can be opened by its number without rights to the folders above it, but the rights of the file itself count. So the system must not accept numbers from programs.
- Windows and Linux cannot read this format. Moving files out needs chos.
