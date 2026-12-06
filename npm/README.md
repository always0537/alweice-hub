# Alweice Hub

A local hub for one user. The core listens on 127.0.0.1 only.

## Install

```
npm i -g @alweice0537/alweice-hub
```

Supported platforms: Windows x64, Linux x64 and Linux arm64. The package carries a native executable for each; the core itself does not need Node.

## Commands

```
alweice-hub status [--json]   Is the core running, and does it start at login
alweice-hub start             Start the core in the background
alweice-hub stop              Stop it
alweice-hub restart           Stop, then start
alweice-hub autostart on|off  Start it at login, or stop doing so
alweice-hub run               Run in the foreground (what the login item runs)
alweice-hub version           Print the version
```

Every command takes `--port <n>` (default 7800).

## Upgrade

`alweice-hub status` tells you when a newer version is on npm. To upgrade:

```
npm i -g @alweice0537/alweice-hub@latest
alweice-hub restart
```

To stop checking npm for a newer version, set `HUB_UPDATE_CHECK=off` in the environment of the core and of `alweice-hub status`.

## More

Full documentation: https://github.com/always0537/alweice-hub#readme
