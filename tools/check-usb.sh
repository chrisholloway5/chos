#!/bin/bash
# Tests the USB drivers: unit tests with pretend devices that misbehave, the real
# driver in virtual PCs with virtual devices, and bugs planted in a copy to see
# that the tests notice. No real USB device, drive or sound card is ever used.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}"
export CARGO_TARGET_DIR="$CHOS_BUILD/usb"
# Fast, but a number that gets too large still stops the test.
export CARGO_PROFILE_DEV_OPT_LEVEL=1
mkdir -p "$CHOS_BUILD"
work=$(mktemp -d "$CHOS_BUILD/usb.XXXXXX")
cleanup() {
    jobs -rp | xargs -r kill 2> /dev/null || true
    wait 2> /dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

target=x86_64-unknown-uefi
cargo fmt --check -p chos-usb -p chos-usb-vm
cargo clippy -q -p chos-usb --all-targets -- -D warnings
cargo clippy -q --release -p chos-usb-vm --target $target -- -D warnings
# Drivers hold no pointers and take no memory. Only tests may.
if grep -nE '\bunsafe \{|\*(const|mut) |extern crate|\bdyn\b|\balloc::|\bfn\(' devices/usb/src/*.rs \
    | grep -vE 'tests\.rs:|pretend\.rs:'; then
    echo "the driver must not contain any of this"
    exit 1
fi
cargo build -q --release -p chos-usb-vm --target $target
cargo test -q -p chos-usb --lib --no-run 2> "$work/tests.log" || { cat "$work/tests.log"; exit 1; }

plant() { # name, file, what to replace, with what, the test that must notice
    local copy="$work/$1"
    mkdir "$copy"
    cp -r devices/usb devices/bus rust-toolchain.toml "$copy"
    printf '[workspace]\nmembers = ["usb", "bus"]\nresolver = "3"\n' > "$copy/Cargo.toml"
    python3 -I - "$copy/usb/src/$2" "$3" "$4" << 'EOF'
import sys
path, old, new = sys.argv[1:]
text = open(path).read()
assert text.count(old) == 1, f"{old!r} is there {text.count(old)} times"
open(path, "w").write(text.replace(old, new))
EOF
    cd "$copy"
    export CARGO_TARGET_DIR="$CHOS_BUILD/usb-planted/$1" CARGO_BUILD_JOBS=2
    if ! cargo test -q --offline -p chos-usb --lib --no-run > build.log 2>&1; then
        echo "FAILED: the bug $1 does not build"
        cat build.log
        return 1
    fi
    timeout 60 cargo test --offline -p chos-usb --lib -- "$5" > run.log 2>&1 || true
    if ! grep -q "$5 \.\.\. FAILED" run.log; then
        echo "FAILED: $5 did not notice the bug $1"
        tail -n 20 run.log
        return 1
    fi
    echo "ok   noticed the bug $1: $5"
}

pids=() names=()
start() { # name, command...
    local name=$1
    shift
    "$@" > "$work/$name.result" 2>&1 &
    pids+=($!) names+=("$name")
}
start vms python3 devices/usb-vm/vm.py "$CARGO_TARGET_DIR/$target/release/chos-usb-vm.efi"
start unit timeout 60 cargo test -q -p chos-usb --lib -- --show-output
bug() { start "$1" plant "$@"; }
bug writes-locked-blocks stick.rs 'if task == Task::Write && !s.may_write()' 'if false' \
    a_stick_is_only_written_where_it_was_unlocked
bug stays-unlocked-for-a-new-card stick.rs "            s.lock();
            s.blocks = 0;" '            s.blocks = 0;' another_card_in_the_reader_locks_it_again
bug takes-any-answer stick.rs 'tag != s.tag' 'false' \
    a_stick_that_breaks_the_rules_is_reset_then_given_up
bug hides-missing-data stick.rs 'Task::Read | Task::Write if s.got != s.length' \
    'Task::Write if s.got != s.length' missing_data_is_noticed_even_if_the_stick_hides_it
bug believes-half-a-write stick.rs 'Task::Read | Task::Write if s.got != s.length' \
    'Task::Read if s.got != s.length' a_write_that_was_not_taken_whole_is_reported
bug stays-unlocked-when-unsure stick.rs '0 | 2 | 6 => Trouble::NotReady' \
    '2 | 6 => Trouble::NotReady' a_failure_without_a_clear_reason_locks_the_stick
bug loses-a-paused-speaker speaker.rs 'if p.waiting < s.tell_every || last_one' 'if last_one' \
    a_pause_in_the_sound_does_not_lose_the_speaker
bug believes-any-length pipe.rs ' && t.left <= p.length' '' a_million_random_answers_do_no_harm
bug keys-stay-down lib.rs 'self.hids[h].let_go(id, &mut self.news);' '' \
    keys_come_up_when_the_keyboard_is_pulled_out
bug shows-half-a-job pipe.rs 'p.ring.push_held(&mut self.bus, words)?' \
    'p.ring.push(&mut self.bus, words)?' sticks_are_read_correctly
bug reads-short-reports hid.rs '(body.len() as u32) * 8 < self.reports[report].input' 'false' \
    reports_that_do_not_fit_are_ignored

failed=0
for i in "${!pids[@]}"; do
    wait "${pids[$i]}" || failed=1
    if [ "${names[$i]}" = unit ]; then
        grep -E 'wrong answers|^test result|panicked|^seed|left:|right:' "$work/unit.result" || cat "$work/unit.result"
    else
        cat "$work/${names[$i]}.result"
    fi
done
exit $failed
