mod common;

use std::fs;

use common::Core;
use hub_platform::testing::{interrupt, private_file_problem};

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
