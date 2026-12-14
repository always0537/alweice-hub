//! `forward` and `Tunnel` against the sshd container: the local port reaches the container's
//! sshd (port 22), with `cat >/dev/null` as the remote command that waits for its stdin. Needs
//! `HUB_TEST_SSHD_IMAGE`.

#![cfg(feature = "test-hooks")]

mod common;

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use common::{Env, eventually, no_askpass, text};
use hub_ssh::testing::Account;
use hub_ssh::{RemoteCmd, SshError, Tunnel};

fn waiting_cat() -> RemoteCmd {
    RemoteCmd::sh("cat >/dev/null")
}

/// Whether the forwarded port answers with sshd's banner.
fn banner(port: u16) -> bool {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut buf = [0u8; 8];
    stream.read_exact(&mut buf).is_ok() && &buf == b"SSH-2.0-"
}

fn listens(port: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2)).is_ok()
}

/// Whether keyuser's `cat` runs in the container (looked for with `docker exec`, not over the
/// network).
fn remote_cat(env: &Env) -> bool {
    env.sshd
        .exec(Account::Key, "pgrep -u keyuser -x cat")
        .status
        .success()
}

fn gone(pid: u32) -> bool {
    !hub_platform::native().is_alive(pid)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_local_port_reaches_the_remote_port_and_stays_open() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let tunnel = env.ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap();
    assert!(banner(tunnel.local_port));
    // Idle for a while: nothing (a thread that started ssh going away, keepalives) ends it.
    tokio::time::sleep(Duration::from_secs(25)).await;
    assert!(banner(tunnel.local_port));
    tunnel.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_network_is_noticed_within_15_seconds() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let mut tunnel = env.ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap();
    env.sshd.disconnect_network();
    let why = tokio::time::timeout(Duration::from_secs(15), tunnel.closed())
        .await
        .expect("closed() within 15 seconds");
    assert_eq!(why, SshError::Timeout);
    env.sshd.reconnect_network();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_local_port_is_replaced() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let busy_port = busy.local_addr().unwrap().port();
    let ssh = env.ssh.clone().with_forward_ports(vec![busy_port]);
    let tunnel = ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap();
    assert_ne!(tunnel.local_port, busy_port);
    assert!(banner(tunnel.local_port));
    tunnel.close().await;

    let more: Vec<TcpListener> = (0..2)
        .map(|_| TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let all_busy = std::iter::once(busy_port)
        .chain(more.iter().map(|l| l.local_addr().unwrap().port()))
        .collect();
    let ssh = env.ssh.clone().with_forward_ports(all_busy);
    assert_eq!(
        ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap_err(),
        SshError::ForwardFailed
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn close_ends_ssh_and_the_remote_command() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let tunnel = env.ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap();
    let port = tunnel.local_port;
    let pid = tunnel.ssh_pid().unwrap();
    assert!(eventually(Duration::from_secs(10), || remote_cat(&env)));
    tunnel.close().await;
    assert!(gone(pid), "ssh {pid} still runs");
    assert!(!listens(port));
    assert!(
        eventually(Duration::from_secs(10), || !remote_cat(&env)),
        "{}",
        text(&env.sshd.exec(Account::Root, "ps -ef").stdout)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_tunnel_ends_the_remote_command() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let tunnel: Tunnel = env.ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap();
    let pid = tunnel.ssh_pid().unwrap();
    assert!(eventually(Duration::from_secs(10), || remote_cat(&env)));
    drop(tunnel);
    assert!(eventually(Duration::from_secs(10), || gone(pid)));
    assert!(eventually(Duration::from_secs(10), || !remote_cat(&env)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_network_ends_the_remote_command_too() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let mut tunnel = env.ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap();
    assert!(eventually(Duration::from_secs(10), || remote_cat(&env)));
    env.sshd.disconnect_network();
    // The container's sshd drops the client after its own keepalives (4 s, twice).
    assert!(eventually(Duration::from_secs(20), || !remote_cat(&env)));
    let _ = tokio::time::timeout(Duration::from_secs(20), tunnel.closed()).await;
    env.sshd.reconnect_network();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_command_that_ends_closes_the_tunnel() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let pinned = env.pinned(Account::Key).await;
    let missing = RemoteCmd::sh("sleep 3; no-such-hub-command");
    let mut tunnel = env.ssh.forward(&pinned, 22, &missing).await.unwrap();
    match tokio::time::timeout(Duration::from_secs(20), tunnel.closed())
        .await
        .unwrap()
    {
        SshError::Remote { code, .. } => assert_eq!(code, 127),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_host_key_is_not_retried() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let mut pinned = env.pinned(Account::Key).await;
    pinned.alias = "alweice-01notpinned000000000000".into();
    assert_eq!(
        env.ssh
            .forward(&pinned, 22, &waiting_cat())
            .await
            .unwrap_err(),
        SshError::HostKeyUnknown
    );
}

/// A `LocalForward` of the user's config for the host whose port is taken (for example by the
/// user's own ssh session to it) makes ssh warn about that port; the hub's own port works.
#[tokio::test(flavor = "multi_thread")]
async fn a_failing_local_forward_of_the_config_is_not_ours() {
    let Some(env) = Env::start(no_askpass()) else {
        return;
    };
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    std::fs::write(
        &env.config,
        format!(
            "Host test-box\n  HostName 127.0.0.1\n  Port {}\n  User keyuser\n  \
             LocalForward 127.0.0.1:{taken_port} 127.0.0.1:22\n",
            env.sshd.port()
        ),
    )
    .unwrap();
    let probe = env
        .ssh
        .probe(&hub_ssh::parse_target("test-box").unwrap())
        .await
        .unwrap();
    let pinned = env.ssh.pin(&probe).await.unwrap();
    let tunnel = env.ssh.forward(&pinned, 22, &waiting_cat()).await.unwrap();
    assert!(banner(tunnel.local_port));
    tunnel.close().await;
}
