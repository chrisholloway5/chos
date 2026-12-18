#!/bin/bash
# Prints where the fast copy of cuda-oxide's compiler part is, and makes it first if needed.
#
# On Linux, cargo-oxide makes this part without any optimising, so it needs ten minutes for
# the desktop. This is the same source, made the way NVIDIA makes it for Windows. It takes a
# minute, once.
set -euo pipefail
. "$(dirname "$0")/env.sh"
cd "$(dirname "$0")/../gpu"
toolchain="$(rustup show active-toolchain | cut -d' ' -f1)"
made="$CHOS_BUILD/backend-$toolchain-0.5.0"
file="$made/release/librustc_codegen_cuda.so"
if [ ! -f "$file" ]; then
    # 32b93c1 is the tag cuda-oxide/v0.5.0, which setup.sh installs.
    cd "$HOME"/.cargo/git/checkouts/cuda-rust-*/32b93c1/cuda-oxide/crates/rustc-codegen-cuda
    RUSTUP_TOOLCHAIN="$toolchain" RUSTC_BOOTSTRAP=1 CARGO_ENCODED_RUSTFLAGS="" \
        CARGO_TARGET_DIR="$made" cargo build -q --lib --release --locked >&2
fi
echo "$file"
