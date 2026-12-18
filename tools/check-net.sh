#!/bin/bash
# Tests the wired network: the unit tests, and the drivers in virtual PCs. Nothing here
# reaches a real network: every virtual PC is on QEMU's closed one, or on a pretend cable.
# The TCP/IP in Linux is tested too, in an empty network namespace that ends with the test.
#
#   tools/check-net.sh          everything, with small transfers (under 30 seconds)
#   tools/check-net.sh long     50 MB each way, on every card and over a bad cable, and TCP
#                               alone over 30,000 random ones
#   tools/check-net.sh planted  puts mistakes into a copy and checks that the tests notice
#   tools/check-net.sh planted 2/3   only the second third of them
#   tools/check-net.sh gpu      the same network code on the GPU, against the processor
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
mode=${1:-quick}

# Unlike the normal build, the tests also stop at numbers that get too large.
unit_tests() {
    CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true \
        cargo test -q --release --lib "$@"
}

mkdir -p "$CHOS_BUILD"
work=$(mktemp -d "$CHOS_BUILD/net.XXXXXX")
cleanup() {
    jobs -p | xargs -r kill 2> /dev/null || true
    # The virtual PCs too. Only ours have this folder in their command line.
    pkill -f "$work" || true
    wait 2> /dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

if [ "$mode" = gpu ]; then
    cargo fmt --check --manifest-path devices/net/gpu/Cargo.toml
    # What two virtual PCs asked of their cards, written down on the processor.
    life="$work/life"
    mkdir "$life"
    CHOS_NET_LIFE="$life" unit_tests -p chos-net can_be_repeated > "$work/life.log" 2>&1 \
        || { cat "$work/life.log"; exit 1; }
    gpu="$CHOS_BUILD/net-gpu"
    cd devices/net/gpu
    RUSTC_BOOTSTRAP=1 CARGO_TARGET_DIR="$gpu/clippy" cargo clippy -q --release -- -D warnings
    CARGO_TARGET_DIR="$gpu" cargo oxide build -- --release > "$work/build.log" 2>&1 \
        || { cat "$work/build.log"; exit 1; }
    "$gpu/release/chos-net-gpu" life "$life"
    "$gpu/release/chos-net-gpu" crowd "${2:-1024}"
    exit
fi

if [ "$mode" = planted ]; then
    copy="$work/devices"
    missed=0
    count=0
    part=${2:-1/1}
    plant() { # file, what to replace, with what, and what it means
        count=$((count + 1))
        [ $((count % ${part#*/})) = $((${part%/*} % ${part#*/})) ] || return 0
        rm -rf "$copy"
        mkdir -p "$copy/net-vm/src"
        cp -r devices/net "$copy/net"
        cp devices/net-vm/src/router.rs "$copy/net-vm/src/"
        sed -i "s|path = \"\.\./\.\./|path = \"$PWD/|; s|path = \"\.\./bus|path = \"$PWD/devices/bus|" \
            "$copy/net/Cargo.toml"
        printf '\n[workspace]\n' >> "$copy/net/Cargo.toml"
        cp Cargo.lock "$copy/net/"
        python3 -I - "$copy/net/src/$1" "$2" "$3" << 'EOF'
import sys
path, old, new = sys.argv[1:]
text = open(path).read()
assert text.count(old) == 1, f"{old!r} is there {text.count(old)} times"
open(path, "w").write(text.replace(old, new))
EOF
        if ! unit_tests --manifest-path "$copy/net/Cargo.toml" --no-run 2> "$work/build.log"; then
            cat "$work/build.log"
            exit 1
        fi
        if unit_tests --manifest-path "$copy/net/Cargo.toml" > "$work/planted.log" 2>&1; then
            echo "MISSED: $4"
            missed=1
        else
            echo "caught: $4"
            grep -E '^    [a-z:]*tests::' "$work/planted.log" | sort -u | sed 's/ *\(.*\)tests::/    by \1/' \
                | head -3
        fi
    }
    plant virtio.rs ' || !self.card_has(slot)' '' "believes any buffer number from the card"
    plant virtio.rs '        bus.barrier();
        bus.store32(queue.page + OFFERS, (' '        bus.store32(queue.page + OFFERS, (' \
        "counts entries the card cannot see yet"
    plant intel.rs '(HEADER..=FRAME).contains(&length)' 'length >= HEADER' "believes the length of a frame"
    plant intel.rs '(self.tx_next + 1) % SLOTS == self.tx_oldest' 'false' "overwrites frames that wait"
    plant card.rs '> STUCK_US' '> u64::MAX - 1' "does not notice a stuck card"
    plant gate.rs 'verdict.answer == Answer::Allow && ' '' "ignores the firewall's answer"
    plant gate.rs 'same(&arp[8..14], &frame[6..12])' 'true' "believes a forged ARP sender"
    plant setup.rs 'hops != 255' 'false' "obeys routers that are somewhere else"
    plant handle.rs ' && user.program == program' '' "lets programs use each other's connections"
    plant card.rs '                    self.waiting_since = now;
                    self.look' '                    self.look' "gives a card less time to send on a PC that has been on for long"
    plant card.rs 'oldest != self.oldest || ' '' "takes a busy card for a stuck one"
    plant clock.rs 'seconds.checked_sub(TO_1970)?' '(seconds - TO_1970)' "believes any time from a server"
    plant network.rs '        self.connections.give_up();
        self.lookups.give_up();
        self.ports.give_up();
' '' "lets programs wait for a network that is gone"
    plant connections.rs 'let at = self.visitors.knock(now, row, &pair, &hello);
        self.greet(link, at, ROOM as u32);' 'if let Some(index) = self.waiting(own_port) {
            self.pairs[index] = pair;
            self.tcp[index].accept(now, &hello, 0, ROOM as u32);
        }' "lets a silent visitor end the waiting for others"
    plant visitors.rs 'seg.acknowledged == self.hello.ours.wrapping_add(1)' 'true' \
        "lets in visitors who never saw our answer"
    plant connections.rs '(user.forgotten, user.ended) = (true, true);' 'user.forgotten = true;' \
        "tells the firewall of an ended program before its last message has left"
    plant tcp.rs '} else if seg.sequence == self.next_in {
                self.vanish();' '} else if true {
                self.vanish();' "lets a stranger end a connection with a guess"
    plant tcp.rs 'after(seg.acknowledged, self.highest) || after(oldest' 'after(oldest' \
        "believes that data arrived which was never sent"
    plant tcp.rs 'end = earlier(end, last);' '' "takes more than it has room for"
    plant tcp.rs 'left.min(self.most).min(usable)' 'left.min(self.most)' "sends more than the other side has room for"
    plant tcp.rs 'let lost = tail || self.repeats >= 3 || after(self.lost_end(), self.unanswered);' \
        'let lost = false;' "repairs a loss only after a long wait"
    plant tcp.rs 'self.threshold = (flying / 2).max(2 * self.most);' \
        'self.threshold = MOST_IN_FLIGHT;' "does not slow down when packets get lost"
    plant tcp.rs '        self.in_flight = self.most;
        self.backoff += 1;' '        self.backoff += 1;' "begins at full speed after a long silence"
    plant gate.rs 'owner.until = now + REST_US;' '*owner = NOBODY;' \
        "gives a closed port to another program at once"
    plant setup.rs 'place.preferred_until <= now' 'place.preferred_until <= now && false' \
        "goes on using an address that its router takes out of use"
    plant address.rs ' + 2 * !own.retiring as u32' '' "begins with an address that retires"
    plant dhcp.rs '            && four(message, 4) == self.number
' '' "takes an address from an answer to somebody else"
    plant dhcp.rs 'if self.stage == Stage::Bound && now >= self.ends_at {' 'if false {' \
        "keeps an address after its time"
    plant hosts.rs 'if host.asking {' 'if true {' "lets anybody take over a neighbour's address"
    plant dns.rs '&& two(message, 0) == self.number' '' "believes a name server nobody asked"
    plant lanes.rs '+ marks.trailing_zeros() as usize' '+ 63 - marks.leading_zeros() as usize' \
        "mixes up the packets of a connection"
    plant tcp.rs 'found = self.packet(now, room, number, 0, false);' \
        'found = self.packet(now, room, self.next, 0, false);' \
        "answers with an old number while it repeats data"
    plant tcp.rs '(number == self.unanswered
                && (after(' '(true
                && (after(' "believes the room that an old packet offers"
    plant tcp.rs '} else if self.highest == self.unanswered {' '} else if false {' \
        "takes silence for a dead connection although nothing is open"
    plant tcp.rs '} else if self.say_reset && now.saturating_sub(self.asked) > LAST_WORD {' \
        '} else if false {' "keeps a place for ever for a computer that has vanished"
    plant visitors.rs 'let patience = if visitor.tries == 0 { NO_WAY } else { LONGEST };' \
        'let patience = u64::MAX;' "keeps visitors who do not exist"
    plant hosts.rs 'let may_go = for_us || (worth == 0 && !is_open);' 'let may_go = true;' \
        "lets strangers push out the neighbours we use"
    plant link.rs 'for_us || hop != to' 'for_us' "lets strangers push out the router"
    plant connections.rs '} else if tcp.only_lacks_goodbye() && closed_at < oldest {' \
        '} else if false {' "lets a few visitors who never leave keep all others out"
    plant connections.rs 'if closed_at == 0 || user.ended {' 'if closed_at == 0 {' \
        "does not tell the firewall of the end of a program when places are rare"
    plant connections.rs 'if self.users[index].closed_at == 0 {' 'if true {' \
        "loses what a program sent just before it ended"
    plant datagrams.rs 'self.output[index].count = 0;
            }
        }
    }' '}
        }
    }' "tries to send messages of a program that has ended"
    plant dns.rs 'jumps > JUMPS' 'false' "follows a name over any number of jumps"
    plant dns.rs 'left -= length + 1;' 'left -= 1;' "is slow when names go in circles"
    plant dhcp.rs '            self.next_at = now + SECOND;
        } else if' '        } else if' "asks a server that says no without a break"
    exit $missed
fi

cargo fmt --check -p chos-net -p chos-net-vm
cargo clippy -q -p chos-net -p chos-net-vm --all-targets -- -D warnings
cargo clippy -q -p chos-net-vm --target x86_64-unknown-uefi -- -D warnings
cargo build -q --release -p chos-net-vm
cargo build -q --release -p chos-net-vm --target x86_64-unknown-uefi
target=${CARGO_TARGET_DIR:-target}
program="$target/release/chos-net-vm"
efi="$target/x86_64-unknown-uefi/release/chos-net-vm.efi"

pc() { # name, role, bytes, card, network options
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$work/$1.fd"
    local result=0
    timeout 100 qemu-system-x86_64 -machine q35,accel=kvm:tcg -m 256M -display none -no-reboot \
        -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
        -drive if=pflash,format=raw,unit=1,file="$work/$1.fd" \
        -kernel "$efi" -device isa-debug-exit,iobase=0xf4,iosize=0x04 -serial file:"$work/$1.log" \
        -fw_cfg name=opt/chos/role,string="$2" -fw_cfg name=opt/chos/bytes,string="$3" \
        -netdev "$5" -device "$4" > "$work/$1.qemu" 2>&1 || result=$?
    if [ $result != 33 ]; then # 33 means that the program inside was happy
        echo "the virtual PC \"$1\" failed ($result):"
        cat "$work/$1.qemu"
        tail -n 40 "$work/$1.log"
        return 1
    fi
}
solo() { # card, bytes: alone, with QEMU's own TCP on the other side
    pc "$1" solo "$2" "$1,netdev=n,romfile=" \
        "user,id=n,restrict=on,guestfwd=tcp:10.0.2.100:7000-cmd:$program serve"
}
pair() { # name, first card, second card, bytes, then how bad the cable is
    local folder="$work/$1" hub a b i
    mkdir "$folder"
    "$program" hub "$folder" "${@:5}" > "$work/$1.cable" 2>&1 &
    hub=$!
    for i in {1..200}; do
        [ -S "$folder/hub-b" ] && break
        sleep 0.05
    done
    [ -S "$folder/hub-b" ] || { echo "the cable did not start"; cat "$work/$1.cable"; return 1; }
    local cable="dgram,id=n,local.type=unix,remote.type=unix"
    pc "$1-asks" asks "$4" "$2,netdev=n,romfile=,mac=52:54:00:00:00:0a" \
        "$cable,local.path=$folder/a,remote.path=$folder/hub-a" &
    a=$!
    pc "$1-serves" serves "$4" "$3,netdev=n,romfile=,mac=52:54:00:00:00:0b" \
        "$cable,local.path=$folder/b,remote.path=$folder/hub-b" &
    b=$!
    wait $a
    wait $b
    wait $hub || { cat "$work/$1.cable"; return 1; }
}
jobs_ok() { # process numbers
    local job failed=0
    for job in "$@"; do wait "$job" || failed=1; done
    return $failed
}

[ "$mode" = long ] && export CHOS_NET_CABLES=30000
unit_tests -p chos-net > "$work/tests.log" 2>&1 &
tests=$!
small=4000000
large=52428800
if [ "$mode" = long ]; then
    solo virtio-net-pci $large & one=$!
    solo e1000e $large & two=$!
    solo igb $large & three=$!
    jobs_ok $one $two $three
    pair igb-virtio igb virtio-net-pci $large 0 0 0 0 1 & one=$!
    pair virtio-e1000e virtio-net-pci e1000e $large 20 100 100 20 9 & two=$!
    jobs_ok $one $two
else
    solo e1000e $small & one=$!
    solo igb $small & two=$!
    # Of 10,000 frames, so many are lost, repeated, delayed and damaged.
    pair bad-cable virtio-net-pci e1000e 1000000 50 100 200 50 7 & three=$!
    jobs_ok $one $two $three
fi
wait $tests || { cat "$work/tests.log"; exit 1; }
# Against the TCP/IP in Linux, in a network of its own that is gone afterwards.
CHOS_NET_LINUX=1 unshare --net --map-root-user bash -c "$(declare -f unit_tests)
    unit_tests -p chos-net understand_linux -- --nocapture" > "$work/linux.log" 2>&1 \
    || { cat "$work/linux.log"; exit 1; }
cat "$work"/*.cable
grep -h "2 MB each way" "$work/linux.log" | sed 's/^/    Linux: /'
grep -ah -e "bytes each way" -e "restarted" "$work"/*.log | sed 's/^/    /' || true
echo "the network works on three kinds of virtual card"
