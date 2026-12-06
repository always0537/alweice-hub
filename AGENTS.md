# Alweice Hub development rules

For coding agents working in this repo. Read this before changing anything.

Alweice Hub is a single-user tool: a local core (an HTTP server that listens on `127.0.0.1` only) shipped as a native `alweice-hub` command through npm (Windows x64, Linux x64, Linux arm64), plus a Tauri desktop app for Windows x64 that runs the same core in-process. Everything is Rust except the desktop window UI (Vite + Vue).

## Your SPEC comes first

When a SPEC you were given conflicts with this file, follow the SPEC and point out the conflict in your report and PR description. Where the SPEC is silent, follow this file. Stay inside the SPEC's scope; when a fact contradicts the SPEC, stop and report instead of changing the requirement.

## Layout

| Path | What |
| :--- | :--- |
| `crates/hub-core` | Product logic (library). No OS calls. |
| `crates/hub-platform` | Platform traits and their Windows, Linux and fake implementations. |
| `crates/hub-cli` | `alweice-hub` (console) and `alweice-hubw` (Windows GUI subsystem) entry points, one shared `main`. |
| `desktop/src-tauri` | Desktop app (package `hub-desktop`), Windows only. |
| `desktop/ui` | Window UI (Vite + Vue + vitest). |
| `npm/` | npm package skeleton. |
| `xtask/` | Build and check commands (`cargo xtask <command>`). |
| `docs/decisions.md` | Things deliberately not done, with reasons. |

The version lives only in `[workspace.package] version` in the root `Cargo.toml`; every crate inherits it. `npm/package.json`, `desktop/src-tauri/tauri.conf.json` and `desktop/ui/package.json` must carry the same value (`cargo xtask check-versions`).

## Commands

```bash
cargo xtask ci   # every check; must pass before you commit
```

It runs `npm ci` (and on Windows `npm run build`) in `desktop/ui`, `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` (0 tests is a failure), `cargo xtask check-platform`, `cargo xtask check-versions` and `vitest run` (0 tests is a failure). On Linux it excludes `hub-desktop`. Always run the whole thing; do not skip steps.

The Rust version is pinned in `rust-toolchain.toml`; rustup installs it on the first `cargo` call. If a dependency needs a newer rustc, raise that version. Add dependencies with `cargo add` (latest version).

## Platform code

- OS-specific code goes only in `crates/hub-platform`: `cfg(target_os ...)`, `cfg(windows)`/`cfg(unix)`, `std::os::*`, crates such as `windows`, `windows-sys`, `windows-registry`, `libc`, `nix`, the registry and `systemctl`/`loginctl`. `cargo xtask check-platform` scans `hub-core` and `hub-cli` (sources and `Cargo.toml`) and fails on any of these. Within those two crates the only exception is the `windows_subsystem` line in `crates/hub-cli/src/bin/alweice-hubw.rs`. Do not add exceptions there.
- `desktop/src-tauri` (`hub-desktop`) is a Windows-only crate outside the `check-platform` scan; it may call Win32 and the `windows` crate directly (the one exception to ADR-029). Every other crate keeps OS code in `hub-platform` only.
- A new OS difference means: extend the trait, then implement it three times (Windows, Linux, fake).
- Platform calls return `PlatformError` instead of panicking.
- Run external programs with `std::process::Command` directly, never through a shell; arguments are fixed or computed values, never raw user input. Kill processes by pid only, never by name.

## Tests and the user's real setup

The user runs the real hub on this machine. Tests and manual checks must never touch it:

- Data: set `HUB_DATA_DIR` to a temporary directory. Never read or write the real `~/.alweice-hub`.
- Autostart: use `HUB_SERVICE_NAME` starting with `alweice-hub-test` (or construct the platform implementation with such a name). Never touch the real Run values `AlweiceHub`/`AlweiceHubDesktop` or the real systemd unit `alweice-hub.service`.
- Ports: use 7801 and up. Never use or connect to 7800.
- Set `HUB_UPDATE_CHECK=off`.
- Tests must not change environment variables (tests run in parallel); make the values injectable instead. Core and CLI tests use `Platform::fake`.
- Clean up processes your tests start, by pid.
- Do not write into any agent's config directory (`~/.claude*`, `~/.gemini`, `~/.codex*`, ...). Never read credential contents.

Switches that exist only for test builds go behind a `test-hooks` cargo feature; their environment variables start with `HUB_TEST_`, and the code reading them is wrapped in `#[cfg(feature = "test-hooks")]`. Release builds never enable that feature.

## Code style

- Comments, docs, commit messages and README are in English.
- Comment only what the code cannot say: behaviour of external systems (measured), security constraints. No comments that restate the requirement or defend the implementation.
- Things deliberately not done go in `docs/decisions.md` (format at the top of that file).

## desktop/ui

- Vue 3 `<script setup lang="ts">` with the Composition API; no Options API; no UI framework.
- Text shown to people lives in `src/texts.ts`, not in components. No `v-html`.
- List every imported package in `desktop/ui/package.json` (an ignored `node_modules` higher up can hide a missing one locally; CI will catch it).

## Git

- Work on a branch and open a PR to `master`. Never push `master`, create tags or releases, publish to npm or merge.
- Never `git add -A` / `git add .`; add files by name.
- Commit messages: English, imperative, capitalised, no `feat:`-style prefix, subject at most 72 characters.
