#![cfg(feature = "test-hooks")]

mod common;

use common::{Env, no_askpass};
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
