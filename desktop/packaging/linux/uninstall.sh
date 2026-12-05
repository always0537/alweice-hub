#!/bin/sh
# Removes the Alweice Hub desktop app installed by install.sh; your data stays: ./uninstall.sh [--port <n>]
set -eu

dest=$(cd "$(dirname "$0")" && pwd)
hub=$dest/bin/alweice-hub
autostart=${XDG_CONFIG_HOME:-$HOME/.config}/autostart/${HUB_SERVICE_NAME:-alweice-hub}.desktop

portargs=
while [ $# -gt 0 ]; do
  case $1 in
    --port)
      case ${2:-} in
        '' | *[!0-9]*) echo "--port needs a number from 1 to 65535" >&2; exit 1 ;;
      esac
      if [ ${#2} -gt 5 ] || [ "$2" -lt 1 ] || [ "$2" -gt 65535 ]; then echo "--port needs a number from 1 to 65535" >&2; exit 1; fi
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

# Quits the whole app, whatever it answers
"$hub" stop $portargs || true

if grep -qF "Exec=\"$dest/alweice-hub-desktop\"" "$autostart" 2>/dev/null; then rm -f "$autostart"; fi
rm -f "${HUB_DATA_DIR:-$HOME/.alweice-hub}/desktop.json"

link=$HOME/.local/bin/alweice-hub
if [ "$(readlink "$link" 2>/dev/null || true)" = "$hub" ]; then rm -f "$link"; fi
entry=$HOME/.local/share/applications/alweice-hub.desktop
if grep -qF "Exec=\"$dest/alweice-hub-desktop\"" "$entry" 2>/dev/null; then rm -f "$entry"; fi

cd /
rm -rf "$dest"
echo "Removed Alweice Hub. Your data stays; the line ending in '# added by Alweice Hub' in ~/.bashrc or ~/.zshrc can be deleted by hand."
