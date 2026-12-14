use super::*;

fn linux(arch: &str) -> RemoteOs {
    RemoteOs::Linux {
        arch: arch.to_string(),
    }
}

fn windows(build: u32, arch: &str) -> RemoteOs {
    RemoteOs::Windows {
        build,
        arch: arch.to_string(),
    }
}

#[test]
fn only_the_systems_the_hub_is_built_for_are_supported() {
    for os in [linux("x86_64"), linux("aarch64"), windows(26100, "AMD64")] {
        assert!(supported(&os), "{os:?}");
    }
    for os in [
        linux("armv7l"),
        linux("i686"),
        windows(22631, "AMD64"),
        windows(26100, "ARM64"),
        windows(26100, "x86"),
    ] {
        assert!(!supported(&os), "{os:?}");
    }
    assert!(supported(&windows(27000, "AMD64")));
}

#[test]
fn another_system_or_shell_is_unsupported_os() {
    // What detect_os answers for macOS: neither Linux nor Windows.
    let mac = SshError::Remote {
        code: 0,
        stdout_tail: "hub-detect %OS%\nDarwin arm64\n".into(),
        stderr_tail: String::new(),
    };
    assert_eq!(detect_error(&mac).code, "UNSUPPORTED_OS");
    assert_eq!(detect_error(&SshError::AuthFailed).code, "AUTH_FAILED");
}

#[test]
fn ssh_errors_end_a_job_with_their_codes() {
    let cases = [
        (SshError::AuthFailed, "AUTH_FAILED"),
        (SshError::HostKeyChanged, "HOST_KEY_MISMATCH"),
        (SshError::HostKeyUnknown, "HOST_KEY_UNKNOWN"),
        (SshError::Unreachable, "UNREACHABLE"),
        (SshError::Timeout, "TIMEOUT"),
        (SshError::SshMissing, "SSH_MISSING"),
        (SshError::ForwardFailed, "UNREACHABLE"),
        (SshError::Io("known_hosts".into()), "UNREACHABLE"),
        (
            SshError::Remote {
                code: 2,
                stdout_tail: String::new(),
                stderr_tail: String::new(),
            },
            "UNREACHABLE",
        ),
    ];
    for (e, code) in cases {
        assert_eq!(job_error(&e).code, code, "{e:?}");
    }
}

#[test]
fn a_machine_is_told_apart_by_its_resolved_login() {
    let r = Resolved {
        host: "10.0.0.5".into(),
        port: 2222,
        user: "wc".into(),
    };
    assert_eq!(resolved_key(&r), "wc@10.0.0.5:2222");
}

#[test]
fn one_job_per_machine_at_a_time() {
    let jobs = Jobs::default();
    let (first, _) = jobs.start("wc@h:22".into()).unwrap();
    assert!(jobs.start("wc@h:22".into()).is_none());
    let (other, _) = jobs.start("wc@h:2222".into()).unwrap();
    assert_ne!(first, other);
    jobs.finish(&first);
    assert!(jobs.start("wc@h:22".into()).is_some());
}
