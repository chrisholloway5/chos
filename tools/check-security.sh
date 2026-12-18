#!/bin/bash
# Looks for passwords and keys in the whole history, known holes and unwanted licences in
# the code we use, and mistakes in our scripts and in what GitHub runs.
#
#   tools/check-security.sh get    downloads the scanners. Each must have the right hash
#   tools/check-security.sh        uses them
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
scanners="$CHOS_BUILD/scanners"

if [ "${1:-}" = get ]; then
    mkdir -p "$scanners"
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    get() { # program, SHA-256, address
        curl -fsSL --proto '=https' --retry 3 -o "$work/$1.tar" "https://github.com/$3"
        echo "$2  $work/$1.tar" | sha256sum --check --quiet
        mkdir "$work/$1"
        tar -xf "$work/$1.tar" -C "$work/$1"
        find "$work/$1" -type f -name "$1" -exec install -m 755 {} "$scanners/$1" \;
        [ -x "$scanners/$1" ]
    }
    get gitleaks 551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb \
        gitleaks/gitleaks/releases/download/v8.30.1/gitleaks_8.30.1_linux_x64.tar.gz
    get cargo-deny f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c \
        EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-unknown-linux-musl.tar.gz
    get actionlint 8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8 \
        rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_linux_amd64.tar.gz
    get zizmor 3e6a301c7a820a2501915f5a9de8c0486da82bdec7965f068477538a98743d43 \
        zizmorcore/zizmor/releases/download/v1.33.1/zizmor-x86_64-unknown-linux-gnu.tar.gz
    get shellcheck 8c3be12b05d5c177a04c29e3c78ce89ac86f1595681cab149b65b97c4e227198 \
        koalaman/shellcheck/releases/download/v0.11.0/shellcheck-v0.11.0.linux.x86_64.tar.xz
    exit
fi

# Without Git, the scanners below would look at nothing and find nothing.
git rev-parse HEAD > /dev/null
export PATH="$scanners:$PATH"
failed=0
look() { # what for, then the command
    echo "== $1"
    "${@:2}" || { echo "FAILED: $1"; failed=1; }
}
holes() {
    local lock bad=0
    while read -r lock; do
        echo "-- $(dirname "$lock")"
        cargo deny --manifest-path "$(dirname "$lock")/Cargo.toml" --config deny.toml --locked --color never \
            check --hide-inclusion-graph advisories bans licenses sources || bad=1
    done < <(git ls-files | grep 'Cargo\.lock$')
    return $bad
}
scripts() {
    git ls-files -z '*.sh' | xargs -0 shellcheck -S warning -s bash -x
}

look "passwords and keys in the history" gitleaks git --no-banner --redact --log-level warn .
look "holes and licences in the code we use" holes
look "mistakes in scripts" scripts
look "mistakes in what GitHub runs" actionlint
look "dangers in what GitHub runs" zizmor --offline --persona pedantic --no-progress .github
[ $failed -eq 0 ] && echo "nothing found"
exit $failed
