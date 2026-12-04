# @alweice0537/alweice-hub

The core of Alweice Hub: a small local server for one person's own machines. It listens on `127.0.0.1` only (port 7800) and can start itself every time you log in.

## Install

Requires Node.js 24 or later.

```bash
npm i -g @alweice0537/alweice-hub
alweice-hub install
alweice-hub status
```

`install` registers the core to start at login (a Run value on Windows, a systemd user service on Linux, a LaunchAgent on macOS) and starts it now. No administrator rights or `sudo` are needed.

## Commands

```
alweice-hub status [--json]      Is the core running, and does it start at login
alweice-hub start                Start the core in the background
alweice-hub stop                 Stop it
alweice-hub restart              Stop, then start
alweice-hub install [--if-none]  Start it now and every time you log in
alweice-hub uninstall            Stop it and stop starting it at login (keeps your data)
alweice-hub run                  Run in the foreground (what the login item runs)
alweice-hub version              Print the version
```

Every command takes `--port <n>` to use another port than 7800.

## Upgrade and remove

- Upgrade: `npm i -g @alweice0537/alweice-hub@latest`, then `alweice-hub restart`.
- Remove: `alweice-hub uninstall` first, then `npm uninstall -g @alweice0537/alweice-hub`. npm does not remove the login item for you.
- After moving Node (for example switching versions with nvm), run `alweice-hub install` again.

## Where things are

- Data: `~/.alweice-hub` (`uninstall` leaves it in place)
- Log: `~/.alweice-hub/logs/hub.log`
