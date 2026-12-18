#!/bin/bash
# Style, lint and unit tests for the shared formats.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
export CARGO_TARGET_DIR="$CHOS_BUILD/host"
cargo fmt --check
(cd gpu && cargo fmt --check)
cargo clippy -q -p chos-abi --all-targets -- -D warnings
cargo clippy -q -p chos-loader --target x86_64-unknown-uefi -- -D warnings
timeout 120 cargo test -q -p chos-abi --release
