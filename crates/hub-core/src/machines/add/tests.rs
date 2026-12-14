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

#[test]
fn the_install_log_is_the_last_one_the_output_names() {
    let output = "Downloading...\nAlweice Hub did not start: x. Log: /home/a/.alweice-hub/logs/core.log\n\
                  install failed at port: busy. Log: /home/a/.alweice-hub/logs/install.log\n";
    assert_eq!(
        install_log_path(output).as_deref(),
        Some("/home/a/.alweice-hub/logs/install.log")
    );
    assert_eq!(install_log_path("Checksum mismatch: x\n"), None);
    assert_eq!(install_log_path("Log: \n"), None);
}

fn failure(stop: Stop) -> (ApiError, Option<String>) {
    match stop {
        Stop::Failed { error, log } => (error, log),
        Stop::NeedsPassword => panic!("needs_password"),
    }
}

#[test]
fn a_failed_install_carries_the_end_of_its_output() {
    let (error, log) = failure(install_error(SshError::Remote {
        code: 1,
        stdout_tail: "out\n".into(),
        stderr_tail: "Checksum mismatch: alweice-hub-x86_64-unknown-linux-musl\n".into(),
    }));
    assert_eq!(error.code, "INSTALL_FAILED");
    assert_eq!(error.message, "Install failed on the machine.");
    assert_eq!(
        log.as_deref(),
        Some("out\nChecksum mismatch: alweice-hub-x86_64-unknown-linux-musl\n")
    );

    let (error, _) = failure(install_error(SshError::Remote {
        code: 1,
        stdout_tail: String::new(),
        stderr_tail: "Install failed at port: busy. Log: /h/.alweice-hub/logs/install.log".into(),
    }));
    assert_eq!(
        error.message,
        "Install failed on the machine. Log: /h/.alweice-hub/logs/install.log"
    );

    let long = "é".repeat(3000);
    let (_, log) = failure(install_error(SshError::Remote {
        code: 1,
        stdout_tail: long.clone(),
        stderr_tail: long,
    }));
    let log = log.unwrap();
    assert!(log.len() <= INSTALL_LOG_MAX && log.len() > INSTALL_LOG_MAX - 2);

    let (error, log) = failure(install_error(SshError::Timeout));
    assert_eq!((error.code, log.as_deref()), ("INSTALL_FAILED", Some("")));
    let (error, log) = failure(install_error(SshError::Unreachable));
    assert_eq!((error.code, log), ("UNREACHABLE", None));
}

#[test]
fn the_install_downloads_from_the_base_it_is_given() {
    for kind in [RemoteKind::Linux, RemoteKind::Windows] {
        let cmd = kind.install("http://host.docker.internal:4321").unwrap();
        let arg = cmd.to_ssh_arg();
        assert!(!arg.contains("{base}"), "{arg}");
        assert!(kind.install("http://x/'; rm -rf ~").is_err());
    }
    let linux = RemoteKind::Linux
        .install(INSTALL_BASE)
        .unwrap()
        .to_ssh_arg();
    assert!(linux.starts_with("sh -c 'setsid -w sh -c "), "{linux}");
    assert!(
        linux.contains("https://always0537.github.io/alweice-hub/install.sh"),
        "{linux}"
    );
    assert!(linux.contains("--port auto"), "{linux}");
    assert!(!linux.contains("--with-web"), "{linux}");
}

#[test]
fn a_hub_with_this_hubs_id_is_this_hub() {
    assert!(is_self(Some("01J"), Some("01J")));
    assert!(!is_self(Some("01J"), Some("01K")));
    assert!(!is_self(Some("01J"), None));
    // An old remote reports no id: it cannot be told apart that way.
    assert!(!is_self(None, None));
    assert!(!is_self(None, Some("01J")));
}

#[test]
fn a_machine_is_known_by_its_hub_id_else_by_its_login() {
    assert_eq!(dedupe_key(Some("01J"), "wc@h:22"), "01J");
    assert_eq!(dedupe_key(None, "wc@h:22"), "wc@h:22");
}

#[test]
fn a_target_is_kept_as_it_reads_back() {
    for raw in [
        "dev-box",
        "wc@10.0.0.5",
        "wc@10.0.0.5:2222",
        "h:22",
        "wc@[fe80::1]:22",
    ] {
        let t = parse_target(raw).unwrap();
        assert_eq!(target_text(&t), raw);
        assert_eq!(parse_target(&target_text(&t)).unwrap(), t);
    }
}

#[test]
fn a_remote_core_out_of_reach_ends_the_hub_step_with_its_code() {
    let offline = |reason| OpenError::Offline {
        reason,
        detail: String::new(),
    };
    let cases = [
        (Reason::Timeout, "TIMEOUT"),
        (Reason::AuthFailed, "AUTH_FAILED"),
        (Reason::HostKeyChanged, "HOST_KEY_MISMATCH"),
        (Reason::HostKeyUnknown, "HOST_KEY_UNKNOWN"),
        (Reason::SshMissing, "SSH_MISSING"),
        (Reason::Unreachable, "UNREACHABLE"),
        (Reason::StartFailed, "UNREACHABLE"),
        (Reason::HubMissing, "UNREACHABLE"),
    ];
    for (reason, code) in cases {
        assert_eq!(open_error(offline(reason)).code, code, "{reason:?}");
    }
}

#[test]
fn only_a_hub_this_job_installed_is_removed_and_only_when_it_is_not_kept() {
    use Step::*;
    // A hub that was there before: never.
    for step in [Connect, System, Hub, ConnectHub] {
        for cancelled in [false, true] {
            for adding in [false, true] {
                assert!(!purges(false, step, cancelled, adding), "{step:?}");
            }
        }
    }
    // Cancelled once the install began, adding or redeploying.
    for step in [Install, Hub, ConnectHub] {
        assert!(purges(true, step, true, true), "{step:?}");
        assert!(purges(true, step, true, false), "{step:?}");
    }
    // A failed install keeps its log there.
    assert!(!purges(true, Install, false, true));
    // Adding that fails after the install: no machine, so no hub left behind.
    assert!(purges(true, Hub, false, true));
    assert!(purges(true, ConnectHub, false, true));
    // A redeploy that fails later keeps it: the machine is still on the list.
    assert!(!purges(true, Hub, false, false));
    assert!(!purges(true, ConnectHub, false, false));
}

#[test]
fn a_cancel_reaches_the_job_once() {
    let jobs = Jobs::default();
    let (id, cancelled) = jobs.start("wc@h:22".into()).unwrap();
    assert!(!*cancelled.borrow());
    assert!(jobs.cancel(&id));
    assert!(*cancelled.borrow());
    assert!(!jobs.cancel("nope"));
    jobs.finish(&id);
    assert!(!jobs.cancel(&id));
}

#[test]
fn a_data_folder_that_was_there_outlives_the_removal() {
    for kind in [RemoteKind::Linux, RemoteKind::Windows] {
        let kept = removal(kind, true).to_ssh_arg();
        let made = removal(kind, false).to_ssh_arg();
        assert_eq!(kept, kind.uninstall().to_ssh_arg());
        assert_eq!(made, kind.purge().to_ssh_arg());
    }
    assert!(
        !RemoteKind::Linux
            .uninstall()
            .to_ssh_arg()
            .contains("--purge")
    );
}
