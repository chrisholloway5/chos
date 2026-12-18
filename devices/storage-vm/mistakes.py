"""Plants one mistake at a time in a copy of the driver, and checks that the tests
notice. Usage: mistakes.py FOLDER, where the copies go. Used by check-storage.sh.
"""

import os
import pathlib
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

MISTAKES = [
    ("the gate forgets the length of a write", "gate.rs",
     "first - range_first <= range_blocks - blocks",
     "first - range_first <= range_blocks"),
    ("the gate accepts any serial number", "gate.rs",
     "named.is_empty() || !same(named, trim(&drive.serial))",
     "named.is_empty()"),
    ("the gate stays open after a restart", "drive.rs",
     "        self.gate.lock();\n        self.fault = Some(error);",
     "        self.fault = Some(error);"),
    ("the gate is asked only once, before waiting", "drive.rs",
     "Kind::Write => match self.gate.permit(first, blocks) {",
     "Kind::Write => match everything(&self.identity).permit(first, blocks) {"),
    ("buffers come back before the drive has stopped", "drive.rs",
     "        self.state = State::Stopping;\n    }\n\n    fn give_up_requests",
     "        self.state = State::Stopping;\n        self.give_up_requests();\n"
     "    }\n\n    fn give_up_requests"),
    ("a restart does not put unflushed writes in doubt", "drive.rs",
     "self.in_doubt = true;", ""),
    ("requests have no time limit", "drive.rs",
     "entry.stage == Stage::Sent && now > entry.deadline",
     "entry.stage == Stage::Sent && now == u64::MAX"),
    ("NVMe: any answer counts for any request", "nvme.rs",
     "Some(sent) if number != 0 && *sent == number => *sent = 0,",
     "Some(sent) => *sent = 0,"),
    ("NVMe: the mark for new answers never turns", "nvme.rs",
     "queue.phase ^= 1;", ""),
    ("NVMe: memory is taken to be in one piece", "nvme.rs",
     "let address = bus.device_address(entry.data_at + page * PAGE)?;",
     "let address = bus.device_address(entry.data_at)? + (page * PAGE) as u64;"),
    ("NVMe: an answer to nobody counts", "nvme.rs",
     "number != 0 && *sent == number", "*sent == number"),
    ("NVMe: a failed flush before shutting down is ignored", "nvme.rs",
     "self.save_failed = answer.ending != Ending::Good;", ""),
    ("shutting down hides writes that are in doubt", "drive.rs",
     "if self.in_doubt {\n                    // No", "if false {\n                    // No"),
    ("SATA: nobody looks whether the drive was swapped", "ahci.rs",
     "            self.events(bus)?;\n", ""),
    ("SATA: a controller that was reset counts as finished", "ahci.rs",
     "self.read(bus, COMMAND)? & START != 0 {", "true || self.read(bus, COMMAND)? != 0 {"),
    ("SATA: a dropped write is called unsent", "drive.rs",
     "if entry.deadline == 0 { error } else { Error::Lost }", "error"),
    ("SATA: a flush does not wait for the writes", "ahci.rs",
     "(!queued && others != 0)", "(!queued && others == u32::MAX)"),
    ("SATA: dropped requests count as done", "ahci.rs",
     "self.dropped = self.queued & !(1 << index);",
     "self.good |= self.queued & !(1 << index);"),
]

# Only for the mistake that needs a gate that is always open.
EVERYTHING = """
fn everything(drive: &Identity) -> Gate {
    let mut gate = Gate::locked();
    let _ = gate.unlock(drive, &drive.serial, 0, drive.blocks);
    gate
}
"""


def notice(number):
    name, file, right, wrong = MISTAKES[number]
    copy = pathlib.Path(sys.argv[1]) / f"mistake-{number}"
    for crate in ("bus", "storage"):
        shutil.copytree(f"devices/{crate}", copy / "devices" / crate)
    (copy / "Cargo.toml").write_text('[workspace]\nresolver = "3"\nmembers = ["devices/*"]\n')
    path = copy / "devices/storage/src" / file
    text = path.read_text()
    if text.count(right) != 1:
        return f"FAIL {name}: the line to spoil was not found"
    text = text.replace(right, wrong)
    path.write_text(text + EVERYTHING if "everything(" in wrong else text)

    environment = dict(os.environ, CARGO_TARGET_DIR=str(copy / "target"), CARGO_BUILD_JOBS="2")
    test = ["cargo", "test", "-q", "--offline", "--release", "--lib", "--tests"]
    run = lambda extra: subprocess.run(test + extra, cwd=copy, env=environment, text=True,
                                       capture_output=True, timeout=40)
    built = run(["--no-run"])
    if built.returncode != 0:
        return f"FAIL {name}: did not even build\n{built.stderr}"
    result = run(["--no-fail-fast"])
    if result.returncode == 0:
        return f"FAIL {name}: NOBODY NOTICED"
    failed = result.stdout.count("FAILED") - result.stdout.count("test result: FAILED")
    if failed < 1:
        return f"FAIL {name}: something else went wrong\n{result.stdout}{result.stderr}"
    return f"ok   caught by {failed} tests: {name}"


with ThreadPoolExecutor(6) as pool:
    lines = list(pool.map(notice, range(len(MISTAKES))))
print("\n".join(lines))
sys.exit(any(line.startswith("FAIL") for line in lines))
