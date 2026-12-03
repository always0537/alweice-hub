#!/bin/sh
# Removes Alweice Agent Hub; your data in ~/.alweice-agent-hub stays
set -eu

dest=$(cd "$(dirname "$0")" && pwd)
"$dest/bin/alweice-hub" uninstall || true
link=$HOME/.local/bin/alweice-hub
if [ "$(readlink "$link" 2>/dev/null)" = "$dest/bin/alweice-hub" ]; then rm -f "$link"; fi
# Only what install.sh put there, in case ALWEICE_HUB_HOME points at a folder with other things in it
rm -rf "$dest/runtime" "$dest/app" "$dest/bin" "$dest/uninstall.sh"
rmdir "$dest" 2>/dev/null || true
echo "Removed. Your data is still in ~/.alweice-agent-hub"
