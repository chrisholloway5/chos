#!/bin/bash
# Builds the GPU code and runs it on the real card, in runs of 50 ms.
# With "build", only builds it.
set -euo pipefail
cd "$(dirname "$0")/../gpu"
. ../tools/env.sh
export CARGO_TARGET_DIR="$CHOS_BUILD/gpu"
cargo oxide build -- --release > "$CHOS_BUILD/gpu-build.log" 2>&1 || { tail -60 "$CHOS_BUILD/gpu-build.log"; exit 1; }
[ "${1:-}" = build ] || timeout 60 "$CARGO_TARGET_DIR/release/chos-gpu"
