//! The fixtures are the stderr of real runs, recorded byte for byte (see
//! `tests/fixtures/stderr/README.md`); the file name ends in the exit code.

use super::*;

macro_rules! fixture {
    ($client:literal, $name:literal) => {
        (
            concat!($client, "/", $name),
            include_bytes!(concat!("../../tests/fixtures/stderr/", $client, "/", $name)).as_slice(),
        )
    };
}

fn code_of(name: &str) -> i32 {
    let stem = name.strip_suffix(".txt").unwrap();
    stem.rsplit('.').next().unwrap().parse().unwrap()
}

fn run(name: &str, stderr: &[u8]) -> Result<Output, SshError> {
    // The Windows resolver message is in the system's code page, not UTF-8.
    let stderr = String::from_utf8_lossy(stderr).into_owned();
    classify(Some(code_of(name)), String::new(), stderr)
}

#[test]
fn the_recorded_failures_of_both_clients() {
    let cases = [
        (fixture!("linux", "resolve.255.txt"), SshError::Unreachable),
        (fixture!("win32", "resolve.255.txt"), SshError::Unreachable),
        (fixture!("linux", "refused.255.txt"), SshError::Unreachable),
        (fixture!("win32", "refused.255.txt"), SshError::Unreachable),
        (fixture!("linux", "timeout.255.txt"), SshError::Timeout),
        (fixture!("win32", "timeout.255.txt"), SshError::Timeout),
        (fixture!("linux", "auth.255.txt"), SshError::AuthFailed),
        (fixture!("win32", "auth.255.txt"), SshError::AuthFailed),
        (
            fixture!("linux", "changed.255.txt"),
            SshError::HostKeyChanged,
        ),
        (
            fixture!("win32", "changed.255.txt"),
            SshError::HostKeyChanged,
        ),
        (
            fixture!("linux", "unknown.255.txt"),
            SshError::HostKeyUnknown,
        ),
        (
            fixture!("win32", "unknown.255.txt"),
            SshError::HostKeyUnknown,
        ),
        (fixture!("linux", "server_alive.255.txt"), SshError::Timeout),
        (fixture!("win32", "server_alive.255.txt"), SshError::Timeout),
    ];
    for ((name, stderr), want) in cases {
        assert_eq!(run(name, stderr), Err(want), "{name}");
    }
}

#[test]
fn another_exit_code_is_the_remote_commands() {
    for (name, stderr) in [
        fixture!("linux", "remote.127.txt"),
        fixture!("win32", "remote.127.txt"),
    ] {
        assert_eq!(
            run(name, stderr),
            Err(SshError::Remote {
                code: 127,
                stdout_tail: String::new(),
                stderr_tail: "sh: 1: nonexistent-cmd: not found\n".to_string(),
            }),
            "{name}"
        );
    }
    // A remote command may exit 255 itself; without ssh's words it stays the remote's.
    assert_eq!(
        classify(Some(255), "out".into(), "my own error\n".into()),
        Err(SshError::Remote {
            code: 255,
            stdout_tail: "out".into(),
            stderr_tail: "my own error\n".into(),
        })
    );
    assert_eq!(
        classify(None, String::new(), String::new()),
        Err(SshError::Remote {
            code: -1,
            stdout_tail: String::new(),
            stderr_tail: String::new(),
        })
    );
}

#[test]
fn exit_zero_is_the_output() {
    assert_eq!(
        classify(Some(0), "hello\n".into(), "warning\n".into()),
        Ok(Output {
            code: 0,
            stdout: "hello\n".into(),
            stderr: "warning\n".into(),
        })
    );
}

#[test]
fn a_busy_local_port_is_seen_in_the_forward_warning() {
    // The ports the recordings used.
    for ((name, stderr), port) in [
        (fixture!("linux", "forward_busy.0.txt"), 5000),
        (fixture!("win32", "forward_busy.0.txt"), 59200),
    ] {
        let stderr = String::from_utf8_lossy(stderr);
        assert!(forward_failed(&stderr, port), "{name}");
        // Another forward of the same run (a LocalForward of the user's config) is not ours.
        assert!(!forward_failed(&stderr, port + 1), "{name}");
    }
    assert!(!forward_failed(
        "Warning: Permanently added 'x' (ED25519) to the list of known hosts.\r\n",
        22
    ));
}

#[test]
fn the_tails_keep_the_last_2_kb() {
    let long = format!("{}end", "x".repeat(5000));
    let SshError::Remote {
        stdout_tail,
        stderr_tail,
        ..
    } = classify(Some(3), long.clone(), long).unwrap_err()
    else {
        panic!("not Remote");
    };
    assert_eq!(stdout_tail.len(), TAIL);
    assert!(stdout_tail.ends_with("xend"));
    assert_eq!(stderr_tail, stdout_tail);
    // Never in the middle of a character.
    let wide = "é".repeat(2000);
    let cut = tail(&wide, 2047);
    assert_eq!(cut.len(), 2046);
}
