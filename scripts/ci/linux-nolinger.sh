#!/usr/bin/env bash
# CI only (GitHub's ubuntu-24.04 runner), run with sudo:
#
#   sudo scripts/ci/linux-nolinger.sh target/debug/alweice-hub
#
# Checks `config set autostart on`, `status` and `install` for a user who may not turn on linger.
# The executable must be a test-hooks build, so its user service is called alweice-hub-test, never
# alweice-hub. `DATA=<folder> run ...` runs the CLI on another data folder.
#
# The user `nolinger` (no sudo) gets a polkit rule that refuses
# org.freedesktop.login1.set-self-linger: on Ubuntu 24.04 polkit otherwise lets any user turn on
# their own linger. Its systemd user manager is started by root (`systemctl start user@<uid>`),
# without linger, and the CLI talks to it through XDG_RUNTIME_DIR and the session bus. The runner's
# own user, which has linger, is not touched. Everything is removed at the end.

set -euo pipefail

exe="$(realpath "$1")"
user=nolinger
rules=/etc/polkit-1/rules.d/50-alweice-test.rules
work=/tmp/alweice-test

cleanup() {
    set +e
    if [ -n "${uid:-}" ]; then
        run config set autostart off >/dev/null 2>&1
        DATA="$work/installed" run uninstall --purge >/dev/null 2>&1
        systemctl stop "user@${uid}.service"
    fi
    rm -f "$rules"
    rm -rf "$work"
    userdel --remove "$user" 2>/dev/null
}

# A clean environment: the runner's own (XDG_CONFIG_HOME=/home/runner/.config, ...) would send
# the unit file into the runner's home, which this user may not write.
run() {
    sudo -u "$user" env -i \
        PATH=/usr/local/bin:/usr/bin:/bin \
        HOME="/home/$user" \
        XDG_RUNTIME_DIR="/run/user/$uid" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus" \
        HUB_DATA_DIR="${DATA:-$work/data}" \
        "$work/alweice-hub" "$@"
}

fail() {
    echo "linux-nolinger: $*" >&2
    exit 1
}

trap cleanup EXIT

useradd --create-home --shell /bin/bash "$user"
uid="$(id -u "$user")"

mkdir -p "$(dirname "$rules")"
cat >"$rules" <<'RULES'
polkit.addRule(function (action, subject) {
    if (action.id == "org.freedesktop.login1.set-self-linger" && subject.user == "nolinger") {
        return polkit.Result.NO;
    }
});
RULES

loginctl disable-linger "$user" || true
systemctl start "user@${uid}.service"
test -S "/run/user/$uid/bus" || fail "no user bus for $user"

# /home/runner is closed to other users: copy the executable where they can run it, and put it
# where an install would (login start needs <data>/bin/alweice-hub).
mkdir -p "$work/data/bin"
cp "$exe" "$work/alweice-hub"
cp "$exe" "$work/data/bin/alweice-hub"
chown -R "$user:" "$work"

echo "--- config set autostart on"
out="$(run config set autostart on 2>&1)" || fail "config set autostart on failed: $out"
echo "$out"
grep -qxF "Alweice Hub will start at login." <<<"$out" || fail "no success line"
grep -qF "To keep it running, run: sudo loginctl enable-linger $user" <<<"$out" ||
    fail "no sudo loginctl line"
test ! -e "/var/lib/systemd/linger/$user" || fail "linger was turned on"

echo "--- status"
out="$(run status 2>&1)" || fail "status failed: $out"
echo "$out"
grep -qxF "Starts at login: on" <<<"$out" || fail "login start is not on"
grep -qxF "Linger is off: it starts when you log in and stops when you log out. Run: sudo loginctl enable-linger $user" <<<"$out" ||
    fail "no linger line"

echo "--- install"
run config set autostart off >/dev/null
out="$(DATA="$work/installed" run install --port 7851 2>&1)" || fail "install failed: $out"
echo "$out"
grep -qF "is running at http://127.0.0.1:7851/." <<<"$out" || fail "no running line"
grep -qF "To keep it running, run: sudo loginctl enable-linger $user" <<<"$out" ||
    fail "no sudo loginctl line after install"
test ! -e "/var/lib/systemd/linger/$user" || fail "linger was turned on"
out="$(DATA="$work/installed" run status 2>&1)" || fail "status failed: $out"
grep -qxF "Starts at login: on" <<<"$out" || fail "login start is not on after install"
out="$(DATA="$work/installed" run uninstall --purge 2>&1)" || fail "uninstall failed: $out"
echo "$out"
test ! -e "$work/installed" || fail "the data folder is still there"

echo "linux-nolinger: ok"
