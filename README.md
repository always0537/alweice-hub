# Alweice Hub

Alweice Hub v3: a core that manages agents (Claude Code, Antigravity CLI, Codex) on your machines, used through a CLI and a web app.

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

`--port auto` (Windows: `$env:ALWEICE_HUB_PORT = 'auto'`) takes the first free port from 7800 to
7899.

Running the install command again installs the latest version over the installed one (stopping
and starting the core) and puts back what is missing: the PATH entry, the core running, and
starting at login when that setting is on. It never changes your settings: the port and
whether it starts at login are set only by the first install. An install after `uninstall`
counts as a first install (it turns starting at login on and sets the port again; the rest of
your data is kept). If the port is in use, the install
says so; run it again with another `--port`. Before it swaps the executable it backs up the
database, and when the swap fails it puts back the installed version and its database. If the
script's version is older than the installed one, it refuses and changes nothing; to install an
older version, run `alweice-hub uninstall --purge` first (this deletes your data).

The executables are not code-signed: Windows SmartScreen or your antivirus may warn about them.

## Web app

```sh
alweice-hub web install     # download the web app of the installed version
alweice-hub web uninstall   # remove it; the core keeps running
alweice-hub password set    # the password for signing in to the web app
```

The web app is at `http://127.0.0.1:<port>/` (port 7800 unless you picked another). Neither
command restarts the core.
To keep a lost phone or laptop from opening the Hub, see [docs/devices.md](docs/devices.md).
To get notifications on a phone or computer, see [docs/notifications.md](docs/notifications.md).

## Use

```sh
alweice-hub status          # version, running or not, port, login start, web app, new version
alweice-hub start
alweice-hub stop
alweice-hub restart         # open conversations come back by themselves
alweice-hub config list
alweice-hub config set autostart off   # do not start at login (on to start again)
alweice-hub config set port 7900       # then: alweice-hub restart
alweice-hub config set update-check off   # do not check for new versions (on to check again)
alweice-hub config add proxy-origins https://mypc.example.ts.net   # then: alweice-hub restart
```

Over SSH without a login shell (`ssh host 'alweice-hub status'`), PATH may not have been read:
use the full path, `~/.alweice-hub/bin/alweice-hub`. The install adds the PATH line to
`~/.profile` and `~/.bashrc` (and `~/.bash_profile`, `~/.bash_login`, `~/.zshenv` when they
exist); for fish or another shell, add `~/.alweice-hub/bin` to its PATH yourself.

## Open from another computer

The core listens only on this machine's `127.0.0.1`. To use it from another computer, run a
reverse proxy on this machine and add the proxy's address to `proxy-origins`.

With [Tailscale](https://tailscale.com/) (both computers in the same tailnet, the web app
installed with `alweice-hub web install` and a password set with `alweice-hub password set`):

1. Turn on HTTPS certificates in the Tailscale admin console (DNS page, HTTPS Certificates).
2. On this machine, run `tailscale serve --bg 7800` (7800 is the default port; use yours if you
   picked another).
3. Run `tailscale serve status` and note the address, such as `https://mypc.example.ts.net`.
4. Run `alweice-hub config add proxy-origins https://mypc.example.ts.net` (that address), then
   `alweice-hub restart`.
5. On the other computer, open that address and sign in with the password.

With [Caddy](https://caddyserver.com/), for example on this machine's address in the local
network:

```
http://192.168.1.103:8080 {
    reverse_proxy 127.0.0.1:7800
}
```

```sh
alweice-hub config add proxy-origins http://192.168.1.103:8080
alweice-hub restart
```

Before you do, read [docs/proxy.md](docs/proxy.md): what to keep in mind for safety, and what
to do when the browser shows `BAD_HOST`.

## Update

```sh
alweice-hub update
```

When a newer release is out, `alweice-hub status` ends with
`New version <version> is available. Run: alweice-hub update`. The core checks for the
latest release within a minute of starting, every 6 hours after that, and when you open
Machines in the web app or click Reconnect there; `status` shows what it found last, also
while the core is not running. To stop checking (an offline
machine, or one that should not reach the internet), run
`alweice-hub config set update-check off`: `status` stops showing the line at once, and
after `alweice-hub restart` the core stops checking.

`update` downloads the latest release's executable for this machine (and the web app, when
it is installed), checks the signature of the release's `SHA256SUMS` with the public key
built into the installed version, then the SHA-256 of each file, and only then installs it.
A core that was running is restarted on the new version and has to answer within 30
seconds; a core that was not running is not started. Your settings stay as they are. If a
step fails, the installed version and its database are put back, and a core that was
running keeps running. Either way, open conversations come back by themselves. Run it with
the installed `alweice-hub` (the one on PATH); an executable built from source refuses.

The install command checks the SHA-256 only, not the signature. If the signing key is ever
lost or leaked, a release with a new key comes out; `update` refuses it and says to run the
install command again. Do that once; `update` works again after it.

Neither `update` nor the install command installs a version older than the installed one.
To go back, run `alweice-hub uninstall --purge` (this deletes your data), then run the older
version's install script, attached to its GitHub Release.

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

Written here so nobody reads it as an oversight: the install scripts check the downloads
against `SHA256SUMS` only (`update` also checks the signature), Alweice Hub never updates
itself (run `alweice-hub update`), there is no way to install an older or chosen version, and
the scripts do not check the Linux distribution.

## Development

See [AGENTS.md](AGENTS.md): `cargo xtask ci` runs every check, `cargo xtask e2e` the browser
tests, and `cargo xtask dist` builds the executable with the web app next to it.
