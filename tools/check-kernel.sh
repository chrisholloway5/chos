#!/bin/bash
# Style, lint, tests and the disaster simulator for the kernel core, alone and in groups.
#   tools/check-kernel.sh          on the processor, with 20 seconds of disasters (or SECONDS_EACH=50)
#   tools/check-kernel.sh planted  puts mistakes into copies and checks that the simulator (or a test) notices
#   tools/check-kernel.sh gpu      the same kernel on the real card, in runs of 50 ms, also with 128 programs
#                                  over 1 to 128 groups, and as 1024 groups. Some minutes
#   tools/check-kernel.sh proofs   what cuda-oxide's safety proofs accept, refuse and miss. Needs
#                                  root, and Lean v4.33.1 installed by elan in $CHOS_BUILD/elan
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}"
project="$PWD"
mkdir -p "$CHOS_BUILD"

# The simulator must also notice numbers that overflow.
simulator() {
    CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
        CARGO_TARGET_DIR="$1" cargo build -q --release -p chos-kernel --features sim --bin simulate
}

# name of the mistake, file, what to replace, what with
plant() {
    local copy="$work/$((++planted))"
    mkdir -p "$copy/kernel"
    cp -r "$project/abi" "$copy/"
    cp -r "$project/kernel/Cargo.toml" "$project/kernel/src" "$copy/kernel/"
    printf '[workspace]\nresolver = "3"\nmembers = ["abi", "kernel"]\n[profile.release]\npanic = "abort"\n' \
        > "$copy/Cargo.toml"
    if ! OLD="$3" NEW="$4" perl -0pi -e \
        'BEGIN { $n = 0 } $n += s/\Q$ENV{OLD}\E/$ENV{NEW}/; END { exit($n != 1) }' "$copy/kernel/src/$2"; then
        echo "FAILED: could not plant: $1"
        return 1
    fi
    (cd "$copy" && RUSTFLAGS=-Awarnings simulator "$work/target") || { echo "FAILED: does not build: $1"; return 1; }
    local out="$copy/out"
    # In a shell of its own, which keeps the notice of a crash out of the list.
    if (timeout 60 "$work/target/release/simulate" --seconds 25) > "$out" 2>&1; then
        # A few mistakes need rare luck there, and have a unit test instead.
        (cd "$copy" && RUSTFLAGS=-Awarnings CARGO_TARGET_DIR="$work/target" \
            timeout 100 cargo test -q -p chos-kernel -p chos-abi) > "$out" 2>&1 || true
        if grep -q '^test result: FAILED' "$out"; then
            echo "caught  $1"
            echo "        not by the simulator, but by the unit test$(grep -m1 '^    [a-z_]*tests::' "$out" | tr -s ' ')"
            return 0
        fi
        echo "MISSED  $1"
        missed=$((missed + 1))
        return 0
    fi
    grep -q '^FAIL  seed' "$out" || { echo "FAILED: ended in some other way: $1"; return 1; }
    # The seed alone must bring back exactly the same failure.
    local first seed
    first="$(grep -m1 '^FAIL  seed' "$out")"
    seed="$(sed -E 's/^FAIL  seed ([0-9]+).*/\1/' <<< "$first")"
    (timeout 60 "$work/target/release/simulate" --seed "$seed") > "$out" 2>&1 || true
    grep -qxF -- "$first" "$out" || { echo "FAILED: seed $seed did not repeat: $1"; return 1; }
    echo "caught  $1"
    echo "        ${first#FAIL  }" | cut -c 1-150
}

case "${1:-}" in
planted)
    work="$CHOS_BUILD/planted"
    rm -rf "$work"/[0-9]*
    planted=0 missed=0
    # Without a mistake nothing may fail, or the rest would prove nothing.
    simulator "$CHOS_BUILD/sim"
    "$CHOS_BUILD/sim/release/simulate" --seconds 25 > "$CHOS_BUILD/sim.log" 2>&1 \
        || { tail -5 "$CHOS_BUILD/sim.log"; echo "FAILED: without any planted mistake"; exit 1; }
    plant "copies outlive a cancelled handle" table.rs \
        'if !self.row_is_live(row.parent, row.parent_generation)' 'if false'
    plant "cancelled handles keep their number" table.rs \
        'row.cap.generation = next_generation(row.cap.generation).unwrap_or(u32::MAX);' ''
    plant "a worn-out row is used again" table.rs \
        'let worn_out = row.cap.generation == u32::MAX;' 'let worn_out = false;'
    plant "one handle more than the limit" table.rs \
        'if owner.own_rows >= owner.limits.handles' 'if owner.own_rows > owner.limits.handles'
    plant "no limit on gifts" table.rs '[program] >= GIFTS as u32' '[program] >= 2 * GIFTS as u32'
    plant "memory is not zeroed" pages.rs 'word.store(0, Ordering::Relaxed);' 'let _ = word;'
    plant "the last words of a block are not zeroed" pages.rs \
        'for word in &pool[first..first + words]' 'for word in &pool[first..first + words - 1]'
    plant "free blocks are joined without a look at their size" pages.rs \
        'found.state != UNUSED as u16 || found.order != order as u16' 'found.state != UNUSED as u16'
    plant "memory is freed at once, and again after zeroing" pages.rs \
        'pages.pages[page].next = 0;' 'pages.pages[page].next = 0; pages.give_back(page);'
    plant "the newest request is done twice" call.rs \
        'seen > 0 && request.id <= last_id' 'seen > 0 && request.id < last_id'
    plant "a changed request gets the old answer" call.rs \
        'if !same_words(&past.request, words)' 'if false'
    plant "flags are ignored" call.rs 'if request.flags != 0' 'if false'
    plant "later requests overtake waiting ones" call.rs \
        'must |= wait.request.code == code && wait.object == object;' ''
    plant "more rights than the original" call.rs \
        'let copy = self.rows[row].cap.narrow(offset, length, wanted)?;' \
        'let mut copy = self.rows[row].cap.narrow(offset, length, self.rows[row].cap.rights)?; copy.rights = wanted;'
    plant "a task can hog the processor" task.rs \
        'self.program_time[program] += charge << (top - owner.limits.priority);' ''
    plant "the time limit is ignored" task.rs \
        'self.ready_programs & !self.paused_programs' 'self.ready_programs'
    plant "a task runs on after its code was taken away" task.rs \
        'if !self.row_is_live(code_row, code_generation) || !self.chain_is_live(at(code_row))' 'if false'
    plant "a low priority starves" task.rs \
        'if ready && owner.level_time[other] < owner.level_time[level]' 'if ready'
    plant "a program that slept gets all the time it missed" task.rs \
        'self.program_time[program] = self.program_time[program].max(self.program_floor);
        }
    }

    fn unqueue_task' '}
    }

    fn unqueue_task'
    plant "handles from an ended program still work" table.rs \
        '&& self.is_running(at(row) / ROWS)' ''
    plant "a new program is taken for the old one" program.rs 'program.requests = 0;' ''
    plant "introductions to a program that took back its handle" program.rs \
        'if !self.row_is_live(parent, itself_generation)' 'if false'
    plant "the clock follows every jump" kernel.rs '.min(MAX_JUMP_US)' ''
    plant "a queue position is not saved" kernel.rs \
        'found.sent + done.replies as u64);' 'found.sent);'
    plant "the newest cancelled handle is cleaned up first" table.rs \
        'if self.dead_last != 0 {
            self.rows[at(self.dead_last)].next = link(id);
        } else {
            self.dead = link(id);
        }
        self.dead_last = link(id);' \
        'if self.dead == 0 {
            self.dead_last = link(id);
        }
        self.rows[id].next = self.dead;
        self.dead = link(id);'
    plant "a task without its code costs others their turn" task.rs 'continue;' 'return None;'
    plant "tiny pieces do not count towards the time limit" task.rs \
        'owner.time_used += charge;' 'owner.time_used += used_us;'
    plant "an ended program keeps its own handles" table.rs 'if !self.is_running(id / ROWS)' 'if false'
    plant "an ended program can still ask for things" call.rs 'if !self.is_running(program)' 'if false'
    plant "memory is zeroed while a piece still uses it" pages.rs \
        'self.pages.dirty_first == 0 || self.piece != 0' 'self.pages.dirty_first == 0'
    plant "one copy of a copy too many" table.rs 'if depth > MAX_DEPTH' 'if depth > MAX_DEPTH + 1'
    plant "a part of some memory reaches the rest" call.rs \
        '+ cap.check_access(offset, length, wanted)?)' \
        '+ cap.check_access(offset, length, wanted).map(|_| offset)?)'
    plant "a copy for someone else may be one too deep" table.rs \
        'if depth > MAX_DEPTH' 'if depth > MAX_DEPTH + (giver != 0) as u32'
    plant "a paused program gets back the turns it missed" task.rs \
        '// It does not get back the turns it missed.
            self.program_time[program] = self.program_time[program].max(self.program_floor);' ''
    plant "a waiting request is forgotten" call.rs 'if wait.request.id == words[0]' 'if false'
    plant "with one answer, the other requests of a program are forgotten" look.rs \
        'found.due = found.due & before | found.due >> 1 & !before;' 'found.due = 0;'
    plant "a handle that was dropped still works" call.rs \
        '// Anyone may let go of what is theirs, without any right.
                let row = self.lookup(program, request.handle)?;
                unused(args)?;
                self.kill(row);' \
        'self.lookup(program, request.handle)?; unused(args)?;'
    plant "random numbers before there is any randomness" random.rs \
        'if !run.has_enough() {' 'if false {'
    plant "a copy of a kernel repeats its random numbers" random.rs \
        'let nonce = [run.number as u32, (run.number >> 32) as u32, run.made as u32];' \
        'let nonce = [0, 0, 0];'
    plant "the random key is not replaced" random.rs \
        'self.key = [made[0], made[1], made[2], made[3], made[4], made[5], made[6], made[7]];' ''
    plant "groups that start together get the same random numbers" random.rs \
        '&[self.group, 0,' '&[0, 0,'
    plant "cancelling is not written on the board" group.rs \
        'board.rows[at(dead)].alive.store(0, Ordering::Relaxed);' ''
    plant "nobody looks at the board of another group" group.rs \
        'if away != 0 && !run.world.is_alive(away)' 'if false'
    plant "a letter about a cancelled handle still counts" group.rs \
        'if !run.world.is_alive(mail.by) {' 'if false {'
    plant "memory is zeroed while another group uses it" pages.rs \
        'let (first, last) = if lent {' 'let (first, last) = if false {'
    plant "memory that was never lent waits for other groups" pages.rs \
        'let (first, last) = if lent {' 'let (first, last) = if true {'
    plant "an ended program that waits for another group holds up the others" program.rs \
        'left &= left - 1;' 'left = 0;'
    plant "a group says it moved on in the middle of a piece" group.rs \
        'if self.piece != 0 {
            return; // It may be using memory of another group.
        }' ''
    plant "half a letter is taken" group.rs \
        'if slot[SUM].load(Ordering::Relaxed) != seal(taken, &words)' \
        'if slot[SUM].load(Ordering::Relaxed) == 0'
    plant "a letter is taken before its number is there" group.rs \
        'if slot[NUMBER].load(Ordering::Relaxed) != taken + 1 {' 'if false {'
    plant "one program takes every place for questions" group.rs \
        'if first != 0 && first != token && self.is_in_line(first) {' 'if false {'
    plant "a program that went away keeps the next place for questions" group.rs \
        'if since == 0 || self.clock + 1 - since < PATIENCE_US {' 'if true {'
    plant "a task sleeps on after another group closed its channel" group.rs \
        'self.refresh(run, task.program as usize, task.wait_handle);' ''
    plant "other groups do not hear that a program ended" group.rs \
        'self.end_program(program);
        self.announce_programs(run);' 'self.end_program(program);'
    plant "a request asks another group for ever" group.rs 'asking.late || ' ''
    plant "a program is not told that a channel has changed" look.rs \
        'if self.programs[program].waits[which].object == object {' 'if false {'
    plant "a program is not told about a new notice" look.rs \
        'if self.programs[program].waits[which].request.handle == 0 {' 'if false {'
    plant "a program is not told that its own handle was cancelled" look.rs \
        'if handle != 0 && handle as u32 as usize == id % ROWS {' 'if false {'
    plant "the next in line is not told that it is first" look.rs 'if in_vain {' 'if true {'
    plant "nobody looks at requests whose time is up" kernel.rs 'if clock >= look_at && (' 'if false && ('
    plant "a busy kernel never looks whose time is up" kernel.rs \
        '(self.due_programs == 0 || clock - look_at >= LATE_US)' 'self.due_programs == 0'
    plant "if many are late, only one is looked at" look.rs \
        'next = if late & (late - 1) != 0 { clock } else { next.min(soonest) };' 'next = next.min(soonest);'
    plant "a task that sleeps is forgotten" task.rs 'self.rest_task(index);' ''
    plant "a quiet program waits for all the busy ones" kernel.rs \
        'let hurry = self.hurried < HURRIES && quiet != 0 && quiet != able;' 'let hurry = false;'
    plant "busy programs starve behind quiet ones" kernel.rs 'self.hurried < HURRIES && ' ''
    plant "quiet programs overtake each other" kernel.rs \
        'if self.early & quiet != 0 { self.early & quiet } else { quiet }' 'quiet'
    plant "memory waits for a group that has stopped" group.rs \
        'if passed != 0 && passed <= self.grace {' 'if passed <= self.grace {'
    plant "memory does not wait for the turns of other groups" group.rs \
        'if passed != 0 && passed <= self.grace {' 'if false {'
    plant "nobody waits for a group that comes back" group.rs \
        'board.passed.store(self.passed, Ordering::Relaxed);
        // Either' '// Either'
    plant "a copy with a kernel of another run is accepted" group.rs \
        'together &= kernel.left == run && kernel.group == groups;' ''
    plant "a copy with the mail of another run is accepted" group.rs \
        'together &= post.left.load(Ordering::Relaxed) == run;' ''
    plant "an introduction reaches a later program with the same number" group.rs \
        'mail.args[0] == self.programs[program].starts as u64' 'true'
    plant "new programs go to the first group that has room" place.rs '&& load < least' '&& best.is_none()'
    plant "a new program finds what the last one left in its queue" place.rs \
        'word.store(0, Relaxed);' 'let _ = word;'
    plant "all queues have the same key" place.rs 'ring.key_word().store(key, Relaxed);' \
        'ring.key_word().store(1, Relaxed);'
    plant "the stamp does not depend on the key" ../../abi/src/ring/sealed.rs \
        'let a = a ^ key ^ SALT[2 * pair];' 'let a = a ^ SALT[2 * pair];'
    echo "$((planted - missed)) of $planted planted mistakes caught"
    [ "$missed" = 0 ]
    ;;
gpu)
    cd kernel/gpu
    cargo fmt --check
    # NVIDIA's crates use unfinished language features, also on the normal compiler.
    RUSTC_BOOTSTRAP=1 CARGO_TARGET_DIR="$CHOS_BUILD/gpu-clippy" cargo clippy -q --release -- -D warnings
    export CARGO_TARGET_DIR="$CHOS_BUILD/gpu"
    cargo oxide build -- --release > "$CHOS_BUILD/gpu-build.log" 2>&1 || { tail -60 "$CHOS_BUILD/gpu-build.log"; exit 1; }
    for part in test speed crowd many groups; do
        timeout 200 "$CARGO_TARGET_DIR/release/chos-kernel-gpu" "$part"
    done
    ;;
proofs)
    export ELAN_HOME="$CHOS_BUILD/elan" CUDA_OXIDE_LEAN_CACHE_DIR="$CHOS_BUILD/lean-cache"
    export PATH="$ELAN_HOME/bin:$PATH" CARGO_TARGET_DIR="$CHOS_BUILD/verify"
    lake --version > /dev/null || { echo "no Lean in $ELAN_HOME"; exit 1; }
    cd kernel/verify
    cargo fmt --check
    cargo fetch -q
    # The proofs are built inside NVIDIA's source folder, which others use too. Only this
    # script sees our copy in its place.
    shared="$(echo "$HOME"/.cargo/git/checkouts/cuda-rust-*/32b93c1/cuda-oxide/oxide-proofs-preview)"
    [ -d "$CHOS_BUILD/oxide-proofs" ] || cp -r "$shared" "$CHOS_BUILD/oxide-proofs"
    export shared
    unshare -m bash -euo pipefail -c '
        mount --bind "$CHOS_BUILD/oxide-proofs" "$shared"
        (cd "$shared" && lake build > "$CHOS_BUILD/proofs.log" 2>&1) || { tail "$CHOS_BUILD/proofs.log"; exit 1; }
        # a feature from kernel/verify/Cargo.toml, what must appear, what that means
        expect() {
            local log="$CHOS_BUILD/proofs-$1.log"
            timeout 200 cargo oxide build -- --release --features "$1" > "$log" 2>&1 || true
            grep -qF -- "$2" "$log" || { tail -20 "$log"; echo "FAILED: $1 gave another answer"; exit 1; }
            echo "$1: $3"
        }
        proven="[lean-verifier] Verified kernel"
        refused="lean proof check failed"
        expect queue "$proven" "proven, in a simplified copy"
        expect handles "$proven" "proven, in a simplified copy"
        expect bug_slot "$refused" "mistake noticed"
        expect bug_race "$refused" "mistake noticed"
        expect bug_index "$refused" "mistake noticed"
        expect bug_parent "$refused" "mistake noticed"
        expect bug_order "$proven" "mistake NOT noticed: the slot is announced before it is filled"
        expect bug_generation "$proven" "mistake NOT noticed: expired handles are accepted"
        expect real_queue "unmodeled function call" "the real code is not supported yet"
        expect real_handles "unmodeled function call" "the real code is not supported yet"
    '
    echo PASS
    ;;
"")
    cargo fmt --check -p chos-kernel -p chos-abi
    export CARGO_TARGET_DIR="$CHOS_BUILD/host"
    # Without the simulator, this must build without the standard library.
    cargo clippy -q -p chos-kernel -- -D warnings
    cargo clippy -q -p chos-kernel --all-targets --features sim -- -D warnings
    timeout 100 cargo test -q -p chos-kernel -p chos-abi
    simulator "$CHOS_BUILD/sim"
    "$CHOS_BUILD/sim/release/simulate" --seconds "${SECONDS_EACH:-20}" --from "${FIRST_SEED:-1}"
    echo PASS
    ;;
*)
    echo "say nothing, planted, gpu or proofs"
    exit 1
    ;;
esac
