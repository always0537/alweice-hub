use base64::Engine;

use super::*;

fn decode_powershell(arg: &str) -> String {
    let encoded = arg
        .strip_prefix("powershell -NoProfile -NonInteractive -EncodedCommand ")
        .unwrap_or_else(|| panic!("not an encoded PowerShell command: {arg}"));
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
fn an_sh_template_is_wrapped_in_sh_c_with_its_quotes_escaped() {
    let cmd = RemoteCmd::sh("echo 'it''s' {port} && kill {pid}")
        .port("port", 7801)
        .pid("pid", 4242);
    assert_eq!(
        cmd.to_ssh_arg(),
        r"sh -c 'echo '\''it'\'''\''s'\'' 7801 && kill 4242'"
    );
}

#[test]
fn a_powershell_template_is_sent_as_utf16le_base64() {
    let template = "$p = {port}; Write-Output \"ü $p\"";
    let cmd = RemoteCmd::powershell(template).port("port", 65535);
    assert_eq!(
        decode_powershell(&cmd.to_ssh_arg()),
        "$p = 65535; Write-Output \"ü $p\""
    );
    let plain = RemoteCmd::powershell("Get-Date");
    assert_eq!(decode_powershell(&plain.to_ssh_arg()), "Get-Date");
    // Standard alphabet with padding: "Get-Date" is 16 bytes of UTF-16LE.
    assert!(plain.to_ssh_arg().ends_with("=="));
}

#[test]
fn every_placeholder_with_the_name_is_filled() {
    let cmd = RemoteCmd::sh("a {port} b {port}").port("port", 22);
    assert_eq!(cmd.to_ssh_arg(), "sh -c 'a 22 b 22'");
}

#[test]
#[should_panic(expected = "no {port}")]
fn a_missing_placeholder_is_a_bug() {
    let _ = RemoteCmd::sh("echo").port("port", 22);
}

#[test]
fn urls_take_only_plain_characters() {
    let ok = RemoteCmd::sh("curl -fsS '{url}'")
        .url("url", "http://host.docker.internal:7801/install.sh")
        .unwrap();
    assert_eq!(
        ok.to_ssh_arg(),
        r"sh -c 'curl -fsS '\''http://host.docker.internal:7801/install.sh'\'''"
    );
    for bad in [
        "",
        "http://x/'; rm -rf ~",
        "http://x/$(id)",
        "http://x/a b",
        "http://x/?a=1&b=2",
        "http://x/`id`",
        "http://x/\n",
        "http://x/\"",
    ] {
        assert_eq!(
            RemoteCmd::sh("{url}").url("url", bad),
            Err(SshError::InvalidTarget),
            "{bad:?}"
        );
    }
}

#[test]
fn key_lines_take_only_public_key_characters() {
    let key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGx+/0= alweice-hub";
    let ok = RemoteCmd::sh("echo '{key}'").line("key", key).unwrap();
    assert_eq!(ok.to_ssh_arg(), format!(r"sh -c 'echo '\''{key}'\'''"));
    for bad in [
        "",
        "ssh-ed25519 AAAA x'; id",
        "ssh-ed25519 AAAA\nid",
        "ssh-ed25519 AAAA $(id)",
        "ssh-ed25519 AAAA \"x\"",
        "ssh-ed25519 AAAA x;y",
    ] {
        assert_eq!(
            RemoteCmd::sh("{key}").line("key", bad),
            Err(SshError::InvalidTarget),
            "{bad:?}"
        );
    }
}

#[test]
fn the_detect_line_is_sent_unwrapped() {
    assert_eq!(
        RemoteCmd::detect().to_ssh_arg(),
        "echo hub-detect %OS% $PSHOME"
    );
}

#[test]
#[should_panic(expected = "takes no parameters")]
fn nothing_can_be_filled_into_the_detect_line() {
    let _ = RemoteCmd::detect().port("port", 22);
}
