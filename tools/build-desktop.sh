#!/bin/bash
# Builds the desktop for the GPU. Says nothing unless it fails.
set -euo pipefail
cd "$(dirname "$0")/../gpu"
. ../tools/env.sh
export CARGO_TARGET_DIR="$CHOS_BUILD/gpu"
export CUDA_OXIDE_OPT="$PWD/../tools/gpu-opt.sh"
log="$CHOS_BUILD/desktop-build.log"
cargo oxide build -- --release --bin desktop > "$log" 2>&1 || { tail -60 "$log"; exit 1; }
# The graphics driver translates a new program once and then remembers it. Doing that
# here means that the desktop always opens quickly.
"$CARGO_TARGET_DIR/release/desktop" warm-up
