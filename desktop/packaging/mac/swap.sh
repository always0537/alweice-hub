#!/bin/sh
# Replaces the Alweice Hub app with the one in a downloaded dmg once the running app has quit, then starts it
# again the way it was: swap.sh <app path> <dmg path> <old pid> [--port <n>]
# The updater runs a copy of this script from the download folder, so replacing the app leaves it alone.
set -u

# Read before anything is checked, so that a bad argument still ends in finish, which starts the old app again
app=${1:-}
dmg=${2:-}
oldpid=${3:-}
port=
bad=
case $oldpid in
  '' | *[!0-9]*) bad="the old pid is not a number: '$oldpid'" ;;
esac
if [ $# -ge 3 ]; then shift 3; else shift $#; fi
while [ $# -gt 0 ]; do
  case $1 in
    --port)
      case ${2:-} in
        '' | *[!0-9]*) bad="--port needs a number" ;;
        *) port=$2 ;;
      esac
      if [ $# -ge 2 ]; then shift 2; else shift; fi
      ;;
    *)
      bad="unknown argument '$1'"
      shift
      ;;
  esac
done
[ -n "$dmg" ] || bad="no dmg path"
[ -n "$app" ] || bad="no app path"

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

# True while the old app runs; an unusable pid counts as ended
old_running() {
  case $oldpid in
    '' | *[!0-9]*) return 1 ;;
  esac
  kill -0 "$oldpid" 2>/dev/null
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
  # The updater always passes the app; with no app path (only when run by hand) there is nothing to start again
  if [ -z "$app" ]; then
    say "no app path; nothing to start again"
    return
  fi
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
  if [ -n "$dmg" ] && [ -f "$dmg" ]; then
    downloads=$HOME/Downloads
    mkdir -p "$downloads"
    kept=$downloads/$(basename "$dmg")
    mv -f "$dmg" "$kept" || kept=$dmg
    # Before the old app starts: at start it removes the download folder, where the dmg stays if the move failed.
    # From PATH, not /usr/bin/open, so a test can stand in for it
    open "$kept" || say "could not open $kept"
  fi
  # A second copy would only hand over to an old app still quitting, so wait for it to end first; without a usable
  # pid, give it the minute it is given above
  case $oldpid in
    '' | *[!0-9]*) sleep 60 ;;
  esac
  i=0
  while old_running && [ "$i" -lt 600 ]; do
    i=$((i + 1))
    sleep 1
  done
  if old_running; then
    say "process $oldpid still runs after 10 minutes; not starting another copy"
    return
  fi
  start_app
}
trap finish EXIT
# sh skips the EXIT trap when a signal ends the script
trap 'exit 1' INT TERM HUP

if [ -n "$bad" ]; then
  say "$bad; usage: swap.sh <app path> <dmg path> <old pid> [--port <n>]"
  exit 2
fi

say "waiting for process $oldpid to end"
i=0
while old_running; do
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
