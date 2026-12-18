"""Makes and checks the drive files of the virtual PCs. Used by check-storage.sh.

Every path must be an ordinary file in the build folder. Devices are refused.
"""

import array
import os
import re
import stat
import struct
import sys

MASK = 0xFFFFFFFF


def open_file(path, mode):
    """Opens an ordinary file, and never a real drive."""
    path = os.path.realpath(path)
    if not path.startswith(os.path.realpath(os.environ["CHOS_BUILD"]) + os.sep):
        sys.exit(f"{path} is not in the build folder")
    if os.path.exists(path) and not stat.S_ISREG(os.stat(path).st_mode):
        sys.exit(f"{path} is not an ordinary file")
    return open(path, mode)


def pattern(seed, block, block_bytes):
    """The same as `pattern` in src/tests.rs."""
    start = (seed * 0x9E3779B1 ^ block * 0x85EBCA6B ^ (block >> 32) * 0xC2B2AE35) & MASK
    words = array.array("I")
    for i in range(block_bytes // 4):
        x = start ^ i * 0x27D4EB2F & MASK
        words.append((x ^ x >> 15) * 0x2545F491 & MASK)
    return words.tobytes()


def expect(before, after, block_bytes, *ranges):
    """The file must be as before, except for the pattern in each first:blocks:seed."""
    with open_file(before, "rb") as file:
        wanted = bytearray(file.read())
    with open_file(after, "rb") as file:
        found = file.read()
    for one in ranges:
        first, blocks, seed = map(int, one.split(":"))
        for block in range(first, first + blocks):
            at = block * block_bytes
            wanted[at : at + block_bytes] = pattern(seed, block, block_bytes)
    if found != wanted:
        wrong = [n for n in range(0, len(wanted), block_bytes)
                 if found[n : n + block_bytes] != wanted[n : n + block_bytes]]
        sys.exit(f"{len(wrong)} blocks are wrong, the first is {wrong[0] // block_bytes}")


def expect_huge(path, first, blocks, seed):
    """A huge file that was empty may hold data only where it was written."""
    first, blocks, seed = int(first), int(blocks), int(seed)
    with open_file(path, "rb") as file:
        wanted = b"".join(pattern(seed, first + n, 512) for n in range(blocks))
        file.seek(first * 512)
        if file.read(len(wanted)) != wanted:
            sys.exit("the pattern is not where it should be")
        at, size = 0, os.fstat(file.fileno()).st_size
        while at < size:
            try:
                at = os.lseek(file.fileno(), at, os.SEEK_DATA)
            except OSError:
                break  # no more data
            end = os.lseek(file.fileno(), at, os.SEEK_HOLE)
            file.seek(at)
            data = file.read(end - at)
            for n in range(0, len(data), 512):
                block = (at + n) // 512
                if any(data[n : n + 512]) and not first <= block < first + blocks:
                    sys.exit(f"block {block} was written, which is outside the range")
            at = end


def hash_file(path):
    """The same as `hash_all` in src/tests.rs."""
    with open_file(path, "rb") as file:
        words = array.array("I", file.read())
    value = 0xCBF29CE484222325
    for word in words:
        value = (value ^ word) * 0x100000001B3 & 0xFFFFFFFFFFFFFFFF
    print(f"{value:016x}")


def make_growing(path, size):
    """An empty qcow2 file. QEMU keeps its index in memory until a flush, so when
    QEMU is killed, writes that were not flushed are lost. That makes it behave
    like a real drive with a cache in a power cut."""
    cluster, size = 65536, int(size)
    tables = -(-size // (cluster * cluster // 8))
    header = struct.pack(">4sIQIIQIIQQIIQ", b"QFI\xfb", 2, 0, 0, 16, size, 0, tables,
                         cluster * 3, cluster, 1, 0, 0)
    with open_file(path, "wb") as file:
        file.write(header)
        file.seek(cluster)  # says where the list of used clusters is
        file.write(struct.pack(">Q", cluster * 2))
        file.seek(cluster * 2)  # the list: the first four are in use
        file.write(struct.pack(">4H", 1, 1, 1, 1))
        file.truncate(cluster * 4)


def check_trace(path, first, blocks):
    """QEMU lists what the drive received. Only these commands may be in it, and
    writes only for these blocks."""
    first, end = int(first), int(first) + int(blocks)
    seen = writes = 0
    with open_file(path, "r") as file:
        for line in file:
            where = None
            if found := re.match(r"pci_nvme_(io|admin)_cmd .* opc (0x\w+)", line):
                allowed = {"io": (0, 1, 2), "admin": (1, 2, 5, 6, 9)}[found[1]]
            elif found := re.match(r"(ide)_bus_exec_cmd .* cmd (0x\w+)", line):
                # Not 35, a write that is not queued: QEMU does not list its blocks,
                # and the driver never needs it with QEMU's drives.
                allowed = (0xEC, 0x25, 0xEA, 0xE0, 0x2F, 0xB0)
            elif found := re.match(r"(process_ncq)_command .* op (0x\w+)", line):
                allowed = (0x60, 0x61)
            elif found := re.match(r"pci_nvme_write .* nlb (\d+) .* lba (0x\w+)", line):
                where = int(found[2], 16), int(found[1])
            elif found := re.match(r"execute_ncq_command_write .* (\d+) sectors to LBA (\d+)", line):
                where = int(found[2]), int(found[1])
            else:
                continue
            if where is None:
                seen += 1
                if int(found[2], 16) not in allowed:
                    sys.exit(f"the drive was sent a forbidden command: {line}")
            else:
                writes += 1
                if where[0] < first or where[0] + where[1] > end:
                    sys.exit(f"a write outside the range reached the drive: {line}")
    if seen < 3:
        sys.exit("QEMU listed hardly any commands, so this check proves nothing")
    print(writes)


if __name__ == "__main__":
    globals()[sys.argv[1]](*sys.argv[2:3], *[
        int(text) if text.isdigit() else text for text in sys.argv[3:]])
