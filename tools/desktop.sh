#!/bin/bash
# Opens the chos desktop, running on the GPU, in a window.
# From Windows: wsl -d Ubuntu-24.04 -- ./tools/desktop.sh
#
#   tools/desktop.sh                        a window of 1600 by 900
#   tools/desktop.sh 1920 1080              another size
#   tools/desktop.sh play SCRIPT FOLDER     no window: plays a script, saves pictures
set -euo pipefail
cd "$(dirname "$0")/.."
. tools/env.sh
mkdir -p "$CHOS_BUILD"
bash tools/build-desktop.sh
if [ "${1:-}" != play ]; then
    cat <<'TEXT'
Windows keeps some keys for itself, such as the Windows key, Ctrl+Esc and Alt+Tab.
  start menu        click its button in the middle of the taskbar
  switch windows    Alt+` (the key above Tab)
Close it with "Shut down" in its start menu.
TEXT
fi
exec "$CHOS_BUILD/gpu/release/desktop" "$@"
