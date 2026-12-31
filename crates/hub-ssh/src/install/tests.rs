use base64::Engine;

use super::*;

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHf0+/= alweice-hub";

fn windows() -> RemoteOs {
    RemoteOs::Windows {
        build: 26100,
        arch: "AMD64".into(),
    }
}

fn decoded(cmd: &RemoteCmd) -> String {
    let arg = cmd.to_ssh_arg();
    let encoded = arg
        .strip_prefix("powershell -NoProfile -NonInteractive -EncodedCommand ")
        .expect("an encoded PowerShell command");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap();
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16(&units).unwrap()
}

#[test]
fn windows_adds_the_key_for_the_right_kind_of_account() {
    let script = decoded(&add_key_command(&windows(), KEY).unwrap());
    assert!(script.contains(&format!("$key = '{KEY}'")), "{script}");
    assert!(script.contains("IsInRole([Security.Principal.SecurityIdentifier]'S-1-5-32-544')"));
    assert!(script.contains("Join-Path $env:ProgramData 'ssh\\administrators_authorized_keys'"));
    assert!(
        script
            .contains("icacls $file /inheritance:r /grant '*S-1-5-18:F' /grant '*S-1-5-32-544:F'")
    );
    assert!(script.contains("Join-Path $env:USERPROFILE '.ssh'"));
    assert!(script.contains("Join-Path $dir 'authorized_keys'"));
    assert!(script.contains("if ($lines -notcontains $key)"));
    assert!(script.contains("[IO.File]::AppendAllText"));
    assert!(!script.contains("WriteAllText"));
    assert!(!script.contains("Set-Content"));
}

#[test]
fn linux_appends_the_key_once() {
    let arg = add_key_command(
        &RemoteOs::Linux {
            arch: "x86_64".into(),
        },
        KEY,
    )
    .unwrap()
    .to_ssh_arg();
    assert!(arg.starts_with("sh -c '"), "{arg}");
    assert!(arg.contains("umask 077"));
    assert!(arg.contains(&format!(r"grep -qxF '\''{KEY}'\''")), "{arg}");
    assert!(arg.contains(">> \"$f\""));
    assert!(!arg.contains("> \"$f\"\n"));
}

#[cfg(unix)]
#[test]
fn linux_keeps_the_keys_that_were_there() {
    let _children = crate::tests::CHILDREN.blocking_read();
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    std::fs::create_dir(&ssh).unwrap();
    let file = ssh.join("authorized_keys");
    let other = "ssh-ed25519 AAAAother someone@else";
    std::fs::write(&file, other).unwrap();
    let os = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    let arg = add_key_command(&os, KEY).unwrap().to_ssh_arg();
    for _ in 0..2 {
        let status = std::process::Command::new("sh")
            .args(["-c", &arg])
            .env("HOME", home.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("{other}\n{KEY}\n")
        );
    }
}

#[test]
fn a_key_line_with_other_characters_is_refused() {
    assert_eq!(
        add_key_command(&windows(), "ssh-ed25519 AAAA'; Remove-Item x"),
        Err(SshError::InvalidTarget)
    );
}

#[test]
fn the_openssh_version_decides_the_password_login() {
    let cases = [
        ("OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2", Some((9, 5))),
        (
            "OpenSSH_9.6p1 Ubuntu-3ubuntu13.20, OpenSSL 3.0.13 30 Jan 2024",
            Some((9, 6)),
        ),
        ("OpenSSH_8.4p1 Debian-5, OpenSSL 1.1.1k", Some((8, 4))),
        ("OpenSSH_for_Windows_8.1p1, LibreSSL 3.0.2", Some((8, 1))),
        ("OpenSSH_7.4p1, OpenSSL 1.0.2k-fips", Some((7, 4))),
        ("Dropbear v2022.83", None),
        ("", None),
    ];
    for (text, want) in cases {
        assert_eq!(openssh_version(text), want, "{text}");
    }
    assert!(has_askpass_require("OpenSSH_8.4p1 Debian-5"));
    assert!(has_askpass_require("OpenSSH_10.0p2"));
    assert!(!has_askpass_require("OpenSSH_for_Windows_8.1p1"));
    assert!(!has_askpass_require("Dropbear v2022.83"));
}

/// Only parsed: running it would change this machine's own authorized keys.
#[test]
fn the_windows_script_is_valid_powershell() {
    if !cfg!(windows) {
        return;
    }
    let _children = crate::tests::CHILDREN.blocking_read();
    let script = decoded(&add_key_command(&windows(), KEY).unwrap());
    let check = "$errors = $null; \
        [void][Management.Automation.Language.Parser]::ParseInput([Console]::In.ReadToEnd(), \
        [ref]$null, [ref]$errors); if ($errors) { $errors | ForEach-Object { $_.Message }; exit 1 }";
    let mut child = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", check])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}
