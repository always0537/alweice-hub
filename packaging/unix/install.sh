#!/bin/sh
# Installs Alweice Agent Hub for this user, no sudo: ./install.sh [--with-ui]
set -eu

src=$(cd "$(dirname "$0")" && pwd)
dest=$HOME/.local/share/alweice-hub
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

case ":$PATH:" in
  *":$bindir:"*) ;;
  *) echo "Add $bindir to your PATH to use the alweice-hub command." ;;
esac
