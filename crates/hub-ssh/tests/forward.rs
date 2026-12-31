#![cfg(feature = "test-hooks")]

mod common;

use std::io::Read;
use std::net::TcpStream;
use std::time::Duration;

use common::{Env, eventually, no_askpass};
use hub_ssh::testing::Account;
use hub_ssh::{RemoteCmd, Tunnel};

fn waiting_cat() -> RemoteCmd {
    RemoteCmd::sh("cat >/dev/null")
}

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
    tokio::time::sleep(Duration::from_secs(25)).await;
    assert!(banner(tunnel.local_port));
    tunnel.close().await;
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
