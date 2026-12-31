#![cfg(feature = "test-hooks")]

mod common;

use std::time::{Duration, Instant};

use common::{Env, eventually, no_askpass};
use hub_ssh::testing::Account;
use hub_ssh::{RemoteCmd, Ssh, SshError};

#[tokio::test]
async fn pinned_keys_are_checked() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let hello = RemoteCmd::sh("echo 'hello there'");
    let out = env
        .ssh
        .exec(&pinned, &hello, hub_ssh::DEFAULT_TIMEOUT)
        .await
        .unwrap();
    assert_eq!(out.stdout, "hello there\n");
    assert_eq!(out.code, 0);

    let failing = RemoteCmd::sh("echo out; echo err >&2; exit 3");
    assert_eq!(
        env.ssh
            .exec(&pinned, &failing, hub_ssh::DEFAULT_TIMEOUT)
            .await,
        Err(SshError::Remote {
            code: 3,
            stdout_tail: "out\n".into(),
            stderr_tail: "err\n".into(),
        })
    );

    let other = tempfile::tempdir().unwrap();
    env.sshd.put_hub_key(other.path());
    let stranger =
        Ssh::new(other.path().to_path_buf(), no_askpass()).with_config_file(env.config.clone());
    assert_eq!(
        stranger
            .exec(&pinned, &hello, hub_ssh::DEFAULT_TIMEOUT)
            .await,
        Err(SshError::HostKeyUnknown)
    );

    env.sshd.replace_host_key();
    assert_eq!(
        env.ssh
            .exec(&pinned, &hello, hub_ssh::DEFAULT_TIMEOUT)
            .await,
        Err(SshError::HostKeyChanged)
    );

    env.ssh.forget_host_key(&pinned.alias).await.unwrap();
    assert_eq!(
        env.ssh
            .exec(&pinned, &hello, hub_ssh::DEFAULT_TIMEOUT)
            .await,
        Err(SshError::HostKeyUnknown)
    );
}

#[tokio::test]
async fn a_command_that_runs_too_long_is_ended() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let started = Instant::now();
    let slow = RemoteCmd::sh("sleep 60");
    assert_eq!(
        env.ssh.exec(&pinned, &slow, Duration::from_secs(3)).await,
        Err(SshError::Timeout)
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    let log = env.sshd.sshd_log();
    let port = log
        .lines()
        .rfind(|l| l.starts_with("Starting session: command for keyuser"))
        .and_then(|l| l.split(" port ").nth(1)?.split_whitespace().next())
        .unwrap_or_else(|| panic!("no session in {log}"))
        .to_string();
    let closed = |log: &str| {
        log.lines().any(|l| {
            l.ends_with(&format!(" port {port}"))
                && (l.starts_with("Connection closed by")
                    || l.starts_with("Connection reset by")
                    || l.starts_with("Disconnected from"))
        })
    };
    assert!(
        eventually(Duration::from_secs(15), || closed(&env.sshd.sshd_log())),
        "{}",
        env.sshd.sshd_log()
    );
}
