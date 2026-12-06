# Alweice Hub

A local hub for one user. Its core is an HTTP server that listens on `127.0.0.1` only.

It comes in two kinds. **Only one kind can be installed on a computer**: each refuses to run, or to install, while the other is there.

- **npm version** (`@alweice0537/alweice-hub`): the `alweice-hub` command and the core, for Windows x64, Linux x64 and Linux arm64.
- **Desktop app** (Windows x64 only): a tray app that runs the same core, with its own `alweice-hub` command.

The data folder is `~/.alweice-hub` for both (logs in `~/.alweice-hub/logs/hub.log`).

## npm version

### Install

```
npm i -g @alweice0537/alweice-hub
```

Supported platforms: Windows x64, Linux x64 and Linux arm64. On any other platform the command prints the list of supported platforms and stops.

```
alweice-hub start            # start the core in the background
alweice-hub status           # is it running, and does it start at login
alweice-hub autostart on     # start it at login (does not start it now)
```

If port 7800 is used by another program, add `--port <n>` to every command, for example `alweice-hub start --port 7801` and `alweice-hub autostart on --port 7801`.

`alweice-hub status` says when a newer version is on npm. `HUB_UPDATE_CHECK=off` turns that check off.

Linux: the login item is a systemd user service, which stops when you log out. To keep it running after you log out:

```
loginctl enable-linger
```

### Upgrade

```
npm i -g @alweice0537/alweice-hub@latest
alweice-hub restart
```

The core keeps running the old version until `alweice-hub restart`.

### Uninstall

npm does not remove the login item, so decide first:

1. `alweice-hub stop` to stop the core.
2. `alweice-hub autostart off` if you turned on start at login; otherwise the login item stays behind and keeps starting the copy in `~/.alweice-hub/runtime/` at every login.
3. `npm uninstall -g @alweice0537/alweice-hub`

The core runs from a copy in `~/.alweice-hub/runtime/`, which stays in the data folder; you can delete that folder by hand.

### Coming from 0.1.0 (the Node version)

Use the old version first, then install the new one:

```
alweice-hub stop
alweice-hub autostart off
npm i -g @alweice0537/alweice-hub@latest
alweice-hub autostart on      # only if you want it to start at login
```

## Desktop app (Windows)

### Install

Download `alweice-hub-<version>-win-x64.exe` from the [Releases](https://github.com/always0537/alweice-hub/releases) page and run it. It needs no administrator rights and nothing else installed first. `SHA256SUMS` on the same page lists the installer's checksum.

If SmartScreen says "Windows protected your PC" (the installer is not signed), click **More info**, then **Run anyway**.

If you have the npm version, the installer refuses and tells you how to remove it first (`alweice-hub stop`, `alweice-hub autostart off`, `npm uninstall -g @alweice0537/alweice-hub`).

If you used the old Electron version of Alweice Hub, uninstall it from **Settings > Apps > Installed apps** before installing this one.

After installing:

- The app runs in the background at every login (tray icon, no window).
- Windows 11 puts new tray icons in the overflow area (the ^ on the taskbar); drag the Alweice Hub icon onto the taskbar to keep it in view.
- The `alweice-hub` command works in any terminal opened after the install (`alweice-hub status`, `start`, `stop`, `restart`). Start at login is managed by the installer, so `alweice-hub autostart` is not available here.

### Update

Run the installer of the newer version. A running app quits first and comes back the way it was (window open, or in the background); an app that was not running stays stopped.

If the key that signs updates is ever lost or leaked, a version with a new public key is released, and you install that version once by hand.

### Uninstall

From **Settings > Apps > Installed apps**. The app quits and no longer starts at login; your data stays in `~/.alweice-hub`.

## Development

Tools:

- Rust, the version pinned in `rust-toolchain.toml` (rustup installs it on the first `cargo` call).
- Node 24 or later.
- Windows only: MSVC Build Tools and WebView2 (for the desktop app).

Run every check with one command from the repo root:

```bash
cargo xtask ci
```

It installs and (on Windows) builds the window UI in `desktop/ui`, then runs `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` for the whole workspace (the core library, the platform crate, the CLI, xtask and, on Windows, the desktop app), checks that every version number matches, and runs the window UI tests with vitest. Zero tests in `cargo test` or vitest counts as a failure. On Linux the desktop app is not built (it targets Windows only).

Build the desktop app (Windows, after `cargo xtask ci` has built `desktop/ui`), from Git Bash:

```bash
cd desktop/src-tauri
../ui/node_modules/.bin/tauri build --no-bundle
```

The executable is written to `target/release/Alweice Hub.exe`.

Build the installer (Windows, after `npm ci` in `desktop/ui`):

```bash
cargo xtask dist-win
```

It writes `target/dist/alweice-hub-<version>-win-x64.exe`. The installer comes from `desktop/src-tauri/windows/installer.nsi`, a copy of Tauri's template with the changes listed at its top. `cargo xtask installer-smoke` installs, updates and uninstalls it, so it only runs on CI.

## Releasing

Push a `v<major>.<minor>.<patch>` tag on a commit on `master`. The `Release` workflow (`.github/workflows/release.yml`) runs every check, builds and smoke-tests the executables on each platform, publishes the npm package, and creates the GitHub Release `v<version>` with two files: `alweice-hub-<version>-win-x64.exe` and `SHA256SUMS`. The Release stays a draft until both are there, and becomes latest unless a larger version is already published.

When a release fails, re-run the workflow for the same tag: npm is skipped when it already has that commit, and the Release only gets the files it is missing (`SHA256SUMS` is made again from the files on the Release).
