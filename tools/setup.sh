#!/bin/bash
# Installs everything needed to build chos. For Ubuntu 24.04 under WSL, as root.
# It only adds packages: it stops if any would be upgraded or removed, and it
# never installs an NVIDIA driver, because WSL uses the one from Windows.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
export NEEDRESTART_MODE=l # never restart other people's services
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

curl -fsSL -o "$work/cuda-keyring.deb" \
    https://developer.download.nvidia.com/compute/cuda/repos/ubuntu2404/x86_64/cuda-keyring_1.1-1_all.deb
dpkg -i "$work/cuda-keyring.deb"
install -d /etc/apt/keyrings
curl -fsSL https://apt.llvm.org/llvm-snapshot.gpg.key -o /etc/apt/keyrings/llvm.asc
echo "deb [signed-by=/etc/apt/keyrings/llvm.asc] http://apt.llvm.org/noble/ llvm-toolchain-noble-21 main" \
    > /etc/apt/sources.list.d/llvm21.list
apt-get update -qq

packages="build-essential pkg-config cmake ninja-build libssl-dev
    qemu-system-x86 ovmf mtools dosfstools gdisk
    clang-21 libclang-21-dev libclang-common-21-dev lld-21 llvm-21 cuda-toolkit-13-3"
# shellcheck disable=SC2086
apt-get install -s --no-install-recommends --no-upgrade $packages > "$work/plan"
if grep -E '^Remv|^Inst [^ ]+ \[|^Inst (nvidia-(driver|dkms|open|kernel)|cuda-drivers)' "$work/plan"; then
    echo "Stopped: the packages above would be changed. Nothing was installed."
    exit 1
fi
# shellcheck disable=SC2086
apt-get install -y -qq --no-install-recommends --no-upgrade $packages

curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs -o "$work/rustup.sh"
sh "$work/rustup.sh" -y -q --no-modify-path --profile minimal --default-toolchain none
. "$(dirname "$0")/env.sh"
cd "$(dirname "$0")/.."
rustup toolchain install # reads rust-toolchain.toml
cargo install --locked --git https://github.com/NVIDIA/cuda-rust --tag cuda-oxide/v0.5.0 cargo-oxide
cargo oxide doctor
