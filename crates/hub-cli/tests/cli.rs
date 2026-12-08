use std::process::Command;

fn exe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_alweice-hub"))
}

#[test]
fn version_prints_name_and_version() {
    let out = exe().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        concat!("alweice-hub ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_succeeds() {
    let out = exe().arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("Usage: alweice-hub"));
}

#[test]
fn the_client_speaks_the_core_s_api_version() {
    assert_eq!(hub_client::API_VERSION, hub_core::API_VERSION);
}
