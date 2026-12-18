# Puts the build tools on the path. Use: . tools/env.sh
export CUDA_TOOLKIT_PATH=/usr/local/cuda-13.3
export PATH="$HOME/.cargo/bin:$CUDA_TOOLKIT_PATH/bin:/usr/lib/llvm-21/bin:/usr/lib/wsl/lib:$PATH"
# Build outside /mnt/c, which is slow from Linux.
export CHOS_BUILD="${CHOS_BUILD:-$HOME/chos-build}"
case "$(realpath -m "$CHOS_BUILD")" in
    /mnt/*) echo "CHOS_BUILD must not be on a Windows drive"; exit 1 ;;
esac
