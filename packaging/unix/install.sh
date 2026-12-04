#!/bin/sh
# Installs Alweice Agent Hub for this user, no sudo: ./install.sh [--with-ui]
set -eu

src=$(cd "$(dirname "$0")" && pwd)
dest=$HOME/.local/share/alweice-hub
bindir=$HOME/.local/bin

with_ui=
for a in "$@"; do
  case $a in
    --with-ui) with_ui=1 ;;
    *) echo "Unknown option $a" >&2; exit 1 ;;
  esac
done

# The desktop app comes as its own archive from the same release, next to this folder or inside it
install_ui() {
  version=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "$dest/app/package.json" | head -n 1)
  case $(uname -s)-$(uname -m) in
    Linux-x86_64) t=linux-x64 ;;
    Linux-aarch64 | Linux-arm64) t=linux-arm64 ;;
    Darwin-x86_64) t=darwin-x64 ;;
    Darwin-arm64) t=darwin-arm64 ;;
    *) echo "There is no desktop app for $(uname -s) $(uname -m)." >&2; return 1 ;;
  esac
  name=alweice-hub-desktop-$version-$t.tar.gz
  archive=
  for d in "$src/.." "$src"; do
    if [ -f "$d/$name" ]; then archive=$d/$name; fi
  done
  if [ -z "$archive" ]; then
    echo "The Hub is installed, but not the desktop app: download $name from the same release, put it next to this folder and run ./install.sh --with-ui again." >&2
    return 1
  fi
  ui=$(mktemp -d)
  tar -xzf "$archive" -C "$ui"
  if [ "$(uname -s)" = Darwin ]; then
    mkdir -p "$HOME/Applications"
    rm -rf "$HOME/Applications/Alweice Agent Hub.app"
    mv "$ui/Alweice Agent Hub.app" "$HOME/Applications/"
    # An unsigned app downloaded by a browser would be blocked by Gatekeeper
    xattr -dr com.apple.quarantine "$HOME/Applications/Alweice Agent Hub.app" 2>/dev/null || true
    echo "Installed the desktop app in ~/Applications."
  else
    rm -rf "$dest/desktop"
    mv "$ui/alweice-hub-desktop" "$dest/desktop"
    mkdir -p "$HOME/.local/share/applications"
    # chrome-sandbox would need root to be set up, and Electron aborts without it unless --no-sandbox is given
    # on the command line (app.commandLine is too late); the window only shows this machine's Hub
    cat >"$HOME/.local/share/applications/alweice-hub.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Alweice Agent Hub
Exec="$dest/desktop/alweice-agent-hub" --no-sandbox
Icon=$dest/desktop/icon.png
Categories=Development;
EOF
    echo "Installed the desktop app; it is in your applications menu."
  fi
  rm -rf "$ui"
}

chmod +x "$src/runtime/bin/node"
if ! err=$("$src/runtime/bin/node" -v 2>&1); then
  echo "The bundled Node.js can't run on this machine:" >&2
  echo "$err" >&2
  case $err in
    *libatomic*) echo "Install libatomic first, e.g. sudo apt install libatomic1 (Debian/Ubuntu) or sudo dnf install libatomic (Fedora/RHEL)." >&2 ;;
  esac
  exit 1
fi

old=$dest/.previous
moved=
stopped=

restore() {
  set +e
  if [ -n "$moved" ]; then
    for d in runtime app bin uninstall.sh; do rm -rf "${dest:?}/$d"; done
    for d in $moved; do mv "$old/$d" "$dest/"; done
    rm -rf "$old"
    echo "Put the previous version back." >&2
  fi
  if [ -n "$stopped" ]; then "$dest/bin/alweice-hub" start || true; fi
}

if [ "$src" != "$dest" ]; then
  if [ -x "$dest/bin/alweice-hub" ]; then
    if "$dest/bin/alweice-hub" status --json 2>/dev/null | grep -q '"state":"running"'; then stopped=1; fi
    if ! "$dest/bin/alweice-hub" stop && "$dest/runtime/bin/node" -v >/dev/null 2>&1; then
      echo "The running Hub did not stop; nothing was changed." >&2
      exit 1
    fi
  fi
  mkdir -p "$dest"
  rm -rf "$old"
  mkdir "$old"
  trap 'restore' EXIT
  for d in runtime app bin uninstall.sh; do
    if [ -e "$dest/$d" ]; then
      mv "$dest/$d" "$old/"
      moved="$moved $d"
    fi
  done
  cp -R "$src/runtime" "$src/app" "$src/bin" "$src/uninstall.sh" "$dest/"
fi
chmod +x "$dest/runtime/bin/node" "$dest/bin/alweice-hub" "$dest/uninstall.sh"

mkdir -p "$bindir"
ln -sf "$dest/bin/alweice-hub" "$bindir/alweice-hub"
"$dest/bin/alweice-hub" install
trap - EXIT
rm -rf "$old"
if [ -n "$with_ui" ]; then install_ui || exit 1; fi

case ":$PATH:" in
  *":$bindir:"*) ;;
  *) echo "Add $bindir to your PATH to use the alweice-hub command." ;;
esac
