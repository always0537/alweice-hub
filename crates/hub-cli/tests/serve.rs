mod common;

use std::fs;
use std::net::TcpListener;

use common::{Core, hub};
use hub_platform::testing::{interrupt, private_file_problem};

fn core_json(data: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(data.join("core.json")).unwrap()).unwrap()
}

#[test]
fn data_dir_option_wins_over_hub_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let env_dir = dir.path().join("env");
    let opt_dir = dir.path().join("opt");
    let mut cmd = hub(&env_dir, &["serve", "--port", "0", "--data-dir"]);
    cmd.arg(&opt_dir).arg("--web-dir").arg(dir.path());
    let core = Core::start(cmd);
    assert_eq!(core_json(&opt_dir)["port"], core.port);
    assert!(!env_dir.exists());
}

#[test]
fn hub_port_environment_variable_sets_the_port() {
    let dir = tempfile::tempdir().unwrap();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let out = hub(&dir.path().join("data"), &["serve"])
        .env("HUB_PORT", &port)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!("Port {port} is in use.")
    );
}

#[test]
fn the_token_is_new_on_every_start_and_private() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let token_file = data.join("token");
    let mut tokens = Vec::new();
    for _ in 0..2 {
        let core = Core::serve(&data, dir.path());
        let token = fs::read_to_string(&token_file).unwrap();
        assert_eq!(token.len(), 43, "32 bytes in base64url");
        assert_eq!(private_file_problem(&token_file).unwrap(), None);
        tokens.push(token);
        drop(core);
    }
    assert_ne!(tokens[0], tokens[1]);
}

#[test]
fn ctrl_c_stops_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut core = Core::serve(&data, dir.path());
    assert!(data.join("core.json").exists());
    if !interrupt(core.pid()).unwrap() {
        eprintln!("skipped: this OS cannot send Ctrl+C to the core from a test");
        return;
    }
    assert_eq!(core.wait_exit(), Some(0));
    assert!(!data.join("core.json").exists());
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    assert!(log.contains(" INFO Stopped."), "{log}");
}
