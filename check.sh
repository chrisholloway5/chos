#!/bin/bash
# Builds and tests everything. From Windows: wsl -d Ubuntu-24.04 -- ./check.sh
# With "full" it also does the slow ones: 100 boots, long transfers, and mistakes put in
# on purpose to see that the tests notice.
set -uo pipefail
cd "$(dirname "$0")" || exit
. tools/env.sh
mkdir -p "$CHOS_BUILD"
exec 9> "$CHOS_BUILD/lock"
flock -n 9 || { echo "another check is already running"; exit 1; }
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}"

failed=0
begin() { # name, then the command
    local name=$1
    shift
    {
        SECONDS=0
        "$@" > "$CHOS_BUILD/$name.log" 2>&1 9>&-
        local code=$?
        if [ $code -eq 0 ]; then
            echo "PASS  $name (${SECONDS}s)"
        else
            # A failure shows why. The whole log stays in the build folder.
            echo "FAIL  $name (${SECONDS}s), see $CHOS_BUILD/$name.log"
            tail -n 40 "$CHOS_BUILD/$name.log" | sed 's/^/      /'
        fi
        exit $code
    } &
    running+=($!)
}
finish() {
    local one
    for one in "${running[@]}"; do wait "$one" || failed=1; done
    running=()
}

running=()
# None of these needs the graphics card. Virtual PCs are sensitive to a busy PC, so they
# do not all run at once.
begin formats bash tools/check-formats.sh
begin parts bash tools/check-parts.sh
begin loader bash tools/check-loader.sh
begin kernel bash tools/check-kernel.sh
finish
begin storage bash tools/check-storage.sh
begin usb bash tools/check-usb.sh
begin net bash tools/check-net.sh
finish
begin sound bash tools/check-sound.sh
begin disk bash tools/check-disk.sh
finish

# These share one graphics card and measure speed, so they run alone.
begin gpu bash tools/check-gpu.sh
finish
begin desktop bash tools/check-desktop.sh
finish
begin kernel-gpu bash tools/check-kernel.sh gpu
finish
begin net-gpu bash tools/check-net.sh gpu
finish
begin disk-gpu bash tools/check-disk.sh gpu
finish

if [ "${1:-}" = full ]; then
    begin kernel-planted bash tools/check-kernel.sh planted
    finish
    begin loader-100 bash tools/check-loader-100.sh
    finish
    begin net-long bash tools/check-net.sh long
    finish
    begin net-planted bash tools/check-net.sh planted
    finish
    begin disk-planted bash tools/check-disk.sh planted
    finish
    begin disk-long bash tools/check-disk.sh long 60
    finish
fi
[ $failed -eq 0 ] && echo "everything passed"
exit $failed
