# Alweice Hub

Rewrite in progress: Rust core (npm package for Windows x64 / Linux x64 / Linux arm64) and a Tauri desktop app for Windows.

The previous Node + Electron version lives on the `node-electron` branch; the original prototype is on `legacy`.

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
