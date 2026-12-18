#!/bin/bash
# Builds the loader, the packer and the GPU programs twice and compares them byte
# for byte. The two builds use different project folders, build folders, Cargo
# folders and times, as two different people would. Works on copies only.
# With "processor", leaves out the GPU programs, which take the longest.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
mkdir -p "$CHOS_BUILD"
work=$(mktemp -d "$CHOS_BUILD/repeat.XXXXXX")
trap 'rm -rf "$work"' EXIT
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
which=${1:-all}

one="$work/one"
two="$work/a/much longer/name for two"
two="${two// /-}"
mkdir -p "$one" "$two"
# One copy, then a copy of that, so that both hold the same code even if someone
# is editing the project.
tar cf - --exclude=.git --exclude=target --exclude=.oxide-artifacts --exclude='*.ll' --exclude='*.ptx' . \
    | tar xf - -C "$one"
cp -a "$one/." "$two"

# A made-up public key, so that the loader is the same size as a real one.
head -c 1984 /dev/zero | tr '\0' 'k' > "$work/public"
export CHOS_PUBLIC_KEYS="$work/public" CHOS_LOWEST_VERSION=5

# Cargo mixes the full name of our folder into the names of functions, because `gpu`
# uses crates from outside its own workspace. Give our crates a fixed mark instead.
# The GPU programs are only repeatable when built this way.
cat > "$work/rustc" << 'END'
#!/bin/bash
words=("$@")
if [[ "${CARGO_MANIFEST_DIR:-}/" == "$CHOS_FOLDER/"* ]]; then
    mark="$CARGO_PKG_NAME $CARGO_PKG_VERSION"
    for at in "${!words[@]}"; do
        case "${words[at]}" in --crate-name | --crate-type) mark+=" ${words[at + 1]}" ;; esac
    done
    for at in "${!words[@]}"; do
        [[ "${words[at]}" != metadata=* ]] || words[at]="metadata=${mark// /-}"
    done
fi
exec "${words[@]}"
END
chmod +x "$work/rustc"

build() { # project folder, build folder, Cargo folder
    (
        export CARGO_HOME="$3"
        mkdir -p "$3"
        # Hard links: the same downloads under another name, without copying them.
        [ "$3" = "$cargo_home" ] || cp -al "$cargo_home/registry" "$cargo_home/git" "$3"
        cd "$1"
        . loader/flags.sh
        build_pack "$2"
        build_efi "$2"
        [ "$which" = all ] || exit 0
        cd gpu
        export CARGO_TARGET_DIR="$2/gpu" RUSTFLAGS="$chos_flags"
        export CHOS_FOLDER="$1" RUSTC_WRAPPER="$work/rustc"
        cargo oxide build -- --release --locked
        # The same way as tools/build-desktop.sh.
        export CUDA_OXIDE_NO_OPT=1 CUDA_OXIDE_LLC="$1/tools/gpu-llc.sh" CUDA_OXIDE_BACKEND="$backend"
        cargo oxide build -- --release --locked --bin desktop
    ) > "$1.log" 2>&1 || { tail -40 "$1.log"; return 1; }
}

backend=""
[ "$which" != all ] || backend="$(bash tools/gpu-backend.sh)"
build "$one" "$work/build-one" "$cargo_home" &
first=$!
sleep 2 # so that a build time in a file would show
build "$two" "$work/another-build" "$work/cargo" &
second=$!
failed=0
wait $first || failed=1
wait $second || failed=1
[ $failed -eq 0 ] || { echo "a build failed, so nothing was compared"; exit 1; }

compare() { # what it is, file in the first build, file in the second
    if cmp -s "$2" "$3"; then
        echo "same       $1  $(sha256sum "$2" | cut -c 1-16)"
    elif [[ "$2" = *.ptx ]] && cmp -s <(sort "$2") <(sort "$3"); then
        # cuda-oxide 0.5.0 writes some constants in a random order, on every run.
        echo "REORDERED  $1  the same lines in another order"
        failed=1
    else
        echo "DIFFERENT  $1  $(cmp -l "$2" "$3" 2> /dev/null | wc -l) bytes, sizes $(stat -c %s "$2") and $(stat -c %s "$3")"
        failed=1
    fi
}
compare_built() { # what it is, name inside the build folder
    compare "$1" "$work/build-one/$2" "$work/another-build/$2"
}
compare_built "loader       " x86_64-unknown-uefi/release/chos-loader.efi
compare_built "packer       " release/chos-pack
if [ "$which" = all ]; then
    compare "queue test, GPU code" "$one/gpu/chos_gpu.ptx" "$two/gpu/chos_gpu.ptx"
    compare "desktop, GPU code   " "$one/gpu/desktop.ptx" "$two/gpu/desktop.ptx"
    compare_built "queue test, program " gpu/release/chos-gpu
    compare_built "desktop, program    " gpu/release/desktop
fi
[ -z "${KEEP:-}" ] || { trap - EXIT; echo "kept $work"; }
exit $failed
