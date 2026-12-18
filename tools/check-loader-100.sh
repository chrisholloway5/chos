#!/bin/bash
# Starts 100 virtual PCs, a few at once, each with a different OS image. All
# must load it perfectly and leave every drive unchanged.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
. loader/vm.sh
build_loader
make_base

for n in $(seq 100); do
    while [ "$(jobs -rp | wc -l)" -ge $MAX_PCS ]; do wait -n || true; done
    case $n in
        1) length=1 ;;
        2) length=$OS_MAX_LEN ;; # fills the partition to the last byte
        *) length=$((1 + (RANDOM * 32768 + RANDOM) % OS_MAX_LEN)) ;;
    esac
    (
        pc="$vm/boot-$n"
        make_pc "$pc" "$length"
        # The right drive must be found whether it comes first or last.
        [ $((n % 2)) -eq 0 ] || mv "$pc/A-DECOY-0002.nvme" "$pc/Z-DECOY-0002.nvme"
        check_pc "$pc" $EXIT_OK "copied $length bytes into video memory, hash is correct" && rm -r "$pc"
    ) > "$vm/boot-$n.result" 2>&1 &
done
wait

good=$(cat "$vm"/boot-*.result | grep -c '^ok' || true)
grep -hv '^ok' "$vm"/boot-*.result || true
echo "$good of 100 boots loaded the right image and left every drive unchanged"
[ "$good" -eq 100 ]
