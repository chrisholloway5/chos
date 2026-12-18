#!/bin/bash
# The LLVM optimiser for GPU code, told to copy only very small functions into their
# callers. Without any such copies, a frame takes half as long again. With as many as usual,
# the program is three times as large and no faster.
exec "$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/opt" \
    -inline-threshold=40 "$@"
