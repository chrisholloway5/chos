# Compiler settings that the loader needs, and that make its build repeatable: the
# same code gives the same file in any folder at any time.
# Use: . tools/env.sh; . loader/flags.sh; from the project folder.

# Replaces the names of your own folders, which would end up inside the programs.
chos_flags="--remap-path-prefix=$PWD=/chos"
chos_flags+=" --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
chos_flags+=" --remap-path-prefix=$(rustc --print sysroot)=/rust"

build_pack() { # where to build
    CARGO_TARGET_DIR="$1" RUSTFLAGS="$chos_flags" \
        cargo build -q --release -p chos-pack
}

# /Brepro: no build time in the file. /DEBUG:NONE: no link to a debug file, whose
# number is different in every folder. The last setting keeps the Ed25519 code away
# from vector instructions, which cannot be used under UEFI.
build_efi() { # where to build
    CARGO_TARGET_DIR="$1" \
        RUSTFLAGS="$chos_flags -C link-arg=/Brepro -C link-arg=/DEBUG:NONE \
            --cfg curve25519_dalek_backend=\"serial\"" \
        cargo build -q --release -p chos-loader --target x86_64-unknown-uefi
}
