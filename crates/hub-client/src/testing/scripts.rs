//! What a test serves the install scripts from: a `SHA256SUMS` for the files it puts on a
//! [`FakeRelease`](super::fake_release::FakeRelease), and the scripts rendered to download from
//! it (`cargo xtask render-scripts`).

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// SHA-256 as 64 lowercase hex characters.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A `SHA256SUMS` for the files.
pub fn sha256sums(files: &[(&str, &[u8])]) -> String {
    files
        .iter()
        .map(|(name, bytes)| format!("{}  {name}\n", sha256_hex(bytes)))
        .collect()
}

/// One `cargo run -p xtask` at a time.
static RENDER: Mutex<()> = Mutex::new(());

/// Variables cargo sets for the package under test (`CARGO_PKG_NAME`, `CARGO_MANIFEST_DIR`,
/// ...), which must not reach a nested cargo: ring, which xtask uses through hub-client, is
/// fingerprinted with some of them, so cargo would rebuild xtask, and on Windows that fails while
/// `cargo xtask ci` is running the executable. Same list as `is_package_variable` in
/// `xtask/src/ci.rs`, which strips them from the cargo commands xtask runs.
fn is_package_variable(name: &str) -> bool {
    const PREFIXES: &[&str] = &["CARGO_PKG_", "CARGO_MANIFEST_", "CARGO_BIN_"];
    const NAMES: &[&str] = &[
        "CARGO_CRATE_NAME",
        "CARGO_PRIMARY_PACKAGE",
        "CARGO_TARGET_TMPDIR",
        "CARGO_RUSTC_CURRENT_DIR",
        "OUT_DIR",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p)) || NAMES.contains(&name)
}

/// `cargo xtask render-scripts --version <version> --base <base> --out <out>`, without the
/// package variables of the test (see `is_package_variable`). Panics when it fails.
pub fn render_scripts(version: &str, base: &str, out: &Path) {
    let _one = RENDER.lock().unwrap_or_else(|p| p.into_inner());
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the repository above crates/hub-client");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut cmd = Command::new(cargo);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(is_package_variable) {
            cmd.env_remove(name);
        }
    }
    let status = cmd
        .args([
            "run",
            "--quiet",
            "--package",
            "xtask",
            "--",
            "render-scripts",
        ])
        .args(["--version", version, "--base", base, "--out"])
        .arg(out)
        .current_dir(repo_root)
        .stdout(Stdio::null())
        .status()
        .expect("run cargo");
    assert!(status.success(), "render-scripts failed");
}
