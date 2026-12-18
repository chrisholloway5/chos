#!/bin/bash
# Style, lint and tests for the desktop, its shell and its services: first on the
# processor, then on the GPU. With "processor", only the first half.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
mkdir -p "$CHOS_BUILD"
cargo fmt --check -p chos-desktop -p chos-shell -p chos-services
(cd gpu && cargo fmt --check)
CARGO_TARGET_DIR="$CHOS_BUILD/host" cargo clippy -q -p chos-desktop -p chos-shell -p chos-services --all-targets -- -D warnings
# NVIDIA's crates use unfinished language features, also on the normal compiler.
[ "${1:-}" = processor ] || (cd gpu && RUSTC_BOOTSTRAP=1 CARGO_TARGET_DIR="$CHOS_BUILD/gpu-clippy" cargo clippy -q --release --bin desktop -- -D warnings)
# Compiling takes as long as it takes. Only the tests themselves have a limit.
export CARGO_TARGET_DIR="$CHOS_BUILD/host"
cargo test -q -p chos-desktop -p chos-shell -p chos-services --release --no-run
timeout "${TEST_LIMIT:-120}" cargo test -q -p chos-desktop -p chos-shell -p chos-services --release
[ "${1:-}" != processor ] || exit 0
bash tools/build-desktop.sh
# Each script has a limit of its own, so that one which hangs is known by name.
for script in desktop/scripts/*.txt; do
    timeout 60 "$CHOS_BUILD/gpu/release/desktop" test "$script" || { echo "$script failed"; exit 1; }
done
timeout 60 "$CHOS_BUILD/gpu/release/desktop" test
