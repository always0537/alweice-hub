#!/bin/sh
# Removes Alweice Agent Hub; your data in ~/.alweice-agent-hub stays
set -eu

dest=$(cd "$(dirname "$0")" && pwd)
"$dest/bin/alweice-hub" uninstall || true
link=$HOME/.local/bin/alweice-hub
if [ "$(readlink "$link" 2>/dev/null)" = "$dest/bin/alweice-hub" ]; then rm -f "$link"; fi
# Only what install.sh put there
rm -rf "$dest/runtime" "$dest/app" "$dest/bin" "$dest/desktop" "$dest/uninstall.sh"
entry=$HOME/.local/share/applications/alweice-hub.desktop
if grep -qF "$dest/desktop/" "$entry" 2>/dev/null; then rm -f "$entry"; fi
if [ "$(uname -s)" = Darwin ]; then rm -rf "$HOME/Applications/Alweice Agent Hub.app"; fi
rmdir "$dest" 2>/dev/null || true
echo "Removed. Your data is still in ~/.alweice-agent-hub"
