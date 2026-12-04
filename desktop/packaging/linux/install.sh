#!/bin/sh
# Installs the Alweice Hub desktop app for this user, without sudo: ./install.sh [--port <n>]
# --port is for tests; it is passed on to the alweice-hub command.
set -eu

src=$(cd "$(dirname "$0")" && pwd)
dest=$HOME/.local/share/alweice-hub/desktop
old=$HOME/.local/share/alweice-hub/desktop.previous
hub=$dest/bin/alweice-hub
line='export PATH="$HOME/.local/bin:$PATH" # added by Alweice Hub'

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

if [ "$src" = "$dest" ]; then
  echo "Run install.sh from the folder you downloaded, not from $dest." >&2
  exit 1
fi
# The path goes inside double quotes in the launcher and the menu entry
case $dest in
  *[\"\$\`%]* | *'\'*) echo "Can't install into $dest: the path has one of \" \$ \` \\ %" >&2; exit 1 ;;
esac

moved=
stopped=
stop_new=

restore() {
  set +e
  if [ -n "$moved" ]; then
    # install can fail after starting the new core (e.g. the login item could not be set)
    if [ -n "$stop_new" ]; then "$hub" stop $portargs >/dev/null 2>&1; fi
    rm -rf "$dest"
    mv "$old" "$dest"
    echo "Put the previous version back." >&2
  fi
  if [ -n "$stopped" ]; then "$hub" start $portargs; fi
}

trap 'restore' EXIT
# dash skips the EXIT trap when a signal ends the script
trap 'exit 1' INT TERM HUP
if [ -x "$hub" ]; then
  status=$("$hub" status --json $portargs 2>/dev/null || true)
  real=$(cd "$dest" && pwd -P)
  # A core this copy registered, or one started from this folder without a login item
  if printf '%s' "$status" | grep -qF '"state":"running"' &&
    { printf '%s' "$status" | grep -qF "\"launcher\":[\"$hub\"]" ||
      printf '%s' "$status" | grep -qF "\"runningExecPath\":\"$real/alweice-hub-desktop\""; }; then
    if ! "$hub" stop $portargs; then
      echo "The running core did not stop, so nothing was changed. Run alweice-hub stop, then run install.sh again." >&2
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

case $("$hub" status --json $portargs 2>/dev/null || true) in
  *'"state":"running"'*) ;;
  *) stop_new=1 ;;
esac
"$hub" install --if-none $portargs
trap - EXIT INT TERM HUP
rm -rf "$old"
echo "Installed Alweice Hub in $dest. It is in your applications menu; open a new terminal to use the alweice-hub command."
