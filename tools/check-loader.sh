#!/bin/bash
# Builds the loader and starts it in a virtual PC. Never touches a real drive.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
export CARGO_TARGET_DIR="$CHOS_BUILD/loader"
cargo build -q -p chos-loader --target x86_64-unknown-uefi
disk=$(mktemp -d "$CHOS_BUILD/vm.XXXXXX")
trap 'rm -rf "$disk"' EXIT
mkdir -p "$disk/esp/EFI/BOOT"
cp "$CARGO_TARGET_DIR/x86_64-unknown-uefi/debug/chos-loader.efi" "$disk/esp/EFI/BOOT/BOOTX64.EFI"
cp /usr/share/OVMF/OVMF_VARS_4M.fd "$disk/vars.fd"
status=0
timeout 40 qemu-system-x86_64 -machine q35,accel=kvm:tcg -m 256M -display none -no-reboot -net none \
    -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
    -drive if=pflash,format=raw,unit=1,file="$disk/vars.fd" \
    -drive format=raw,file=fat:rw:"$disk/esp" \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
    -serial file:"$disk/serial.log" || status=$?
# The loader exits with 0x10, which QEMU reports as 0x10 * 2 + 1.
if [ "$status" -ne 33 ]; then
    tail -20 "$disk/serial.log" || true
    echo "the loader did not start (QEMU exit code $status)"
    exit 1
fi
grep -a 'chos loader: started, format version' "$disk/serial.log" || { echo "the loader printed nothing"; exit 1; }
