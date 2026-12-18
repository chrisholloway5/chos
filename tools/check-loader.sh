#!/bin/bash
# Tests the boot loader in virtual PCs: good starts, and everything it must
# refuse. Never touches a real drive.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
. loader/vm.sh
build_loader
cargo clippy -q -p chos-pack --all-targets -- -D warnings
cargo clippy -q -p chos-loader --lib --tests -- -D warnings
cargo test -q -p chos-pack --release > "$vm/tests.log" 2>&1 || { cat "$vm/tests.log"; exit 1; }
cargo test -q -p chos-loader --lib --release > "$vm/tests.log" 2>&1 || { cat "$vm/tests.log"; exit 1; }
# The interface we use could also write. Make sure nobody calls that part.
if grep -rnE 'write_blocks|write_disk|flush_blocks|ReadWrite|RuntimeServices|runtime::' loader/src; then
    echo "the loader must not contain code that writes to a drive"
    exit 1
fi
# Nothing secret may end up in the project: private keys are 64 bytes long.
if find loader pack abi/src tools docs -type f -size 64c | grep .; then
    echo "these files look like private keys"
    exit 1
fi
# The loader must hold the keys it was told to hold, also when the new key's file is
# older than the last build, as after `mv new.public chos.public`.
in_hex() { od -An -v -tx1 "$1" | tr -d ' \n'; }
keys="$CHOS_BUILD/loader-keys"
for key in stranger first; do
    cp -p "$vm/$key.public" "$vm/changing.public"
    CHOS_PUBLIC_KEYS="$vm/changing.public" CHOS_LOWEST_VERSION=1 build_efi "$keys"
    in_hex "$keys/x86_64-unknown-uefi/release/chos-loader.efi" > "$vm/loader.hex"
    in_hex "$vm/$key.public" > "$vm/key.hex"
    grep -qFf "$vm/key.hex" "$vm/loader.hex" || { echo "the loader still holds an older key"; exit 1; }
done
if CHOS_PUBLIC_KEYS="$vm/first.public" build_efi "$keys" > "$vm/no-version.log" 2>&1 \
    || ! grep -q "give CHOS_LOWEST_VERSION too" "$vm/no-version.log"; then
    echo "a loader with keys must not be built without a lowest version"
    exit 1
fi
make_base

poke() { # file, offset, bytes as \x..
    printf "$3" | dd of="$1" bs=1 seek="$2" conv=notrunc status=none
}
flip() { # file, offset: changes one bit
    local byte
    byte=$(od -An -tu1 -j "$2" -N 1 "$1")
    poke "$1" "$2" "\\x$(printf %02x $((byte ^ 1)))"
}
little_endian() { # number: as 8 bytes
    local i
    for i in 0 1 2 3 4 5 6 7; do printf '\\x%02x' $(($1 >> (8 * i) & 255)); done
}

copy_bytes() { # from file, offset, length, to file
    dd if="$1" of="$4" bs=1 skip="$2" count="$3" status=none
}
ED25519=$((MIB + 512 + 3309)) # where the second signature starts on the drive

# The change that makes each PC a test. $pc is its folder, $os its OS drive.
prepare() {
    case $1 in
        good-by-serial | good-full-partition) ;;
        good-by-disk-id) # and with the decoy attached last
            mv "$pc/A-DECOY-0002.nvme" "$pc/Z-DECOY-0002.nvme"
            approve "$pc" "disk=$OS_DISK partition=$OS_PART"
            ;;
        good-beside-copy) # the same disk and partition IDs, but a different valid OS
            cp "$os" "$pc/A-COPY-0003.nvme"
            dd if="$vm/wrong.image" of="$pc/A-COPY-0003.nvme" bs=$MIB seek=1 conv=notrunc status=none
            ;;
        good-4096-byte-blocks)
            rm "$os"
            truncate -s $((OS_PART_LEN + 2 * MIB)) "$os"
            printf '%s\n' g n 1 $((MIB / 4096)) +$((OS_PART_LEN / 4096 - 1)) t $OS_TYPE \
                x i $OS_DISK u $OS_PART r w | fdisk -b 4096 "$os" > /dev/null
            dd if="$pc/image" of="$os" bs=$MIB seek=1 conv=notrunc status=none
            PC_OPTIONS="-set device.$OS_SERIAL.logical_block_size=4096 -set device.$OS_SERIAL.physical_block_size=4096"
            ;;
        not-on-list) mv "$os" "$pc/OTHER-0003.nvme" ;;
        two-matching) cp "$os" "$pc/CLONE-0004.nvme"; approve "$pc" "disk=$OS_DISK partition=$OS_PART" ;;
        damaged-image) flip "$os" $((MIB + 4096 + 1234567)) ;;
        damaged-header) flip "$os" $((MIB + 3)) ;;
        damaged-hash) flip "$os" $((MIB + 24)) ;;
        wrong-version) poke "$os" $((MIB + 8)) '\x01' ;; # the old kind, without signatures
        wrong-formats) poke "$os" $((MIB + 12)) '\xff' ;;
        good-second-key) sign "$pc" second $OS_VERSION ;;
        good-lowest-version) sign "$pc" first $LOWEST_VERSION ;;
        too-old) sign "$pc" first $((LOWEST_VERSION - 1)) ;;
        too-old-edited) # an old version that claims to be new
            sign "$pc" first $((LOWEST_VERSION - 1))
            poke "$os" $((MIB + 56)) "$(little_endian $OS_VERSION)"
            ;;
        unsigned) head -c $((4096 - 512)) /dev/zero | dd of="$os" bs=1 seek=$((MIB + 512)) conv=notrunc status=none ;;
        only-post-quantum) flip "$os" $((ED25519 + 5)) ;;
        only-classic) flip "$os" $((MIB + 512 + 2000)) ;;
        unknown-key) sign "$pc" stranger $OS_VERSION ;;
        false-key-name) # a stranger's signatures, under the name of a key we trust
            copy_bytes "$pc/image" 64 16 "$pc/name"
            sign "$pc" stranger $OS_VERSION
            dd if="$pc/name" of="$os" bs=1 seek=$((MIB + 64)) conv=notrunc status=none
            ;;
        swapped-fields) # the version and the length change places
            copy_bytes "$pc/image" 16 8 "$pc/length"
            poke "$os" $((MIB + 16)) "$(little_endian $OS_VERSION)"
            dd if="$pc/length" of="$os" bs=1 seek=$((MIB + 56)) conv=notrunc status=none
            ;;
        swapped-signatures) # good ones, but from another image
            copy_bytes "$vm/wrong.image" 512 3373 "$pc/signatures"
            dd if="$pc/signatures" of="$os" bs=1 seek=$((MIB + 512)) conv=notrunc status=none
            ;;
        new-hash) # changed contents, with a hash that matches them
            flip "$os" $((MIB + 4096 + 1234567))
            flip "$pc/contents" 1234567
            poke "$os" $((MIB + 24)) "$(sha256sum "$pc/contents" | cut -c 1-64 | sed 's/../\\x&/g')"
            ;;
        truncated-signature) head -c 32 /dev/zero | dd of="$os" bs=1 seek=$((ED25519 + 32)) conv=notrunc status=none ;;
        short-signature) poke "$os" $((MIB + 80)) "\x2c" ;; # says that it is one byte shorter
        stretched-signature) poke "$os" $((ED25519 + 64)) '\x01' ;;
        too-long) poke "$os" $((MIB + 16)) "$(little_endian $((OS_MAX_LEN + 1)))" ;;
        absurd-length) poke "$os" $((MIB + 16)) '\xff\xff\xff\xff\xff\xff\xff\xff' ;;
        missing-drive) rm "$os" ;;
        no-drives) rm "$pc"/*.nvme ;;
        no-list) mdel -i "$pc/startup.img@@$MIB" ::/EFI/chos/approved.txt ;;
        bad-list) approve "$pc" "any drive will do" ;;
        damaged-table) flip "$os" $((512 + 60)) ;;
        damaged-spare-table) flip "$os" $(($(stat -c %s "$os") - 512 + 60)) ;;
        wrong-partition) sgdisk -u 1:R "$os" > /dev/null ;;
        ordinary-partition) sgdisk -t 1:0700 "$os" > /dev/null ;;
        no-video-memory) rm "$pc/vram" ;;
        small-video-memory) truncate -s $MIB "$pc/vram" ;;
        two-video-cards) PC_OPTIONS="-object memory-backend-ram,id=more,size=16M,share=on -device ivshmem-plain,memdev=more" ;;
        unreadable-drive) # fails in the middle of the image
            printf '[inject-error]\nevent = "read_aio"\nsector = "%d"\nonce = "off"\n' \
                $(((2 * MIB) / 512)) > "$pc/fault"
            PC_OPTIONS="-set drive.$OS_SERIAL.file=blkdebug:$pc/fault:$os"
            ;;
        too-little-memory) # an honest header for an image bigger than the PC's memory
            truncate -s $((400 * MIB)) "$os"
            sgdisk -e -d 1 -n 1:2048:+$((390 * MIB / 512)) -t 1:$OS_TYPE -u 1:$OS_PART "$os" > /dev/null
            truncate -s $((380 * MIB)) "$pc/contents"
            sign "$pc" first $OS_VERSION
            truncate -s $((512 * MIB)) "$pc/vram"
            ;;
        faulty-video-memory) VRAM_OPTIONS=,readonly=on ;; # quietly ignores writes
    esac
}

running=()
run() { # name, the loader's exit code, text it must show, length of the OS if not 3 MiB
    while [ "$(jobs -rp | wc -l)" -ge $MAX_PCS ]; do sleep 0.05; done
    (
        pc="$vm/$1" os="$vm/$1/$OS_SERIAL.nvme"
        make_pc "$pc" "${4:-$((3 * MIB + 77))}"
        prepare "$1"
        check_pc "$pc" "$2" "$3"
    ) > "$vm/$1.result" 2>&1 &
    running+=("$!:$1")
}

run good-by-serial $EXIT_OK "copied $((3 * MIB + 77)) bytes into video memory, hash is correct"
run good-by-disk-id $EXIT_OK "copied 1 bytes into video memory, hash is correct" 1
run good-full-partition $EXIT_OK "copied $OS_MAX_LEN bytes into video memory, hash is correct" $OS_MAX_LEN
run good-beside-copy $EXIT_OK "copied $((3 * MIB + 77)) bytes into video memory, hash is correct"
run good-4096-byte-blocks $EXIT_OK "copied $((3 * MIB + 77)) bytes into video memory, hash is correct"
run good-second-key $EXIT_OK "copied $((3 * MIB + 77)) bytes into video memory, hash is correct"
run good-lowest-version $EXIT_OK "OS version $LOWEST_VERSION, both signatures are correct"
run not-on-list 0x23 "stopped: no drive here is on the approved list"
run two-matching 0x24 "stopped: more than one match"
run damaged-image 0x2c "stopped: the OS image is damaged"
run damaged-header 0x29 "stopped: the OS image header is missing or damaged"
run damaged-hash 0x39 "stopped: both signatures are wrong"
run wrong-version 0x2a "stopped: the OS image uses format version 1, we need 2"
run wrong-formats 0x32 "stopped: the OS was built for shared formats 255"
run too-old 0x3a "stopped: version 4 of the OS is too old, the lowest allowed is 5"
run too-old-edited 0x39 "stopped: both signatures are wrong"
run unsigned 0x33 "stopped: the OS image is not signed"
run only-post-quantum 0x38 "stopped: the Ed25519 signature is wrong"
run only-classic 0x37 "stopped: the ML-DSA-65 signature is wrong"
run unknown-key 0x36 "stopped: this loader does not know the key"
run false-key-name 0x39 "stopped: both signatures are wrong"
run swapped-fields 0x39 "stopped: both signatures are wrong"
run swapped-signatures 0x39 "stopped: both signatures are wrong"
run new-hash 0x39 "stopped: both signatures are wrong"
run truncated-signature 0x38 "stopped: the Ed25519 signature is wrong"
run short-signature 0x34 "stopped: the OS image has 3372 bytes of signatures, not 3373"
run stretched-signature 0x35 "stopped: something is stored after the signatures"
run too-long 0x2b "stopped: an OS image of $((OS_MAX_LEN + 1)) bytes"
run absurd-length 0x2b "stopped: an OS image of 18446744073709551615 bytes"
run missing-drive 0x23 "stopped: no drive here is on the approved list"
run no-drives 0x22 "stopped: found no NVMe drive"
run no-list 0x20 "stopped: cannot read the approved list"
run bad-list 0x21 "stopped: line 2 of the approved list is not valid"
run damaged-table 0x26 "stopped: the drive's partition table is damaged"
run damaged-spare-table $EXIT_OK "copied" # nothing may repair it
run wrong-partition 0x27 "stopped: the approved partition is not on the drive"
run ordinary-partition 0x28 "stopped: the approved partition is not marked"
run no-video-memory 0x2d "stopped: did not find exactly one card"
run small-video-memory 0x2e "stopped: the OS image does not fit in video memory"
run two-video-cards 0x2d "stopped: did not find exactly one card"
run unreadable-drive 0x25 "stopped: the drive could not be read"
run too-little-memory 0x2f "stopped: not enough ordinary memory"
run faulty-video-memory 0x31 "stopped: video memory does not hold what was written"

failed=0
for job in "${running[@]}"; do
    wait "${job%%:*}" || failed=1
    cat "$vm/${job#*:}.result"
done
[ $failed -eq 0 ] && echo "every drive file is byte-for-byte unchanged"
exit $failed
