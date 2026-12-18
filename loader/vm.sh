# Virtual PCs for testing the loader. Use: . tools/env.sh; . loader/vm.sh
# Every drive here is a file in a temporary folder. No real drive is ever used.

MIB=1048576
EXIT_OK=0x10
OS_TYPE=af837cf2-3497-42e7-beb2-04241c4b6094 # the same as in loader/src/gpt.rs
OS_DISK=c405a001-0000-4000-8000-000000000001
OS_PART=c405a001-0000-4000-8000-000000000002
OS_SERIAL=CHOS-TEST-0001
OS_PART_LEN=$((8 * MIB))
OS_MAX_LEN=$((OS_PART_LEN - 4096)) # the rest of the partition after the header
VRAM_LEN=$((16 * MIB))
OS_VERSION=7
LOWEST_VERSION=5
MAX_PCS=4 # at once, so that a busy PC does not make them run out of time

mkdir -p "$CHOS_BUILD"
vm=$(mktemp -d "$CHOS_BUILD/vm.XXXXXX")
trap 'rm -rf "$vm"' EXIT
. loader/flags.sh

# The keys are made up for this run and thrown away after it. The loader knows
# `first` and `second`, but not `stranger`.
build_loader() {
    local name
    export CARGO_TARGET_DIR="$CHOS_BUILD/loader"
    build_pack "$CARGO_TARGET_DIR"
    pack="$CARGO_TARGET_DIR/release/chos-pack"
    for name in first second stranger; do
        "$pack" make-key "$vm/$name.private" "$vm/$name.public" > /dev/null
    done
    CHOS_PUBLIC_KEYS="$vm/first.public:$vm/second.public" CHOS_LOWEST_VERSION=$LOWEST_VERSION \
        build_efi "$CARGO_TARGET_DIR"
}

# Makes the parts that every virtual PC starts from.
make_base() {
    local start="$vm/startup.img" os="$vm/os.nvme" decoy="$vm/decoy.nvme"
    truncate -s $((18 * MIB)) "$start"
    sgdisk -n 1:2048:+16M -t 1:ef00 "$start" > /dev/null
    mformat -i "$start@@$MIB" -T $((16 * MIB / 512)) ::
    mmd -i "$start@@$MIB" ::/EFI ::/EFI/BOOT ::/EFI/chos
    mcopy -i "$start@@$MIB" \
        "$CARGO_TARGET_DIR/x86_64-unknown-uefi/release/chos-loader.efi" ::/EFI/BOOT/BOOTX64.EFI

    truncate -s $((OS_PART_LEN + 2 * MIB)) "$os"
    sgdisk -U $OS_DISK -n 1:2048:+$((OS_PART_LEN / 512)) -t 1:$OS_TYPE -u 1:$OS_PART "$os" > /dev/null

    # The decoy has ordinary partitions, and also a perfectly good OS image that
    # nobody approved. A loader that guesses or falls back would start it.
    truncate -s $((32 * MIB)) "$decoy"
    sgdisk -n 1:2048:+8M -t 1:ef00 -n 2:0:+4M -t 2:0700 -n 3:0:+4M -t 3:8300 \
        -n 4:0:+4M -t 4:$OS_TYPE "$decoy" > /dev/null
    mformat -i "$decoy@@$MIB" -T $((8 * MIB / 512)) ::
    echo "someone's file" | mcopy -i "$decoy@@$MIB" - ::/file.txt
    head -c $MIB /dev/urandom | dd of="$decoy" bs=$MIB seek=9 conv=notrunc status=none
    echo "the wrong operating system" > "$vm/wrong"
    "$pack" sign "$vm/first.private" $OS_VERSION "$vm/wrong" "$vm/wrong.image" > /dev/null
    dd if="$vm/wrong.image" of="$decoy" bs=$MIB seek=17 conv=notrunc status=none

    # Not zeros, so that we notice if the loader writes where it should not.
    head -c $VRAM_LEN /dev/zero | tr '\0' '\252' > "$vm/vram"
}

# Makes one PC: a folder in which every NAME.nvme is an NVMe drive with the
# serial number NAME, and `vram` is the card's memory.
make_pc() { # folder, length of the OS
    mkdir "$1"
    cp --sparse=always "$vm/startup.img" "$vm/vram" "$1"
    cp --sparse=always "$vm/os.nvme" "$1/$OS_SERIAL.nvme"
    # Drives are attached in order of name. The wrong one comes first, so a loader
    # that simply takes the first drive fails.
    cp --sparse=always "$vm/decoy.nvme" "$1/A-DECOY-0002.nvme"
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$1/vars.fd"
    head -c "$2" /dev/urandom > "$1/contents"
    sign "$1" first $OS_VERSION
    approve "$1" "serial=$OS_SERIAL partition=$OS_PART"
}

# Signs the contents, and puts the result on the OS drive.
sign() { # folder, key, version
    rm -f "$1/image"
    "$pack" sign "$vm/$2.private" "$3" "$1/contents" "$1/image" > /dev/null
    dd if="$1/image" of="$1/$OS_SERIAL.nvme" bs=$MIB seek=1 conv=notrunc status=none
}

approve() { # folder, the approved list
    printf '# approved drives\n%s\n' "$2" | mcopy -o -i "$1/startup.img@@$MIB" - ::/EFI/chos/approved.txt
}

# Starts a PC and waits for it. The answer is QEMU's exit code. VRAM_OPTIONS adds
# to the card's memory, PC_OPTIONS to the whole PC.
start_pc() { # folder
    local drive serial parts=()
    for drive in "$1"/*.nvme; do
        [ -e "$drive" ] || continue
        serial=$(basename "$drive" .nvme)
        parts+=(-drive "if=none,id=$serial,format=raw,file=$drive" -device "nvme,id=$serial,serial=$serial,drive=$serial")
    done
    if [ -e "$1/vram" ]; then
        parts+=(-object "memory-backend-file,id=vram,share=on,mem-path=$1/vram,size=$(stat -c %s "$1/vram")${VRAM_OPTIONS:-}")
        parts+=(-device ivshmem-plain,memdev=vram)
    fi
    timeout -k 2 40 qemu-system-x86_64 -machine q35,accel=kvm:tcg -m 256M -display none -no-reboot -net none \
        -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
        -drive if=pflash,format=raw,unit=1,file="$1/vars.fd" \
        -drive if=none,id=startup,format=raw,file="$1/startup.img" -device ide-hd,drive=startup,bootindex=0 \
        -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
        -serial file:"$1/serial.log" -D "$1/trace.log" \
        -trace pci_nvme_io_cmd -trace pci_nvme_admin_cmd "${parts[@]}" ${PC_OPTIONS:-}
}

# Starts a PC and checks everything about how it ended. Prints one line.
check_pc() { # folder, the loader's exit code, text it must show
    local name kind status=0 problem=""
    name=$(basename "$1")
    cp "$1/vram" "$1/expected" 2> /dev/null || true
    [ "$2" != $EXIT_OK ] || dd if="$1/contents" of="$1/expected" bs=$MIB conv=notrunc status=none
    (cd "$1" && find . -name '*.nvme' -o -name startup.img | sort | xargs sha256sum) > "$1/before"

    start_pc "$1" > "$1/qemu.log" 2>&1 || status=$?

    # QEMU reports the loader's code as code * 2 + 1.
    [ $status -eq $(($2 * 2 + 1)) ] || problem+=" [QEMU exit code $status, not $(($2 * 2 + 1))]"
    grep -aq "^chos loader: $3" "$1/serial.log" || problem+=" [did not say: $3]"
    (cd "$1" && sha256sum --quiet -c before) > /dev/null 2>&1 || problem+=" [A DRIVE WAS CHANGED]"
    # QEMU also listed every command the drives received. Allowed: read (2), and the
    # firmware's own setup: make a queue (1 and 5) and identify (6). No "grep -q" at
    # the end of a pipe: with pipefail it can hide a match in a long list.
    grep -E 'pci_nvme_(io|admin)_cmd' "$1/trace.log" \
        | grep -vE 'io_cmd .* opc 0x2 |admin_cmd .* opc 0x[156] ' > "$1/forbidden" || true
    [ ! -s "$1/forbidden" ] || problem+=" [A DRIVE WAS SENT A FORBIDDEN COMMAND: $(head -1 "$1/forbidden")]"
    if [ "$2" = $EXIT_OK ]; then
        for kind in 'io_cmd .* opc 0x2 ' 'admin_cmd .* opc 0x6 '; do
            grep -q "$kind" "$1/trace.log" || problem+=" [QEMU listed no $kind, so that check proves nothing]"
        done
    fi
    [ ! -e "$1/vram" ] || cmp -s "$1/vram" "$1/expected" || problem+=" [video memory holds the wrong bytes]"

    if [ -n "$problem" ]; then
        echo "FAIL $name:$problem"
        grep -a '^chos loader' "$1/serial.log" | sed 's/^/     /' || true
        head -5 "$1/qemu.log"
        return 1
    fi
    echo "ok   $name: $(grep -a "^chos loader: $3" "$1/serial.log" | head -1 | tr -d '\r' | cut -c 14-)"
}
