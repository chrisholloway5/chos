#!/bin/bash
# Tests sound: the mixer, the sound chip's driver, and both together in virtual
# PCs whose sound goes to files that we then measure. No real sound card or
# drive is ever used. Also plants bugs in a copy, to see that the tests notice.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
. devices/sound-vm/vm.sh # makes $vm, a temporary folder
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}"
host="$CHOS_BUILD/host" uefi="$CHOS_BUILD/vm"

cargo fmt --check -p chos-sound -p chos-sound-vm
CARGO_TARGET_DIR="$uefi" cargo clippy -q --release -p chos-sound-vm --target x86_64-unknown-uefi -- -D warnings &
clippy=$!
CARGO_TARGET_DIR="$host" cargo clippy -q --release -p chos-sound --all-targets -- -D warnings
wait $clippy
# Drivers hold no pointers and take no memory. Only the test program may.
if grep -rnE '\bunsafe\b|\*(const|mut) |extern crate|\bdyn\b|alloc::' devices/sound/src --include='*.rs' \
    | grep -vE '/tests\.rs:|/measure\.rs:'; then
    echo "the driver and the mixer must not contain any of this"
    exit 1
fi
CARGO_TARGET_DIR="$uefi" cargo build -q --release -p chos-sound-vm --target x86_64-unknown-uefi
CARGO_TARGET_DIR="$host" cargo build -q --release -p chos-sound --example listen
CARGO_TARGET_DIR="$host" timeout 60 cargo test -q --release -p chos-sound --lib > "$vm/tests.log" 2>&1 \
    || { cat "$vm/tests.log"; exit 1; }
grep '^test result' "$vm/tests.log"
make_start_disk "$uefi/x86_64-unknown-uefi/release/chos-sound-vm.efi"

# Starts a PC and checks what it says and what it sounds like.
check_pc() { # folder, test, sound devices...
    local pc="$vm/$1" test=$2 status try sound
    shift 2
    # If this PC is too busy to keep the virtual one supplied with sound, the
    # virtual one notices that itself and says so. Only then do we try again.
    for try in 1 2 3; do
        status=0
        start_pc "$pc" "$test" "$@" > "$pc.log" 2>&1 || status=$?
        grep -q 'this PC was too busy' "$pc/serial.log" || break
    done
    if [ $status -ne 33 ]; then # 0x10 * 2 + 1
        echo "FAILED $(basename "$pc"), exit code $status, try $try"
        head -c 2000 "$pc.log"
        tail -n 5 "$pc/serial.log" | tr -d '\033'
        return 1
    fi
    sound="$pc/out.wav"
    [ "$test" != record ] || sound="$pc/out.raw"
    case $test in
        no-*) ;;
        *) "$host/release/examples/listen" "$test" "$sound" || return 1 ;;
    esac
    echo "passed: $(basename "$pc")"
}

plant() { # name, file, what to replace, what with (as for sed), the test that must notice
    local copy="$vm/bugs/$1"
    mkdir -p "$copy"
    cp -r devices/sound devices/bus rust-toolchain.toml "$copy"
    printf '[workspace]\nmembers = ["sound", "bus"]\nresolver = "3"\n[profile.release]\nopt-level = 1\n' > "$copy/Cargo.toml"
    sed -i "s/$3/$4/" "$copy/sound/src/$2"
    if cmp -s "$copy/sound/src/$2" "devices/sound/src/$2"; then
        echo "FAILED: the bug $1 could not be planted"
        return 1
    fi
    cd "$copy"
    export CARGO_TARGET_DIR="$CHOS_BUILD/bugs/$1" CARGO_BUILD_JOBS=2
    if ! cargo test -q --release --offline -p chos-sound --lib --no-run > build.log 2>&1; then
        echo "FAILED: the bug $1 does not build"
        cat build.log
        return 1
    fi
    # Only the right test counts. Anything else, such as a PC that is too busy,
    # would prove nothing, and some other tests never end with a bug in there.
    timeout 60 cargo test --release --offline -p chos-sound --lib -- "$5" > run.log 2>&1 || true
    if ! grep -q "$5 \.\.\. FAILED" run.log; then
        echo "FAILED: $5 did not notice the bug $1"
        tail -n 20 run.log
        return 1
    fi
    echo "noticed the bug $1: $5"
}

jobs=()
start() {
    local name="$1-$2"
    "$@" > "$vm/$name.result" 2>&1 &
    jobs+=("$!:$name")
}
finish() {
    local job
    for job in "${jobs[@]}"; do
        wait "${job%%:*}" || failed=1
        cat "$vm/${job#*:}.result"
    done
    jobs=()
}
failed=0

start plant old-sound-again hda\/stream.rs 'bus.store32(self.frame(from + i), 0)?;' '' \
    if_we_are_late_there_is_silence_not_old_sound
start plant any-answer-will-do hda\/mod.rs 'from \& 0x1f == self.address' 'from < 99' \
    confusing_answers_do_not_confuse_us
start plant no-time-limit hda\/mod.rs 'const ANSWER_US: u64 = .*' 'const ANSWER_US: u64 = u64::MAX;' \
    a_broken_device_is_given_up_with_a_reason
start plant speakers-stay-on hda\/codec.rs '!self.routes\[..index\]' 'true || !self.routes[..index]' \
    a_laptop_plays_through_its_speakers_or_headphones
start plant no-fade-at-the-end mixer.rs 'wanted.min(ready)' 'wanted' \
    nothing_ever_clicks
start plant too-loud-is-cut-off mixer.rs 'recovered.min(self.safe).min(safe_gain(peak))' 'recovered' \
    too_much_at_once_is_turned_down_not_clipped
start plant rough-filter resample.rs 'place \& 0xffff' '0 \& place' \
    tones_keep_their_height_at_every_rate
start plant reset-without-waiting hda\/mod.rs 'if self.still_running(bus)? == 0 ||' 'if true ||' \
    streams_have_stopped_before_a_reset_or_a_restart
start plant loud-first-moment mixer.rs 'self.now = self.goal();' '' \
    a_quiet_program_is_quiet_from_its_first_moment
bugs=("${jobs[@]}") jobs=()

# Four virtual PCs at most, because others use this PC too.
start check_pc tones tones -device ich9-intel-hda -device hda-duplex,audiodev=sound
start check_pc volume volume -device intel-hda -device hda-output,audiodev=sound
start check_pc record record -device intel-hda -device hda-micro,audiodev=sound
start check_pc recover recover -device intel-hda -device hda-micro,audiodev=sound
finish
start check_pc no-codec no-codec -device intel-hda
start check_pc no-device no-device
jobs+=("${bugs[@]}")
finish

# The listener must be strict too: take one millisecond out of a good file.
if [ $failed -eq 0 ]; then
    head -c $((44 + 4 * 48000)) "$vm/tones/out.wav" > "$vm/gap.wav"
    tail -c +$((45 + 4 * 48048)) "$vm/tones/out.wav" >> "$vm/gap.wav"
    if "$host/release/examples/listen" tones "$vm/gap.wav" > /dev/null 2>&1; then
        echo "FAILED: a gap of one millisecond was not heard"
        failed=1
    else
        echo "a gap of one millisecond is heard"
    fi
fi
exit $failed
