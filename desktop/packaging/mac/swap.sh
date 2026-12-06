#!/bin/sh
# Replaces the Alweice Hub app with the one in a downloaded dmg once the running app has quit, then starts it
# again the way it was: swap.sh <app path> <dmg path> <old pid> [--port <n>]
# The updater runs a copy of this script from the download folder, so replacing the app leaves it alone.
set -u

if [ $# -lt 3 ]; then
  echo "usage: swap.sh <app path> <dmg path> <old pid> [--port <n>]" >&2
  exit 2
fi
app=$1
dmg=$2
oldpid=$3
shift 3
port=
if [ "${1:-}" = --port ]; then
  case ${2:-} in
    '' | *[!0-9]*) echo "--port needs a number" >&2; exit 2 ;;
  esac
  port=$2
fi

parent=$(dirname "$app")
name=$(basename "$app")
new=$parent/.$name.new
old=$parent/.$name.old
mnt=$(dirname "$0")/mnt
# start → mounted → placed; once placed, the new app is in the app's place and is what gets started
stage=start
finished=

say() {
  echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) swap.sh: $*"
}

# In the background so it outlives this script; never as Node, whatever started this script had set
start_app() {
  if [ -n "$port" ]; then
    nohup env -u ELECTRON_RUN_AS_NODE -u ALWEICE_HUB_LAUNCHER "$app/Contents/MacOS/Alweice Hub" --resume --port "$port" >/dev/null 2>&1 &
  else
    nohup env -u ELECTRON_RUN_AS_NODE -u ALWEICE_HUB_LAUNCHER "$app/Contents/MacOS/Alweice Hub" --resume >/dev/null 2>&1 &
  fi
}

detach() {
  if [ "$stage" != start ]; then hdiutil detach "$mnt" -force >/dev/null 2>&1 || say "could not detach $mnt"; fi
}

# The only trap handler: the stage decides between putting the old app back and starting the new one anyway
# shellcheck disable=SC2329 # run by the EXIT trap below
finish() {
  [ -n "$finished" ] && return
  finished=1
  set +e
  if [ "$stage" = placed ]; then
    say "the new app is in place but a later step failed; starting it anyway"
    detach
    start_app
    return
  fi
  say "putting the old app back"
  if [ ! -e "$app" ] && [ -e "$old" ]; then mv "$old" "$app" || say "could not move $old back to $app"; fi
  rm -rf "$new"
  detach
  downloads=$HOME/Downloads
  mkdir -p "$downloads"
  kept=$downloads/$(basename "$dmg")
  mv -f "$dmg" "$kept" || kept=$dmg
  # Before the old app starts: at start it removes the download folder, where the dmg stays if the move failed.
  # From PATH, not /usr/bin/open, so a test can stand in for it
  open "$kept" || say "could not open $kept"
  # A second copy would only hand over to an old app still quitting, so wait for it to end first
  i=0
  while kill -0 "$oldpid" 2>/dev/null && [ "$i" -lt 600 ]; do
    i=$((i + 1))
    sleep 1
  done
  if kill -0 "$oldpid" 2>/dev/null; then
    say "process $oldpid still runs after 10 minutes; not starting another copy"
    return
  fi
  start_app
}
trap finish EXIT
# sh skips the EXIT trap when a signal ends the script
trap 'exit 1' INT TERM HUP

say "waiting for process $oldpid to end"
i=0
while kill -0 "$oldpid" 2>/dev/null; do
  i=$((i + 1))
  if [ "$i" -gt 60 ]; then
    say "process $oldpid did not end within 60 s"
    exit 1
  fi
  sleep 1
done

say "mounting $dmg"
hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$dmg" || exit 1
stage=mounted
rm -rf "$new"
say "copying the new app to $new"
ditto "$mnt/Alweice Hub.app" "$new" || exit 1
# Not set on a file net.fetch wrote, but a copy from somewhere else could carry it
xattr -dr com.apple.quarantine "$new" 2>/dev/null || true

say "replacing $app"
rm -rf "$old"
mv "$app" "$old" || exit 1
mv "$new" "$app" || exit 1
stage=placed
rm -rf "$old" || say "could not remove $old"
detach
say "starting the new app"
start_app
finished=1
exit 0
