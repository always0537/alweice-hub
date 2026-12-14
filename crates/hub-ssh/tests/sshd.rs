//! The sshd container and the tools that drive it (`hub_ssh::testing`). Needs
//! `HUB_TEST_SSHD_IMAGE` (see `testing`); the tests that put a Linux `alweice-hub` in the
//! container run on Linux, or with `HUB_TEST_SSHD_EXE`.

#![cfg(feature = "test-hooks")]

use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, TcpStream};
use std::process::{Command, Stdio};
use std::time::Duration;

use hub_client::testing::fake_release::FakeRelease;
use hub_ssh::testing::{Account, IMAGE_ENV, Sshd};

const HELPER_ENV: &str = "HUB_TEST_HELPER";

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// With `HUB_TEST_HELPER=no-image` this test executable, run with this test's name and without
/// `HUB_TEST_SSHD_IMAGE`, checks that no container is started.
#[test]
fn helper_no_image() {
    if std::env::var(HELPER_ENV).as_deref() != Ok("no-image") {
        return;
    }
    assert!(Sshd::start().is_none());
}

#[test]
fn without_the_image_variable_nothing_starts() {
    for value in [None, Some("")] {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["helper_no_image", "--exact", "--nocapture"])
            .env(HELPER_ENV, "no-image")
            .stdin(Stdio::null());
        match value {
            None => cmd.env_remove(IMAGE_ENV),
            Some(v) => cmd.env(IMAGE_ENV, v),
        };
        let out = cmd.output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{stderr}");
        assert!(
            stderr.contains("skipped: HUB_TEST_SSHD_IMAGE is not set"),
            "{stderr}"
        );
    }
}

/// Whether sshd's banner comes on `127.0.0.1:port` within 3 seconds.
fn banner(port: u16) -> bool {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut buf = [0u8; 8];
    stream.read_exact(&mut buf).is_ok() && &buf == b"SSH-2.0-"
}

fn container_exists(id: &str) -> bool {
    let out = Command::new("docker")
        .args([
            "ps",
            "-a",
            "-q",
            "--no-trunc",
            "--filter",
            &format!("id={id}"),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    !stdout(&out).is_empty()
}

#[test]
fn starts_runs_commands_and_is_removed_when_dropped() {
    let Some(sshd) = Sshd::start() else { return };
    let id = sshd.id().to_string();
    assert!(container_exists(&id));
    assert_eq!(stdout(&sshd.exec(Account::Key, "id -un")), "keyuser");
    assert_eq!(stdout(&sshd.exec(Account::Password, "id -un")), "pwuser");
    assert_eq!(stdout(&sshd.exec(Account::Root, "id -un")), "root");
    assert_eq!(
        sshd.target(Account::Key),
        format!("keyuser@127.0.0.1:{}", sshd.port())
    );
    assert!(sshd.host_fingerprint().starts_with("SHA256:"));
    assert!(sshd.sshd_log().contains("Server listening on"));
    assert!(sshd.client_key().is_file());
    drop(sshd);
    assert!(!container_exists(&id));
}

#[test]
fn the_host_key_can_be_replaced() {
    let Some(sshd) = Sshd::start() else { return };
    let before = sshd.host_fingerprint();
    sshd.replace_host_key();
    assert_ne!(sshd.host_fingerprint(), before);
}

#[test]
fn the_network_can_be_cut_and_restored() {
    let Some(sshd) = Sshd::start() else { return };
    assert!(banner(sshd.port()));
    sshd.disconnect_network();
    assert!(!banner(sshd.port()), "the cut container still answers");
    sshd.reconnect_network();
    assert!(banner(sshd.port()));
    // reconnect_network waits for the banner on the same port of this machine.
    assert_eq!(stdout(&sshd.exec(Account::Key, "echo back")), "back");
}

#[test]
fn accounts_passwords_keys_and_session_variables() {
    let Some(sshd) = Sshd::start() else { return };
    let keys = "test -f ~/.ssh/authorized_keys && echo yes || echo no";
    assert_eq!(stdout(&sshd.exec(Account::Key, keys)), "yes");
    assert_eq!(stdout(&sshd.exec(Account::Password, keys)), "no");
    sshd.remove_authorized_keys(Account::Key);
    assert_eq!(stdout(&sshd.exec(Account::Key, keys)), "no");
    sshd.set_password(Account::Password, "another-Pw2");
    sshd.set_session_env(&[("HUB_TEST_X", "a b")]);
    let env = sshd.exec(Account::Root, "cat /etc/environment");
    assert!(
        stdout(&env).contains("HUB_TEST_X=\"a b\""),
        "{}",
        stdout(&env)
    );
}

#[test]
fn a_container_reaches_a_fake_release_server_here() {
    let Some(sshd) = Sshd::start() else { return };
    let server = FakeRelease::start_on(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    server.put_file("/install.sh", b"echo installed\n");
    let url = format!("{}/install.sh", server.base_for(Sshd::host_gateway()));
    let out = sshd.exec(Account::Key, &format!("curl -fsS '{url}'"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "echo installed\n");
    assert_eq!(server.requests(), ["/install.sh"]);
}

#[test]
fn a_hub_installed_in_the_container_runs() {
    let Some(sshd) = Sshd::start() else { return };
    if Sshd::linux_exe().is_none() {
        eprintln!("skipped: no Linux alweice-hub (HUB_TEST_SSHD_EXE)");
        return;
    }
    let status = sshd.install_hub(Account::Key);
    assert_eq!(status["running"], true, "{status}");
    assert!(status["port"].is_u64(), "{status}");
    assert_eq!(sshd.hub_status(Account::Key), status);
}
