use std::path::PathBuf;

use super::*;

#[test]
fn ssh_g_output_is_read() {
    let text = "user keyuser\nhostname 127.0.0.1\nport 2222\nidentityfile ~/.ssh/id_rsa\n";
    assert_eq!(
        parse_resolved(text),
        Some(Resolved {
            host: "127.0.0.1".into(),
            port: 2222,
            user: "keyuser".into(),
        })
    );
    assert_eq!(parse_resolved("hostname x\nport 22\n"), None);
}

fn missing_ssh(dir: &std::path::Path) -> Ssh {
    Ssh::new(dir.to_path_buf(), PathBuf::from("alweice-hub"))
        .with_ssh_program(dir.join("no-ssh"), dir.join("no-ssh-keygen"))
}

#[tokio::test]
async fn without_ssh_every_call_is_ssh_missing() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = missing_ssh(dir.path());
    let target = parse_target("dev-box").unwrap();
    assert_eq!(ssh.resolve(&target).await, Err(SshError::SshMissing));
}

#[test]
fn config_hosts_reads_the_given_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::write(&config, "Host one two\nHost *\n").unwrap();
    let ssh =
        Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub")).with_config_file(config);
    assert_eq!(ssh.config_hosts(), ["one", "two"]);
}
