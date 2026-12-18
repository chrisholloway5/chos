#!/bin/bash
# The LLVM optimiser for GPU code, told not to copy small functions into their
# callers. With copies, the shell and the apps grow so large that the graphics driver
# needs most of a minute to translate them. Without, it needs about ten seconds.
exec "$(rustc --print sysroot)/lib/rustlib/x86_64-unknown-linux-gnu/bin/opt" \
    -inline-threshold=0 "$@"
