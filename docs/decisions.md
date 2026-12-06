# Decisions

Written down so they are not read as omissions later. One bullet per decision: one sentence, then `Reason:` with a fact the reader can check on the spot (a command to run, a file to open). Later changes only add bullets.

- OS-specific code lives only in `crates/hub-platform`; `cargo xtask check-platform` fails the build when `hub-core` or `hub-cli` contains any. Reason: run `cargo xtask check-platform` after adding `#[cfg(windows)]` to `hub-core`.
- The desktop crate (`hub-desktop`) is built and tested only on Windows; `cargo xtask ci` excludes it on Linux. Reason: the desktop app only targets Windows, and Tauri on Linux needs system WebKit libraries that the core does not.
- PR checks run on Windows x64 and Linux x64 only; Linux arm64 is built and smoke-tested when a release is published. Reason: the arm64 binary comes from the same source with no arm64-specific code (see `check-platform`).
- `alweice-hubw` is also built on Linux, where it is not shipped. Reason: it is the same `main` as `alweice-hub`; the only difference is the Windows subsystem attribute.
- On Linux kernels without `CLOSE_RANGE_CLOEXEC` (before 5.11), `spawn_detached` marks only descriptors 3 to 65535 close-on-exec instead of every descriptor up to `_SC_OPEN_MAX`. Reason: in containers `ulimit -n` can report about a billion, and that many `fcntl` calls between fork and exec would delay the start by minutes.
- The core's HTTP port refuses unknown host names and cross-site changes even though it only listens on 127.0.0.1. Reason: any web page the user opens can send requests to 127.0.0.1, and a site that points its own domain at this machine (DNS rebinding) would otherwise be same-origin.
- The npm copy refuses every command when the desktop app is installed. Reason: two copies would share the same port and data folder.
- Force stop kills a process only when its pid and start time match `core.json` in the user's own data folder. Reason: the OS reuses pids, and the port may belong to another program or another user's core.
- The login item starts the core once at login and never restarts it (`Restart=no` on Linux; a Run value runs once on Windows). Reason: open the unit file or the Run value; `alweice-hub run` also exits with 1 when the port is taken, since nothing would retry it.
- Windows builds link the VC++ runtime statically (`+crt-static` in `.cargo/config.toml`), for the whole workspace. Reason: `dumpbin /dependents` on a dynamically linked build lists `VCRUNTIME140.dll`, which is not part of Windows; a machine with only Node installed does not have it.
- The npm package sets no `engines`, `os` or `cpu`. Reason: run `node npm/bin/alweice-hub.js` on macOS; the shim prints the supported platforms, which reads better than npm's `EBADPLATFORM`, and the shim is ES5, which any Node that runs npm can load.
- Re-running a release compares `buildCommit` in the published `package.json` with the commit being built, not the tarball's shasum. Reason: build the same commit twice and compare the executables; Rust builds are not byte-for-byte reproducible, so the shasum would always differ.
