# Alweice Hub

A personal hub for working across machines: a lightweight core (an npm package that listens on 127.0.0.1 only) and an Electron desktop app that embeds it. Being rebuilt from scratch; the repository is currently a skeleton, and the previous version is on the `legacy` branch.

## Install the core (npm)

Requires Node.js 24 or later.

```bash
npm i -g @alweice0537/alweice-hub
alweice-hub install
alweice-hub status
```

`install` starts the core now and every time you log in, without administrator rights or `sudo`. The core listens on `127.0.0.1:7800`.

- **Upgrade:** `npm i -g @alweice0537/alweice-hub@latest`, then `alweice-hub restart`. Until you restart, the older version keeps running; `alweice-hub status` points this out.
- **Remove:** run `alweice-hub uninstall` first, then `npm uninstall -g @alweice0537/alweice-hub`. npm does not remove the login item for you. Your data in `~/.alweice-hub` stays.
- **Moved Node** (for example switched versions with nvm): run `alweice-hub install` again, since the login item points at the Node it was installed with.
- **Linux:** without lingering, the core stops when you log out. To keep it running, enable it with `loginctl enable-linger`.
- **Port 7800 taken** (for example another user on the same machine already runs the core): add `--port <n>` to every command, such as `alweice-hub install --port 7810`.

Run `alweice-hub` without arguments for all commands.

## Development

Requires Node.js 24 or later. The repository is an npm workspace with two packages, `core/` and `desktop/`; run everything from the root:

```bash
npm ci
npm run build
npm run typecheck
npm test
```
