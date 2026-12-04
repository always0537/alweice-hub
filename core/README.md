# @alweice0537/alweice-hub

The core of Alweice Hub: a small local server for one person's own machines. It listens on `127.0.0.1` only (port 7800) and can start every time you log in.

## Install

Requires Node.js 24 or later.

```bash
npm i -g @alweice0537/alweice-hub
alweice-hub start
alweice-hub autostart on
alweice-hub status
```

Installing does not start the core or set it to start at login. `start` starts it now. `autostart on` registers it to start at login (a Run value on Windows, a systemd user service on Linux, a LaunchAgent on macOS) without starting it; `autostart off` removes that without stopping it. No administrator rights or `sudo` are needed.

On a machine with the Alweice Hub desktop app, this package refuses to run: use one or the other.

## Commands

```
alweice-hub status [--json]   Is the core running, and does it start at login
alweice-hub start             Start the core in the background
alweice-hub stop              Stop it
alweice-hub restart           Stop, then start
alweice-hub autostart on|off  Start it at login, or stop doing so (does not start or stop it now)
alweice-hub run               Run in the foreground (what the login item runs)
alweice-hub version           Print the version
```

Every command takes `--port <n>` to use another port than 7800, for example `alweice-hub start --port 7810`. `stop` asks the core to stop and ends its process if it does not.

## Upgrade and remove

- Upgrade: `npm i -g @alweice0537/alweice-hub@latest`, then `alweice-hub restart`.
- Remove: decide whether to run `alweice-hub stop` and `alweice-hub autostart off` first, then `npm uninstall -g @alweice0537/alweice-hub`. npm does not remove the login item for you.
- After moving Node (for example switching versions with nvm), run `alweice-hub autostart on` again.

## Where things are

- Data: `~/.alweice-hub` (`npm uninstall` leaves it in place)
- Log: `~/.alweice-hub/logs/hub.log`
