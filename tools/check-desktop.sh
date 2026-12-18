#!/bin/bash
# Style, lint and tests for the desktop, its shell and its services: first on the
# processor, then on the GPU.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
mkdir -p "$CHOS_BUILD"
cargo fmt --check -p chos-desktop -p chos-shell -p chos-services
(cd gpu && cargo fmt --check)
CARGO_TARGET_DIR="$CHOS_BUILD/host" cargo clippy -q -p chos-desktop -p chos-shell -p chos-services --all-targets -- -D warnings
# NVIDIA's crates use unfinished language features, also on the normal compiler.
(cd gpu && RUSTC_BOOTSTRAP=1 CARGO_TARGET_DIR="$CHOS_BUILD/gpu-clippy" cargo clippy -q --release --bin desktop -- -D warnings)
CARGO_TARGET_DIR="$CHOS_BUILD/host" timeout 120 cargo test -q -p chos-desktop -p chos-shell -p chos-services --release
bash tools/build-desktop.sh
timeout 60 "$CHOS_BUILD/gpu/release/desktop" test desktop/scripts/*.txt
timeout 60 "$CHOS_BUILD/gpu/release/desktop" test
