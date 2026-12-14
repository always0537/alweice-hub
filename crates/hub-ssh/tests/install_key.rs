//! `install_key` and `detect_os_with_password` against the sshd container's password account,
//! with this build's `alweice-hub` as ssh's askpass program. Needs `HUB_TEST_SSHD_IMAGE` and
//! `cargo build -p hub-cli --features test-hooks` first.

#![cfg(feature = "test-hooks")]

mod common;

use std::path::Path;

use common::{Env, text};
use hub_ssh::testing::{Account, PASSWORD, hub_exe};
use hub_ssh::{DEFAULT_TIMEOUT, RemoteCmd, RemoteOs, Secret, SshError, parse_target};

const OTHER_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOtherKeyOtherKeyOtherKeyOtherKey00 someone-else";

fn files_under(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn successful_logins(log: &str) -> usize {
    log.matches("Accepted ").count()
}

#[tokio::test]
async fn a_password_puts_the_hubs_key_on_the_host_once() {
    let Some(env) = Env::start_without_key(hub_exe) else {
        return;
    };
    // Someone else's key is there already, its line not ended.
    let setup = env.sshd.exec(
        Account::Password,
        &format!("mkdir -p ~/.ssh && printf '%s' '{OTHER_KEY}' > ~/.ssh/authorized_keys"),
    );
    assert!(setup.status.success());

    let target = parse_target(&env.sshd.target(Account::Password)).unwrap();
    let probe = env.ssh.probe(&target).await.unwrap();
    assert!(!probe.key_works);
    let pinned = env.ssh.pin(&probe).await.unwrap();

    let password = Secret::new(PASSWORD.to_string());
    let os = env
        .ssh
        .detect_os_with_password(&pinned, &password)
        .await
        .unwrap();
    assert!(matches!(os, RemoteOs::Linux { .. }), "{os:?}");

    env.ssh.install_key(&pinned, password, &os).await.unwrap();
    assert!(env.ssh.probe(&target).await.unwrap().key_works);
    let out = env
        .ssh
        .exec(&pinned, &RemoteCmd::sh("id -un"), DEFAULT_TIMEOUT)
        .await
        .unwrap();
    assert_eq!(out.stdout, "pwuser\n");

    // Again: nothing changes.
    env.ssh
        .install_key(&pinned, Secret::new(PASSWORD.to_string()), &os)
        .await
        .unwrap();
    let hub_key = std::fs::read_to_string(env.data_dir().join("ssh").join("id_ed25519.pub"))
        .unwrap()
        .trim()
        .to_string();
    let keys = text(
        &env.sshd
            .exec(Account::Password, "cat ~/.ssh/authorized_keys")
            .stdout,
    );
    let lines: Vec<&str> = keys.lines().collect();
    assert_eq!(lines, [OTHER_KEY, hub_key.as_str()], "{keys}");

    // A wrong password: refused, and nobody logged in.
    let before = env.sshd.sshd_log();
    assert_eq!(
        env.ssh
            .install_key(&pinned, Secret::new("wrong-password".into()), &os)
            .await,
        Err(SshError::AuthFailed)
    );
    let log = env.sshd.sshd_log();
    let after = &log[before.len()..];
    assert_eq!(successful_logins(after), 0, "{after}");
    assert!(after.contains("Failed "), "{after}");

    // The password is in no file of the hub's, and the hub's private key is private.
    let mut files = Vec::new();
    files_under(env.data_dir(), &mut files);
    for file in &files {
        let bytes = std::fs::read(file).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(PASSWORD),
            "{} holds the password",
            file.display()
        );
    }
    let private = env.data_dir().join("ssh").join("id_ed25519");
    assert!(private.is_file());
    assert_eq!(
        hub_platform::testing::private_file_problem(&private).unwrap(),
        None
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&private).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn a_wrong_password_cannot_detect_the_system() {
    let Some(env) = Env::start_without_key(hub_exe) else {
        return;
    };
    let target = parse_target(&env.sshd.target(Account::Password)).unwrap();
    let pinned = env
        .ssh
        .pin(&env.ssh.probe(&target).await.unwrap())
        .await
        .unwrap();
    assert_eq!(
        env.ssh
            .detect_os_with_password(&pinned, &Secret::new("nope".into()))
            .await,
        Err(SshError::AuthFailed)
    );
}
