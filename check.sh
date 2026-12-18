#!/bin/bash
# Builds and tests everything. From Windows: wsl -d Ubuntu-24.04 -- ./check.sh
set -uo pipefail
cd "$(dirname "$0")"
. tools/env.sh
mkdir -p "$CHOS_BUILD"
exec 9> "$CHOS_BUILD/lock"
flock -n 9 || { echo "another check is already running"; exit 1; }

failed=0
report() { # name, exit code
    if [ "$2" -eq 0 ]; then echo "PASS  $1"; else echo "FAIL  $1"; failed=1; fi
    sed 's/^/      /' "$CHOS_BUILD/$1.log"
}

bash tools/check-formats.sh > "$CHOS_BUILD/formats.log" 2>&1 & formats=$!
bash tools/check-loader.sh > "$CHOS_BUILD/loader.log" 2>&1 & loader=$!
bash tools/check-gpu.sh build > "$CHOS_BUILD/gpu.log" 2>&1 & build=$!
wait $formats; report formats $?
wait $loader; report loader $?
# The GPU part measures speed, so it runs once everything else is quiet.
wait $build && bash tools/check-gpu.sh > "$CHOS_BUILD/gpu.log" 2>&1
report gpu $?
exit $failed
