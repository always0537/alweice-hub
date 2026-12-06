use std::process::{Command, Output};

/// Runs a built entry point with the test-only environment, so it never sees the real data
/// directory or autostart entry.
fn run(exe: &str, args: &[&str]) -> Output {
    let data = tempfile::tempdir().unwrap();
    Command::new(exe)
        .args(args)
        .env("HUB_DATA_DIR", data.path())
        .env(
            "HUB_SERVICE_NAME",
            format!("alweice-hub-test-{}", std::process::id()),
        )
        .env("HUB_UPDATE_CHECK", "off")
        .output()
        .unwrap()
}

#[test]
fn version_prints_version() {
    let out = run(env!("CARGO_BIN_EXE_alweice-hub"), &["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "0.2.0\n");
}

#[test]
fn unknown_command_fails() {
    let out = run(env!("CARGO_BIN_EXE_alweice-hub"), &["nope"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unknown command nope"));
}

#[test]
fn background_entry_prints_version() {
    let out = run(env!("CARGO_BIN_EXE_alweice-hubw"), &["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "0.2.0\n");
}
