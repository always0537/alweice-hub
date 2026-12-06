use std::process::Command;

#[test]
fn version_prints_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_alweice-hub"))
        .arg("version")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "0.2.0\n");
}

#[test]
fn unknown_command_fails() {
    let out = Command::new(env!("CARGO_BIN_EXE_alweice-hub"))
        .arg("nope")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unknown command nope"));
}

#[test]
fn background_entry_prints_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_alweice-hubw"))
        .arg("version")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "0.2.0\n");
}
