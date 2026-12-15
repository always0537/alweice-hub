use super::*;

#[test]
fn debug_and_channel_lines_are_left_out_and_the_session_start_is_seen() {
    let stderr = Stderr::default();
    stderr.add_line("debug1: Local forwarding listening on 127.0.0.1 port 50999.");
    assert!(!stderr.started.load(Ordering::SeqCst));
    stderr.add_line("channel 2: open failed: connect failed: Connection refused");
    stderr.add_line("debug1: Entering interactive session.");
    assert!(stderr.started.load(Ordering::SeqCst));
    stderr.add_line("Timeout, server 127.0.0.1 not responding.");
    assert_eq!(
        stderr.snapshot(),
        "Timeout, server 127.0.0.1 not responding.\n"
    );
}

#[test]
fn the_forward_warning_is_kept() {
    let stderr = Stderr::default();
    for line in [
        "debug1: Local forwarding listening on 127.0.0.1 port 5000.",
        "bind [127.0.0.1]:5000: Address already in use",
        "channel_setup_fwd_listener_tcpip: cannot listen to port: 5000",
        "Could not request local forwarding.",
    ] {
        stderr.add_line(line);
    }
    assert!(classify::forward_failed(&stderr.forward_warnings(), 5000));
    assert_eq!(stderr.snapshot(), "");
    assert!(!classify::forward_failed(&stderr.forward_warnings(), 5001));
}

#[test]
fn a_free_port_is_free() {
    // Alone: no other test of this binary starts a process meanwhile (see `CHILDREN`).
    let _alone = crate::tests::CHILDREN.blocking_write();
    let port = free_port().unwrap();
    assert_ne!(port, 0);
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
}

/// A program that reads its stdin to the end, then exits.
fn reads_stdin() -> tokio::process::Command {
    if cfg!(windows) {
        let mut cmd = tokio::process::Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$null = [Console]::In.ReadToEnd()",
        ]);
        cmd
    } else {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", "cat >/dev/null"]);
        cmd
    }
}

/// The forward's stdin is a pipe held open (with the null device, the remote command would
/// end at once), and closing it lets the command end.
#[tokio::test]
async fn the_command_waits_for_its_stdin_to_close() {
    let _children = crate::tests::CHILDREN.read().await;
    let mut started = Started::spawn(reads_stdin()).unwrap();
    assert!(started.stdin.is_some());
    // Checks that something does not happen: no event says "still waiting", so a while of
    // real time it is (a child process does not follow a paused Tokio clock).
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        started.child.try_wait().unwrap().is_none(),
        "it did not wait"
    );
    drop(started.stdin.take());
    let status = tokio::time::timeout(Duration::from_secs(20), started.child.wait())
        .await
        .expect("it ends once its stdin is closed")
        .unwrap();
    assert!(status.success());
}

/// A `LocalForward` of the user's config that Windows refused, then a lost connection: the
/// tunnel's error is the lost connection, not a refused login.
#[test]
fn a_refused_config_forward_does_not_read_as_a_refused_login() {
    let stderr = Stderr::default();
    for line in [
        "bind [127.0.0.1]:55629: Permission denied",
        "channel_setup_fwd_listener_tcpip: cannot listen to port: 55629",
        "debug1: Entering interactive session.",
        "Timeout, server 127.0.0.1 not responding.",
    ] {
        stderr.add_line(line);
    }
    assert_eq!(
        classify::classify(Some(255), String::new(), stderr.snapshot()),
        Err(SshError::Timeout)
    );
}
