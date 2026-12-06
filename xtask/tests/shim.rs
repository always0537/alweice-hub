//! The npm shim (`npm/bin/alweice-hub.js`), run with the real `node`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn shim() -> PathBuf {
    repo_root().join("npm").join("bin").join("alweice-hub.js")
}

fn node() -> Command {
    let mut cmd = Command::new("node");
    cmd.stdin(Stdio::null());
    cmd
}

fn run(cmd: &mut Command) -> Output {
    cmd.output().unwrap_or_else(|e| {
        panic!(
            "cannot run {:?} (is Node installed?): {e}",
            cmd.get_program()
        )
    })
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Pretends to be `platform`-`arch` and runs the shim.
fn run_as(platform: &str, arch: &str) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let preload = dir.path().join("preload.js");
    std::fs::write(
        &preload,
        format!(
            "Object.defineProperty(process, 'platform', {{ value: '{platform}' }});\n\
             Object.defineProperty(process, 'arch', {{ value: '{arch}' }});\n"
        ),
    )
    .unwrap();
    run(node()
        .arg("--require")
        .arg(&preload)
        .arg(shim())
        .arg("version"))
}

#[test]
fn unsupported_platforms_get_one_line() {
    for (platform, arch) in [("darwin", "arm64"), ("win32", "arm64")] {
        let out = run_as(platform, arch);
        assert_eq!(out.status.code(), Some(1), "{platform}-{arch}");
        assert_eq!(
            text(&out.stderr),
            format!(
                "Alweice Hub runs on Windows x64, Linux x64 and Linux arm64 (this is {platform}-{arch}).\n"
            )
        );
        assert_eq!(text(&out.stdout), "");
    }
}

/// The npm platform key of this machine.
fn this_key() -> &'static str {
    match (cfg!(windows), std::env::consts::ARCH) {
        (true, "x86_64") => "win32-x64",
        (false, "x86_64") => "linux-x64",
        (false, "aarch64") => "linux-arm64",
        other => panic!("no npm platform key for {other:?}"),
    }
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "alweice-hub.exe"
    } else {
        "alweice-hub"
    }
}

/// `alweice-hub` from the debug build. `cargo test` builds it before running tests; on its own,
/// `cargo test -p xtask` needs `cargo build -p hub-cli` first.
fn built_cli() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("target"));
    let exe = target.join("debug").join(exe_name());
    assert!(
        exe.is_file(),
        "{} is missing; run cargo build -p hub-cli first",
        exe.display()
    );
    exe
}

/// Environment for running the CLI: a scratch data folder, a test service name, no update check.
fn isolate(cmd: &mut Command, data: &Path) {
    cmd.env("HUB_DATA_DIR", data)
        .env("HUB_SERVICE_NAME", "alweice-hub-test-xtask-shim")
        .env("HUB_UPDATE_CHECK", "off")
        .env_remove("HUB_TEST_NPM_URL");
}

#[test]
fn passes_arguments_output_and_exit_code_through() {
    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("package");
    let bin = package.join("bin");
    let native = package.join("native").join(this_key());
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&native).unwrap();
    std::fs::copy(shim(), bin.join("alweice-hub.js")).unwrap();
    let cli = built_cli();
    std::fs::copy(&cli, native.join(exe_name())).unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();

    for args in [&["version"][..], &["status", "--port", "abc"]] {
        let mut direct = Command::new(&cli);
        direct.args(args).stdin(Stdio::null());
        isolate(&mut direct, &data);
        let want = run(&mut direct);

        let mut via_shim = node();
        via_shim.arg(bin.join("alweice-hub.js")).args(args);
        isolate(&mut via_shim, &data);
        let got = run(&mut via_shim);

        assert_eq!(got.status.code(), want.status.code(), "{args:?}");
        assert_eq!(text(&got.stdout), text(&want.stdout), "{args:?}");
        assert_eq!(text(&got.stderr), text(&want.stderr), "{args:?}");
    }
    let mut version = Command::new(&cli);
    version.arg("version");
    isolate(&mut version, &data);
    assert!(run(&mut version).status.success());
    let mut bad = Command::new(&cli);
    bad.args(["status", "--port", "abc"]);
    isolate(&mut bad, &data);
    assert_eq!(run(&mut bad).status.code(), Some(1));
}

/// A rough guard; the full ES5 parse is `npx acorn --ecma5` (see SPEC C4).
#[test]
fn shim_uses_no_es2015_syntax() {
    let source = std::fs::read_to_string(shim()).unwrap();
    for (i, line) in source.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        for token in [
            "=>", "`", "const ", "let ", "class ", "...", "async ", "await ",
        ] {
            assert!(
                !code.contains(token),
                "line {}: {token:?} is not ES5: {line}",
                i + 1
            );
        }
    }
    assert!(source.starts_with("#!/usr/bin/env node\n"));
}
