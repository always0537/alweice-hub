use std::process::Command;

fn exe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_alweice-hub"))
}

#[test]
fn the_client_speaks_the_core_s_api_version() {
    assert_eq!(hub_client::API_VERSION, hub_core::API_VERSION);
}

#[test]
fn askpass_without_a_password_fails_quietly() {
    let out = exe()
        .args(["askpass", "Password: "])
        .env_remove(hub_ssh::ASKPASS_ENV)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let help = exe().arg("--help").output().unwrap();
    assert!(!String::from_utf8_lossy(&help.stdout).contains("askpass"));
}
