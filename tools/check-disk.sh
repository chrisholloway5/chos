#!/bin/bash
# Tests the file system. Every drive here is a pretend one, or a plain file in a temporary
# folder.
#
#   tools/check-disk.sh            unit tests, and every kind of random work for 4 seconds
#   tools/check-disk.sh long 300   the same for 300 seconds each
#   tools/check-disk.sh planted    puts mistakes into a copy and checks that the tests notice
#   tools/check-disk.sh planted 2/3   only the second third of them
#   tools/check-disk.sh gpu        on the GPU: the same bytes as the processor, and being killed
#   tools/check-disk.sh gpu 100    the same, and killed 100 times
#   tools/check-disk.sh speed      how fast it is on the GPU
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
mode=${1:-quick}
# Unlike the normal build, the tests also stop at numbers that get too large.
export CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true
threads=${CARGO_BUILD_JOBS:-6}
# A new first seed each time, so that each run tries something new. A failure prints its own.
seed=$(($(date +%s) * 1000))

mkdir -p "$CHOS_BUILD"
work=$(mktemp -d "$CHOS_BUILD/disk.XXXXXX")
cleanup() {
    jobs -p | xargs -r kill -9 2> /dev/null || true
    wait 2> /dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

random_work() { # program, kind, seconds
    timeout $(($3 + 300)) "$1" "$2" "$3" "$seed" "$threads"
}
build_sim() { # the folder of the package: says where the program is
    cargo build -q --release --features sim --manifest-path "$1/Cargo.toml"
}
target=${CARGO_TARGET_DIR:-target}

if [ "$mode" = gpu ] || [ "$mode" = speed ]; then
    gpu="$CHOS_BUILD/disk-gpu"
    cargo fmt --check --manifest-path disk/gpu/Cargo.toml
    (
        unset CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS
        cd disk/gpu
        RUSTC_BOOTSTRAP=1 CARGO_TARGET_DIR="$gpu/clippy" cargo clippy -q --release -- -D warnings
        CARGO_TARGET_DIR="$gpu" cargo oxide build -- --release > "$work/build.log" 2>&1 \
            || { cat "$work/build.log"; exit 1; }
    )
    program="$gpu/release/chos-disk-gpu"
    if [ "$mode" = speed ]; then
        "$program" speed "$work/drive"
        "$program" processor "$work/drive"
        exit
    fi
    "$program" same 3000 "$((seed / 1000))"
    build_sim disk
    mkdir "$work/bad"
    "$target/release/disk-sim" bad-drives "$work/bad" 40
    "$program" bad 150 "$work/bad"
    rm -rf "$work/bad"
    # A program that writes files is killed at a random moment, again and again. The helper
    # also loses what was not flushed, as a drive does when the power goes.
    drive="$work/drive"
    found=0
    for ((i = 1; i <= ${2:-10}; i++)); do
        : > "$work/promised"
        "$program" write "$drive" 1000000 > "$work/promised" 2> "$work/errors" &
        writer=$!
        # It takes a while to start. Then it says how much is safe. Every fourth time, it
        # may be killed before that.
        until [ -s "$work/promised" ] || [ $((i % 4)) = 0 ]; do
            kill -0 $writer 2> /dev/null || { cat "$work/errors"; exit 1; }
            sleep 0.05
        done
        sleep "$((RANDOM % 2)).$((RANDOM % 10))"
        kill -9 $writer
        wait $writer 2> /dev/null || true
        # The last line may be cut off.
        promised=$(head -c -1 "$work/promised" | tail -n 2 | head -n 1)
        # What was found the last time must still be there.
        promised=${promised:-$found}
        found=$("$program" check "$drive" "$promised")
        echo "killed: $promised versions were promised, $found are there"
        echo "$found" > "$drive.next"
    done
    exit
fi

if [ "$mode" = planted ]; then
    copy="$work/disk"
    missed=0
    count=0
    part=${2:-1/1}
    export CARGO_TARGET_DIR="$CHOS_BUILD/disk-planted"
    plant() { # which test must notice, file, what to replace, with what, and what it means
        count=$((count + 1))
        [ $((count % ${part#*/})) = $((${part%/*} % ${part#*/})) ] || return 0
        rm -rf "$copy"
        cp -r disk "$copy"
        rm -rf "$copy/gpu"
        sed -i "s|path = \"\.\./|path = \"$PWD/|" "$copy/Cargo.toml"
        printf '\n[workspace]\n' >> "$copy/Cargo.toml"
        cp Cargo.lock "$copy/"
        python3 -I - "$copy/src/$2" "$3" "$4" << 'EOF'
import sys
path, old, new = sys.argv[1:]
text = open(path).read()
assert text.count(old) == 1, f"{old!r} is there {text.count(old)} times"
open(path, "w").write(text.replace(old, new))
EOF
        local result=0
        if [ "${1%%:*}" = unit ]; then
            cargo test -q --release --lib --no-run --manifest-path "$copy/Cargo.toml" \
                2> "$work/build.log" || { cat "$work/build.log"; exit 1; }
            timeout 200 cargo test -q --release --lib --manifest-path "$copy/Cargo.toml" \
                "${1#*:}" > "$work/planted.log" 2>&1 || result=$?
        else
            build_sim "$copy" 2> "$work/build.log" || { cat "$work/build.log"; exit 1; }
            random_work "$CARGO_TARGET_DIR/release/disk-sim" "$1" 8 > "$work/planted.log" 2>&1 \
                || result=$?
        fi
        if [ $result = 0 ]; then
            echo "MISSED: $5"
            missed=1
        else
            echo "caught: $5"
            grep -A1 -m1 'panicked at' "$work/planted.log" | tail -n 1 | cut -c1-110 \
                | sed 's/^/    /' || true
        fi
    }
    plant cuts save.rs '                    self.want_flush = 1;
                    Stage::Flush
' '                    Stage::Flush
' "writes the head before the rest is safe"
    plant cuts save.rs '                    self.want_flush = 1;
                    Stage::FlushHead' '                    Stage::FlushHead' \
        "promises a save before its head is safe"
    plant cuts save.rs '.addr = self.shape.head(self.epoch);' '.addr = self.shape.head(0);' \
        "writes each head over the last one"
    plant cuts disk.rs 'head.commit > best.commit && ' '' "opens an old save"
    plant cuts map.rs '                    self.pocket_held[pocket].words[word] |= bit;
' '' "uses blocks again that the last save needs"
    plant faults cache.rs 'let good = same(sum, &self.frames[i].check) && self.makes_sense(frame);' \
        'let good = self.makes_sense(frame);' "believes blocks with a wrong checksum"
    plant unit:checks cache.rs 'if wrong != 0 && in_time' 'if wrong == 99 && in_time' \
        "does not repair a bad copy"
    plant unit:numbers disk.rs 'self.next_unique = best.unique_limit;' \
        'self.next_unique = best.unique_limit - (1 << 32);' \
        "uses a number twice that encryption may use only once"
    plant forgetful tree.rs '            self.leaf_beside(&path, 0)?;
' '' "begins to change something before all of it is in memory"
    plant work shares.rs 'self.change_share(part, whole, part.extra + 1)?;' '' \
        "does not count who uses a shared block"
    plant work map.rs 'release.own == 0 && release.birth <= self.head.newest' \
        'release.own == 0 && release.birth < self.head.newest' "frees a block that a snapshot needs"
    plant work files.rs 'self.blocks[frame as usize].clear_from(rest as usize);' '' \
        "shows old contents when a file grows again"
    plant work files.rs 'if record.trail != 0 || self.is_copied(id.number) {' \
        'if self.is_copied(id.number) {' "makes a file longer before old contents are gone"
    plant full files.rs '(self.head.blocks / 64).clamp(256, 1 << 18)' '0' "keeps no space back"
    plant work map.rs '                if self.forget_address(region * REGION + bit as u64) != 0 {
                    break;
                }
' '' "remembers what was in a block that is used again"
    plant work snapshots.rs '.set_long(at + DEAD_FROM, self.head.next_serial);
        self.head.roots[LEFT]' '.set_long(at + DEAD_FROM, 0);
        self.head.roots[LEFT]' "gives up blocks that going back has brought to life again"
    plant unit:nodes node.rs '                if words != 8 {
                    return false;
                }
' '' "reads after the end of a node"
    plant hostile files.rs 'if fits { Ok(id) } else { Err(Error::Damaged) }' 'Ok(id)' \
        "follows folders that lead in circles"
    plant hostile map.rs '            if block.words[word] & fixed != fixed {
                return false;
            }
' '' "believes a space map that gives away the head"
    plant hostile head.rs '        self.place &= 1;
' '' "looks for the space map outside the drive"
    plant hostile disk.rs 'let inside = shape.holds(addr[0], 1) && shape.holds(addr[1], 1);' \
        'let inside = true;' "believes any address in the head"
    plant unit:checks scrub.rs 'self.scrub.report.damaged += 1;' '' \
        "does not tell about a damaged file"
    plant unit:checks scrub.rs '            good[copy] = self.is_good_probe(frames[copy]);' \
        '            good[copy] = copy == 1 || self.is_good_probe(frames[copy]);' \
        "never looks at the second copy"
    plant unit:checks scrub.rs 'if mapped != 0 && !self.is_marked(addr[copy]) {' 'if false {' \
        "does not compare with the space map"
    plant unit:checks disk.rs 'head.must_know != 0' 'false' "opens an encrypted drive"
    plant unit:shell files.rs '(!sticky || who.user == record.owner' '(true || who.user == record.owner' \
        "lets people delete what others have in /tmp"
    plant unit:names names.rs 'return lower(code as u8) as u32;' 'return code;' \
        "takes Notes and notes for two names"
    plant unit:nodes node.rs 'if self.is_at(slot, key) { slot } else { slot - 1 }' 'slot - 1' \
        "looks on the wrong side of a key"
    plant unit:formatting disk.rs 'self.frames[frame as usize].addr = self.shape.head(place);' \
        'self.frames[frame as usize].addr = self.shape.head(0);' "leaves old heads behind"
    plant unit:together disk.rs 'if self.read_only != 0 {
            (self.safe, self.safe_changes)' 'if true {
            (self.safe, self.safe_changes)' \
        "promises what a drive that kept running has not flushed"
    plant unit:together copying.rs 'child = self.entry_after(&root, &key)?;' \
        'child = self.next_entry(&root, here.old_parent)?;' \
        "goes on in another folder when a file moves while it is copied"
    plant unit:together copying.rs 'if self.copying.root != 0 && self.drain > 0 {' 'if false {' \
        "two copies stop each other for ever"
    plant unit:together files.rs '            if at == Id::DOOMED {
                return Err(Error::Gone);
            }
            let Some' '            if at == Id::DOOMED {
                return Ok(record);
            }
            let Some' "lets people change half a copy"
    plant tall files.rs '        if depth >= DEPTH_MAX {
            return Err(Error::PathTooLong);
        }
        let room = DEPTH_MAX - depth - 1;' '        let room = DEPTH_MAX.saturating_sub(depth + 1);' \
        "lets a file into the deepest folder, where nothing fits"
    plant together copying.rs 'self.raise(folder, 1, 1)?;' '' "a copy does not know how deep it is"
    plant unit:together snapshots.rs 'if done && self' 'if false && done && self' \
        "gives an old answer to a new question"
    plant unit:last_number files.rs '            && self.place < NUMBER_END
' '' "lists the bin for ever"
    plant unit:last_number node.rs 'if item.at >= NUMBER_END {' 'if false {' \
        "lists the snapshots for ever"
    plant unit:no_pointer node.rs 'shape.holds(addr[0], 1) && shape.holds(addr[1], 1)' \
        'addr[0] < shape.blocks && addr[1] < shape.blocks' "writes over a head when it repairs a node"
    plant unit:a_missing_save disk.rs 'self.older = self.is_head_broken((best.commit + 1) % HEADS) as u32;' \
        '' "does not say that the newest save is gone"
    plant unit:a_missing_save cache.rs 'self.blocks[frame as usize].words[0] = !0;' '' \
        "takes a head that cannot be read for an empty place"
    exit $missed
fi

[ "$mode" = quick ] || [ "$mode" = long ] || { echo "there is no mode $mode"; exit 1; }
seconds=4
[ "$mode" = long ] && seconds=${2:-60}
cargo fmt --check -p chos-disk
cargo clippy -q -p chos-disk --all-targets --features sim -- -D warnings
cargo clippy -q -p chos-disk --lib -- -D warnings
cargo test -q --release -p chos-disk --lib
build_sim disk
sim="$target/release/disk-sim"
for kind in work together forgetful deep tall cold large full cuts full-cuts faults hostile; do
    random_work "$sim" $kind $seconds
done
if random_work "$sim" liar 3 > "$work/liar.log" 2>&1; then
    echo "a drive that lies about flushing was not noticed, so the tests are too weak"
    exit 1
fi
echo "liar: noticed, as it must be"
