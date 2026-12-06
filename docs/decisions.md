# Decisions

Things Alweice Hub deliberately does not do, and why.

- **The npm package has no install scripts** (`preinstall`, `install`, `postinstall`). npm's docs say "If the script exits with a code other than 0, then this will abort the process" and "You should almost never have to explicitly set a preinstall or install script" (https://docs.npmjs.com/cli/v11/using-npm/scripts), and npm 12 "will no longer execute `preinstall`, `install`, or `postinstall` scripts from dependencies unless they are explicitly allowed in your project" (https://github.blog/changelog/2026-06-24-upcoming-breaking-changes-for-npm-v12/). Registering the login item is an explicit `alweice-hub autostart on` instead.
- **There is no `open` command**: the core has no web UI.
- **The Linux desktop app runs with `--no-sandbox`** (in the menu entry and the autostart entry `install.sh` writes, and whenever `install.sh` or `alweice-hub` starts it): chrome-sandbox has to be set up by root, and the installer runs without sudo. Without it Electron stops at start with "The SUID sandbox helper binary was found, but is not configured correctly … You need to make sure that …/chrome-sandbox is owned by root and has mode 4755."
- **The macOS app does not run outside `/Applications` or `~/Applications`**: macOS may run an app opened from elsewhere from a random temporary path (App Translocation, a path under `/private/var/folders/…/AppTranslocation/` that `ps` shows), and the login item the app writes would stop working once the app is moved or the disk image is ejected.
- **Pre-release tags such as `v1.0.0-beta.1` are not released**: `npm publish` tags every version `latest` unless `--tag` says otherwise (https://docs.npmjs.com/cli/v11/commands/npm-publish), so a beta would become what `npm i -g @alweice0537/alweice-hub` installs.
- **The core's `.tgz` is not attached to the GitHub Release**: the same file is on npm, where `npm view @alweice0537/alweice-hub dist.tarball dist.shasum` gives its URL and checksum.
- **Closing the desktop app's window does not quit it; only Quit (or `alweice-hub stop`) does**: the app, its tray icon and the core are one program, and closing the window only hides it.
- **`autostart on|off` only changes the login item; it does not start or stop the core**: starting and running are separate: `start`/`stop` control the core now, `autostart` controls the next login.
- **The npm package refuses to run when the desktop app is installed on the same machine**: two copies would fight over the same port and data folder.
- **Force stop kills a process only when its start time matches the one the core recorded**: process ids are reused by the OS, so a pid alone can name an unrelated program.
- **The npm package's login item does not restart a core that exits** (no `KeepAlive` in the plist, `Restart=no` in the unit): `alweice-hub stop` could otherwise end the core only for the service manager to start it again.
- **The Windows tray icon has no fixed GUID**: Windows ties a tray icon GUID to the executable's path (https://learn.microsoft.com/en-us/windows/win32/api/shellapi/ns-shellapi-notifyicondataw, `guidItem`), and Setup always installs to the same path, so the icon keeps its place without one.
- **Nothing stops macOS from reopening the window at login**: macOS may reopen the window when it restores apps at login; there is no Mac to test a workaround on.
- **The desktop app's `alweice-hub autostart` is refused**: the installers manage the desktop app's login item (Setup and `install.sh` write it, the uninstallers remove it, the macOS app writes it at every start).
- **Installing over 0.1.0 does not migrate it**: 0.1.0's desktop app registered its core under the npm package's login item name (`AlweiceHub`, `com.alweice.hub`, `alweice-hub.service`), which this version never removes, so the README asks to remove 0.1.0 first.

Written down here so they are not read as oversights:

- **`alweice-hub status --json` carries no update information**: Setup (`desktop/packaging/windows/setup.iss`), `install.sh` and CI match its text, for example `"desktop":{"running":true}`, without a JSON parser, and no program needs to read update information from it.
- **The npm package does not update itself, and `alweice-hub status` does not ask npm on the spot**: on a machine that can't reach `registry.npmjs.org`, a request waits for its timeout (15 seconds here) before failing, and `status` would wait with it; it reads the last check's result instead and asks again in the background.
- **The installers are not signed one by one**: `update-manifest.json` already lists each installer's SHA-256, so signing the manifest once covers all of them.
