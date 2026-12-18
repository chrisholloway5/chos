#!/bin/bash
# Style, lint and tests for the parts that only decide: firewall, services, driver manager.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
export CARGO_TARGET_DIR="$CHOS_BUILD/host"
parts=(-p chos-firewall -p chos-services -p chos-drivers)
cargo fmt --check "${parts[@]}"
cargo clippy -q --release "${parts[@]}" --all-targets -- -D warnings
CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true timeout 120 cargo test -q --release "${parts[@]}"
