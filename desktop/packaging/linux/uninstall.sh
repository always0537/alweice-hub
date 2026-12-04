#!/bin/sh
# Removes the Alweice Hub desktop app installed by install.sh; your data stays: ./uninstall.sh [--port <n>]
set -eu

dest=$(cd "$(dirname "$0")" && pwd)
hub=$dest/bin/alweice-hub

portargs=
while [ $# -gt 0 ]; do
  case $1 in
    --port)
      case ${2:-} in
        '' | *[!0-9]*) echo "--port needs a number" >&2; exit 1 ;;
      esac
      portargs="--port $2"
      shift 2
      ;;
    *) echo "Unknown option $1" >&2; exit 1 ;;
  esac
done

if [ ! -x "$hub" ]; then
  echo "$dest is not an installed copy; run the uninstall.sh in ~/.local/share/alweice-hub/desktop." >&2
  exit 1
fi

status=$("$hub" status --json $portargs 2>/dev/null || true)
# The core reports its executable with symlinks resolved
real=$(cd "$dest" && pwd -P)
if printf '%s' "$status" | grep -qF "\"launcher\":[\"$hub\"]"; then
  "$hub" uninstall $portargs
elif printf '%s' "$status" | grep -qF '"state":"running"' &&
  printf '%s' "$status" | grep -qF "\"runningExecPath\":\"$real/alweice-hub-desktop\""; then
  # Started from this folder without a login item; it would keep running from deleted files
  "$hub" stop $portargs
fi

link=$HOME/.local/bin/alweice-hub
if [ "$(readlink "$link" 2>/dev/null || true)" = "$hub" ]; then rm -f "$link"; fi
entry=$HOME/.local/share/applications/alweice-hub.desktop
if grep -qF "Exec=\"$dest/alweice-hub-desktop\"" "$entry" 2>/dev/null; then rm -f "$entry"; fi

cd /
rm -rf "$dest"
echo "Removed Alweice Hub. Your data stays; the line ending in '# added by Alweice Hub' in ~/.bashrc or ~/.zshrc can be deleted by hand."
