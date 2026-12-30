use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn sha256sums(files: &[(&str, &[u8])]) -> String {
    files
        .iter()
        .map(|(name, bytes)| format!("{}  {name}\n", sha256_hex(bytes)))
        .collect()
}

static RENDER: Mutex<()> = Mutex::new(());

/// ring is fingerprinted with some of these, so a nested cargo would rebuild xtask, which fails
/// on Windows while `cargo xtask ci` runs its executable.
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
