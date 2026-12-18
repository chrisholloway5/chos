#!/bin/bash
# Do the tests notice mistakes? Puts one bug at a time into a copy of this crate
# and expects its tests to fail. The real files are never changed. First without a
# bug: if the tests fail or run out of time then, "caught" would mean nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
work="$CHOS_BUILD/planted"
export CARGO_TARGET_DIR="$work/target"
missed=0

fresh_copy() {
    rm -rf "$work/src"
    mkdir -p "$work/src"
    cp -r abi drivers Cargo.lock rust-toolchain.toml "$work/src"
    printf '[workspace]\nresolver = "3"\nmembers = ["abi", "drivers"]\n' > "$work/src/Cargo.toml"
}

fresh_copy
(cd "$work/src" && cargo test -q -p chos-drivers --lib --release --no-run > "$work/log" 2>&1 \
    && timeout 20 cargo test -q -p chos-drivers --lib --release > "$work/log" 2>&1) \
    || { echo "FAIL  the tests don't pass without a bug"; tail -20 "$work/log"; exit 1; }

plant() { # name, file, text to find, replacement
    fresh_copy
    local file="$work/src/drivers/src/$2"
    local before
    before=$(sha256sum "$file")
    FIND="$3" PUT="$4" perl -0pi -e 's/\Q$ENV{FIND}\E/$ENV{PUT}/' "$file"
    if [ "$before" = "$(sha256sum "$file")" ]; then echo "FAIL  $1: nothing to change"; missed=1; return; fi
    (cd "$work/src" && cargo test -q -p chos-drivers --lib --release --no-run > "$work/log" 2>&1) \
        || { echo "FAIL  $1: does not compile"; tail -20 "$work/log"; missed=1; return; }
    local result=0
    (cd "$work/src" && timeout 20 cargo test -q -p chos-drivers --lib --release > "$work/log" 2>&1) \
        || result=$?
    case $result in
        0) echo "MISSED  $1"; missed=1 ;;
        124) echo "caught  $1 (the tests never ended)" ;;
        *) echo "caught  $1 ($(grep -c -- '--- FAILED' "$work/log" || true) tests failed)" ;;
    esac
}

plant "signature not checked" store.rs \
    'PublicKey::new(key.public).verify(description, &signature).is_ok()' '{ let _ = &signature; true }'
plant "altered file accepted" run.rs 'if same(file_sha256, &device.file_sha256) {' 'if file_sha256.len() == 32 {'
plant "withdrawn key still works" choose.rs 'self.keys[version.key as usize].state != 1' 'false'
plant "two devices may claim the same memory" arrive.rs 'found = Why::Overlap;' 'found = Why::Nothing;'
plant "memory of chos not kept back" arrive.rs 'return Why::OwnedByChos;' 'i += 0;'
plant "shared memory is the same for all" choose.rs 'row as u64 * self.dma_share()' '(row as u64 / 2) * self.dma_share()'
plant "rights handed on before the driver ended" run.rs \
    'device.stage = Stage::MustKill;
                Step::Again' 'self.rest(row);
                Step::Again'
plant "last good version thrown away" store.rs 'if works || !can_go_back {' 'if driver.used != 0 {'
plant "goes round a feature list for ever" pci.rs '|| seen >> (at / 4) & 1 == 1' ''
plant "two USB drivers share a pipe" usb.rs 'i != current && used & bit != 0' 'i != current && used & bit != 0 && i > 99'
plant "a fixed device skips the owner" choose.rs '&& version.needs.windows == 0' ''
plant "rights before the file was checked" run.rs 'if device.checked == 0 {' 'if device.checked > 1 {'
plant "one call decides about everything" run.rs 'const REVIEWS: u32 = 16;' 'const REVIEWS: u32 = 999;'
plant "tied to the card, but still used" choose.rs 'return Why::TiedToChos;' 'i += 0;'
plant "a stranger passes for the card" arrive.rs \
    'if !self.leads_to(device.parent, window) {' 'if false {'
plant "a driver gets the pipe of a hub" device.rs 'hub || self.is_bridge()' 'self.is_bridge()'
plant "keeps a version that may not run" store.rs 'if works || !can_go_back {' \
    'if works || driver.previous.used == 0 {'
plant "failures counted from the first one" run.rs 'device.failed_at[0] = device.failed_at[1];
            device.failures -= 1;' 'device.failures = 0;'
plant "an old id still works" state.rs '|| device.generation != id.generation' ''
plant "USB devices half listed" arrive.rs 'if self.free_rows() < wanted {' 'if wanted == 0 {'
plant "lists mix two devices" list.rs \
    'state.devices[row].generation as u64 != *cursor >> 32' 'false'
exit $missed
