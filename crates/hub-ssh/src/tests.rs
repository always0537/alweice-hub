use std::path::PathBuf;

use tokio::sync::RwLock;

use super::*;

/// Held for reading by every test in this binary that starts a child process, and for writing
/// by `forward::tests::a_free_port_is_free`, so that test never runs while another one starts
/// a process. On Linux a child starts as a copy of the test process (a fork) with a copy of
/// each of its open descriptors, and holds them until it runs its program, which closes
/// them. A fork while `free_port` has its listener open keeps that port listening in the child
/// after `free_port` lets it go, and the test's own bind of the port fails with `AddrInUse`.
pub(crate) static CHILDREN: RwLock<()> = RwLock::const_new(());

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
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let ssh = missing_ssh(dir.path());
    let target = parse_target("dev-box").unwrap();
    assert_eq!(ssh.resolve(&target).await, Err(SshError::SshMissing));
    assert_eq!(ssh.probe(&target).await, Err(SshError::SshMissing));
    let pinned = Pinned {
        target,
        alias: "alweice-01TEST".into(),
    };
    let cmd = RemoteCmd::sh("true");
    assert_eq!(
        ssh.exec(&pinned, &cmd, DEFAULT_TIMEOUT).await,
        Err(SshError::SshMissing)
    );
    assert_eq!(ssh.detect_os(&pinned).await, Err(SshError::SshMissing));
    assert_eq!(
        ssh.forward(&pinned, 7800, &cmd).await.unwrap_err(),
        SshError::SshMissing
    );
    let linux = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    let password = Secret::new("pw".into());
    assert_eq!(
        ssh.detect_os_with_password(&pinned, &password).await,
        Err(SshError::SshMissing)
    );
    assert_eq!(
        ssh.install_key(&pinned, password, &linux).await,
        Err(SshError::SshMissing)
    );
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

#[test]
fn the_detect_line_is_sent_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    let pinned = Pinned {
        target: parse_target("u@h:2222").unwrap(),
        alias: "alweice-01TEST".into(),
    };
    let args = ssh.args(
        &ssh.known_hosts(),
        &pinned.alias,
        Purpose::Exec,
        &pinned.target.destination(),
        &RemoteCmd::detect().to_ssh_arg(),
    );
    let last: Vec<String> = args[args.len() - 3..]
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        last,
        ["--", "ssh://u@h:2222", "echo hub-detect %OS% $PSHOME"]
    );
}

#[test]
fn the_hubs_key_is_offered_once_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    let offered = |ssh: &Ssh| {
        ssh.args(&ssh.known_hosts(), "a", Purpose::Exec, "h", "exit")
            .iter()
            .any(|a| a.to_string_lossy().starts_with("IdentityFile="))
    };
    assert!(!offered(&ssh));
    std::fs::create_dir_all(dir.path().join("ssh")).unwrap();
    std::fs::write(dir.path().join("ssh").join("id_ed25519"), "key").unwrap();
    assert!(offered(&ssh));
}

#[tokio::test]
async fn pin_and_forget_report_io_errors_of_the_hubs_files() {
    let dir = tempfile::tempdir().unwrap();
    // A file where `<data>/ssh` should be.
    std::fs::write(dir.path().join("ssh"), "x").unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    let probe = Probe {
        target: parse_target("h").unwrap(),
        alias: "alweice-01TEST".into(),
        key_type: "ssh-ed25519".into(),
        fingerprint: "SHA256:x".into(),
        host_key_line: "alweice-01TEST ssh-ed25519 AAAA".into(),
        key_works: true,
    };
    assert!(matches!(ssh.pin(&probe).await, Err(SshError::Io(_))));
    assert!(matches!(
        ssh.forget_host_key("alweice-01TEST").await,
        Err(SshError::Io(_))
    ));
    assert!(matches!(
        ssh.probe(&probe.target).await,
        Err(SshError::Io(_))
    ));
}

/// An `ssh` that only answers `-V`, as `name`.
fn fake_ssh(dir: &std::path::Path, version: &str) -> Ssh {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ssh = hub_platform::testing::write_failing_cli(&bin, "ssh", version, 0).unwrap();
    Ssh::new(dir.to_path_buf(), PathBuf::from("alweice-hub"))
        .with_ssh_program(ssh, bin.join("no-ssh-keygen"))
}

#[tokio::test]
async fn install_key_needs_openssh_8_4() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let ssh = fake_ssh(dir.path(), "OpenSSH_for_Windows_8.1p1, LibreSSL 3.0.2");
    let pinned = Pinned {
        target: parse_target("h").unwrap(),
        alias: "alweice-01test".into(),
    };
    let linux = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    assert_eq!(
        ssh.install_key(&pinned, Secret::new("pw".into()), &linux)
            .await,
        Err(SshError::SshMissing)
    );
}

#[tokio::test]
async fn install_key_reports_io_errors_of_the_hubs_key() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let ssh = fake_ssh(dir.path(), "OpenSSH_9.6p1 Ubuntu-3ubuntu13.20");
    // A file where `<data>/ssh` should be.
    std::fs::write(dir.path().join("ssh"), "x").unwrap();
    let pinned = Pinned {
        target: parse_target("h").unwrap(),
        alias: "alweice-01test".into(),
    };
    let linux = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    assert!(matches!(
        ssh.install_key(&pinned, Secret::new("pw".into()), &linux)
            .await,
        Err(SshError::Io(_))
    ));
}

#[test]
fn askpass_answers_only_the_prompts_for_the_machine() {
    let alias = "alweice-01kfz0abcd";
    assert!(askpass_reply(
        &format!("pwuser@{alias}'s password: "),
        alias
    ));
    assert!(askpass_reply(
        &format!("(pwuser@{alias}) Password: "),
        alias
    ));
    // A jump host's ssh asks under its own name.
    assert!(!askpass_reply("jumper@bastion's password: ", alias));
    assert!(!askpass_reply("(jumper@bastion) Password: ", alias));
    assert!(!askpass_reply(
        &format!("Enter passphrase for key '/home/u/.ssh/{alias}': "),
        alias
    ));
    assert!(!askpass_reply("pwuser@'s password: ", ""));
}
