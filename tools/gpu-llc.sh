#!/bin/bash
# The last step of a GPU build: from LLVM's own code to code for the card. The optimiser runs
# here, and not where cuda-oxide wants to run it, for two reasons:
#
# - cuda-oxide gives it the names of all fixed texts and tables as one argument. Linux allows
#   128 KB for that, which about 2500 of them fill. After that cuda-oxide 0.5.0 goes on
#   without the optimiser, and a frame takes four times as long.
# - Only very small functions should be copied into their callers. Without any such copies, a
#   frame takes half as long again. With as many as usual, the program is three times as
#   large and no faster.
set -euo pipefail
bin="$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin"
# cuda-oxide asks for the version first. Otherwise the end is always: INPUT -o OUTPUT.
if [ $# -lt 4 ]; then
    exec "$bin/llc" "$@"
fi
input="${*: -3:1}"
small="${input%.ll}.opt.ll"
same=()
for word in "$@"; do
    case "$word" in -mcpu=* | --nvvm-reflect-add=*) same+=("$word") ;; esac
done
# `internalize` keeps the four functions that the host starts, and hides the rest, so that
# what nobody uses goes away.
"$bin/opt" -S "-passes=internalize,default<O2>" -inline-threshold=40 \
    -switch-to-lookup=false "${same[@]}" "$input" -o "$small"
exec "$bin/llc" "${@:1:$#-3}" "$small" -o "${*: -1}"
