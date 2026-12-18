#!/bin/bash
# Builds the desktop for the GPU. Says nothing unless it fails.
set -euo pipefail
cd "$(dirname "$0")/../gpu"
. ../tools/env.sh
export CARGO_TARGET_DIR="$CHOS_BUILD/gpu"
export CUDA_OXIDE_NO_OPT=1 CUDA_OXIDE_LLC="$PWD/../tools/gpu-llc.sh"
CUDA_OXIDE_BACKEND="$(bash ../tools/gpu-backend.sh)"
export CUDA_OXIDE_BACKEND
log="$CHOS_BUILD/desktop-build.log"
cargo oxide build -- --release --bin desktop > "$log" 2>&1 || { tail -60 "$log"; exit 1; }
# Translate the GPU program for this card now, so that the desktop always opens quickly.
"$CARGO_TARGET_DIR/release/desktop" warm-up
