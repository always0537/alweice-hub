use super::*;

macro_rules! fixture {
    ($name:literal) => {
        String::from_utf8_lossy(include_bytes!(concat!(
            "../../tests/fixtures/detect/",
            $name
        )))
        .into_owned()
    };
}

#[test]
fn the_recorded_detect_output_of_each_shell() {
    assert_eq!(shell(&fixture!("linux_sh.txt")), Some(RemoteShell::Sh));
    assert_eq!(
        shell(&fixture!("linux_ssh_bash.txt")),
        Some(RemoteShell::Sh)
    );
    assert_eq!(shell(&fixture!("windows_cmd.txt")), Some(RemoteShell::Cmd));
    assert_eq!(
        shell(&fixture!("windows_powershell.txt")),
        Some(RemoteShell::PowerShell)
    );
}

#[test]
fn other_output_is_no_known_shell() {
    for stdout in [
        "",
        "hub-detect\n",
        "PSHOME: Undefined variable.\n",
        "hub-detect %OS% /opt/x\n",
        "something else\nhub-detect %OS%\n",
    ] {
        assert_eq!(shell(stdout), None, "{stdout:?}");
    }
}

#[test]
fn the_recorded_answers_to_the_question() {
    assert_eq!(
        os(RemoteShell::Sh, &fixture!("linux_uname.txt")),
        Some(RemoteOs::Linux {
            arch: "x86_64".into()
        })
    );
    let windows = Some(RemoteOs::Windows {
        build: 26300,
        arch: "AMD64".into(),
    });
    assert_eq!(
        os(RemoteShell::Cmd, &fixture!("windows_build_arch.txt")),
        windows
    );
    assert_eq!(
        os(RemoteShell::PowerShell, &fixture!("windows_build_arch.txt")),
        windows
    );
}

#[test]
fn other_systems_are_not_read() {
    assert_eq!(os(RemoteShell::Sh, "Darwin arm64\n"), None);
    assert_eq!(os(RemoteShell::Sh, "Linux\n"), None);
    assert_eq!(os(RemoteShell::Sh, ""), None);
    assert_eq!(os(RemoteShell::PowerShell, "x\r\nAMD64\r\n"), None);
    assert_eq!(os(RemoteShell::Cmd, "26300\r\n"), None);
    assert_eq!(
        os(RemoteShell::Sh, "Linux aarch64\n"),
        Some(RemoteOs::Linux {
            arch: "aarch64".into()
        })
    );
}

#[test]
fn the_questions_are_wrapped_for_their_shell() {
    assert_eq!(question(RemoteShell::Sh).to_ssh_arg(), "sh -c 'uname -sm'");
    for s in [RemoteShell::Cmd, RemoteShell::PowerShell] {
        assert!(
            question(s)
                .to_ssh_arg()
                .starts_with("powershell -NoProfile -NonInteractive -EncodedCommand ")
        );
    }
}
