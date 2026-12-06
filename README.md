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

- **Upgrade:** `npm i -g @alweice0537/alweice-hub@latest`, then `alweice-hub restart`. Until you restart, the older version keeps running; `alweice-hub status` points this out. `alweice-hub status` also tells you when npm has a newer version: the core asks npm every 6 hours while it runs. `status` only reads the last answer, so it never waits for the network; when that answer is older than 6 hours, it asks again in the background and the next `status` shows the result. Set `HUB_UPDATE_CHECK=off` to turn the check off; the core reads it from its own environment, so a core started at login does not see a value set only in your shell.
- **Remove:** decide whether to run `alweice-hub stop` and `alweice-hub autostart off` first, then `npm uninstall -g @alweice0537/alweice-hub`. npm does not remove the login item for you. Your data in `~/.alweice-hub` stays.
- **Moved Node** (for example switched versions with nvm): run `alweice-hub autostart on` again, since the login item points at the Node it was turned on with.
- **Linux:** without lingering, the core stops when you log out. To keep it running, enable it with `loginctl enable-linger`.
- **Port 7800 taken** (for example another user on the same machine already runs the core): add `--port <n>` to every command, such as `alweice-hub start --port 7810`.
- **The desktop app is installed:** the npm package refuses to run next to it; use one or the other.

Run `alweice-hub` without arguments for all commands.

## Install the desktop app

The desktop app is one program: the core, a tray icon (the menu bar on macOS) and a status window. It includes the core, so it needs neither Node.js nor administrator rights or `sudo`. After you log in it runs in the background with its tray icon and no window. Open the window from the tray icon (double-click on Windows, or **Open Alweice Hub** in its menu) or from the Start menu, Launchpad or your applications menu; it shows the core's version, its address and whether Alweice Hub starts at login. Closing the window leaves the app and its core running. **Quit** in the tray icon's menu, or `alweice-hub stop`, ends the whole app; so do Cmd+Q and the Dock's **Quit** on macOS.

Only one kind can be installed on a computer. If you already have the npm package, run `alweice-hub stop`, `alweice-hub autostart off` and `npm uninstall -g @alweice0537/alweice-hub` first; the installer stops and explains this when it finds it.

- **Windows:** run `alweice-hub-<version>-win-x64.exe`. If SmartScreen says "Windows protected your PC" (the installer is not signed), click **More info**, then **Run anyway**. Windows 11 puts new tray icons in the overflow area (the `^` on the taskbar); drag the Alweice Hub icon onto the taskbar to keep it in view.
- **macOS:** open `alweice-hub-<version>-mac-arm64.dmg` (Apple silicon) or `alweice-hub-<version>-mac-x64.dmg` (Intel), drag Alweice Hub into Applications, then open it from there. Opened anywhere else (for example straight from the disk image), it only explains this and quits. The first time, macOS blocks it because it is not notarized: go to **System Settings → Privacy & Security** and click **Open Anyway**.
- **Linux:** extract `alweice-hub-<version>-linux-x64.tar.gz` (or `-linux-arm64`), then run `./install.sh` in the extracted folder. It installs into `~/.local/share/alweice-hub/desktop`, adds Alweice Hub to your applications menu and to the programs that start at login, and starts it in the background. Run without `install.sh`, the app only explains this and quits. The app runs with `--no-sandbox`, because Chromium's sandbox helper has to be set up by root and the installer runs without `sudo`. On GNOME the tray icon only shows with the AppIndicator extension installed (for example `gnome-shell-extension-appindicator`); the app can't tell whether its icon is visible.

The installer manages whether Alweice Hub starts at login: Setup and `install.sh` set it up and the uninstallers remove it; on macOS the app sets it up each time it starts. `alweice-hub autostart` does not work with the desktop app.

The desktop app also provides the `alweice-hub` command with the same subcommands as the npm package; open a new terminal to use it. `start` starts the whole app in the background, `stop` ends it, `restart` does both, and `status` shows whether it runs and where its core listens. On macOS and Linux the command is linked from `~/.local/bin`, which the installer adds to your shell profile (`~/.zprofile` or `~/.bashrc`, plus `~/.bash_profile` or `~/.zshrc` if you have one) with a line ending in `# added by Alweice Hub`. fish users add `~/.local/bin` to their PATH themselves.

If another program already uses port 7800, the core moves to a free port; the window and `alweice-hub status` show the one it uses, and it tries 7800 again the next time it starts.

- **Upgrade:** when a newer version is out, the app shows a notification once and adds `Update to v<version>` under **Open Alweice Hub** in the tray icon's menu; the window shows it too, with an **Update** button. Choose it and the app downloads the new version, checks its signature, installs it and comes back as it was, with or without its window. If anything goes wrong, a notification says "Update failed" and the window points to the log folder; the old version keeps running and you can choose **Update** again. The app checks 30 seconds after it starts, then every 6 hours while it runs, and on waking from sleep once 6 hours have passed. Set `HUB_UPDATE_CHECK=off` to turn the check off; the app reads it from its own environment.
- On macOS the app replaces `Alweice Hub.app` itself. If macOS does not let it (for example **App Management** under **Privacy & Security**), the old version comes back and the downloaded disk image opens: drag the new version into Applications as below.
- On Windows, Smart App Control may block the update; run the new installer yourself then.
- Version 0.1.0 and older can't update themselves: install the new version once by hand.
- **Upgrade by hand on Windows and Linux:** run the new installer. A running app quits while it updates and comes back as it was, with or without its window; an app that was not running stays that way.
- **Upgrade by hand on macOS:** **Quit** Alweice Hub first, then drag the new version into Applications over the old one.
- **Upgrading from 0.1.0:** remove 0.1.0 first (on macOS and Linux with its `alweice-hub uninstall`, then as below), then install the new version.
- **Remove on Windows:** use **Settings → Apps**.
- **Remove on Linux:** run `~/.local/share/alweice-hub/desktop/uninstall.sh`.
- **Remove on macOS:** **Quit** Alweice Hub, then move it from Applications to the Trash and delete `~/.local/bin/alweice-hub`. The login item it leaves behind does nothing once the app is gone.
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
3. The Release workflow checks the tag (format, both versions, on `master`), runs the tests on Windows, macOS and Linux, builds and smoke-tests every installer, then publishes the core to npm as `@alweice0537/alweice-hub` and creates the GitHub Release `v<version>` as a draft with these files:
   - `alweice-hub-<version>-win-x64.exe`
   - `alweice-hub-<version>-mac-arm64.dmg`
   - `alweice-hub-<version>-mac-x64.dmg`
   - `alweice-hub-<version>-linux-x64.tar.gz`
   - `alweice-hub-<version>-linux-arm64.tar.gz`
   - `SHA256SUMS`
   - `update-manifest.json`: the version and the SHA-256 and size of each installer, signed with Ed25519, for the desktop app's updates
4. Only once every file is on it does the workflow publish the Release. It becomes the latest Release unless a Release with a higher version is already published, so releasing a fix for an older version later does not move latest back.

If the workflow fails partway, open its run for the same tag and use **Re-run all jobs**. It skips npm if that version is already there with the same content (and fails if the content differs), uploads only the files the Release is missing, and regenerates `SHA256SUMS` and `update-manifest.json` from the files on the Release. On a Release that is already published, it only replaces `update-manifest.json` when the content changed.

Only one publish job runs at a time, and GitHub keeps only one more waiting: if you push three or more tags together, a waiting publish job is cancelled when the next one arrives. Use **Re-run all jobs** on the cancelled tag's run once the others are done.

The workflow needs the repository secret `UPDATE_SIGNING_KEY`: the Ed25519 private key (PKCS#8 PEM) whose public key is `desktop/update/public-key.pem`. Without it, or with a key that does not match, the workflow fails before it publishes to npm. A test repository can set the repository variable `SKIP_NPM` to `true` to skip npm. If the private key is lost or leaks, generate a new pair, put the new public key in `desktop/update/public-key.pem` and release a version with it; apps that have the old key can't verify that version, so users install it once by hand.
