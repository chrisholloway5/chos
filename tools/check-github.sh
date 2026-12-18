#!/bin/bash
# The checks that GitHub runs on its own computers, which are small and have no graphics
# card. ./check.sh does all of this and more.
#
#   tools/check-github.sh setup    installs the virtual PCs. Only for GitHub's computers
#   tools/check-github.sh NAME     one group of checks: see below
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
mkdir -p "$CHOS_BUILD"

# The tests have a time limit, and compiling on a slow computer would use it up.
compile() { # target folder, then the packages
    CARGO_TARGET_DIR="$CHOS_BUILD/$1" cargo test -q --release --no-run "${@:2}"
}
compile_kernel() { # its script tests the build without --release
    CARGO_TARGET_DIR="$CHOS_BUILD/host" cargo test -q --no-run -p chos-kernel -p chos-abi
}
desktop() { # the half of check-desktop.sh that needs no graphics card
    export CARGO_TARGET_DIR="$CHOS_BUILD/host"
    cargo fmt --check -p chos-desktop -p chos-shell
    cargo clippy -q -p chos-desktop -p chos-shell --all-targets -- -D warnings
    timeout 600 cargo test -q -p chos-desktop -p chos-shell --release
}

case "${1:-}" in
setup)
    [ "${GITHUB_ACTIONS:-}" = true ] || { echo "use tools/setup.sh on your own PC"; exit 1; }
    sudo apt-get update -qq
    sudo apt-get install -y -qq --no-install-recommends \
        qemu-system-x86 ovmf mtools dosfstools gdisk clang lld > /dev/null
    # These computers are thrown away afterwards, so it does no harm to open this up.
    if [ -e /dev/kvm ]; then sudo chmod 666 /dev/kvm; else echo "no KVM: virtual PCs will be slow"; fi
    sudo sysctl -q kernel.apparmor_restrict_unprivileged_userns=0
    ;;
parts)
    compile host -p chos-abi
    bash tools/check-formats.sh
    CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true compile host -p chos-firewall -p chos-services -p chos-drivers
    bash tools/check-parts.sh
    ;;
desktop) desktop ;;
kernel)
    compile_kernel
    bash tools/check-kernel.sh
    ;;
files) bash tools/check-disk.sh ;;
loader) bash tools/check-loader.sh ;;
drives) bash tools/check-storage.sh ;;
usb) bash tools/check-usb.sh ;;
sound) bash tools/check-sound.sh ;;
network) bash tools/check-net.sh ;;
long-kernel)
    compile_kernel
    SECONDS_EACH=600 FIRST_SEED=$(($(date +%s) * 1000)) bash tools/check-kernel.sh
    ;;
long-files) bash tools/check-disk.sh long 60 ;;
long-network) bash tools/check-net.sh long ;;
long-loader) bash tools/check-loader-100.sh ;;
*)
    echo "there is no group of that name: see the end of this file"
    exit 1
    ;;
esac
