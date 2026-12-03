#!/bin/sh
# Installs Alweice Agent Hub for this user, no sudo: ./install.sh [--with-ui]
set -eu

src=$(cd "$(dirname "$0")" && pwd)
dest=${ALWEICE_HUB_HOME:-$HOME/.local/share/alweice-hub}
bindir=$HOME/.local/bin

for a in "$@"; do
  case $a in
    --with-ui) echo "The desktop app is not available yet; installing the Hub only." >&2 ;;
    *) echo "Unknown option $a" >&2; exit 1 ;;
  esac
done

chmod +x "$src/runtime/bin/node"
if ! err=$("$src/runtime/bin/node" -v 2>&1); then
  echo "The bundled Node.js can't run on this machine:" >&2
  echo "$err" >&2
  case $err in
    *libatomic*) echo "Install libatomic first, e.g. sudo apt install libatomic1 (Debian/Ubuntu) or sudo dnf install libatomic (Fedora/RHEL)." >&2 ;;
  esac
  exit 1
fi

if [ "$src" != "$dest" ]; then
  if [ -x "$dest/bin/alweice-hub" ]; then "$dest/bin/alweice-hub" stop || true; fi
  mkdir -p "$dest"
  rm -rf "$dest/runtime" "$dest/app" "$dest/bin"
  cp -R "$src/runtime" "$src/app" "$src/bin" "$src/uninstall.sh" "$dest/"
fi
chmod +x "$dest/runtime/bin/node" "$dest/bin/alweice-hub" "$dest/uninstall.sh"

mkdir -p "$bindir"
ln -sf "$dest/bin/alweice-hub" "$bindir/alweice-hub"
"$dest/bin/alweice-hub" install

case ":$PATH:" in
  *":$bindir:"*) ;;
  *) echo "Add $bindir to your PATH to use the alweice-hub command." ;;
esac
