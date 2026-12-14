//! `resolve`, `probe`, `pin`, `exec`, `detect_os` against the sshd container, with the real
//! ssh of this machine (Windows: the system OpenSSH). Needs `HUB_TEST_SSHD_IMAGE`.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::{Duration, Instant};

use common::{Env, eventually, no_askpass, text};
use hub_ssh::testing::Account;
use hub_ssh::{Pinned, RemoteCmd, RemoteOs, Resolved, Ssh, SshError, parse_target};

#[tokio::test]
async fn resolve_reads_the_target_and_the_config() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let port = env.sshd.port();
    let direct = parse_target(&env.sshd.target(Account::Key)).unwrap();
    let want = Resolved {
        host: "127.0.0.1".into(),
        port,
        user: "keyuser".into(),
    };
    assert_eq!(env.ssh.resolve(&direct).await, Ok(want.clone()));

    std::fs::write(
        &env.config,
        format!("Host test-box\n  HostName 127.0.0.1\n  Port {port}\n  User keyuser\n"),
    )
    .unwrap();
    let alias = parse_target("test-box").unwrap();
    assert_eq!(env.ssh.resolve(&alias).await, Ok(want));
    assert_eq!(env.ssh.config_hosts(), ["test-box"]);
}

#[tokio::test]
async fn probe_shows_the_host_key_and_whether_the_key_works() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let key = env
        .ssh
        .probe(&parse_target(&env.sshd.target(Account::Key)).unwrap())
        .await
        .unwrap();
    assert!(key.alias.starts_with("alweice-"), "{}", key.alias);
    assert_eq!(key.key_type, "ssh-ed25519");
    assert_eq!(key.fingerprint, env.sshd.host_fingerprint());
    assert!(
        key.host_key_line
            .starts_with(&format!("{} ssh-ed25519 ", key.alias)),
        "{}",
        key.host_key_line
    );
    assert!(key.key_works);

    let password_only = env
        .ssh
        .probe(&parse_target(&env.sshd.target(Account::Password)).unwrap())
        .await
        .unwrap();
    assert!(!password_only.key_works);
    assert_eq!(password_only.fingerprint, key.fingerprint);
    assert_ne!(password_only.alias, key.alias);

    // Nothing was pinned, and no temporary file is left.
    let ssh_dir = env.data_dir().join("ssh");
    let mut names: Vec<String> = std::fs::read_dir(&ssh_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["id_ed25519", "id_ed25519.pub"]);
}

#[tokio::test]
async fn probe_of_a_closed_port_is_unreachable() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let target = parse_target(&format!("keyuser@127.0.0.1:{port}")).unwrap();
    assert_eq!(env.ssh.probe(&target).await, Err(SshError::Unreachable));
}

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

    // Another Hub data folder has not pinned the alias.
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
async fn output_is_capped_at_64_kb() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let big = RemoteCmd::sh(
        "head -c 100000 /dev/zero | tr '\\000' a; echo END; \
         head -c 100000 /dev/zero | tr '\\000' b >&2; echo END >&2",
    );
    let out = env
        .ssh
        .exec(&pinned, &big, hub_ssh::DEFAULT_TIMEOUT)
        .await
        .unwrap();
    assert_eq!(out.stdout.len(), 64 * 1024);
    assert!(out.stdout.ends_with("aaaEND\n"));
    assert_eq!(out.stderr.len(), 64 * 1024);
    assert!(out.stderr.ends_with("bbbEND\n"));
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
    // The ssh process is gone: the connection of that session closed while `sleep 60` still
    // ran, which sshd logs.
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

#[tokio::test]
async fn detect_os_finds_linux_and_its_cpu() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let arch = text(&env.sshd.exec(Account::Key, "uname -m").stdout);
    assert_eq!(
        env.ssh.detect_os(&pinned).await,
        Ok(RemoteOs::Linux { arch })
    );
}

#[tokio::test]
async fn an_unpinned_alias_is_unknown() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = Pinned {
        target: parse_target(&env.sshd.target(Account::Key)).unwrap(),
        alias: "alweice-01NOTPINNED0000000000000".into(),
    };
    assert_eq!(
        env.ssh
            .exec(&pinned, &RemoteCmd::sh("true"), hub_ssh::DEFAULT_TIMEOUT)
            .await,
        Err(SshError::HostKeyUnknown)
    );
}
