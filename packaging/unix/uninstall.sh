#!/bin/sh
# Removes Alweice Agent Hub; your data in ~/.alweice-agent-hub stays
set -eu

dest=$(cd "$(dirname "$0")" && pwd)
"$dest/bin/alweice-hub" uninstall || true
link=$HOME/.local/bin/alweice-hub
if [ "$(readlink "$link" 2>/dev/null)" = "$dest/bin/alweice-hub" ]; then rm -f "$link"; fi
rm -rf "$dest"
echo "Removed. Your data is still in ~/.alweice-agent-hub"
