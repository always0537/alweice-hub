# Alweice Hub

Alweice Hub v3: a core that manages agents (Claude Code, Antigravity CLI, ...) on your machines, used through a CLI and a web app.

v3 is a rewrite with a fresh history. The previous Rust version (v2) is on the `v2-rust` branch.

## Supported platforms

- Windows 11 24H2 (build 26100) or later, x64
- Linux x86_64 and aarch64, any distribution (the executables are statically linked)

## Install

Windows, in PowerShell:

```powershell
irm https://always0537.github.io/alweice-hub/install.ps1 | iex
```

Linux, in a shell (as your own user, not root):

```sh
curl -fsSL https://always0537.github.io/alweice-hub/install.sh | sh
```

The script downloads this platform's executable and `SHA256SUMS` from the GitHub Release
(`https://github.com/always0537/alweice-hub/releases/download/v<version>/`), checks the SHA-256,
and installs into `~/.alweice-hub/bin/` (`%USERPROFILE%\.alweice-hub\bin\` on Windows). It adds
that folder to your PATH, turns on starting at login, starts the core in the background and
checks that it answers. It asks nothing and needs no administrator rights or `sudo`, so it also
runs over SSH without a terminal. Open a new terminal afterwards to use the `alweice-hub` command.

To pick the port (default 7800) or install the web app at the same time:

```sh
curl -fsSL https://always0537.github.io/alweice-hub/install.sh | sh -s -- --port 7900 --with-web
```

```powershell
$env:ALWEICE_HUB_PORT = '7900'; $env:ALWEICE_HUB_WITH_WEB = '1'
irm https://always0537.github.io/alweice-hub/install.ps1 | iex
```

Running the install command again installs the latest version over the installed one (stopping
and starting the core) and puts back what is missing: the PATH entry, the core running, and
starting at login when that setting is on. It never changes your settings: the port and
whether it starts at login are set only by the first install. An install after `uninstall`
counts as a first install (it turns starting at login on and sets the port again; the rest of
your data is kept). If the port is in use, the install
says so; run it again with another `--port`.

The executables are not code-signed: Windows SmartScreen or your antivirus may warn about them.

## Web app

```sh
alweice-hub web install     # download the web app of the installed version
alweice-hub web uninstall   # remove it; the core keeps running
alweice-hub password set    # the password for signing in to the web app
```

The web app is at `http://127.0.0.1:<port>/` (port 7800 unless you picked another). Neither
command restarts the core.

## Use

```sh
alweice-hub status          # version, running or not, port, login start, web app
alweice-hub start
alweice-hub stop
alweice-hub restart
alweice-hub config list
alweice-hub config set autostart off   # do not start at login (on to start again)
alweice-hub config set port 7900       # then: alweice-hub restart
```

Over SSH without a login shell (`ssh host 'alweice-hub status'`), PATH may not have been read:
use the full path, `~/.alweice-hub/bin/alweice-hub`. The install adds the PATH line to
`~/.profile` and `~/.bashrc` (and `~/.bash_profile`, `~/.bash_login`, `~/.zshenv` when they
exist); for fish or another shell, add `~/.alweice-hub/bin` to its PATH yourself.

## Starting at login (Linux)

On Linux the core runs as a systemd user service. The install tries to turn on linger, so the
core starts at boot and keeps running after you log out. If that is not allowed, the core
starts when you log in and stops when you log out, and the install prints the command to turn
linger on:

```sh
sudo loginctl enable-linger <user>
```

On a machine without systemd (WSL1, many containers) Alweice Hub installs and runs, but does not
start automatically: run `alweice-hub start` after a reboot.

On Windows the core starts when you log in (a value under the user's Run key).

## Uninstall

```sh
alweice-hub uninstall           # stops the core, removes login start, PATH and the executable
alweice-hub uninstall --purge   # also deletes ~/.alweice-hub: database, settings, logs
```

Without `--purge` your data stays in `~/.alweice-hub`; installing again uses it. Uninstall does
not change linger; on Linux it prints `loginctl disable-linger <user>` in case you want it off.

## One copy per user

Alweice Hub is one copy per user. `HUB_DATA_DIR` picks another data folder (for development
and tests), but there is only one login start item: it follows whichever folder last turned it
on.

## Not done on purpose

Written here so nobody reads it as an oversight: the downloads are checked against
`SHA256SUMS` only (no signature yet), there is no `update` command (run the install command
again) and no way to install an older or chosen version, and the scripts do not check the Linux
distribution.

## Development

See [AGENTS.md](AGENTS.md): `cargo xtask ci` runs every check, `cargo xtask e2e` the browser
tests, and `cargo xtask dist` builds the executable with the web app next to it.
