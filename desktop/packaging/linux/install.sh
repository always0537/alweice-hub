#!/bin/sh
# Installs or updates the Alweice Hub desktop app for this user, without sudo: ./install.sh [--port <n>]
# --port is for tests; it is passed on to the app and its login item only when given.
set -eu

src=$(cd "$(dirname "$0")" && pwd)
dest=$HOME/.local/share/alweice-hub/desktop
old=$HOME/.local/share/alweice-hub/desktop.previous
hub=$dest/bin/alweice-hub
line='export PATH="$HOME/.local/bin:$PATH" # added by Alweice Hub'
# Same name rule as the core (service/desktop-login-item.ts)
autostart=${XDG_CONFIG_HOME:-$HOME/.config}/autostart/${HUB_SERVICE_NAME:-alweice-hub}.desktop

portargs=
portexec=
while [ $# -gt 0 ]; do
  case $1 in
    --port)
      case ${2:-} in
        '' | *[!0-9]*) echo "--port needs a number from 1 to 65535" >&2; exit 1 ;;
      esac
      if [ ${#2} -gt 5 ] || [ "$2" -lt 1 ] || [ "$2" -gt 65535 ]; then echo "--port needs a number from 1 to 65535" >&2; exit 1; fi
      portargs="--port $2"
      portexec=" --port $2"
      shift 2
      ;;
    *) echo "Unknown option $1" >&2; exit 1 ;;
  esac
done

if [ "$src" = "$dest" ]; then
  echo "Run install.sh from the folder you downloaded, not from $dest." >&2
  exit 1
fi
# The path goes inside double quotes in the launcher, the menu entry and the login item
case $dest in
  *[\"\$\`%]* | *'\'*) echo "Can't install into $dest: the path has one of \" \$ \` \\ %" >&2; exit 1 ;;
esac

# The npm version's alweice-hub on PATH; the link install.sh makes points into $dest, which a fresh install does not have yet
npm_on_path() {
  # readlink -f resolves symlinks in the home folder's own path too
  real_dest=$(cd "$HOME" && pwd -P)/.local/share/alweice-hub/desktop
  rest=$PATH:
  while [ -n "$rest" ]; do
    d=${rest%%:*}
    rest=${rest#*:}
    [ -n "$d" ] && [ -x "$d/alweice-hub" ] || continue
    target=$(readlink -f "$d/alweice-hub" 2>/dev/null || printf '%s' "$d/alweice-hub")
    case $target in "$dest"/* | "$real_dest"/*) continue ;; esac
    return 0
  done
  return 1
}

# Started in its own session so it outlives this script; never as Node, whatever this shell has set
start_app() {
  if command -v setsid >/dev/null 2>&1; then
    setsid nohup env -u ELECTRON_RUN_AS_NODE -u ALWEICE_HUB_LAUNCHER "$dest/alweice-hub-desktop" "$1" --no-sandbox $portargs >/dev/null 2>&1 &
  else
    nohup env -u ELECTRON_RUN_AS_NODE -u ALWEICE_HUB_LAUNCHER "$dest/alweice-hub-desktop" "$1" --no-sandbox $portargs >/dev/null 2>&1 &
  fi
}

fresh=
[ -e "$hub" ] || fresh=1
if [ -n "$fresh" ] && npm_on_path; then
  cat >&2 <<'EOF'
The npm version of Alweice Hub (@alweice0537/alweice-hub) is installed on this computer. Only one kind can be installed.
- To use the desktop app: run alweice-hub stop, alweice-hub autostart off and npm uninstall -g @alweice0537/alweice-hub, then run this installer again.
- To keep the npm version: cancel this installation.
EOF
  exit 1
fi

moved=
stopped=

restore() {
  set +e
  if [ -n "$moved" ]; then
    rm -rf "$dest"
    mv "$old" "$dest"
    echo "Put the previous version back." >&2
  fi
  if [ -n "$stopped" ] && { [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; }; then start_app --resume; fi
}

trap 'restore' EXIT
# dash skips the EXIT trap when a signal ends the script
trap 'exit 1' INT TERM HUP
if [ -z "$fresh" ]; then
  # The installed copy's status --json comes from JSON.stringify, without spaces
  if "$hub" status --json $portargs 2>/dev/null | grep -qF '"desktop":{"running":true}'; then
    if ! "$hub" stop $portargs; then
      echo "Alweice Hub is running and did not quit, so nothing was changed. Quit Alweice Hub from its tray icon, then run install.sh again." >&2
      exit 1
    fi
    stopped=1
  fi
fi

mkdir -p "$(dirname "$dest")"
rm -rf "$old"
if [ -e "$dest" ]; then
  mv "$dest" "$old"
  moved=1
fi
mkdir -p "$dest"
cp -R "$src/." "$dest/"
rm -f "$dest/install.sh"

mkdir -p "$dest/bin"
escaped=$(printf '%s\n' "$dest" | sed 's/[\\|&]/\\&/g')
sed "s|@@APP_DIR@@|$escaped|g" "$dest/launcher.template" >"$hub"
chmod +x "$hub" "$dest/alweice-hub-desktop" "$dest/uninstall.sh"

mkdir -p "$HOME/.local/share/applications"
# chrome-sandbox has to be set up by root; Electron aborts without it unless --no-sandbox is on the command line
cat >"$HOME/.local/share/applications/alweice-hub.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Alweice Hub
Exec="$dest/alweice-hub-desktop" --no-sandbox
Icon=$dest/icon.png
Categories=Development;
EOF

mkdir -p "$(dirname "$autostart")"
cat >"$autostart" <<EOF
[Desktop Entry]
Type=Application
Name=Alweice Hub
Icon=$dest/icon.png
Exec="$dest/alweice-hub-desktop" --background --no-sandbox$portexec
X-GNOME-Autostart-enabled=true
EOF

link=$HOME/.local/bin/alweice-hub
if [ ! -e "$link" ] && [ ! -L "$link" ]; then
  mkdir -p "$HOME/.local/bin"
  ln -s "$hub" "$link"
fi

add_line() {
  if [ -f "$1" ] && grep -qxF "$line" "$1"; then return 0; fi
  if [ -s "$1" ] && [ -n "$(tail -c 1 "$1")" ]; then echo >>"$1"; fi
  printf '%s\n' "$line" >>"$1"
}
for profile in "$HOME/.bashrc" "$HOME/.zshrc"; do
  if [ "$profile" = "$HOME/.zshrc" ] && [ ! -f "$profile" ]; then continue; fi
  add_line "$profile" 2>/dev/null || echo "Could not change $profile; add this line to it yourself: $line" >&2
done

trap - EXIT INT TERM HUP
rm -rf "$old"
echo "Installed Alweice Hub in $dest. It is in your applications menu; open a new terminal to use the alweice-hub command."

# A fresh install starts in the background; an update brings back what was running, with or without its window
if [ -n "$fresh" ] || [ -n "$stopped" ]; then
  if [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; then
    if [ -n "$fresh" ]; then start_app --background; else start_app --resume; fi
  else
    echo "It will start the next time you log in to the desktop."
  fi
fi
