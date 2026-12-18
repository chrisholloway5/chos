"""Runs the USB test program in virtual PCs and judges what it does.

Use: tools/check-usb.sh, which builds the program first.

Every device is one that QEMU pretends to have. Every drive and sound is a file in
a new temporary folder. There is no network, and no real device is ever used.
"""

import json
import math
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import wave
from concurrent.futures import ThreadPoolExecutor

MIB = 1 << 20
STICK_LEN = 3 * MIB
# Seconds for one virtual PC. Ten is usual, but QEMU's own stick forgets to answer
# once in many thousand reads, and starting it again takes a while.
LIMIT = 45


class Failed(Exception):
    pass


def check(good, problem):
    if not good:
        raise Failed(problem)


class PC:
    """One virtual PC with a USB controller, and nothing else of interest."""

    def __init__(self, folder, name, parts):
        self.lines, self.at = [], 0
        self.name = name
        self.folder = os.path.join(folder, name)
        os.mkdir(self.folder)
        start = os.path.join(self.folder, "startup.img")
        shutil.copyfile(os.path.join(folder, "startup.img"), start)
        shutil.copyfile("/usr/share/OVMF/OVMF_VARS_4M.fd", os.path.join(self.folder, "vars"))
        self.talk = os.path.join(self.folder, "qmp")
        for part in parts:
            if stick := re.search(r"@(\w+\.stick)", part):
                with open(os.path.join(self.folder, stick[1]), "wb") as file:
                    file.write(os.urandom(STICK_LEN))
        parts = [part.replace("@", self.folder + "/") for part in parts]
        command = [
            "qemu-system-x86_64", "-machine", "q35,accel=kvm:tcg", "-m", "256M",
            "-display", "none", "-no-reboot", "-nodefaults", "-vga", "none", "-net", "none",
            "-drive", "if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd",
            "-drive", f"if=pflash,format=raw,unit=1,file={self.folder}/vars",
            "-drive", f"if=none,id=startup,format=raw,file={start}",
            "-device", "ide-hd,drive=startup,bootindex=0",
            "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
            "-serial", "stdio", "-qmp", f"unix:{self.talk},server=on,wait=off",
            "-device", "qemu-xhci,id=xhci,p2=8,p3=8",
        ] + parts
        self.errors = open(os.path.join(self.folder, "qemu.log"), "w+")
        self.process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.errors
        )
        self.end = time.monotonic() + LIMIT
        self.news = threading.Condition()
        threading.Thread(target=self.listen, daemon=True).start()
        self.qmp = None

    def listen(self):
        for line in self.process.stdout:
            with self.news:
                self.lines.append(line.decode("utf-8", "replace").strip())
                self.news.notify()
        with self.news:
            self.lines.append("(switched off)")
            self.news.notify()

    def wait(self, pattern):
        """The next line that matches. Lines before it are skipped."""
        with self.news:
            while True:
                while self.at < len(self.lines):
                    line = self.lines[self.at]
                    self.at += 1
                    if found := re.fullmatch(pattern, line):
                        return found
                    check("PANIC" not in line and line != "(switched off)",
                          f"{line!r} while waiting for {pattern!r}")
                left = self.end - time.monotonic()
                check(left > 0, f"no {pattern!r} in time")
                self.news.wait(left)

    def next(self, *expected):
        """The very next lines must be exactly these."""
        for line in expected:
            got = self.wait(".*").group(0)
            check(got == line, f"got {got!r}, not {line!r}")

    def quiet(self, seconds):
        """Nothing at all may be said for a while."""
        time.sleep(seconds)
        with self.news:
            check(self.at == len(self.lines), f"unexpected: {self.lines[self.at:]}")

    def say(self, line):
        self.process.stdin.write(line.encode() + b"\n")
        self.process.stdin.flush()

    def ask(self, line, pattern):
        self.say(line)
        return self.wait(pattern)

    def monitor(self, what, **more):
        if self.qmp is None:
            link = socket.socket(socket.AF_UNIX)
            link.settimeout(10)
            link.connect(self.talk)
            self.qmp = link.makefile("rw")
            self.qmp.readline()
            self.monitor("qmp_capabilities")
        self.qmp.write(json.dumps({"execute": what, "arguments": more}) + "\n")
        self.qmp.flush()
        while True:
            answer = json.loads(self.qmp.readline())
            check("error" not in answer, f"QEMU refused {what}: {answer}")
            if "return" in answer:
                return answer["return"]

    def input(self, *events):
        self.monitor("input-send-event", events=list(events))

    def key(self, name, down):
        self.input({"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": name}}})

    def stop(self):
        self.say("quit")
        code = self.process.wait(timeout=10)
        check(code == 0x10 * 2 + 1, f"QEMU exit code {code}")

    def kill(self):
        self.process.kill()
        self.process.wait()


def move(axis, value):
    return {"type": "rel", "data": {"axis": axis, "value": value}}


def place(axis, value):
    return {"type": "abs", "data": {"axis": axis, "value": value}}


def button(name, down):
    return {"type": "btn", "data": {"button": name, "down": down}}


def sum_of(data):
    """The same simple sum as in test.rs."""
    total = 0xCBF29CE484222325
    for byte in data:
        total = (total ^ byte) * 0x100000001B3 & (1 << 64) - 1
    return f"{total:016x}"


def connected(pc, kinds):
    return pc.wait(rf"connected (\d+) kinds={kinds} .*").group(1)


# --- The tests. Each gets its own virtual PC. "@" in a name stands for its folder.


def test_input(pc):
    """Keyboard behind two hubs, mouse and tablet: every key and movement arrives."""
    pc.wait("status Running")
    found = sorted(pc.wait(r"connected \d+ kinds=(\d) .*")[1] for _ in range(4))
    check(found == ["1", "1", "2", "2"], f"found {found}")
    pc.quiet(0.3)

    # Every letter and digit, one after the other.
    table = [(c, 4 + i) for i, c in enumerate("abcdefghijklmnopqrstuvwxyz")]
    table += [(c, 0x1E + i) for i, c in enumerate("1234567890")]
    table += [("ret", 0x28), ("esc", 0x29), ("spc", 0x2C), ("f12", 0x45), ("up", 0x52)]
    pc.key("a", True)
    keyboard = pc.wait(r"key (\d+) 04 1")[1]
    pc.key("a", False)
    pc.next(f"key {keyboard} 04 0")
    for name, number in table:
        # One at a time: QEMU's keyboard itself forgets keys after 16 events.
        pc.key(name, True)
        pc.key(name, False)
        pc.next(f"key {keyboard} {number:02x} 1", f"key {keyboard} {number:02x} 0")
    # Several at once, let go in another order.
    for name in ("shift", "a", "b"):
        pc.key(name, True)
    for name in ("a", "shift", "b"):
        pc.key(name, False)
    for number, down in ((0xE1, 1), (4, 1), (5, 1), (4, 0), (0xE1, 0), (5, 0)):
        pc.next(f"key {keyboard} {number:02x} {down}")
    pc.ask("lights 2", "ok")

    pc.input(move("x", 5), move("y", -7))
    mouse = pc.wait(r"move (\d+) 5 -7")[1]
    pc.input(move("x", -127), move("y", 100))
    pc.next(f"move {mouse} -127 100")
    for name, number in (("left", 1), ("right", 2), ("middle", 3)):
        pc.input(button(name, True))
        pc.next(f"button {mouse} {number} 1")
        pc.input(button(name, False))
        pc.next(f"button {mouse} {number} 0")
    pc.input(button("wheel-up", True))
    pc.next(f"scroll {mouse} 1 0")
    pc.input(button("wheel-up", False))

    # The tablet says where it is, from 0 to 32,767. We tell it from 0 to 65,535.
    # It comes later, because QEMU gives it all the buttons once it is there.
    pc.monitor("device_add", driver="usb-tablet", id="tablet", bus="xhci.0", port="1.5")
    tablet = connected(pc, 2)
    for x, y in ((0x7FFF, 0), (0, 0x7FFF), (0x4000, 0x2000), (1, 2)):
        pc.input(place("x", x), place("y", y))
        got = pc.wait(r"place (\d+) (\d+) (\d+)")
        want = (tablet, str(x * 65535 // 32767), str(y * 65535 // 32767))
        check(got.groups() == want, f"tablet: {got.groups()}, not {want}")
    pc.input(button("right", True), button("left", True))
    pc.next(f"button {tablet} 1 1", f"button {tablet} 2 1")
    pc.input(button("right", False))
    pc.next(f"button {tablet} 2 0")
    pc.input(button("left", False), button("wheel-down", True))
    pc.next(f"button {tablet} 1 0", f"scroll {tablet} -1 0")
    check(len({keyboard, mouse, tablet}) == 3, "devices are mixed up")
    pc.quiet(0.2)


test_input.parts = [
    "-device", "usb-hub,id=hub1,bus=xhci.0,port=1",
    "-device", "usb-hub,id=hub2,bus=xhci.0,port=1.3",
    "-device", "usb-kbd,id=kbd,bus=xhci.0,port=1.3.2",
    "-device", "usb-mouse,id=mouse,bus=xhci.0,port=2,usb_version=1",
]


def test_plug(pc):
    """Plugging and unplugging while running, with keys held down."""
    pc.wait("status Running")
    hub = connected(pc, 1)
    numbers = set()

    def plug(driver, name, port, kinds, **more):
        pc.monitor("device_add", driver=driver, id=name, bus="xhci.0", port=port, **more)
        number = connected(pc, kinds)
        check(number not in numbers, "an old number was used again")
        numbers.add(number)
        return number

    for turn in range(3):
        # In a socket of the PC, then in one of the hub.
        for port in ("2", "1.4"):
            keyboard = plug("usb-kbd", "kbd", port, 2)
            pc.key("shift", True)
            pc.key("x", True)
            pc.next(f"key {keyboard} e1 1", f"key {keyboard} 1b 1")
            # Pulled out with keys down: they must come up by themselves.
            pc.monitor("device_del", id="kbd")
            pc.next(f"key {keyboard} 1b 0", f"key {keyboard} e1 0", f"disconnected {keyboard}")
            pc.key("x", False)
            pc.key("shift", False)

    # A hub with things in it, pulled out as a whole.
    inner = plug("usb-hub", "inner", "1.2", 1)
    mouse = plug("usb-mouse", "mouse", "1.2.1", 2)
    keyboard = plug("usb-kbd", "kbd", "1.2.8", 2)
    pc.key("q", True)
    pc.next(f"key {keyboard} 14 1")
    pc.monitor("device_del", id="inner")
    gone = [pc.wait(r"key \d+ 14 0|disconnected (\d+)")[0] for _ in range(4)]
    want = [f"key {keyboard} 14 0"] + [f"disconnected {n}" for n in (inner, mouse, keyboard)]
    check(sorted(gone) == sorted(want), f"{gone}")
    pc.key("q", False)

    # A stick pulled out in the middle of reading.
    stick = plug("usb-storage", "stick", "3", 4, drive="stick", serial="PULL")
    pc.wait(f"stick {stick} .*")
    pc.say(f"read {stick} 0 {STICK_LEN // 512}")
    pc.monitor("device_del", id="stick")
    pc.wait(rf"disconnected {stick}")
    # And after all that, everything still works.
    keyboard = plug("usb-kbd", "last", "2", 2)
    pc.key("z", True)
    pc.next(f"key {keyboard} 1d 1")
    pc.key("z", False)
    pc.next(f"key {keyboard} 1d 0")
    check(hub not in numbers, "the hub was lost on the way")


test_plug.parts = [
    "-device", "usb-hub,id=hub1,bus=xhci.0,port=1",
    "-drive", "if=none,id=stick,format=raw,file=@one.stick",
]


def test_stick(pc):
    """Sticks at three speeds: the bytes match, and writing needs unlocking."""
    pc.wait("status Running")
    ready = {}
    while len(ready) < 3:
        number, blocks, size, serial = pc.wait(r"stick (\d+) (\d+) (\d+) (\S*)").groups()
        ready[serial] = (number, int(blocks), int(size))
    files = {"FAST-1": ("one", 512), "SLOW-2": ("two", 512), "BIG-3": ("three", 4096)}
    for serial, (name, size) in files.items():
        data = open(f"{pc.folder}/{name}.stick", "rb").read()
        number, blocks, got_size = ready[serial]
        check((blocks, got_size) == (len(data) // size, size), f"{serial}: {ready[serial]}")
        got = pc.ask(f"read {number} 0 {blocks}", r"copied \d+ (.*)")[1]
        check(got == sum_of(data), f"{serial}: the bytes read do not match the file")
        # One block at the very end, then one past it.
        got = pc.ask(f"read {number} {blocks - 1} 1", r"copied \d+ (.*)")[1]
        check(got == sum_of(data[-size:]), f"{serial}: the last block does not match")
        pc.ask(f"read {number} {blocks - 1} 2", f"refused {number} BadRange")
        pc.ask(f"write {number} 0 1", f"refused {number} ReadOnly")

    # Unlock the wrong way, then some blocks of one stick.
    number, blocks, _ = ready["FAST-1"]
    before = {name: open(f"{pc.folder}/{name}.stick", "rb").read() for name, _ in files.values()}
    pc.ask(f"unlock {number} SLOW-2 100 300", f"refused {number} WrongSerial")
    pc.ask(f"unlock {number} FAST 100 300", f"refused {number} WrongSerial")
    pc.ask(f"write {number} 100 1", f"refused {number} ReadOnly")
    pc.ask(f"unlock {number} FAST-1 100 300", "ok")
    pc.ask(f"write {number} 99 2", f"refused {number} ReadOnly")
    pc.ask(f"write {number} 399 2", f"refused {number} ReadOnly")
    pc.ask(f"write {ready['SLOW-2'][0]} 100 1", f"refused {ready['SLOW-2'][0]} ReadOnly")
    pc.ask(f"write {number} 100 300", r"copied .*")
    pc.ask(f"flush {number}", f"done {number}")
    want = bytearray(before["one"])
    for block in range(100, 400):
        for word in range(128):
            value = block * 0x9E3779B1 ^ word * 0x85EBCA77 ^ 0x5A5A5A5A
            at = block * 512 + word * 4
            want[at:at + 4] = (value & 0xFFFFFFFF).to_bytes(4, "little")
    check(pc.ask(f"read {number} 0 {blocks}", r"copied \d+ (.*)")[1] == sum_of(want),
          "reading back does not give what was written")
    pc.stop()
    for name, data in {**before, "one": bytes(want)}.items():
        now = open(f"{pc.folder}/{name}.stick", "rb").read()
        check(now == data, f"{name}.stick holds the wrong bytes")


test_stick.parts = [
    "-drive", "if=none,id=one,format=raw,file=@one.stick",
    "-drive", "if=none,id=two,format=raw,file=@two.stick",
    "-drive", "if=none,id=three,format=raw,file=@three.stick",
    "-device", "usb-storage,bus=xhci.0,port=1,drive=one,serial=FAST-1",
    "-device", "usb-hub,bus=xhci.0,port=2",
    "-device", "usb-storage,bus=xhci.0,port=2.1,drive=two,serial=SLOW-2",
    "-device", "usb-bot,id=big,bus=xhci.0,port=3,serial=BIG-3",
    "-device", "scsi-hd,bus=big.0,scsi-id=0,lun=0,drive=three,"
               "logical_block_size=4096,physical_block_size=4096",
]


def strength(samples, hertz, rate):
    """How much of the sound is this one tone, from 0 to 1."""
    step = 2 * math.pi * hertz / rate
    real = sum(s * math.cos(step * i) for i, s in enumerate(samples))
    other = sum(s * math.sin(step * i) for i, s in enumerate(samples))
    whole = sum(s * s for s in samples)
    return 2 * (real * real + other * other) / (len(samples) * whole) if whole else 0


def test_sound(pc):
    """A tone of 1,000 Hz, and typing while it plays."""
    pc.wait("status Running")
    speaker, keyboard = None, None
    while not (speaker and keyboard):
        got = pc.wait(r"connected (\d+) kinds=([28]) .*")
        speaker, keyboard = (got[1], keyboard) if got[2] == "8" else (speaker, got[1])
    got = pc.ask(f"play {speaker} 2000 100", rf"speaker {speaker} (\d+) (\d+) (\d+)")
    check(got.groups() == ("48000", "2", "16"), f"speaker: {got[0]}")
    pc.wait(f"playing {speaker}")
    for _ in range(20):
        pc.key("m", True)
        pc.key("m", False)
        pc.wait(f"key {keyboard} 10 1")
        pc.wait(f"key {keyboard} 10 0")
    pc.wait(rf"silent {speaker} gaps=0 lost=0")
    time.sleep(0.3)  # what is left in QEMU's own buffer
    pc.stop()

    with wave.open(f"{pc.folder}/sound.wav") as sound:
        rate, channels = sound.getframerate(), sound.getnchannels()
        check((rate, channels, sound.getsampwidth()) == (48000, 2, 2), "odd wav file")
        data = memoryview(sound.readframes(sound.getnframes())).cast("h")
    left, right = data[0::2].tolist(), data[1::2].tolist()
    heard = [i for i, s in enumerate(left) if s]
    check(heard, "the wav file is silent")
    left, right = left[heard[0]:heard[-1] + 1], right[heard[0]:heard[-1] + 1]
    seconds = len(left) / rate
    check(1.9 <= seconds <= 2.1, f"{seconds:.2f} seconds of sound, not 2")
    check(max(left) > 8000, f"too quiet: {max(left)}")
    # Cut in pieces, so that a click or a gap anywhere shows.
    piece = 4800
    worst = min(strength(part[i:i + piece], 1000, rate)
                for part in (left, right) for i in range(0, len(left) - piece, piece))
    check(worst > 0.999, f"only {worst:.4f} of some piece is the tone")
    ratio = sum(a * b for a, b in zip(left, right)) / sum(a * a for a in left)
    check(abs(ratio + 0.5) < 0.01, f"left and right are mixed up: {ratio:.3f}")


test_sound.parts = [
    "-audiodev", "wav,id=sound,path=@sound.wav,out.frequency=48000",
    "-device", "usb-audio,bus=xhci.0,port=1,audiodev=sound",
    "-device", "usb-kbd,bus=xhci.0,port=2",
]


def test_refuse(pc):
    """It does nothing where it does not see QEMU, as on a real PC."""
    pc.wait(".*This test only runs inside QEMU.*")
    time.sleep(0.5)
    pc.kill()
    check(not any("chos usb" in line for line in pc.lines), "it ran anyway")


test_refuse.parts = ["-cpu", "max,-hypervisor", "-device", "usb-kbd"]


def make_startup(folder, program):
    path = os.path.join(folder, "startup.img")
    with open(path, "wb") as image:
        image.truncate(16 * MIB)
    for command in (["mformat", "-i", path, "-T", str(16 * MIB // 512), "::"],
                    ["mmd", "-i", path, "::/EFI", "::/EFI/BOOT"],
                    ["mcopy", "-i", path, program, "::/EFI/BOOT/BOOTX64.EFI"]):
        subprocess.run(command, check=True, stdout=subprocess.DEVNULL)


def run(folder, test, results):
    name = test.__name__[5:]
    pc, problem = None, None
    start = time.monotonic()
    try:
        pc = PC(folder, name, test.parts)
        test(pc)
        if pc.process.poll() is None:
            pc.stop()
        check(not any("restarting" in line or "gave-up" in line for line in pc.lines),
              "the controller or a device had to be restarted")
    except (Failed, OSError, ValueError, subprocess.SubprocessError) as error:
        problem = f"{type(error).__name__}: {error}"
    finally:
        if pc:
            pc.kill()
    if problem:
        results[name] = f"FAIL {name}: {problem}"
        if pc:
            pc.errors.seek(0)
            last = pc.lines[-25:] + pc.errors.read().splitlines()[-5:]
            results[name] += "".join(f"\n     {line}" for line in last)
    else:
        slowest = next((line for line in pc.lines if line.startswith("slowest")), "")
        results[name] = (f"ok   {name}: {test.__doc__} "
                         f"({time.monotonic() - start:.1f} s, {slowest})")


def main():
    program, only = sys.argv[1], sys.argv[2:]
    build = os.environ["CHOS_BUILD"]
    folder = tempfile.mkdtemp(prefix="vm.", dir=build)
    try:
        make_startup(folder, program)
        tests = [t for t in (test_input, test_plug, test_stick, test_sound, test_refuse)
                 if not only or t.__name__[5:] in only]
        results = {}
        with ThreadPoolExecutor(4) as pool:  # others use this PC too
            for test in tests:
                pool.submit(run, folder, test, results)
        # A busy PC can make a virtual one too late, or leave gaps in its sound. With
        # TRY_AGAIN set, those that failed run once more, alone. A real fault fails twice.
        for test in tests if os.environ.get("TRY_AGAIN") else []:
            name = test.__name__[5:]
            first = results.get(name, f"FAIL {name}")
            if first.startswith("FAIL"):
                os.makedirs(os.path.join(folder, "again"), exist_ok=True)
                shutil.copy(os.path.join(folder, "startup.img"), os.path.join(folder, "again"))
                run(os.path.join(folder, "again"), test, results)
                results[name] += "\n     This was the second try. The first one: " + first
        for test in tests:
            print(results.get(test.__name__[5:], f"FAIL {test.__name__}"))
        return any(text.startswith("FAIL") for text in results.values())
    finally:
        shutil.rmtree(folder, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
