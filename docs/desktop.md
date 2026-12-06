# The desktop app: portable builds and lifecycle tests

The desktop app (`desktop/src-tauri`, Windows only) runs the core inside its own process, with a
tray icon and a status window. Its own `alweice-hub` command lives in a `bin` folder next to
`Alweice Hub.exe` and knows it is the desktop app's command from that place alone. So two
executables laid out like this run as they are, without an installer:

```
<any folder>\Alweice Hub\Alweice Hub.exe          the desktop app
<any folder>\Alweice Hub\bin\alweice-hub.exe      its alweice-hub command
```

## Build a portable copy

Release settings, no test switches:

```
cd desktop/ui && npm ci && npm run build && cd ../src-tauri
../ui/node_modules/.bin/tauri build --no-bundle      # target\release\Alweice Hub.exe
cd ../.. && cargo build --release -p hub-cli         # target\release\alweice-hub.exe
```

Copy the two files into the layout above. CI does the same on every PR and uploads the result
as the `desktop-portable` artifact; the test build below is uploaded as
`desktop-portable-test-hooks`.

Plain `cargo build -p hub-desktop` names the file `hub-desktop.exe` (only the Tauri CLI applies
`mainBinaryName`) and, without `--features tauri/custom-protocol`, builds Tauri's development
mode, not the app as it ships.

## Lifecycle tests

```
cargo xtask desktop-lifecycle              # all of them, about 5 minutes
cargo xtask desktop-lifecycle -- <test>    # one, e.g. hang_limit
```

`cargo xtask ci` runs them last on Windows. They build `desktop/ui`, then the app and the
command with the `test-hooks` feature (and `tauri/custom-protocol`) into `target\lifecycle-build`
with the identifier changed to `com.alweice.hub.test` (through `TAURI_CONFIG`, so the test build's
single-instance lock never meets an installed app's), lay them out in
`target\desktop-lifecycle\Alweice Hub\`, and run `desktop/src-tauri/tests/lifecycle.rs` one test
at a time. The tests start the real app: tray icons and windows appear and go while they run.
Each app gets a temporary data folder, an `alweice-hub-test-*` login item name and its own port
from 7821 up, and is killed by pid when its test ends.

## Test switches

Read only by builds with the `test-hooks` feature; release builds never enable it and ignore
these variables.

| Variable | Read by | Effect |
| :--- | :--- | :--- |
| `HUB_TEST_PANIC_FILE=<path>` | hub-core | When the file exists as the server task starts, the task deletes it and panics. |
| `HUB_TEST_HANG_FILE=<path>` | hub-core | While the file exists, every request to the core hangs. |
| `HUB_TEST_VERSION=<v>` | hub-core | The core reports this version instead of its own. |
| `HUB_TEST_NPM_URL=<url>` | hub-core | Update checks ask this URL instead of npm; unset, test builds do not check. |
| `HUB_TEST_PID_FILE=<path>` | hub-cli | `_update-check` writes its pid there. |
| `HUB_TEST_DEFAULT_PORT=<n>` | desktop app, hub-cli | The port tried first instead of 7800 (the command uses it when `desktop.json` records none). |
| `HUB_TEST_IGNORE_QUIT=1` | desktop app | Quit requests from another copy (`--quit`, `alweice-hub stop`) are logged and ignored. |
