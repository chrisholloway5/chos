#!/bin/bash
# Tests the drive drivers: unit tests, planted mistakes, and virtual PCs. Every
# drive is a file in a temporary folder. No real drive is ever used.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
MIB=1048576
PASSED=33 # the test program's code, 0x10, as QEMU reports it: code * 2 + 1
mkdir -p "$CHOS_BUILD"
vm=$(mktemp -d "$CHOS_BUILD/storage.XXXXXX")
stop_all() {
    jobs -rp | xargs -r kill 2> /dev/null || true
    rm -rf "$vm"
}
trap stop_all EXIT
export CARGO_TARGET_DIR="$CHOS_BUILD/storage"
drives() { python3 devices/storage-vm/drives.py "$@"; }

cargo fmt --check -p chos-storage -p chos-storage-vm
cargo clippy -q -p chos-storage --all-targets -- -D warnings
target=x86_64-unknown-uefi
cargo clippy -q --release -p chos-storage-vm --target $target -- -D warnings
cargo build -q --release -p chos-storage-vm --target $target
program="$CARGO_TARGET_DIR/$target/release/chos-storage-vm.efi"
# Fast, but a number that does not fit still stops the test, as in a debug build.
CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true \
    cargo test -q --release -p chos-storage > "$vm/tests.log" 2>&1 || { cat "$vm/tests.log"; exit 1; }
echo "ok   unit tests, and a million random answers from each kind of drive"
python3 devices/storage-vm/mistakes.py "$vm" > "$vm/mistakes.result" 2>&1 & mistakes=$!

# Starts a PC. Its only drives are the ones given here.
start_pc() { # folder, test, options for the drives...
    local pc=$1 test=$2
    shift 2
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$pc/vars.fd"
    exec timeout -k 2 40 qemu-system-x86_64 -machine q35,accel=kvm:tcg -m 256M \
        ${CPU_OPTIONS:-} -nodefaults -display none -no-reboot \
        -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
        -drive if=pflash,format=raw,unit=1,file="$pc/vars.fd" \
        -kernel "$program" -fw_cfg name=opt/chos/test,string="$test" \
        -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
        -serial file:"$pc/serial.log" -D "$pc/trace.log" \
        -trace pci_nvme_io_cmd -trace pci_nvme_admin_cmd -trace pci_nvme_write \
        -trace pci_nvme_mmio_start_success \
        -trace ide_bus_exec_cmd -trace process_ncq_command -trace execute_ncq_command_write \
        "$@" > "$pc/qemu.log" 2>&1
}

drive() { # kind, name, file, format=raw, more drive options: sets `parts`
    local options="if=none,id=$2,file=$3,format=${4:-raw}${5:-}"
    case $1 in
        nvme) parts+=(-drive "$options" -device "nvme,drive=$2,serial=$2${NVME_OPTIONS:-}") ;;
        # Each SATA drive goes on the next port of the PC's own AHCI controller.
        sata) parts+=(-drive "$options" -device "ide-hd,drive=$2,serial=$2,bus=ide.$((sata_port++))") ;;
    esac
}

said() { grep -aq "chos storage: $1" "$pc/serial.log" || { echo "did not say: $1"; return 1; }; }
shown() { grep -a "chos storage: $1" "$pc/serial.log" | tr -d '\r' | sed 's/.*chos storage: //'; }

# Runs a test that ends by itself, and checks that it passed.
run_pc() { # test
    local status=0
    (start_pc "$pc" "$1" "${parts[@]}") || status=$?
    [ $status -eq $PASSED ] || { echo "QEMU exit code $status, not $PASSED"; return 1; }
    said passed
}

# Compares the drive with what it should be after the test `full`.
full() { # kind, block size
    head -c $((4 * MIB)) /dev/urandom > "$pc/drive"
    cp "$pc/drive" "$pc/before"
    parts=()
    drive "$1" CHOS-1 "$pc/drive"
    run_pc "$1 0 full CHOS-1 101 900 7"
    said "size: $((4 * MIB / $2)) blocks of $2 bytes"
    drives expect "$pc/before" "$pc/drive" "$2" 101:900:7
    said "hash of the whole drive: $(drives hash_file "$pc/drive")"
    echo "$(drives check_trace "$pc/trace.log" 101 900) writes, the rest of the drive is unchanged"
}

after_firmware() { # kind: the firmware has used the drive before us
    head -c $((4 * MIB)) /dev/urandom > "$pc/drive"
    cp "$pc/drive" "$pc/before"
    parts=()
    drive "$1" CHOS-1 "$pc/drive"
    run_pc "$1 0 full CHOS-1 101 900 7 after-firmware"
    drives expect "$pc/before" "$pc/drive" 512 101:900:7
    local starts
    starts=$(grep -cE "pci_nvme_mmio_start_success|cmd 0xec" "$pc/trace.log")
    [ "$starts" -ge 2 ] || { echo "the firmware did not use the drive"; return 1; }
    echo "takes over a drive that the firmware was using"
}

huge() { # kind: 3 TB, so block numbers need more than 32 bits
    truncate -s 3T "$pc/drive"
    parts=()
    drive "$1" CHOS-1 "$pc/drive"
    run_pc "$1 0 full CHOS-1 5000000001 900 8"
    drives expect_huge "$pc/drive" 5000000001 900 8
    drives check_trace "$pc/trace.log" 5000000001 900 > /dev/null
    echo "only blocks 5000000001 to 5000000900 of 3 TB were written"
}

pair() { # two drives on one controller
    local name
    for name in ONE TWO; do
        head -c $((4 * MIB)) /dev/urandom > "$pc/$name"
        cp "$pc/$name" "$pc/$name.before"
    done
    parts=()
    drive sata ONE "$pc/ONE"
    drive sata TWO "$pc/TWO"
    run_pc "sata 0 pair ONE 2000 1500 9"
    drives expect "$pc/ONE.before" "$pc/ONE" 512 2000:1500:9
    drives expect "$pc/TWO.before" "$pc/TWO" 512 2005:1500:10
    drives check_trace "$pc/trace.log" 2000 1505 > /dev/null
    echo "two drives on one controller at once, both correct"
}

read_only() { # kind: the file itself cannot be written either
    head -c $((4 * MIB)) /dev/urandom > "$pc/drive"
    cp "$pc/drive" "$pc/before"
    parts=()
    drive "$1" CHOS-1 "$pc/drive"
    run_pc "$1 0 read-only CHOS-1 0 0 0"
    cmp "$pc/drive" "$pc/before"
    said "hash of the whole drive: $(drives hash_file "$pc/drive")"
    [ "$(drives check_trace "$pc/trace.log" 0 0)" -eq 0 ]
    echo "read in full, no write was sent"
}

unusable() { # port 1 has a DVD drive, and port 2 is empty
    parts=(-device ide-cd,bus=ide.1)
    run_pc "sata $1 unusable X 0 0 0"
    said "not usable: Some($2)"
    shown "not usable"
}

errors() { # kind: QEMU fails one block on reading, another on writing, and a flush
    head -c $((4 * MIB)) /dev/zero > "$pc/drive"
    local fault='"event":"none","once":false,"errno":5'
    parts=(-blockdev '{"driver":"raw","node-name":"disk","file":{"driver":"blkdebug",
        "image":{"driver":"file","filename":"'"$pc/drive"'"},"inject-error":[
        {'"$fault"',"iotype":"read","sector":2010},
        {'"$fault"',"iotype":"write","sector":2025},
        {'"$fault"',"iotype":"flush"}]}}')
    if [ "$1" = nvme ]; then
        parts+=(-device nvme,drive=disk,serial=CHOS-1)
    else
        parts+=(-device ide-hd,drive=disk,serial=CHOS-1,bus=ide.0,rerror=report,werror=report)
    fi
    # The flush at the end cannot work, so the shutdown must not be called clean.
    (start_pc "$pc" "$1 0 errors CHOS-1 2000 40 3" "${parts[@]}") || true
    said "FAILED: did not shut down cleanly"
    printf '%s\n' "read of block 2010 failed: Damaged" "write of block 2025 failed: Damaged" \
        "flush: Err(Refused)" > "$pc/wanted"
    shown ".*\(failed\|flush\): " > "$pc/found"
    diff "$pc/wanted" "$pc/found"
    drives check_trace "$pc/trace.log" 2000 40 > /dev/null
    echo "exactly the two bad blocks and the flush were reported"
}

slow() { # kind: 5 writes each second, when 16 are given 0.4 seconds
    head -c $((4 * MIB)) /dev/urandom > "$pc/drive"
    parts=()
    drive "$1" CHOS-1 "$pc/drive" raw ,throttling.iops-write=5
    run_pc "$1 0 slow CHOS-1 300 16 4"
    said "restarted after a timeout, and locked"
    drives check_trace "$pc/trace.log" 300 16 > /dev/null
    echo "$(shown '.* slow writes'), then it restarted and worked"
}

# Pulls the plug: kills QEMU in the middle of writing. Then starts the PC again and
# counts what is still there. The drive files lose what was not flushed.
power_cut() { # kind, test: sets `claimed` and `survived`
    local name="$1 0 $2 CHOS-1 64 60000 5"
    drives make_growing "$pc/drive" $((64 * MIB))
    parts=()
    drive "$1" CHOS-1 "$pc/drive" qcow2
    (start_pc "$pc" "$name" "${parts[@]}") & local pid=$!
    local wait_for=$((5 + RANDOM % 40)) tries=0
    until grep -aq "batch $wait_for is safe" "$pc/serial.log" 2> /dev/null; do
        sleep 0.02
        [ $((++tries)) -lt 1500 ] || { echo "it never got to batch $wait_for"; return 1; }
    done
    pkill -9 -P $pid # `timeout` runs QEMU
    wait $pid 2> /dev/null || true
    ! pgrep -f "file=$pc/drive" > /dev/null || { echo "QEMU still runs"; return 1; }
    claimed=$(grep -ac "is safe" "$pc/serial.log")
    drives check_trace "$pc/trace.log" 64 60000 > /dev/null
    rm "$pc/serial.log"
    run_pc "$1 0 count CHOS-1 64 60000 5"
    survived=$(shown "complete batches" | tr -dc 0-9)
}

flushed() { # kind
    power_cut "$1" until-killed
    [ "$survived" -ge "$claimed" ] || { echo "LOST: $claimed were safe, $survived survived"; return 1; }
    echo "power cut: $claimed batches were flushed, $survived survived"
}

not_flushed() { # shows that the test above can fail: without flushes, data is lost
    power_cut nvme until-killed-no-flush
    [ "$survived" -lt "$claimed" ] || { echo "nothing was lost, so the test proves nothing"; return 1; }
    echo "without flushes only $survived of $claimed survived, so the test can tell"
}

not_qemu() { # the test program must refuse to run on anything like a real PC
    head -c $((4 * MIB)) /dev/urandom > "$pc/drive"
    cp "$pc/drive" "$pc/before"
    parts=()
    drive nvme CHOS-1 "$pc/drive"
    (CPU_OPTIONS="-cpu qemu64,-hypervisor" start_pc "$pc" "nvme 0 full CHOS-1 101 900 7" "${parts[@]}") & local pid=$!
    local tries=0
    until grep -aq "only runs in QEMU" "$pc/serial.log" 2> /dev/null; do
        sleep 0.05
        [ $((++tries)) -lt 400 ] || { echo "it did not refuse"; return 1; }
    done
    pkill -P $pid
    wait $pid 2> /dev/null || true
    ! grep -aq "chos storage: " "$pc/serial.log" || { echo "it ran anyway"; return 1; }
    cmp "$pc/drive" "$pc/before"
    echo "refuses to run where it does not recognise QEMU"
}

running=()
run() { # name, function, arguments...
    # At most 4 virtual PCs at once: others use this PC too.
    while [ "$(jobs -rp | grep -vc "^$mistakes$")" -ge 4 ]; do sleep 0.05; done
    (
        name=$1 pc="$vm/$1" sata_port=0
        mkdir "$pc"
        shift
        if "$@" > "$pc/result" 2>&1; then
            echo "ok   $name: $(tail -1 "$pc/result")"
        else
            echo "FAIL $name: $(cat "$pc/result")"
            grep -a "chos storage" "$pc/serial.log" | tail -5 | sed 's/^/     /' || true
            head -5 "$pc/qemu.log"
            exit 1
        fi
    ) > "$vm/$1.result" 2>&1 &
    running+=("$!:$1")
}

run nvme full nvme 512
NVME_OPTIONS=,mdts=2,logical_block_size=4096,physical_block_size=4096 run nvme-4096-byte-blocks full nvme 4096
run sata full sata 512
run sata-pair pair
run nvme-huge huge nvme
run sata-huge huge sata
run nvme-after-firmware after_firmware nvme
run sata-after-firmware after_firmware sata
run nvme-read-only read_only nvme
run sata-read-only read_only sata
run sata-empty-port unusable 2 NoDrive
run sata-dvd-drive unusable 1 Unsupported
run nvme-errors errors nvme
run sata-errors errors sata
run nvme-slow slow nvme
run sata-slow slow sata
run nvme-power-cut flushed nvme
run sata-power-cut flushed sata
run power-cut-without-flush not_flushed
run not-in-qemu not_qemu

failed=0
for job in "$mistakes:mistakes" "${running[@]}"; do
    wait "${job%%:*}" || failed=1
    cat "$vm/${job#*:}.result"
done
exit $failed
