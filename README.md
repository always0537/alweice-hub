# Alweice Hub

A personal hub for working across machines: a lightweight core (an npm package that listens on 127.0.0.1 only) and an Electron desktop app that embeds it. Being rebuilt from scratch; the repository is currently a skeleton, and the previous version is on the `legacy` branch.

## Install the core (npm)

Requires Node.js 24 or later.

```bash
npm i -g @alweice0537/alweice-hub
alweice-hub start
alweice-hub autostart on
alweice-hub status
```

Installing does not start anything and does not set anything to start at login. `alweice-hub start` starts the core now; `alweice-hub autostart on` makes it start every time you log in (`autostart off` undoes that; neither starts nor stops the core). No administrator rights or `sudo` are needed. The core listens on `127.0.0.1:7800`. `alweice-hub stop` stops it, and ends it if it does not answer.

- **Upgrade:** `npm i -g @alweice0537/alweice-hub@latest`, then `alweice-hub restart`. Until you restart, the older version keeps running; `alweice-hub status` points this out.
- **Remove:** decide whether to run `alweice-hub stop` and `alweice-hub autostart off` first, then `npm uninstall -g @alweice0537/alweice-hub`. npm does not remove the login item for you. Your data in `~/.alweice-hub` stays.
- **Moved Node** (for example switched versions with nvm): run `alweice-hub autostart on` again, since the login item points at the Node it was turned on with.
- **Linux:** without lingering, the core stops when you log out. To keep it running, enable it with `loginctl enable-linger`.
- **Port 7800 taken** (for example another user on the same machine already runs the core): add `--port <n>` to every command, such as `alweice-hub start --port 7810`.
- **The desktop app is installed:** the npm package refuses to run next to it; use one or the other.

Run `alweice-hub` without arguments for all commands.

## Install the desktop app

The desktop app includes the core, so it needs neither Node.js nor administrator rights or `sudo`. Its window shows the core's version, whether it is running, its port and whether it starts at login. Closing the window leaves the core running.

- **Windows:** run `alweice-hub-<version>-win-x64.exe`. If SmartScreen says "Windows protected your PC" (the installer is not signed), click **More info**, then **Run anyway**.
- **macOS:** open `alweice-hub-<version>-mac-arm64.dmg` (Apple silicon) or `alweice-hub-<version>-mac-x64.dmg` (Intel) and drag Alweice Hub into Applications, then open it from there. The first time, macOS blocks it because it is not notarized: go to **System Settings → Privacy & Security** and click **Open Anyway**. The app only registers the core to start at login when it runs from Applications.
- **Linux:** extract `alweice-hub-<version>-linux-x64.tar.gz` (or `-linux-arm64`), then run `./install.sh` in the extracted folder. It installs into `~/.local/share/alweice-hub/desktop` and adds Alweice Hub to your applications menu. The menu entry starts the app with `--no-sandbox`, because Chromium's sandbox helper has to be set up by root and the installer runs without `sudo`.

The desktop app also provides the `alweice-hub` command with the same subcommands as the npm package, working on the core inside the app; open a new terminal to use it. On macOS and Linux the command is linked from `~/.local/bin`, which the installer adds to your shell profile (`~/.zprofile` or `~/.bashrc`, plus `~/.bash_profile` or `~/.zshrc` if you have one) with a line ending in `# added by Alweice Hub`. fish users add `~/.local/bin` to their PATH themselves.

If the core is already set to start at login (for example by the npm package), the desktop app leaves that login item alone and shows the core that is running.

- **Upgrade:** install the new version over the old one; the core restarts with the new version.
- **Remove on Windows:** use **Settings → Apps**. The uninstaller removes the login item if this app registered it, and leaves one registered by the npm package.
- **Remove on macOS:** run `alweice-hub uninstall` first, then delete Alweice Hub from Applications and `~/.local/bin/alweice-hub`.
- **Remove on Linux:** run `alweice-hub uninstall` first, then `~/.local/share/alweice-hub/desktop/uninstall.sh`.
- On macOS and Linux you can delete the line ending in `# added by Alweice Hub` from your shell profile by hand. Your data in `~/.alweice-hub` stays.

## Development

Requires Node.js 24 or later. The repository is an npm workspace with two packages, `core/` and `desktop/`; run everything from the root:

```bash
npm ci
npm run build
npm run typecheck
npm test
```

## Releasing

1. Set the same `version` in `core/package.json` and `desktop/package.json`, and merge that into `master`.
2. On that commit of `master`, push a tag `v<version>`, for example `git tag v0.1.0 && git push origin v0.1.0`. Only `v<major>.<minor>.<patch>` is released; pre-release tags such as `v1.0.0-beta.1` fail.
3. The Release workflow checks the tag (format, both versions, on `master`), runs the tests on Windows, macOS and Linux, builds and smoke-tests every installer, then publishes the core to npm as `@alweice0537/alweice-hub` and creates the GitHub Release `v<version>` with these files:
   - `alweice-hub-<version>-win-x64.exe`
   - `alweice-hub-<version>-mac-arm64.dmg`
   - `alweice-hub-<version>-mac-x64.dmg`
   - `alweice-hub-<version>-linux-x64.tar.gz`
   - `alweice-hub-<version>-linux-arm64.tar.gz`
   - `SHA256SUMS`

If the workflow fails partway, open its run for the same tag and use **Re-run all jobs**. It skips npm if that version is already there with the same content (and fails if the content differs), uploads only the files the Release is missing, and regenerates `SHA256SUMS`.
